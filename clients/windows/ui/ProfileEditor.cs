// SPDX-License-Identifier: MIT
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using System.Security.Cryptography;

namespace Vault.Desktop;

public sealed partial class MainWindow
{
    private readonly ProfileStore store = new(Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Vault"));
    private Profiles profiles = Profiles.Empty;
    private bool populating, loadFailed;
    private int editing = -1;

    private static bool StorageError(Exception e) => e is IOException or UnauthorizedAccessException
        or CryptographicException or InvalidDataException or System.Text.Json.JsonException;

    private void InitializeProfiles()
    {
        try { profiles = store.Read(); }
        catch (Exception e) when (StorageError(e))
        {
            // A damaged file must not be replaced with an empty list on the next save.
            loadFailed = true;
            validation = "error_config_load";
        }
        BuildProfileRows();
        Dns4.TextChanged += (_, _) => ClearValidation();
        Dns6.TextChanged += (_, _) => ClearValidation();
        MtuInput.TextChanged += (_, _) => ClearValidation();
        ProfileName.TextChanged += (_, _) => ClearValidation();
        Server.TextChanged += (_, _) =>
        {
            // Do not silently forward an existing credential to a different server.
            if (!populating && editing >= 0 && Server.Text.Trim() != profiles.Items[editing].Host)
                Secret.Password = "";
            ClearValidation();
        };
        Port.TextChanged += (_, _) =>
        {
            if (!populating && editing >= 0 && Port.Text.Trim() != profiles.Items[editing].Port)
                Secret.Password = "";
            ClearValidation();
        };
        Secret.PasswordChanged += (_, _) => ClearValidation();
    }

    private void Populate(int index)
    {
        populating = true;
        try
        {
            editing = index;
            SetReveal(false);
            var entry = index < 0 ? null : profiles.Items[index];
            ProfileName.Text = entry?.Name ?? "";
            Server.Text = entry?.Host ?? "";
            Port.Text = entry?.Port ?? "9527";
            Secret.Password = entry?.Password ?? "";
            Dns4.Text = entry?.DnsIpv4 ?? "";
            Dns6.Text = entry?.DnsIpv6 ?? "";
            MtuInput.Text = entry?.Mtu ?? "";
        }
        finally { populating = false; }
    }

    private bool editorOpen, preserveSelection;

    private void SetReveal(bool show)
    {
        Secret.PasswordRevealMode = show ? PasswordRevealMode.Visible : PasswordRevealMode.Hidden;
        Eye.Glyph = show ? "\uED1A" : "\uE890";
        string label = strings.GetString(show ? "hide_password" : "show_password");
        ToolTipService.SetToolTip(Reveal, label);
        AutomationProperties.SetName(Reveal, label);
    }

    private void Reveal_Click(object sender, RoutedEventArgs args) =>
        SetReveal(Secret.PasswordRevealMode != PasswordRevealMode.Visible);

    private void BuildProfileRows()
    {
        ProfileRows.Children.Clear();
        if (profiles.Items.Length == 0)
            ProfileRows.Children.Add(new TextBlock { Text = strings.GetString("add_profile_empty"), TextWrapping = TextWrapping.Wrap });
        for (int i = 0; i < profiles.Items.Length; i++)
        {
            int index = i;
            var item = profiles.Items[i];
            bool selected = index == profiles.Selected;
            var row = new Grid { ColumnSpacing = 10, Padding = new Thickness(14) };
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            row.Children.Add(new FontIcon { Glyph = "\uE968", FontSize = 18 });
            string endpoint = item.Host.Contains(':') && !item.Host.StartsWith('[') ?
                $"[{item.Host}]:{item.Port}" : $"{item.Host}:{item.Port}";
            var label = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Spacing = 3 };
            label.Children.Add(new TextBlock { Text = item.Name, TextTrimming = TextTrimming.CharacterEllipsis });
            label.Children.Add(new TextBlock { Text = endpoint, FontSize = 12, Opacity = .72, TextTrimming = TextTrimming.CharacterEllipsis });
            Grid.SetColumn(label, 1);
            row.Children.Add(label);
            var use = new Button { Content = strings.GetString(selected ? "profile_active" : "use_profile"),
                IsEnabled = !selected, VerticalAlignment = VerticalAlignment.Center };
            use.Click += (_, _) =>
            {
                if (!changing && current?.Running != true && Commit(profiles with { Selected = index })) Render(current);
            };
            Grid.SetColumn(use, 2);
            row.Children.Add(use);
            var edit = new Button { Content = new FontIcon { Glyph = "\uE76C", FontSize = 13 }, VerticalAlignment = VerticalAlignment.Center };
            AutomationProperties.SetName(edit, strings.GetString("profile_details") + " " + item.Name);
            edit.Click += (_, _) => OpenEditor(index);
            Grid.SetColumn(edit, 3);
            row.Children.Add(edit);
            var card = new Border { Style = (Style)Root.Resources["Card"], Child = row, Padding = new Thickness(0) };
            if (selected) card.BorderBrush = Brush(0x736CEA);
            ProfileRows.Children.Add(card);
        }
    }

    private void OpenEditor(int index)
    {
        if (changing || loadFailed || (index >= 0 && current?.Running == true)) return;
        preserveSelection = current?.Running != false;
        Navigate(Page.Configure);
        editorOpen = true;
        validation = null;
        Populate(index);
        ConfigTitle.Text = strings.GetString(index < 0 ? "add_profile" : "profile_details");
        Heading.Text += "  ›  " + ConfigTitle.Text;
        Render(current);
        ProfileName.Focus(FocusState.Programmatic);
    }

    private void NewProfile_Click(object sender, RoutedEventArgs args) => OpenEditor(-1);

    private bool Commit(Profiles next)
    {
        if (loadFailed) return false;
        try { store.Write(next); }
        catch (Exception e) when (StorageError(e))
        {
            LogStore.Append(strings.GetString("error_config_save"), true);
            validation = "error_config_save";
            Render(current);
            return false;
        }
        string operation = next.Items.Length > profiles.Items.Length ? "added" :
            next.Items.Length < profiles.Items.Length ? "deleted" :
            next.Selected != profiles.Selected ? "selected" : "updated";
        LogStore.Append($"Profile {operation} · count={next.Items.Length}");
        profiles = next;
        validation = null;
        BuildProfileRows();
        return true;
    }

    private bool SaveEditor()
    {
        if (!editorOpen || changing || loadFailed || (editing >= 0 && current?.Running == true)) return false;
        string host = Server.Text.Trim();
        var entry = new Profile
        {
            Name = string.IsNullOrWhiteSpace(ProfileName.Text) ? host[..Math.Min(host.Length, 80)] : ProfileName.Text.Trim(),
            Host = host, Port = Port.Text.Trim(), Password = Secret.Password,
            DnsIpv4 = Dns4.Text.Trim(), DnsIpv6 = Dns6.Text.Trim(), Mtu = MtuInput.Text.Trim()
        };
        validation = entry.Validate();
        if (validation == null && profiles.Items.Where((_, i) => i != editing)
            .Any(p => string.Equals(p.Name, entry.Name, StringComparison.OrdinalIgnoreCase)))
            validation = "error_duplicate_profile";
        if (validation != null)
        {
            Render(current);
            if (validation == "error_host_invalid") Server.Focus(FocusState.Programmatic);
            else if (validation == "error_port_invalid") Port.Focus(FocusState.Programmatic);
            else if (validation == "error_duplicate_profile") ProfileName.Focus(FocusState.Programmatic);
            else if (validation == "error_dns_ipv4") Dns4.Focus(FocusState.Programmatic);
            else if (validation == "error_dns_ipv6") Dns6.Focus(FocusState.Programmatic);
            else if (validation == "error_mtu") MtuInput.Focus(FocusState.Programmatic);
            else Secret.Focus(FocusState.Programmatic);
            return false;
        }
        if (editing < 0) return Commit(profiles.Add(entry, preserveSelection || current?.Running != false));
        var items = profiles.Items.ToArray();
        items[editing] = entry;
        return Commit(profiles with { Items = items });
    }

    private void SaveProfile_Click(object sender, RoutedEventArgs args)
    {
        if (SaveEditor()) Navigate(Page.Configure);
    }

    private async void DeleteProfile_Click(object sender, RoutedEventArgs args)
    {
        if (editing < 0 || changing || current?.Running == true) return;
        SetReveal(false);
        var original = profiles;
        var dialog = new ContentDialog
        {
            XamlRoot = Root.XamlRoot,
            Title = strings.GetString("delete_profile_title"),
            Content = string.Format(strings.GetString("delete_profile_confirmation"), profiles.Items[editing].Name),
            PrimaryButtonText = strings.GetString("delete_action"),
            CloseButtonText = strings.GetString("cancel_description"),
            DefaultButton = ContentDialogButton.Close
        };
        if (await dialog.ShowAsync() != ContentDialogResult.Primary || stop.IsCancellationRequested ||
            changing || current?.Running == true || profiles != original) return;
        var items = profiles.Items.Where((_, i) => i != editing).ToArray();
        int selected = profiles.Selected > editing ? profiles.Selected - 1 : Math.Min(profiles.Selected, items.Length - 1);
        if (Commit(new Profiles(items, selected))) Navigate(Page.Configure);
    }
}
