// SPDX-License-Identifier: MIT
using System.Runtime.InteropServices;

namespace Vault.Desktop;

// All calls, including shell callbacks, run on the existing WinUI window thread.
internal sealed class TrayIcon : IDisposable
{
    internal enum Command : uint { Menu, Open, Toggle, Configure, Diagnostics, Quit }
    private const uint Callback = 0x8000 + 51;
    private const uint Add = 0, Modify = 1, Delete = 2;
    private const uint MessageFlag = 1, IconFlag = 2, TipFlag = 4;
    private const uint LeftUp = 0x202, RightUp = 0x205;
    private readonly uint taskbarCreated = RegisterWindowMessage("TaskbarCreated");
    private readonly WindowProc callback;
    private readonly Action<Command> dispatch;
    private readonly bool hooked;
    private IconData data;
    private bool registered;
    public bool Registered => registered;

    public TrayIcon(nint hwnd, string path, Action<Command> dispatch)
    {
        this.dispatch = dispatch;
        callback = HandleMessage;
        data = new IconData
        {
            Size = (uint)Marshal.SizeOf<IconData>(), Window = hwnd, Id = 1,
            Flags = MessageFlag | IconFlag | TipFlag, Callback = Callback, Tip = "Vault",
            Icon = LoadImage(0, path, 1, GetSystemMetrics(49), GetSystemMetrics(50), 0x10)
        };
        hooked = data.Icon != 0 && SetWindowSubclass(hwnd, callback, Callback, 0);
    }

    public void Update(string state)
    {
        if (!hooked || data.Icon == 0) return;
        string tip = $"Vault · {state}";
        if (registered && tip == data.Tip) return;
        data.Tip = tip;
        registered = registered && Shell_NotifyIcon(Modify, ref data) || Shell_NotifyIcon(Add, ref data);
    }

    private nint HandleMessage(nint hwnd, uint message, nuint w, nint l, nuint id, nuint context)
    {
        if (message == taskbarCreated && taskbarCreated != 0 && hooked)
            registered = Shell_NotifyIcon(Add, ref data) || Shell_NotifyIcon(Modify, ref data);
        if (message != Callback || w != data.Id)
            return DefSubclassProc(hwnd, message, w, l);
        if (l == LeftUp) dispatch(Command.Open);
        else if (l == RightUp) dispatch(Command.Menu);
        return 0;
    }

    public void Dispose()
    {
        if (data.Icon == 0) return;
        if (hooked) RemoveWindowSubclass(data.Window, callback, Callback);
        if (registered) Shell_NotifyIcon(Delete, ref data);
        DestroyIcon(data.Icon);
        data.Icon = 0;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct IconData
    {
        public uint Size;
        public nint Window;
        public uint Id, Flags, Callback;
        public nint Icon;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string Tip;
        public uint State, StateMask;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)] public string? Info;
        public uint Version;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)] public string? Title;
        public uint InfoFlags;
        public Guid Guid;
        public nint BalloonIcon;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct Point { public int X, Y; }
    private delegate nint WindowProc(nint hwnd, uint msg, nuint w, nint l, nuint id, nuint context);
    [DllImport("comctl32.dll")] private static extern bool SetWindowSubclass(nint hwnd, WindowProc proc, nuint id, nuint context);
    [DllImport("comctl32.dll")] private static extern bool RemoveWindowSubclass(nint hwnd, WindowProc proc, nuint id);
    [DllImport("comctl32.dll")] private static extern nint DefSubclassProc(nint hwnd, uint msg, nuint w, nint l);
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)] private static extern bool Shell_NotifyIcon(uint command, ref IconData data);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern uint RegisterWindowMessage(string name);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern nint LoadImage(nint module, string path, uint type, int x, int y, uint flags);
    [DllImport("user32.dll")] private static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll")] private static extern bool DestroyIcon(nint icon);
    [DllImport("user32.dll")] internal static extern bool GetCursorPos(out Point point);
}
