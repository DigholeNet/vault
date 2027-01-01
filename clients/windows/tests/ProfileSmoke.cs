// SPDX-License-Identifier: MIT
using System.Security.Cryptography;
using System.Text;
using Vault.Desktop;

internal static class ProfileSmoke
{
    public static void Check()
    {
        var folder = Directory.CreateTempSubdirectory("vault-profile-");
        try
        {
            var store = new ProfileStore(folder.FullName);
            if (store.Read().Active != null) throw new InvalidDataException();
            var first = new Profile { Name = "Work", Host = "vpn.example.com", Port = "9527", Password = "test-password-1" };
            var second = new Profile { Name = "IPv6", Host = "2001:db8::1", Port = "9528", Password = "test-password-2",
                DnsIpv4 = "192.0.2.1", DnsIpv6 = "2001:db8::1", Mtu = "1280" };
            var active = Profiles.Empty.Add(first, keepSelection: false);
            store.Write(active.Add(second, keepSelection: true));
            var connected = store.Read();
            if (connected.Active?.Name != first.Name || connected.Items[1].Name != second.Name)
                throw new InvalidDataException("Adding a profile switched the active tunnel");
            using (var cancelled = store.Prepare(connected with { Selected = 1 }))
                if (store.Read().Active?.Name != first.Name) throw new InvalidDataException("Premature switch");
            var path = folder.GetFiles().Single().FullName;
            using (var blocked = store.Prepare(connected with { Selected = 1 }))
            {
                using var locked = File.Open(path,
                    FileMode.Open, FileAccess.Read, FileShare.Read);
                try { blocked.Commit(); throw new InvalidDataException("Locked profile replaced"); }
                catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
            }
            if (store.Read().Active?.Name != first.Name) throw new InvalidDataException("Failed switch changed selection");
            using (var staged = store.Prepare(connected with { Selected = 1 })) staged.Commit();
            var loaded = new ProfileStore(folder.FullName).Read();
            if (loaded.Active?.Password != second.Password || loaded.Active.Host != second.Host ||
                loaded.Active.DnsIpv4 != second.DnsIpv4 || loaded.Active.DnsIpv6 != second.DnsIpv6 ||
                loaded.Active.Mtu != second.Mtu || loaded.Active.Port != second.Port || loaded.Items[0].Name != first.Name) throw new InvalidDataException();
            var edited = loaded.Edit(0, second);
            if (edited.Active != loaded.Active || loaded.Items[0].Name != first.Name ||
                edited.Items[0] != second || loaded.Edit(0, null).Active != loaded.Active ||
                connected.Edit(1, null).Active != connected.Active || active.Edit(0, null).Selected != -1)
                throw new InvalidDataException("Inactive edit changed selection");
            var bytes = File.ReadAllBytes(path);
            if (bytes.AsSpan().IndexOf(Encoding.UTF8.GetBytes(first.Password)) >= 0 ||
                bytes.AsSpan().IndexOf(Encoding.UTF8.GetBytes(second.Host)) >= 0) throw new InvalidDataException();
            store.Write(new Profiles([first], 0));
            if (store.Read().Items.Length != 1) throw new InvalidDataException();
            store.Write(Profiles.Empty);
            if (store.Read().Active != null) throw new InvalidDataException();
            File.WriteAllBytes(path, [1, 2, 3]);
            try { store.Read(); throw new InvalidDataException("Invalid data was accepted"); }
            catch (CryptographicException) { }
            Console.WriteLine("PASS - profile storage");
        }
        finally { folder.Delete(true); }
    }
}
