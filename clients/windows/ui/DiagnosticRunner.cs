// SPDX-License-Identifier: MIT
using System.Net.NetworkInformation;
using System.Runtime.InteropServices;
using System.Text.Json;

namespace Vault.Desktop;

internal static class Diagnostics
{
    private const string Library = "vault_diagnostics.dll";
    private delegate void Progress(IntPtr bytes, nuint size);
    [DllImport(Library)] private static extern IntPtr vault_checks_new();
    [DllImport(Library)] private static extern void vault_checks_cancel(IntPtr handle);
    [DllImport(Library)] private static extern void vault_checks_free(IntPtr handle);
    [DllImport(Library)] private static extern int vault_checks_run(IntPtr handle,
        [MarshalAs(UnmanagedType.LPUTF8Str)] string json, Progress progress);

    internal sealed record Check(string Stage, int Passed, int Attempted, string State, long DurationMs);
    internal sealed record Request(string Stage, string Domain);
    internal sealed record Probe(Request Request, long DurationMs, JsonElement Observation, bool Succeeded);
    internal sealed record Routes(string[] Issues, string[] Unavailable);
    internal sealed record Snapshot(bool Running, bool Cancelled, string? ActiveStage, string State,
        string[] PlannedChecks, Check[] Checks, Probe[] Probes, Routes Routes, long DurationMs, string[] Domains);
    private static readonly JsonSerializerOptions Json = new() { PropertyNamingPolicy = JsonNamingPolicy.SnakeCaseLower };

    internal static string ContextKey(Status? status) => status switch
    {
        { Stopping: true } or { CleanupPending: true } => "",
        { Connected: true } s => $"{s.Generation}|{s.TransportGeneration}|{s.Endpoint}|{s.TunnelIpv4}|{s.TunnelIpv6}|{s.Mtu}",
        { Running: false } s => $"direct|{s.Generation}",
        _ => ""
    };

    internal static int Run(Status status, string targets, CancellationToken token, Action<Snapshot> update)
    {
        int? index = null, prefix = null;
        string[] dns = [];
        if (status.Connected)
        {
            // Never let a missing adapter silently turn a tunnel check into a direct check.
            var adapters = NetworkInterface.GetAllNetworkInterfaces()
                .Where(n => n.OperationalStatus == OperationalStatus.Up).Select(n => n.GetIPProperties());
            var adapter = adapters.FirstOrDefault(a => a.UnicastAddresses.Any(ip =>
                ip.Address.ToString() == (status.TunnelIpv4 ?? status.TunnelIpv6)));
            if (adapter == null) return 2;
            index = status.TunnelIpv4 != null ? adapter.GetIPv4Properties().Index : adapter.GetIPv6Properties().Index;
            prefix = adapter.UnicastAddresses.FirstOrDefault(ip => ip.Address.ToString() == status.TunnelIpv4)?.PrefixLength;
            dns = adapter.DnsAddresses.Select(ip => ip.ToString()).Take(8).ToArray();
        }
        string json = JsonSerializer.Serialize(new {
            session_id = 1, domains = targets.Split(',', StringSplitOptions.TrimEntries | StringSplitOptions.RemoveEmptyEntries),
            dns_servers = dns, tunnel_ipv4 = status.Connected ? status.TunnelIpv4 : null,
            tunnel_ipv6 = status.Connected ? status.TunnelIpv6 : null, tunnel_ipv4_prefix = prefix,
            tunnel_mtu = status.Connected ? status.Mtu : 1280, @interface = index
        });
        token.ThrowIfCancellationRequested();
        IntPtr handle = vault_checks_new();
        bool failed = false;
        try
        {
            using var registration = token.Register(() => vault_checks_cancel(handle));
            int result = vault_checks_run(handle, json, (data, length) =>
            {
                try
                {
                    var snapshot = JsonSerializer.Deserialize<Snapshot>(
                        Marshal.PtrToStringUTF8(data, checked((int)length))!, Json);
                    if (snapshot != null) update(snapshot);
                }
                catch (Exception) { failed = true; vault_checks_cancel(handle); }
            });
            return failed ? 2 : result;
        }
        finally { vault_checks_free(handle); }
    }
}
