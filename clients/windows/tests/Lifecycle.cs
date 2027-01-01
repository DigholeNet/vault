// SPDX-License-Identifier: MIT
using Vault.Desktop;

// Separate invocations allow the interactive user to sign out or reboot between checks.
internal static class Lifecycle
{
    internal static async Task Run(string[] args)
    {
        if (args.Length < 3 || args[1] is not ("start" or "resume" or "idle"))
            throw new ArgumentException("--lifecycle start|resume|idle <test-profile-directory> [probe-url ...]");
        var stage = args[1];
        var checkpoint = Path.Combine(args[2], "test-generation.txt");
        var targets = Stability.Targets(args.Skip(3));
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(90));
        var token = timeout.Token;
        var current = await ServiceClient.GetStatusAsync(token);
        if (stage == "idle")
        {
            if (!File.Exists(checkpoint) || current.Running || current.Connected || current.Stopping ||
                current.CleanupPending || current.Error != null || current.Generation == File.ReadAllText(checkpoint))
                throw new InvalidOperationException("Previous session has not ended cleanly");
            File.Delete(checkpoint);
            Console.WriteLine("PASS - session ended");
            return;
        }
        if (targets.Length == 0) throw new ArgumentException("Missing tunnel probe");
        string generation;
        if (stage == "start")
        {
            if (current.Running || current.CleanupPending || File.Exists(checkpoint))
                throw new InvalidOperationException("Service or checkpoint busy");
            var profiles = new ProfileStore(args[2]).Read();
            if (profiles.Items.Length != 2) throw new InvalidDataException("Expected two test profiles");
            var peer = await ServiceClient.SendAsync(new { command = "createPeerId" }, token);
            var request = profiles.Items[1].ConnectRequest(current.Generation, peer.PeerId ?? throw new InvalidDataException());
            var started = await ServiceClient.SendAsync(request, token);
            if (started.Error != null || !started.Running || started.Generation == current.Generation)
                throw new InvalidOperationException("Could not start test session");
            generation = started.Generation;
        }
        else generation = File.ReadAllText(checkpoint);

        bool leaveConnected = false;
        try
        {
            do
            {
                await Task.Delay(500, token);
                current = await ServiceClient.GetStatusAsync(token);
                if (!current.Running || current.Error != null || current.Generation != generation)
                    throw new InvalidOperationException("Session replaced or stopped");
            } while (!current.Connected);

            var invalid = new Profile { Name = "Invalid", Host = "::1", Port = "0", Password = "fixture" };
            var validation = await ServiceClient.SendAsync(invalid.ValidationRequest(), token);
            if (validation.Error != "port" || !validation.Connected || validation.Generation != generation)
                throw new InvalidOperationException("Invalid profile interrupted the tunnel");
            foreach (var url in targets) await Stability.Probe(url, validation, token);
            if (stage == "start")
            {
                File.WriteAllText(checkpoint, generation);
                leaveConnected = true;
                Console.WriteLine("READY - test VPN remains connected");
            }
        }
        finally
        {
            if (!leaveConnected)
            {
                var latest = await ServiceClient.GetStatusAsync(CancellationToken.None);
                if (latest.Running && latest.Generation == generation)
                    await ServiceClient.DisconnectAsync(generation, CancellationToken.None);
            }
        }
        if (!leaveConnected)
        {
            File.Delete(checkpoint);
            Console.WriteLine("PASS - original session transferred data");
        }
    }
}
