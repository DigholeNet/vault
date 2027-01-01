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

    private object Settings => new { Host, Port, Password, DnsIpv4, DnsIpv6, Mtu };
    public object ValidationRequest() => new { command = "validate", profile = Settings };
    public object ConnectRequest(string generation, string peerId) =>
        new { command = "connect", generation, peerId, profile = Settings };
}

internal sealed record Profiles(Profile[] Items, int Selected)
{
    [System.Text.Json.Serialization.JsonIgnore]
    public Profile? Active => Selected < 0 ? null : Items[Selected];
    // Adding a profile must never move the selection away from a live tunnel.
    public Profiles Add(Profile entry, bool keepSelection) =>
        new([.. Items, entry], keepSelection && Selected >= 0 ? Selected : Items.Length);

    public Profiles Edit(int index, Profile? entry)
    {
        if (entry != null)
        {
            var copy = Items.ToArray();
            copy[index] = entry;
            return this with { Items = copy };
        }
        var remaining = Items.Where((_, i) => i != index).ToArray();
        return new(remaining, Selected > index ? Selected - 1 : Math.Min(Selected, remaining.Length - 1));
    }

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
                    p.Host is null || p.Port is null || p.Password is null ||
                    p.DnsIpv4 is null || p.DnsIpv6 is null || p.Mtu is null)) throw new InvalidDataException();
            return data;
        }
        finally { CryptographicOperations.ZeroMemory(clear); }
    }

    public void Write(Profiles profiles)
    {
        using var pending = Prepare(profiles);
        pending.Commit();
    }

    internal sealed class PendingWrite(string temp, string destination) : IDisposable
    {
        internal void Commit() => File.Move(temp, destination, true);
        public void Dispose()
        {
            try { File.Delete(temp); }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
        }
    }

    internal PendingWrite Prepare(Profiles profiles)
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
            return new PendingWrite(temp, path);
        }
        catch
        {
            File.Delete(temp);
            throw;
        }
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
