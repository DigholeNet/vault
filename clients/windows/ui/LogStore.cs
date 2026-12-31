// SPDX-License-Identifier: MIT
using System.Globalization;
using System.Runtime.InteropServices;

namespace Vault.Desktop;

public sealed record LogLine(string Timestamp, string Source, string Message)
{
    public string Time => Timestamp.Length >= 19 ? Timestamp[11..19] : Timestamp;
    public override string ToString() => $"{Timestamp}  {Source}  {Message}";
}

internal static class LogStore
{
    private const string Library = "vault_diagnostics.dll";
    private delegate void Emit(IntPtr bytes, nuint size);
    [DllImport(Library)] private static extern void vault_log_append(
        [MarshalAs(UnmanagedType.LPUTF8Str)] string message, [MarshalAs(UnmanagedType.I1)] bool warning);
    [DllImport(Library)] [return: MarshalAs(UnmanagedType.I1)]
    private static extern bool vault_log_read([MarshalAs(UnmanagedType.LPUTF8Str)] string tunnel, Emit emit);
    [DllImport(Library)] [return: MarshalAs(UnmanagedType.I1)]
    private static extern bool vault_log_clear();

    // Keep disk I/O off the dispatcher and preserve order across reads and clears.
    private static readonly object Gate = new();
    private static Task tail = Task.CompletedTask;
    private static Task<T> Schedule<T>(Func<T> action)
    {
        lock (Gate)
        {
            var next = tail.ContinueWith(_ => action(), TaskScheduler.Default);
            tail = next;
            return next;
        }
    }

    internal static void Append(string message, bool warning = false) =>
        _ = Schedule(() => { vault_log_append(message, warning); return true; });

    internal static Task<bool> ClearAsync() => Schedule(vault_log_clear);

    internal static Task<string> ReadAsync(string tunnel) => Schedule(() =>
    {
        string? result = null;
        if (!vault_log_read(tunnel, (p, n) =>
            result = n == 0 ? "" : Marshal.PtrToStringUTF8(p, checked((int)n))) || result == null)
            throw new IOException("Log read failed");
        return result;
    });

    internal static string ProbeFailure(string stage, System.Text.Json.JsonElement observation)
    {
        string? kind = observation.TryGetProperty("kind", out var k) ? k.GetString() : null;
        string reason = kind switch
        {
            "timeout" => "timeout", "dns" => "DNS", "tls" => "TLS", "http" => "HTTP",
            "connect" when stage is "ping" or "ping6" => "ICMP socket",
            "connect" when stage is "dns" or "dns6" => "DNS socket",
            "connect" => "TCP connect", "permission" => "permission", "unavailable" => "unavailable",
            "invalid_response" => "invalid response", _ => "no response"
        };
        if (observation.TryGetProperty("detail", out var detail) && detail.GetString() is string text)
        {
            var match = System.Text.RegularExpressions.Regex.Match(text, @"\(os error ([0-9]{1,10})\)$");
            if (match.Success) reason += $" (Windows {match.Groups[1].Value})";
        }
        return reason;
    }

    internal static LogLine[] Parse(string merged, string app, string tunnel)
    {
        var rows = new List<LogLine>();
        foreach (var line in merged.Split('\n', StringSplitOptions.RemoveEmptyEntries))
        {
            // Shared logger format: [UTC timestamp] [level] [source] message.
            int end = line.IndexOf("] [", StringComparison.Ordinal);
            if (end <= 1 || !DateTimeOffset.TryParseExact(line[1..end], "yyyy-MM-dd HH:mm:ss.fff'Z'",
                CultureInfo.InvariantCulture, DateTimeStyles.AssumeUniversal, out var stamp)) continue;
            int source = line.IndexOf("] [", end + 3, StringComparison.Ordinal);
            if (source < 0) continue;
            int body = line.IndexOf("] ", source + 3, StringComparison.Ordinal);
            if (body < 0) continue;
            string origin = line[(source + 3)..body];
            string level = line[(end + 3)..source];
            string message = line[(body + 2)..];
            rows.Add(new(stamp.ToLocalTime().ToString("yyyy-MM-dd HH:mm:ss.fff zzz", CultureInfo.InvariantCulture),
                origin == "app" ? app : tunnel, level == "INFO" ? message : $"[{level}] {message}"));
        }
        rows.Reverse();
        return rows.ToArray();
    }
}
