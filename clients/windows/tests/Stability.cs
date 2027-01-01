// SPDX-License-Identifier: MIT
using System.Diagnostics;
using System.Net.NetworkInformation;
using System.Net;
using System.Net.Sockets;
using Vault.Desktop;

internal static class Stability
{
    private static string[] Network() => NetworkInterface.GetAllNetworkInterfaces()
        .Where(n => n.OperationalStatus == OperationalStatus.Up)
        .Select(n => $"{n.Id}/{string.Join(",", n.GetIPProperties().DnsAddresses)}")
        .Order().ToArray();

    internal static async Task<double> Probe(Uri url, Status state, CancellationToken token)
    {
        // Bind each request to its assigned tunnel address. Never follow redirects
        // or accept a successful response through a system proxy.
        var destination = IPAddress.Parse(url.DnsSafeHost);
        var source = destination.AddressFamily == AddressFamily.InterNetworkV6 ? state.TunnelIpv6 : state.TunnelIpv4;
        if (!IPAddress.TryParse(source, out var address)) throw new InvalidDataException("Missing tunnel address");
        using var handler = new SocketsHttpHandler
        {
            UseProxy = false, AllowAutoRedirect = false,
            ConnectCallback = async (_, stop) =>
            {
                var socket = new Socket(address.AddressFamily, SocketType.Stream, ProtocolType.Tcp);
                try
                {
                    socket.Bind(new IPEndPoint(address, 0));
                    await socket.ConnectAsync(destination, url.Port, stop);
                    return new NetworkStream(socket, ownsSocket: true);
                }
                catch { socket.Dispose(); throw; }
            }
        };
        using var client = new HttpClient(handler) { Timeout = TimeSpan.FromSeconds(15), MaxResponseContentBufferSize = 1048576 };
        var timer = Stopwatch.StartNew();
        var bytes = await client.GetByteArrayAsync(url, token);
        if (bytes.Length != 1048576) throw new InvalidDataException("Expected a 1 MiB response");
        return bytes.Length / timer.Elapsed.TotalSeconds / 1024;
    }

    internal static Uri[] Targets(IEnumerable<string> values)
    {
        var probes = values.Select(value => new Uri(value, UriKind.Absolute)).ToArray();
        if (probes.Any(url => url.Scheme is not ("http" or "https") || url.UserInfo != "" ||
            !IPAddress.TryParse(url.DnsSafeHost, out _))) throw new ArgumentException("Use IP literal HTTP probes");
        return probes;
    }

    internal static async Task Run(string[] args)
    {
        if (args.Length is < 4 or > 6 || !int.TryParse(args[2], out var cycles) || cycles < 1 ||
            !int.TryParse(args[3], out var minutes) || minutes < 0)
            throw new ArgumentException("--stability <test-profile-directory> <cycles> <hold-minutes> [probe-url ...]");
        var probes = Targets(args.Skip(4));
        if (minutes > 0 && probes.Length == 0) throw new ArgumentException("Supply a 1 MiB probe for a soak test");
        var profiles = new ProfileStore(args[1]).Read();
        if (profiles.Items.Length != 2) throw new InvalidDataException("Expected two isolated test profiles");
        using var cancel = new CancellationTokenSource();
        Console.CancelKeyPress += (_, e) => { e.Cancel = true; cancel.Cancel(); };
        var token = cancel.Token;
        var baseline = Network();
        var idle = await ServiceClient.GetStatusAsync(token);
        if (idle.Running || idle.CleanupPending) throw new InvalidOperationException("Service busy");
        var peers = new List<string>();
        foreach (var profile in profiles.Items)
        {
            var check = await ServiceClient.SendAsync(profile.ValidationRequest(), token);
            if (check.Error != null) throw new InvalidDataException(check.Error);
            var id = await ServiceClient.SendAsync(new { command = "createPeerId" }, token);
            peers.Add(id.PeerId ?? throw new InvalidDataException());
        }
        using var process = Process.GetProcessesByName("VaultService").Single();
        // A standard account may control the VPN without being able to query
        // a LocalSystem process. Fail before starting a session in that case.
        try { _ = process.TotalProcessorTime; }
        catch (System.ComponentModel.Win32Exception error) when (error.NativeErrorCode == 5)
        {
            throw new InvalidOperationException("Service CPU counters require an elevated test console", error);
        }
        Console.WriteLine("cycle,seconds,cpu_ms,working_bytes,handles,received,sent,drops,rtt_ms,probe_kib_s,utc,uplink_drops,downlink_drops,wintun_drops");
        for (int i = 0; i < cycles; i++)
        {
            var slot = i % 2;
            var request = profiles.Items[slot].ConnectRequest(idle.Generation, peers[slot]);
            token.ThrowIfCancellationRequested();
            // Finish the exchange even on Ctrl+C so cleanup knows which session it owns.
            var started = await ServiceClient.SendAsync(request, CancellationToken.None);
            if (started.Error != null || !started.Running || started.Generation == idle.Generation)
                throw new InvalidOperationException(started.Error ?? "Start failed");
            try
            {
                var timer = Stopwatch.StartNew();
                var hold = i == cycles - 1 ? TimeSpan.FromMinutes(minutes) : TimeSpan.Zero;
                TimeSpan? online = null;
                var nextProbe = TimeSpan.Zero;
                var previous = TimeSpan.Zero;
                var samples = new List<(long Memory, int Handles)>();
                while (true)
                {
                    await Task.Delay(online == null ? 250 : 5000, token);
                    var status = await ServiceClient.GetStatusAsync(token);
                    if (status.Generation != started.Generation || !status.Running || status.Error != null)
                        throw new InvalidOperationException(status.FailureStage ?? "Session changed");
                    if (!status.Connected)
                    {
                        if (online != null || timer.Elapsed.TotalSeconds > 40)
                            throw new TimeoutException("Connection lost");
                        continue;
                    }
                    online ??= timer.Elapsed;
                    if (previous != TimeSpan.Zero && timer.Elapsed - previous > TimeSpan.FromSeconds(60))
                        throw new TimeoutException("Sampling gap");
                    previous = timer.Elapsed;
                    double? rate = null;
                    if (timer.Elapsed >= nextProbe && probes.Length != 0)
                    {
                        foreach (var url in probes)
                        {
                            var speed = await Probe(url, status, token);
                            rate = Math.Min(rate ?? speed, speed);
                        }
                        nextProbe = timer.Elapsed + TimeSpan.FromSeconds(30);
                    }
                    process.Refresh();
                    samples.Add((process.WorkingSet64, process.HandleCount));
                    Console.WriteLine(FormattableString.Invariant($"{i + 1},{timer.Elapsed.TotalSeconds:F2},{process.TotalProcessorTime.TotalMilliseconds:F0},{process.WorkingSet64},{process.HandleCount},{status.Received},{status.Sent},{status.Drops},{status.RttMs},{rate:F1},{DateTime.UtcNow:O},{status.UplinkDrops},{status.DownlinkDrops},{status.WintunDrops}"));
                    if (timer.Elapsed - online.Value >= hold) break;
                }
                // Compare five-minute averages after warm-up, not individual spikes.
                if (samples.Count >= 180)
                {
                    var start = samples.Skip(60).Take(60);
                    var end = samples.TakeLast(60);
                    if (end.Average(s => s.Memory) - start.Average(s => s.Memory) > 64 * 1024 * 1024 ||
                        end.Average(s => s.Handles) - start.Average(s => s.Handles) > 32)
                        throw new InvalidDataException("Resource growth exceeded test budget");
                }
            }
            finally
            {
                idle = await ServiceClient.DisconnectAsync(started.Generation, CancellationToken.None);
                for (int wait = 0; wait < 20 && !baseline.SequenceEqual(Network()); wait++)
                    await Task.Delay(250);
                if (!baseline.SequenceEqual(Network())) throw new InvalidDataException("Adapter or DNS drift");
            }
        }
        Console.Error.WriteLine($"PASS - {cycles} cycles");
    }
}
