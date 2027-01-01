// SPDX-License-Identifier: MIT
using System.Text.Json.Nodes;
using Vault.Desktop;

internal static class ContractSmoke
{
    internal static void Check()
    {
        var cases = JsonNode.Parse(File.ReadAllBytes(Path.Combine(AppContext.BaseDirectory, "fixtures", "ipc-v2.json")))!;
        var profile = new Profile { Name = "Local", Host = "2001:db8::1", Port = "9527",
            Password = "fixture", DnsIpv6 = "2001:db8::2", Mtu = "1280" };
        var connect = profile.ConnectRequest("previous", "0123456789abcdef0123456789abcdef");
        if (!JsonNode.DeepEquals(JsonNode.Parse(ServiceClient.Encode(null)), cases["status"]) ||
            !JsonNode.DeepEquals(JsonNode.Parse(ServiceClient.Encode(connect)), cases["connect"]))
            throw new InvalidDataException("Request schema changed");
        var reply = cases["idle"]!;
        Status Read() => ServiceClient.Decode(System.Text.Encoding.UTF8.GetBytes(reply.ToJsonString()));
        if (Read() is not { Generation: "previous", Running: false, RttMs: null, OuterIpv6: null })
            throw new InvalidDataException("Idle contract");
        reply["sent"] = long.MaxValue;
        reply["drops"] = ulong.MaxValue;
        reply["uplinkDrops"] = 2;
        reply["downlinkDrops"] = 3;
        reply["wintunDrops"] = 4;
        reply["outerIpv6"] = true;
        if (Read() is not { Sent: long.MaxValue, Drops: ulong.MaxValue, UplinkDrops: 2, DownlinkDrops: 3, WintunDrops: 4, OuterIpv6: true })
            throw new InvalidDataException("Counter contract");
        reply["running"] = true;
        reply["connected"] = true;
        reply["transportGeneration"] = 7;
        var online = Read();
        var context = Diagnostics.ContextKey(online);
        if (online.TransportGeneration != 7 || context == "" ||
            context == Diagnostics.ContextKey(online with { Generation = "next" }) ||
            context == Diagnostics.ContextKey(online with { TransportGeneration = 8 }) ||
            Diagnostics.ContextKey(online with { Stopping = true }) != "" ||
            Diagnostics.ContextKey(online with { Connected = false, Reconnecting = true }) != "")
            throw new InvalidDataException("Stale diagnostic context");
        reply["error"] = "session";
        try { Read(); throw new InvalidDataException("Session mismatch accepted"); }
        catch (ServiceClient.SessionMismatch) { }
        reply["version"] = 1;
        try { Read(); throw new InvalidDataException("Version mismatch accepted"); }
        catch (ServiceClient.VersionMismatch) { }
        Console.WriteLine("PASS - IPC contract");
    }
}
