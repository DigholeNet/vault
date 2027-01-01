// SPDX-License-Identifier: MIT
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media.Imaging;
using Windows.Graphics;

namespace Vault.Desktop;

public sealed partial class MainWindow
{
    private bool quitting;
    private Window? trayPopup;
    private readonly Dictionary<TrayIcon.Command, (Button Button, TextBlock Caption)> trayButtons = new();
    private readonly TextBlock trayState = new() { FontSize = 12, TextTrimming = TextTrimming.CharacterEllipsis, MaxWidth = 145 };
    private readonly TextBlock trayProfile = new() { FontWeight = Microsoft.UI.Text.FontWeights.SemiBold, TextTrimming = TextTrimming.CharacterEllipsis };
    private readonly TextBlock trayDuration = new() { FontSize = 12 };

    private Window CreateTrayMenu()
    {
        var popup = new Window();
        var presenter = OverlappedPresenter.Create();
        presenter.IsResizable = presenter.IsMaximizable = presenter.IsMinimizable = false;
        presenter.SetBorderAndTitleBar(false, false);
        presenter.IsAlwaysOnTop = true;
        popup.AppWindow.SetPresenter(presenter);
        popup.AppWindow.IsShownInSwitchers = false;
        var stack = new StackPanel { Padding = new Thickness(6) };
        popup.Content = stack;
        stack.KeyDown += (_, e) =>
        {
            if (e.Key == Windows.System.VirtualKey.Escape) popup.AppWindow.Hide();
        };
        popup.Activated += (_, e) =>
        {
            if (!quitting && e.WindowActivationState == WindowActivationState.Deactivated) popup.AppWindow.Hide();
        };
        popup.AppWindow.Closing += (_, e) =>
        {
            if (quitting) return;
            e.Cancel = true;
            popup.AppWindow.Hide();
        };
        void Header(FrameworkElement left, FrameworkElement right)
        {
            var row = new Grid { Height = 40, Padding = new Thickness(12, 0, 12, 0), ColumnSpacing = 6 };
            row.ColumnDefinitions.Add(new ColumnDefinition());
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            left.VerticalAlignment = right.VerticalAlignment = VerticalAlignment.Center;
            Grid.SetColumn(right, 1);
            row.Children.Add(left);
            row.Children.Add(right);
            stack.Children.Add(row);
        }
        var brand = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        brand.Children.Add(new Image { Width = 24, Height = 24, Source = new BitmapImage(new Uri("ms-appx:///Vault.png")) });
        brand.Children.Add(new TextBlock { Text = "Vault", VerticalAlignment = VerticalAlignment.Center,
            FontWeight = Microsoft.UI.Text.FontWeights.SemiBold });
        Header(brand, new Border { CornerRadius = new CornerRadius(14), Padding = new Thickness(9, 4, 9, 4),
            Background = Brush(0x8585EE, 36), Child = trayState });
        Header(trayProfile, trayDuration);
        void Item(TrayIcon.Command command, string glyph)
        {
            if (command is TrayIcon.Command.Open or TrayIcon.Command.Quit)
                stack.Children.Add(new Border { Height = 1, Margin = new Thickness(5), Background = Brush(0x808BAA, 60) });
            var line = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 13 };
            line.Children.Add(new FontIcon { Glyph = glyph, FontSize = 16 });
            var caption = new TextBlock();
            line.Children.Add(caption);
            var button = new Button { Content = line, Height = 38, BorderThickness = new Thickness(0),
                Background = Brush(0, 0), HorizontalAlignment = HorizontalAlignment.Stretch,
                HorizontalContentAlignment = HorizontalAlignment.Left };
            button.Click += (_, _) => TrayCommand(command);
            trayButtons.Add(command, (button, caption));
            stack.Children.Add(button);
        }
        Item(TrayIcon.Command.Toggle, "\uE7E8");
        Item(TrayIcon.Command.Configure, "\uE968");
        Item(TrayIcon.Command.Open, "\uE7F4");
        Item(TrayIcon.Command.Diagnostics, "\uE9D9");
        Item(TrayIcon.Command.Quit, "\uE711");
        return popup;
    }

    private void RefreshTrayMenu()
    {
        ((StackPanel)trayPopup!.Content).Background = Root.Background;
        trayState.Text = State.Text;
        trayState.Foreground = current?.Connected == true ? Tone("passed") : Heading.Foreground;
        trayProfile.Text = profiles.Active?.Name ?? strings.GetString("status_no_profile");
        trayDuration.Text = current?.Connected == true
            ? (current.OuterIpv6 == true ? "IPv6" : "IPv4") + " · " + Summary.Text : "UDP";
        trayDuration.Foreground = ChecksHint.Foreground;
        foreach (var (command, item) in trayButtons)
        {
            item.Caption.Text = command switch
            {
                TrayIcon.Command.Toggle => ActionLabel.Text,
                TrayIcon.Command.Configure => strings.GetString("switch_profile"),
                TrayIcon.Command.Diagnostics => strings.GetString("nav_diagnostics"),
                TrayIcon.Command.Quit => strings.GetString("quit"),
                _ => strings.GetString("windows_open")
            };
            item.Button.IsEnabled = command == TrayIcon.Command.Quit ? !changing :
                command != TrayIcon.Command.Toggle || Toggle.IsEnabled;
        }
    }

    private void ShowTrayMenu()
    {
        if (!TrayIcon.GetCursorPos(out var point)) { ShowExisting(); return; }
        trayPopup ??= CreateTrayMenu();
        RefreshTrayMenu();
        var window = trayPopup.AppWindow;
        var area = DisplayArea.GetFromPoint(new PointInt32(point.X, point.Y), DisplayAreaFallback.Primary).WorkArea;
        window.Move(new PointInt32(point.X, point.Y));
        double scale = GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(trayPopup)) / 96d;
        int width = (int)Math.Ceiling(278 * scale), height = (int)Math.Ceiling(306 * scale);
        int x = Math.Max(area.X, Math.Min(point.X - width / 2, area.X + area.Width - width));
        int y = point.Y - height - 6;
        if (y < area.Y) y = point.Y + 6;
        window.MoveAndResize(new RectInt32(x, Math.Min(y, area.Y + area.Height - height), width, height));
        window.Show();
        trayPopup.Activate();
    }
}
