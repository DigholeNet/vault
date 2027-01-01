// SPDX-License-Identifier: MIT
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.Foundation;
using Windows.UI;

namespace Vault.Desktop;

public sealed partial class MainWindow
{
    private enum Page { Status, Configure, Diagnostics, Logs, About }
    private Page page;
    private readonly Dictionary<Page, (Button Button, TextBlock Label, string Key)> links = new();
    private readonly List<(long Time, double Down, double Up)> samples = new();
    private long lastTime, lastReceived, lastSent;
    private static SolidColorBrush Brush(uint rgb, byte alpha = 255) =>
        new(Color.FromArgb(alpha, (byte)(rgb >> 16), (byte)(rgb >> 8), (byte)rgb));

    private void InitializeLayout()
    {
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(Caption);
        double scale = (double)GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(this)) / 96;
        var area = Microsoft.UI.Windowing.DisplayArea.GetFromWindowId(AppWindow.Id,
            Microsoft.UI.Windowing.DisplayAreaFallback.Primary).WorkArea;
        int width = Math.Min((int)(984 * scale), area.Width);
        int height = Math.Min((int)(704 * scale), area.Height);
        AppWindow.MoveAndResize(new Windows.Graphics.RectInt32(area.X + (area.Width - width) / 2,
            area.Y + (area.Height - height) / 2, width, height));
        AddLink(Page.Status, "nav_status", "\uE9D2");
        AddLink(Page.Configure, "nav_configure", "\uE968");
        Navigation.Children.Add(new Border { Height = 1, Margin = new Thickness(10, 9, 10, 9), Background = Brush(0x808BAA, 48) });
        AddLink(Page.Diagnostics, "nav_diagnostics", "\uE9D9");
        AddLink(Page.Logs, "runtime_logs", "\uE8A5");
        AddLink(Page.About, "nav_about", "\uE946");
        for (int i = 0; i < 22; i++)
        {
            var figure = new PathFigure { StartPoint = new Point(100, 148 + 3*i) };
            figure.Segments.Add(new BezierSegment
            {
                Point1 = new Point(265, 122 + 4*i), Point2 = new Point(295, -30 + 8*i),
                Point3 = new Point(433, 79 + 2*i)
            });
            figure.Segments.Add(new BezierSegment
            {
                Point1 = new Point(571, 188 - 4*i), Point2 = new Point(613, 200 - 9*i),
                Point3 = new Point(787, 6 - 3*i)
            });
            var geometry = new PathGeometry();
            geometry.Figures.Add(figure);
            Ribbon.Children.Add(new Microsoft.UI.Xaml.Shapes.Path
            {
                Data = geometry, Stroke = Brush(0x91A8FF, 85), StrokeThickness = .9
            });
        }
    }

    [System.Runtime.InteropServices.DllImport("user32.dll")]
    private static extern uint GetDpiForWindow(IntPtr window);

    private void AddLink(Page target, string key, string glyph)
    {
        string name = strings.GetString(key);
        var button = target == Page.About ? About : new Button();
        button.HorizontalAlignment = HorizontalAlignment.Stretch;
        button.HorizontalContentAlignment = HorizontalAlignment.Left;
        button.Height = 40;
        button.Padding = new Thickness(10, 0, 0, 0);
        button.BorderThickness = new Thickness(3, 0, 0, 0);
        var row = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 14 };
        var label = new TextBlock { Text = name };
        row.Children.Add(new FontIcon { Glyph = glyph, FontSize = 16 });
        row.Children.Add(label);
        button.Content = row;
        AutomationProperties.SetName(button, name);
        ToolTipService.SetToolTip(button, name);
        button.Click += (_, _) => Navigate(target);
        links.Add(target, (button, label, key));
        if (target != Page.About) Navigation.Children.Add(button);
    }

    private void LayoutChanged(object sender, SizeChangedEventArgs args)
    {
        bool compact = args.NewSize.Width < 860;
        Pane.Width = new GridLength(compact ? 58 : 192);
        Body.Padding = compact ? new Thickness(16) : new Thickness(30, 22, 30, 20);
        foreach (var link in links.Values) link.Label.Visibility = VisibilityFor(!compact);
        LogRows.MaxHeight = Math.Max(140, args.NewSize.Height - 228);
        AboutPanel.Margin = new Thickness(0, Math.Max(16, (args.NewSize.Height - 476) / 2), 0, 0);
        double content = args.NewSize.Width - Pane.Width.Value - Body.Padding.Left - Body.Padding.Right;
        bool narrow = content < 480;
        Heading.MaxWidth = Math.Max(90, narrow ? content - 120 : content - 240);
        foreach (var action in new FrameworkElement[] { Choose, LogActions })
        {
            Grid.SetRow(action, narrow ? 1 : 0);
            Grid.SetColumn(action, narrow ? 0 : 2);
            Grid.SetColumnSpan(action, narrow ? 3 : 1);
            action.Margin = new Thickness(0, narrow ? 8 : 0, 0, 0);
        }
        Grid.SetRow(DeleteProfile, narrow ? 1 : 0);
        Grid.SetColumnSpan(DeleteProfile, narrow ? 3 : 1);
        DeleteProfile.Margin = new Thickness(0, narrow ? 8 : 0, 0, 0);
        HeroContent.Padding = content < 570 ? new Thickness(14) : new Thickness(26, 16, 34, 16);
        SelectedHost.MaxWidth = Math.Clamp(content - 380, 48, 128);
        DownMetric.Orientation = UpMetric.Orientation = content < 670 ? Orientation.Vertical : Orientation.Horizontal;
        Sent.Visibility = Received.Visibility = VisibilityFor(content >= 560);
        DownSpeed.FontSize = UpSpeed.FontSize = content < 560 ? 16 : 20;
    }

    private static Visibility VisibilityFor(bool show) => show ? Visibility.Visible : Visibility.Collapsed;
    private void Configure_Click(object sender, RoutedEventArgs args) => Navigate(Page.Configure);

    private void Navigate(Page target)
    {
        if (editorOpen)
        {
            editorOpen = false;
            SetReveal(false);
            Populate(-1);
            validation = null;
        }
        page = target;
        if (target == Page.Logs) nextLogRead = 0;
        Heading.Text = links[target].Label.Text;
        foreach (var (item, link) in links)
        {
            link.Button.Background = Brush(0x8585EE, item == page ? (byte)36 : (byte)0);
            link.Button.BorderBrush = Brush(0x736CEA, item == page ? (byte)255 : (byte)0);
        }
        Scroller.ChangeView(0, 0, null);
        Render(current);
    }

    private void ShowPage(Status? status, bool running, bool online)
    {
        bool home = page == Page.Status;
        bool empty = !running && profiles.Active is null && status?.CleanupPending != true;
        PreferencesCard.Visibility = ProfilesPanel.Visibility = VisibilityFor(page == Page.Configure && !editorOpen);
        Configuration.Visibility = VisibilityFor(page == Page.Configure && editorOpen);
        Badge.Visibility = VisibilityFor(home);
        Choose.Visibility = Hero.Visibility = VisibilityFor(home && !empty);
        Welcome.Visibility = VisibilityFor(home && empty);
        Offline.Visibility = VisibilityFor(home && !empty && !online);
        TrafficCard.Visibility = VisibilityFor(home && online);
        Network.Visibility = VisibilityFor(home && online);
        ChecksPanel.Visibility = VisibilityFor(page == Page.Diagnostics);
        UpdateChecks(status);
        AboutPanel.Visibility = VisibilityFor(page == Page.About);
        LogsPanel.Visibility = VisibilityFor(page == Page.Logs);
        LogActions.Visibility = VisibilityFor(page == Page.Logs && events.Length > 0);
        if (page == Page.Logs && Environment.TickCount64 >= nextLogRead) _ = LoadLogsAsync();
        if (empty) return;
        string host = profiles.Active?.Host ?? "";
        string endpoint = running && !string.IsNullOrEmpty(status?.Endpoint) ? status.Endpoint :
            host.Length == 0 ? "UDP" :
            (host.Contains(':') && !host.StartsWith('[') ? $"[{host}]" : host) + ":" + profiles.Active?.Port;
        SelectedHost.Text = profiles.Active?.Name ?? endpoint;
        AutomationProperties.SetName(Choose, strings.GetString("nav_configure") + " " + SelectedHost.Text);
        HostDetail.Text = endpoint;
        string family = status?.OuterIpv6 switch { true => "IPv6", false => "IPv4", _ => "—" };
        Transport.Text = online ? $"{endpoint}   ·   UDP / {family}" : endpoint;
        Waves.Visibility = DurationLabel.Visibility = VisibilityFor(online);
        if (online) Hero.Background = (Brush)Root.Resources["Online"];
        else Hero.ClearValue(Border.BackgroundProperty);
        Summary.Foreground = ActionLabel.Foreground = online ? Brush(0xF5F7FF) : Heading.Foreground;
        Transport.Foreground = online ? Brush(0xD4DCF4) : Heading.Foreground;
        Toggle.Background = online ? Brush(0xF5F7FF) : Brush(0x514BC8);
        Toggle.Foreground = online ? Brush(0x273673) : Brush(0xFFFFFF);
        Summary.FontSize = online ? (Root.ActualWidth < 600 ? 26 : 38) : 23;
        if (!online)
        {
            Summary.Text = !running && status is { Error: null, CleanupPending: false } ? strings.GetString("ready_to_connect") : State.Text;
            return;
        }
        var duration = TimeSpan.FromSeconds(status!.ElapsedSeconds);
        Summary.Text = status.Mtu == 0 ? State.Text :
            $"{(int)duration.TotalHours:00}:{duration.Minutes:00}:{duration.Seconds:00}";
        Adapter.Text = status.Mtu > 0 ? $"Wintun · MTU {status.Mtu}" : "Wintun";
        PublicIp.Text = string.IsNullOrEmpty(status.PublicIp) ? "—" : status.PublicIp;
        V4.Text = status.TunnelIpv4 ?? "—";
        V6.Text = status.TunnelIpv6 ?? "—";
        Rtt.Text = status.RttMs is ulong ms ? $"{ms} ms" : "—";
    }

    private static string Bytes(double n) => n switch
    {
        >= 1e9 => $"{n/1e9:N2} GB", >= 1e6 => $"{n/1e6:N2} MB",
        >= 1e3 => $"{n/1e3:N1} KB", _ => $"{n:N0} B"
    };

    private void UpdateTraffic(Status? status)
    {
        if (status is not { Connected: true } && lastTime == 0) return;
        if (status is not { Connected: true } || status.Received < lastReceived || status.Sent < lastSent)
        {
            samples.Clear();
            lastTime = 0;
            DownPlot.Points = new PointCollection();
            UpPlot.Points = new PointCollection();
            DownSpeed.Text = UpSpeed.Text = "—";
            if (status is not { Connected: true }) return;
        }
        Sent.Text = Bytes(status.Sent);
        Received.Text = Bytes(status.Received);
        long now = Environment.TickCount64;
        double seconds = (now - lastTime) / 1000d;
        if (lastTime != 0 && seconds < .5) return;
        if (lastTime != 0)
        {
            double down = (status.Received - lastReceived) / seconds;
            double up = (status.Sent - lastSent) / seconds;
            DownSpeed.Text = Bytes(down) + "/s";
            UpSpeed.Text = Bytes(up) + "/s";
            samples.Add((now, down, up));
            samples.RemoveAll(s => now - s.Time > 60000);
            DrawTraffic(now);
        }
        (lastTime, lastReceived, lastSent) = (now, status.Received, status.Sent);
    }

    private void PlotChanged(object sender, SizeChangedEventArgs args) => DrawTraffic(lastTime);

    private void DrawTraffic(long now)
    {
        if (samples.Count == 0 || Plot.ActualWidth < 2) return;
        double peak = Math.Max(1, samples.Max(s => Math.Max(s.Down, s.Up)));
        var inbound = new PointCollection();
        var outbound = new PointCollection();
        foreach (var sample in samples)
        {
            double x = Plot.ActualWidth * (1 - (now - sample.Time) / 60000d);
            inbound.Add(new Point(x, 75 - 72 * sample.Down / peak));
            outbound.Add(new Point(x, 75 - 72 * sample.Up / peak));
        }
        DownPlot.Points = inbound;
        UpPlot.Points = outbound;
    }
}
