// SPDX-License-Identifier: MIT
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using System.Security.Cryptography;
using System.Text;

namespace Vault.Desktop;

public sealed partial class MainWindow : Window
{
    private readonly CancellationTokenSource stop = new();
    private readonly AppStrings strings = new();
    private readonly SemaphoreSlim requests = new(1, 1);
    private Status? current;
    private string? validation;
    private string? lastState;
    private bool changing;
    private bool startingService;
    private bool monitoring;
    private readonly TrayIcon tray;

    public MainWindow()
    {
        InitializeComponent();
        InitializeLayout();
        ApplyLanguage();
        string icon = Path.Combine(AppContext.BaseDirectory, "Vault.ico");
        AppWindow.SetIcon(icon);
        tray = new TrayIcon(WinRT.Interop.WindowNative.GetWindowHandle(this), icon,
            command => DispatcherQueue.TryEnqueue(() => TrayCommand(command)));
        AppWindow.Closing += (_, args) =>
        {
            if (quitting || !tray.Registered) return;
            args.Cancel = true;
            SetReveal(false);
            AppWindow.Hide();
        };
        Activated += (_, e) =>
        {
            if (e.WindowActivationState == WindowActivationState.Deactivated) SetReveal(false);
        };
        Closed += (_, _) =>
        {
            stop.Cancel();
            tray.Dispose();
            trayPopup?.Close();
        };
        LogStore.Append($"Vault {typeof(App).Assembly.GetName().Version?.ToString(3)} · Windows {Environment.OSVersion.Version}");
        InitializeProfiles();
        LogStore.Append($"Profiles loaded: {profiles.Items.Length}, storage error: {loadFailed}", loadFailed);
        Navigate(Page.Status);
    }

    private void ApplyLanguage()
    {
        LanguagePicker.SelectionChanged -= LanguageChanged;
        LanguagePicker.ItemsSource = strings.Names();
        LanguagePicker.SelectedIndex = strings.Selected;
        LanguagePicker.SelectionChanged += LanguageChanged;
        PreferencesTitle.Text = strings.GetString("preferences");
        LanguageLabel.Text = strings.GetString("language");
        AutomationProperties.SetName(LanguagePicker, LanguageLabel.Text);
        foreach (var link in links.Values)
        {
            link.Label.Text = strings.GetString(link.Key);
            AutomationProperties.SetName(link.Button, link.Label.Text);
            ToolTipService.SetToolTip(link.Button, link.Label.Text);
        }
        LocalizeInfoPages();
        StartTitle.Text = strings.GetString("get_started");
        StartDetail.Text = strings.GetString("add_profile_empty");
        Add.Content = "+  " + strings.GetString("add_profile");
        ProfilesTitle.Text = strings.GetString("profiles");
        CancelEdit.Content = strings.GetString("cancel_description");
        Dns4.Header = strings.GetString("dns_ipv4_servers");
        Dns6.Header = strings.GetString("dns_ipv6_servers");
        MtuInput.Header = strings.GetString("mtu");
        NetworkHint.Text = strings.GetString("dns_defaults_help") + " " + strings.GetString("mtu_help");
        SetReveal(false);
        BuildProfileRows();
        Details.Content = strings.GetString("profile_details");
        OfflineTitle.Text = strings.GetString("tunnel_addresses");
        OfflineDetail.Text = strings.GetString("ready_to_connect_detail");
        DurationLabel.Text = strings.GetString("windows_connected_for");
        RangeLabel.Text = strings.GetString("windows_last_minute");
        NowLabel.Text = strings.GetString("windows_now");
        NetworkTitle.Text = strings.GetString("network_details");
        PublicLabel.Text = strings.GetString("windows_public_ip");
        RttLabel.Text = strings.GetString("windows_round_trip");
        V4Label.Text = strings.GetString("windows_tunnel_ipv4");
        V6Label.Text = strings.GetString("windows_tunnel_ipv6");
        Server.Header = strings.GetString("server_host");
        Port.Header = strings.GetString("port");
        Secret.Header = strings.GetString("password");
        Traffic.Text = strings.GetString("live_traffic");
        UpLabel.Text = "↑ " + strings.GetString("uplink");
        DownLabel.Text = "↓ " + strings.GetString("downlink");
        ProfileName.Header = strings.GetString("profile_name");
        ProfileName.PlaceholderText = "vpn.example.com";
        NewProfile.Content = "+  " + strings.GetString("add_profile");
        SaveProfile.Content = strings.GetString("save_description");
        DeleteProfile.Content = strings.GetString("delete_profile");
    }

    private void LanguageChanged(object sender, SelectionChangedEventArgs args)
    {
        int index = LanguagePicker.SelectedIndex;
        if (index < 0 || index == strings.Selected) return;
        try { strings.Select(index); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            validation = "error_config_save";
        }
        ApplyLanguage();
        Heading.Text = links[page].Label.Text;
        Render(current);
    }

    // Keep the existing per-endpoint identity when a profile is renamed.
    private async Task<string> PeerIdAsync(string host, string port)
    {
        string folder = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Vault", "ids");
        Directory.CreateDirectory(folder);
        var key = SHA256.HashData(Encoding.UTF8.GetBytes(host.Trim().ToLowerInvariant() + "\n" + port.Trim()));
        string path = Path.Combine(folder, Convert.ToHexString(key));
        if (!File.Exists(path))
        {
            var reply = await ServiceClient.SendAsync(new { command = "createPeerId" }, stop.Token);
            string id = reply.PeerId ?? throw new InvalidDataException();
            string temp = Path.Combine(folder, Path.GetRandomFileName());
            try
            {
                await File.WriteAllTextAsync(temp, id, stop.Token);
                try { File.Move(temp, path); }
                catch (IOException) when (File.Exists(path)) { }
            }
            finally { File.Delete(temp); }
        }
        if (new FileInfo(path).Length != 32) throw new InvalidDataException();
        string saved = await File.ReadAllTextAsync(path, stop.Token);
        if (!Guid.TryParseExact(saved, "N", out _)) throw new InvalidDataException();
        return saved;
    }

    private async Task ActivateServiceAsync()
    {
        if (startingService) return;
        startingService = true;
        try
        {
            if (current == null) Render(null);
            bool ready = await ServiceClient.EnsureStartedAsync(stop.Token);
            LogStore.Append(ready ? "VaultService running" : "VaultService activation failed", !ready);
            if (stop.IsCancellationRequested) return;
            if (!monitoring)
            {
                monitoring = true;
                _ = WatchAsync();
            }
            await RequestAsync(false);
        }
        catch (OperationCanceledException) when (stop.IsCancellationRequested) { }
        finally
        {
            startingService = false;
            if (current == null && !stop.IsCancellationRequested) Render(null);
        }
    }

    private async Task WatchAsync()
    {
        try
        {
            using var timer = new PeriodicTimer(TimeSpan.FromSeconds(1));
            while (await timer.WaitForNextTickAsync(stop.Token)) await RequestAsync(false);
        }
        catch (OperationCanceledException) when (stop.IsCancellationRequested) { }
    }

    private void ClearValidation()
    {
        if (populating || loadFailed || validation is null) return;
        validation = null;
        Render(current);
    }

    private static bool ServiceError(Exception e) => e is IOException or TimeoutException or UnauthorizedAccessException
        or OperationCanceledException or InvalidDataException or System.Text.Json.JsonException;

    private static string? FieldError(string? error) => error switch
    {
        "dnsIpv4" => "error_dns_ipv4", "dnsIpv6" => "error_dns_ipv6", "mtu" => "error_mtu",
        "host" => "error_host_invalid", "port" => "error_port_invalid",
        "password" => "error_password_required", "configuration" => "error_config_load",
        "busy" => "error_connect", null => null, _ => "error_connect"
    };

    private async Task<bool> DisconnectAndWaitAsync(string? generation)
    {
        await requests.WaitAsync(stop.Token);
        try
        {
            generation ??= (await ServiceClient.GetStatusAsync(stop.Token)).Generation;
            Render(await ServiceClient.DisconnectAsync(generation, stop.Token));
            return true;
        }
        catch (Exception e) when (ServiceError(e))
        {
            if (!stop.IsCancellationRequested)
            {
                ShowExisting();
                Navigate(Page.Status);
                validation = "error_disconnect";
                Render(current);
            }
            return false;
        }
        finally { requests.Release(); }
    }

    private async void QuitAsync()
    {
        if (changing || quitting) return;
        changing = true;
        Render(current);
        try
        {
            if (!ServiceClient.IsStopped() && !await DisconnectAndWaitAsync(current?.Generation))
            {
                if (stop.IsCancellationRequested || current?.CleanupPending == true) return;
                if (!ServiceClient.IsStopped())
                {
                    var dialog = new ContentDialog
                    {
                        XamlRoot = Root.XamlRoot, Title = strings.GetString("quit"),
                        Content = strings.GetString("windows_quit_unconfirmed"),
                        PrimaryButtonText = strings.GetString("quit"),
                        CloseButtonText = strings.GetString("cancel_description"),
                        DefaultButton = ContentDialogButton.Close
                    };
                    if (await dialog.ShowAsync() != ContentDialogResult.Primary) return;
                }
            }
            quitting = true;
            Close();
        }
        catch (OperationCanceledException) when (stop.IsCancellationRequested) { }
        finally
        {
            changing = false;
            if (!stop.IsCancellationRequested) Render(current);
        }
    }

    private void TrayCommand(TrayIcon.Command command)
    {
        if (stop.IsCancellationRequested) return;
        if (command == TrayIcon.Command.Menu) { ShowTrayMenu(); return; }
        trayPopup?.AppWindow.Hide();
        if (command == TrayIcon.Command.Quit)
        {
            QuitAsync();
            return;
        }
        if (command == TrayIcon.Command.Toggle && (current?.Running == true || current?.CleanupPending == true || profiles.Active != null))
        {
            ToggleConnection();
            return;
        }
        ShowExisting();
        if (editorOpen) return;
        if (command is TrayIcon.Command.Configure or TrayIcon.Command.Toggle) Navigate(Page.Configure);
        if (command == TrayIcon.Command.Diagnostics) Navigate(Page.Diagnostics);
    }

    internal void ShowExisting()
    {
        if (quitting || stop.IsCancellationRequested) return;
        _ = ActivateServiceAsync();
        if (!AppWindow.IsVisible) AppWindow.Show();
        if (AppWindow.Presenter is Microsoft.UI.Windowing.OverlappedPresenter
            { State: Microsoft.UI.Windowing.OverlappedPresenterState.Minimized } presenter)
            presenter.Restore();
        Activate();
    }

    private void Toggle_Click(object sender, RoutedEventArgs args) => ToggleConnection();

    private async void ToggleConnection()
    {
        if (changing || current is not { Stopping: false }) return;
        if (!current.Running && !current.CleanupPending)
        {
            if (profiles.Active is null)
            {
                Navigate(Page.Configure);
                return;
            }
        }
        changing = true;
        Render(current);
        try { await RequestAsync(true); }
        catch (OperationCanceledException) when (stop.IsCancellationRequested) { }
        finally
        {
            changing = false;
            if (!stop.IsCancellationRequested) Render(current);
        }
    }

    private async Task RequestAsync(bool change, string? preparedPeer = null)
    {
        string? generation = current?.Generation;
        bool disconnect = current?.Running == true;
        await requests.WaitAsync(stop.Token);
        try
        {
            object? request = null;
            if (change)
            {
                if (current is null || current.Generation != generation || current.Running != disconnect || current.Stopping)
                {
                    Render(current);
                    return;
                }
                // A confirmed profile switch can only connect from idle.
                if (preparedPeer != null && (current.Running || current.CleanupPending))
                {
                    validation = "error_connect";
                    Render(current);
                    return;
                }
                validation = null;
                if (current.CleanupPending) request = new { command = "retryCleanup", generation };
                else if (disconnect) request = new { command = "disconnect", generation };
                else
                {
                    if (profiles.Active is not Profile profile) return;
                    string host = profile.Host, port = profile.Port;
                    string peerId;
                    try { peerId = preparedPeer ?? await PeerIdAsync(host, port); }
                    catch (Exception e) when (e is InvalidDataException or IOException or UnauthorizedAccessException)
                    {
                        if (stop.IsCancellationRequested) return;
                        validation = "error_config_load";
                        Render(current);
                        return;
                    }
                    request = profile.ConnectRequest(current.Generation, peerId);
                }
            }
            if (change) LogStore.Append(strings.GetString(current?.CleanupPending == true ? "retry_disconnect" : disconnect ? "status_disconnect" : "status_connect"));
            var reply = request == null ? await ServiceClient.GetStatusAsync(stop.Token)
                : await ServiceClient.SendAsync(request, stop.Token);
            serviceIssue = null;
            if (stop.IsCancellationRequested) return;
            if (change)
            {
                validation = reply.Error == "connection" ? null : FieldError(reply.Error);
                if (reply.Running && reply.Error is null)
                {
                    current = reply;
                    Navigate(Page.Status);
                    return;
                }
            }
            Render(reply);
        }
        catch (Exception e) when (e is IOException or TimeoutException or UnauthorizedAccessException
            or OperationCanceledException or InvalidDataException or System.Text.Json.JsonException)
        {
            serviceIssue = e switch
            {
                ServiceClient.VersionMismatch => "windows_update_required",
                ServiceClient.SessionMismatch => "windows_other_session",
                _ => null
            };
            if (!stop.IsCancellationRequested) Render(null);
        }
        finally { requests.Release(); }
    }

    private string? serviceIssue;

    private void Render(Status? status)
    {
        current = status;
        bool running = status?.Running == true;
        string stateKey = status switch {
            null when startingService || !monitoring => "windows_service_starting",
            null => serviceIssue ?? "windows_service_unavailable",
            { CleanupPending: true } => "status_disconnect_failed",
            { Stopping: true } => "status_disconnecting",
            { Connected: true } => "status_connected",
            { Reconnecting: true } => "status_reconnecting",
            { Running: true } => "status_connecting",
            { Error: "connection" } => "status_failed",
            _ => "status_disconnected"
        };
        string? reason = status?.Error == "connection" ? status.FailureStage switch
        {
            "authentication" => "windows_auth_failed",
            "timeout" or "heartbeat" => "error_connection_timeout",
            "clock" => "windows_clock_failed",
            "dns" => "windows_resolve_failed",
            "route" or "socket" => "windows_route_failed",
            "wintun" => "windows_tunnel_open_failed",
            "tunnelAddress" => "windows_tunnel_address_failed",
            "tunnelMtu" => "windows_tunnel_mtu_failed",
            "tunnelDns" => "windows_tunnel_dns_failed",
            "tunnelRoute" => "windows_tunnel_route_failed",
            "network" => "windows_tunnel_failed",
            _ => "error_connect"
        } : null;
        string state = strings.GetString(stateKey);
        State.Text = state;
        if (lastState != stateKey)
        {
            lastState = stateKey;
            if (stateKey != "windows_service_starting")
                LogStore.Append(state + (reason == null ? "" : " · " + strings.GetString(reason)),
                    reason != null || status == null);
        }
        bool online = status?.Connected == true;
        UpdateTraffic(status);
        ShowPage(status, running, online);
        string? message = page switch
        {
            _ when status == null && serviceIssue != null => serviceIssue,
            Page.Configure when validation != null => validation,
            Page.Configure when status is null && !startingService => "windows_service_unavailable",
            Page.Status when status?.CleanupPending == true => "disconnect_cleanup",
            Page.Status when validation == "error_config_load" => validation,
            Page.Status when profiles.Active is null && !running => null,
            Page.Status => validation ?? reason,
            _ => null
        };
        ErrorText.Text = message is null ? "" : strings.GetString(message);
        ErrorText.Visibility = message is null ? Visibility.Collapsed : Visibility.Visible;
        bool canAdd = !changing && !loadFailed;
        bool editable = canAdd && CanEdit(editing);
        Server.IsEnabled = Port.IsEnabled = Secret.IsEnabled = ProfileName.IsEnabled = editable;
        NewProfile.IsEnabled = Add.IsEnabled = canAdd;
        SaveProfile.IsEnabled = editable;
        Dns4.IsEnabled = Dns6.IsEnabled = MtuInput.IsEnabled = editable;
        ProfileList.IsEnabled = canAdd && status is { Stopping: false };
        if (activeEdit != null) activeEdit.IsEnabled = canAdd && !running;
        DeleteProfile.Visibility = VisibilityFor(editing >= 0);
        DeleteProfile.IsEnabled = editable && editing >= 0;
        ActionLabel.Text = strings.GetString(status?.CleanupPending == true ? "retry_disconnect" : !running ? "status_connect" :
            online ? "status_disconnect" : "status_cancel_connection");
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(Toggle, ActionLabel.Text);
        Toggle.IsEnabled = !changing && status is { Stopping: false };
        if (loadFailed && !running && status?.CleanupPending != true) Toggle.IsEnabled = false;
        tray.Update(State.Text);
        if (!tray.Registered && !AppWindow.IsVisible && !quitting) AppWindow.Show();
        if (trayPopup?.AppWindow.IsVisible == true) RefreshTrayMenu();
    }
}
