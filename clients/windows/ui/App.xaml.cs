// SPDX-License-Identifier: MIT
using Microsoft.UI.Xaml;
using System.Security.Principal;

namespace Vault.Desktop;

public partial class App : Application
{
    private MainWindow? window;
    private EventWaitHandle? activation;
    private RegisteredWaitHandle? listener;

    public App() => InitializeComponent();

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        if (window is not null)
        {
            ShowWindow();
            return;
        }
        // Atomic across installation paths. An early activation stays signalled
        // until the first process has initialized its UI dispatcher.
        using var identity = WindowsIdentity.GetCurrent();
        activation = new EventWaitHandle(false, EventResetMode.AutoReset,
            $@"Local\Dighole.Vault.UI.{identity.User}", out bool first);
        if (!first)
        {
            activation.Set();
            activation.Dispose();
            Exit();
            return;
        }

        window = new MainWindow();
        var dispatcher = window.DispatcherQueue;
        listener = ThreadPool.RegisterWaitForSingleObject(activation,
            (_, _) => dispatcher.TryEnqueue(ShowWindow), null, Timeout.Infinite, false);
        window.Closed += (_, _) =>
        {
            listener.Unregister(null);
            activation.Dispose();
            window = null;
        };
        ShowWindow();
    }

    private void ShowWindow() => window?.ShowExisting();
}
