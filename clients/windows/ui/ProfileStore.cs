// SPDX-License-Identifier: MIT
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text.Json;

namespace Vault.Desktop;

internal sealed class Profile
{
    public required string Name { get; init; }
    public required string Host { get; init; }
    public required string Port { get; init; }
    public required string Password { get; init; }

    public string DnsIpv4 { get; init; } = "";
    public string DnsIpv6 { get; init; } = "";
    public string Mtu { get; init; } = "";

    private static bool ValidDns(string value, bool ipv6)
    {
        if (value == null) return false;
        if (value.Length == 0) return true;
        var entries = value.Split(',', StringSplitOptions.TrimEntries);
        return entries.Length <= 4 && entries.All(text =>
            System.Net.IPAddress.TryParse(text, out var ip) &&
            (ipv6 ? ip.AddressFamily == System.Net.Sockets.AddressFamily.InterNetworkV6 &&
                    !ip.IsIPv4MappedToIPv6 && !text.Contains('%')
                  : ip.AddressFamily == System.Net.Sockets.AddressFamily.InterNetwork && ip.ToString() == text));
    }

    public string? Validate()
    {
        if (Host.Length is 0 or > 255 || Uri.CheckHostName(Host) == UriHostNameType.Unknown)
            return "error_host_invalid";
        if (!ushort.TryParse(Port, out var port) || port == 0) return "error_port_invalid";
        if (string.IsNullOrEmpty(Password) || Password.Length > 512) return "error_password_required";
        if (!ValidDns(DnsIpv4, false)) return "error_dns_ipv4";
        if (!ValidDns(DnsIpv6, true)) return "error_dns_ipv6";
        if (Mtu != "" && (!ushort.TryParse(Mtu, out var mtu) || mtu is < 1280 or > 1427)) return "error_mtu";
        return null;
    }
}

internal sealed record Profiles(Profile[] Items, int Selected)
{
    [System.Text.Json.Serialization.JsonIgnore]
    public Profile? Active => Selected < 0 ? null : Items[Selected];
    // Adding a profile must never move the selection away from a live tunnel.
    public Profiles Add(Profile entry, bool keepSelection) =>
        new([.. Items, entry], keepSelection && Selected >= 0 ? Selected : Items.Length);

    public static readonly Profiles Empty = new([], -1);
}

internal sealed class ProfileStore(string folder)
{
    private readonly string path = Path.Combine(folder, "profiles.v1.dat");

    public Profiles Read()
    {
        byte[] encrypted;
        try
        {
            using var file = File.OpenRead(path);
            if (file.Length is 0 or > 4194304) throw new InvalidDataException();
            encrypted = new byte[file.Length];
            file.ReadExactly(encrypted);
        }
        catch (FileNotFoundException) { return Profiles.Empty; }
        catch (DirectoryNotFoundException) { return Profiles.Empty; }

        var clear = Transform(encrypted, false);
        try
        {
            var data = JsonSerializer.Deserialize<Profiles>(clear);
            if (data?.Items is null || (data.Items.Length == 0 ? data.Selected != -1 :
                data.Selected < 0 || data.Selected >= data.Items.Length) ||
                data.Items.Any(p => p is null || string.IsNullOrWhiteSpace(p.Name) ||
                    p.Host is null || p.Validate() != null)) throw new InvalidDataException();
            return data;
        }
        finally { CryptographicOperations.ZeroMemory(clear); }
    }

    public void Write(Profiles profiles)
    {
        byte[] clear = JsonSerializer.SerializeToUtf8Bytes(profiles);
        byte[] encrypted;
        try { encrypted = Transform(clear, true); }
        finally { CryptographicOperations.ZeroMemory(clear); }
        if (encrypted.Length > 4194304) throw new InvalidDataException();
        Directory.CreateDirectory(folder);
        var temp = Path.Combine(folder, Path.GetRandomFileName());
        try
        {
            using (var file = new FileStream(temp, FileMode.CreateNew, FileAccess.Write, FileShare.None))
            {
                file.Write(encrypted);
                file.Flush(true);
            }
            File.Move(temp, path, true);
        }
        finally { File.Delete(temp); }
    }

    // DPAPI current-user scope. Never write plaintext, even to the temporary file.
    private static byte[] Transform(byte[] bytes, bool protect)
    {
        var pin = GCHandle.Alloc(bytes, GCHandleType.Pinned);
        Blob result = default;
        try
        {
            var input = new Blob { Size = bytes.Length, Data = pin.AddrOfPinnedObject() };
            const uint noUi = 1;
            bool ok = protect
                ? CryptProtectData(ref input, 0, 0, 0, 0, noUi, out result)
                : CryptUnprotectData(ref input, 0, 0, 0, 0, noUi, out result);
            if (!ok) throw new CryptographicException(Marshal.GetLastWin32Error());
            var output = new byte[result.Size];
            Marshal.Copy(result.Data, output, 0, result.Size);
            return output;
        }
        finally
        {
            pin.Free();
            if (result.Data != 0)
            {
                if (!protect) Marshal.Copy(new byte[result.Size], 0, result.Data, result.Size);
                LocalFree(result.Data);
            }
        }
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Blob { public int Size; public nint Data; }
    [DllImport("crypt32.dll", SetLastError = true)]
    private static extern bool CryptProtectData(ref Blob data, nint description, nint entropy,
        nint reserved, nint prompt, uint flags, out Blob result);
    [DllImport("crypt32.dll", SetLastError = true)]
    private static extern bool CryptUnprotectData(ref Blob data, nint description, nint entropy,
        nint reserved, nint prompt, uint flags, out Blob result);
    [DllImport("kernel32.dll")] private static extern nint LocalFree(nint memory);
}
