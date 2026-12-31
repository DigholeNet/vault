// SPDX-License-Identifier: MIT
using System.Buffers.Binary;
using System.IO.Pipes;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Security.Principal;
using System.Text.Json;
using Microsoft.Win32.SafeHandles;

namespace Vault.Desktop;

internal sealed record Status(int Version, bool Running, bool Stopping, bool Connected,
    bool? OuterIpv6, ulong? RttMs, long Sent, long Received, ulong Drops, string? Error, string? PeerId,
    string? Endpoint, long ElapsedSeconds, string? PublicIp, string? TunnelIpv4, string? TunnelIpv6, int Mtu, string? FailureStage = null, string? Logs = null);

internal static class ServiceClient
{
    private const string Pipe = "Vault.Control.v1";
    private const uint QueryStatus = 0x04, Start = 0x10;
    private const uint Stopped = 1, StartPending = 2, StopPending = 3, Running = 4;
    private const int AlreadyRunning = 1056;
    private const int MaxFrame = 8192;

    [StructLayout(LayoutKind.Sequential)]
    private struct ServiceStatus
    {
        public uint Type, State, Accepted, Exit, Specific, Checkpoint, WaitHint, ProcessId, Flags;
    }

    [DllImport("advapi32.dll", CharSet = CharSet.Unicode)]
    private static extern IntPtr OpenSCManager(string? machine, string? database, uint access);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode)]
    private static extern IntPtr OpenService(IntPtr scm, string name, uint access);
    [DllImport("advapi32.dll")]
    private static extern bool QueryServiceStatusEx(IntPtr service, int level,
        out ServiceStatus status, int size, out int needed);
    [DllImport("advapi32.dll")]
    private static extern bool CloseServiceHandle(IntPtr handle);
    [DllImport("kernel32.dll")]
    private static extern bool GetNamedPipeServerProcessId(SafePipeHandle pipe, out uint pid);

    [DllImport("advapi32.dll", EntryPoint = "StartServiceW", SetLastError = true)]
    private static extern bool StartService(IntPtr service, uint count, IntPtr args);

    // Only explicit application activation may start the service. Never send a VPN
    // command, credentials or service arguments here. SCM calls can block, so keep
    // them off the dispatcher and let the ordinary pipe monitor observe readiness.
    internal static Task<bool> EnsureStartedAsync(CancellationToken stop) => Task.Run(async () =>
    {
        IntPtr manager = OpenSCManager(null, null, 1);
        if (manager == IntPtr.Zero) return false;
        IntPtr service = IntPtr.Zero;
        try
        {
            service = OpenService(manager, "VaultService", QueryStatus);
            if (service == IntPtr.Zero) return false;
            bool requested = false;
            long deadline = Environment.TickCount64 + 30000;
            while (Environment.TickCount64 < deadline)
            {
                stop.ThrowIfCancellationRequested();
                if (!QueryServiceStatusEx(service, 0, out var status, Marshal.SizeOf<ServiceStatus>(), out _))
                    return false;
                if (status.State == Running) return true;
                if (status.State == Stopped && !requested)
                {
                    IntPtr starter = OpenService(manager, "VaultService", Start);
                    if (starter == IntPtr.Zero) return false;
                    try
                    {
                        if (!StartService(starter, 0, IntPtr.Zero) && Marshal.GetLastWin32Error() != AlreadyRunning)
                            return false;
                        requested = true;
                    }
                    finally { CloseServiceHandle(starter); }
                }
                else if (status.State is not (StartPending or StopPending)) return false;
                await Task.Delay(200, stop).ConfigureAwait(false);
            }
            return false;
        }
        finally
        {
            if (service != IntPtr.Zero) CloseServiceHandle(service);
            CloseServiceHandle(manager);
        }
    }, stop);

    // A pipe name alone does not authenticate the process receiving the password.
    private static void VerifyServer(SafePipeHandle pipe)
    {
        IntPtr manager = OpenSCManager(null, null, 1); // SC_MANAGER_CONNECT
        if (manager == IntPtr.Zero) throw new UnauthorizedAccessException();
        IntPtr service = IntPtr.Zero;
        try
        {
            service = OpenService(manager, "VaultService", QueryStatus);
            if (service == IntPtr.Zero ||
                !GetNamedPipeServerProcessId(pipe, out uint pid) || pid == 0 ||
                !QueryServiceStatusEx(service, 0, out ServiceStatus state, Marshal.SizeOf<ServiceStatus>(), out _) ||
                state.State != Running || state.ProcessId != pid)
                throw new UnauthorizedAccessException();
        }
        finally
        {
            if (service != IntPtr.Zero) CloseServiceHandle(service);
            CloseServiceHandle(manager);
        }
    }

    public static Task<Status> SendAsync(object command, CancellationToken stop) =>
        ExchangeAsync(command, MaxFrame, stop);

    // Only an explicit log read accepts a larger response. Command frames stay bounded.
    internal static Task<Status> ReadLogsAsync(CancellationToken stop) =>
        ExchangeAsync(new { command = "getLogs" }, 4 * 1024 * 1024, stop);

    private static async Task<Status> ExchangeAsync(object command, int maxReply, CancellationToken stop)
    {
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(stop);
        timeout.CancelAfter(TimeSpan.FromSeconds(3));
        var token = timeout.Token;
        using var pipe = new NamedPipeClientStream(".", Pipe, PipeDirection.InOut,
            PipeOptions.Asynchronous, TokenImpersonationLevel.Anonymous);
        await pipe.ConnectAsync(1500, token).ConfigureAwait(false);
        VerifyServer(pipe.SafePipeHandle);
        var header = new byte[4];
        byte[] data = JsonSerializer.SerializeToUtf8Bytes(command, JsonSerializerOptions.Web);
        try
        {
            if (data.Length > MaxFrame) throw new InvalidDataException();
            BinaryPrimitives.WriteInt32LittleEndian(header, data.Length);
            await pipe.WriteAsync(header, token).ConfigureAwait(false);
            await pipe.WriteAsync(data, token).ConfigureAwait(false);
        }
        finally { CryptographicOperations.ZeroMemory(data); }
        await pipe.ReadExactlyAsync(header, token).ConfigureAwait(false);
        int length = BinaryPrimitives.ReadInt32LittleEndian(header);
        if (length < 1 || length > maxReply) throw new InvalidDataException();
        var payload = new byte[length];
        await pipe.ReadExactlyAsync(payload, token).ConfigureAwait(false);
        await pipe.WriteAsync(new byte[] { 1 }, token).ConfigureAwait(false);
        var status = JsonSerializer.Deserialize<Status>(payload, JsonSerializerOptions.Web);
        return status is { Version: 1 } ? status : throw new InvalidDataException();
    }
}
