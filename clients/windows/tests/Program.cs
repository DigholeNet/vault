// SPDX-License-Identifier: MIT
// Exercise the actual GUI transport against SCM without changing any network settings.
using Vault.Desktop;

if (args.FirstOrDefault() == "--lifecycle")
{
    await Lifecycle.Run(args);
    return;
}
if (args.FirstOrDefault() == "--stability")
{
    await Stability.Run(args);
    return;
}
if (args.Contains("--idle-only"))
{
    var state = await ServiceClient.GetStatusAsync(CancellationToken.None);
    if (state.Running || state.Connected || state.Stopping || state.CleanupPending) throw new InvalidOperationException("VPN active");
    Console.WriteLine("PASS - idle VPN");
    return;
}
if (args.Contains("--start-service"))
{
    using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(40));
    var attempts = await Task.WhenAll(ServiceClient.EnsureStartedAsync(timeout.Token),
        ServiceClient.EnsureStartedAsync(timeout.Token));
    if (!attempts.All(ok => ok) || !await ServiceClient.EnsureStartedAsync(timeout.Token))
        throw new InvalidOperationException("Could not start or reattach to VaultService");
    var initialStatus = await ServiceClient.GetStatusAsync(timeout.Token);
    if (initialStatus.Running || initialStatus.Connected || initialStatus.CleanupPending) throw new InvalidOperationException("Unexpected VPN connection");
    var history = await ServiceClient.ReadLogsAsync(timeout.Token);
    if (history.Logs?.Contains("Control pipe ready") != true) throw new InvalidDataException("Missing service startup logs");
    Console.WriteLine($"PASS - {history.Logs.Length} chars from service log");
    Console.WriteLine("PASS - concurrent service start");
    return;
}
var socketError = System.Text.Json.JsonSerializer.SerializeToElement(new
    { kind = "connect", detail = "private.example (os error 10043)" });
if (LogStore.ProbeFailure("ping6", socketError) != "ICMP socket (Windows 10043)" ||
    LogStore.ProbeFailure("dns", socketError) != "DNS socket (Windows 10043)" ||
    LogStore.ProbeFailure("tcp", socketError) != "TCP connect (Windows 10043)")
    throw new InvalidDataException("Diagnostic socket category or redaction");
var parsedLogs = LogStore.Parse("[2027-01-01 00:00:00.000Z] [INFO] [app] ready\n" +
    "[2027-01-01 00:00:01.001Z] [WARNING] [rust] retrying\nbad line", "app", "tunnel");
if (parsedLogs.Length != 2 || parsedLogs[0].Source != "tunnel" || parsedLogs[0].Message != "[WARNING] retrying" ||
    parsedLogs[1].Source != "app" || parsedLogs[1].Message != "ready") throw new InvalidDataException("Log parsing");
Console.WriteLine("PASS - log merge");
ContractSmoke.Check();
ProfileSmoke.Check();
if (args.Contains("--profiles-only")) return;
using var deadline = new CancellationTokenSource(TimeSpan.FromSeconds(20));
var token = deadline.Token;
// The next request must still work after a truncated, empty or oversized frame.
foreach (var frame in new byte[][] { [1, 0], [0, 0, 0, 0], [1, 32, 0, 0], [10, 0, 0, 0, 123] })
using (var abandoned = new System.IO.Pipes.NamedPipeClientStream(".", "Vault.Control.v1",
    System.IO.Pipes.PipeDirection.InOut, System.IO.Pipes.PipeOptions.Asynchronous))
{
    await abandoned.ConnectAsync(1500, token);
    await abandoned.WriteAsync(frame, token);
}
// A stalled writer must not consume the next client's connection budget.
using (var stalled = new System.IO.Pipes.NamedPipeClientStream(".", "Vault.Control.v1",
    System.IO.Pipes.PipeDirection.InOut, System.IO.Pipes.PipeOptions.Asynchronous))
{
    await stalled.ConnectAsync(1500, token);
    await stalled.WriteAsync(new byte[] { 10, 0, 0, 0, 123 }, token);
    var next = await ServiceClient.GetStatusAsync(token);
    if (next.Running || next.Error != null) throw new InvalidDataException("Stalled pipe recovery");
}
var status = await ServiceClient.GetStatusAsync(token);
if (status.Running || status.Connected || status.CleanupPending || status.Error != null ||
    status.ElapsedSeconds != 0 || status.Mtu != 0 || status.TunnelIpv4 != null ||
    status.TunnelIpv6 != null || !string.IsNullOrEmpty(status.PublicIp))
    throw new InvalidOperationException("Unexpected session data while idle");
// Use the installed DLL and cancel at the very first progress callback, before any I/O.
System.Runtime.InteropServices.NativeLibrary.SetDllImportResolver(typeof(Diagnostics).Assembly,
    (name, _, _) => name == "vault_diagnostics.dll"
        ? System.Runtime.InteropServices.NativeLibrary.Load(Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "Vault", name))
        : IntPtr.Zero);
using var cancelled = new CancellationTokenSource();
Diagnostics.Snapshot? last = null;
int result = Diagnostics.Run(status, "example.invalid", cancelled.Token, update =>
{
    last = update;
    cancelled.Cancel();
});
if (result != 0 || last is not { Cancelled: true, Running: false, Probes.Length: 0 })
    throw new InvalidDataException("Diagnostic cancellation failed");
if (Diagnostics.Run(status, "https://invalid/", token, _ => { }) != 1)
    throw new InvalidDataException("Invalid diagnostic input accepted");
Console.WriteLine("PASS - diagnostic guards");
var profile = new Profile { Name = "IPv6", Host = "2001:db8::1", Port = "9527", Password = "test", Mtu = "1280" };
var validated = await ServiceClient.SendAsync(profile.ValidationRequest(), token);
if (validated.Running || validated.Error != null) throw new InvalidDataException("Validation started the VPN or failed");
var bad = new Profile { Name = "Invalid", Host = "::1", Port = "0", Password = "test" };
var invalid = await ServiceClient.SendAsync(bad.ValidationRequest(), token);
if (invalid.Error != "port" || invalid.Running) throw new InvalidDataException("Field validation failed");
var created = await ServiceClient.SendAsync(new { command = "createPeerId" }, token);
if (created.PeerId?.Length != 32) throw new InvalidDataException();
var rejected = await ServiceClient.SendAsync(bad.ConnectRequest(status.Generation, created.PeerId), token);
if (rejected.Error != "port" || rejected.Running) throw new InvalidDataException();
var stale = await ServiceClient.SendAsync(new { command = "disconnect", generation = "obsolete" }, token);
if (stale.Error != "stale" || stale.Generation != status.Generation) throw new InvalidDataException("Stale disconnect");
var idle = await ServiceClient.DisconnectAsync(status.Generation, token);
if (idle.Running || idle.Error != null) throw new InvalidDataException();
Console.WriteLine("PASS - IPC validation");
