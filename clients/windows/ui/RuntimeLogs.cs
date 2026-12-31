// SPDX-License-Identifier: MIT
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.ApplicationModel.DataTransfer;

namespace Vault.Desktop;

public sealed partial class MainWindow
{
    private LogLine[] events = [], matches = [];
    private string? lastMerged;
    private bool loadingLogs, logError;
    private long nextLogRead;

    private void LocalizeInfoPages()
    {
        AboutVersion.Text = $"Windows · {typeof(App).Assembly.GetName().Version?.ToString(3)}";
        AboutDescription.Text = strings.GetString("about_description");
        LicenseLink.Content = strings.GetString("license_link");
        PrivacyLink.Content = strings.GetString("privacy_link");
        CopyrightLabel.Text = strings.GetString("copyright");
        LogSearch.PlaceholderText = strings.GetString("search_logs");
        AutomationProperties.SetName(LogSearch, LogSearch.PlaceholderText);
        ClearLogs.Content = strings.GetString("clear_all_logs");
        RetryLogs.Content = strings.GetString("retry");
        NoMatches.Text = strings.GetString("no_matching_logs");
        EmptyLogsTitle.Text = strings.GetString("no_logs");
        LogFeedback.Visibility = Visibility.Collapsed;
        lastMerged = null;
        nextLogRead = 0;
    }

    private async Task LoadLogsAsync(bool clear = false)
    {
        if (loadingLogs || stop.IsCancellationRequested) return;
        loadingLogs = true;
        ClearLogs.IsEnabled = false;
        RetryLogs.IsEnabled = false;
        if (events.Length == 0) EmptyLogsTitle.Text = strings.GetString("diagnostic_logs_loading");
        bool failed = false;
        string tunnel = "";
        try
        {
            await requests.WaitAsync(stop.Token);
            try
            {
                var response = clear
                    ? await ServiceClient.SendAsync(new { command = "clearLogs" }, stop.Token)
                    : await ServiceClient.ReadLogsAsync(stop.Token);
                if (response.Error == "logs" || !clear && response.Logs == null) failed = true;
                tunnel = response.Logs ?? "";
            }
            catch (Exception ex) when (ex is IOException or TimeoutException or UnauthorizedAccessException
                or OperationCanceledException or InvalidDataException or System.Text.Json.JsonException)
            {
                failed = true;
            }
            finally { requests.Release(); }
            if (stop.IsCancellationRequested) return;
            if (clear && !failed)
            {
                if (!await LogStore.ClearAsync()) failed = true;
                else LogSearch.Text = "";
            }
            if (clear && failed)
            {
                logError = true;
                LogFeedback.Text = strings.GetString("error_clear_logs");
                LogFeedback.Visibility = Visibility.Visible;
                return;
            }
            string merged = await LogStore.ReadAsync(tunnel);
            if (stop.IsCancellationRequested) return;
            if (merged != lastMerged || clear)
            {
                string app = strings.GetString("log_source_app"), service = strings.GetString("log_source_tunnel");
                events = await Task.Run(() => LogStore.Parse(merged, app, service));
                lastMerged = merged;
                RefreshLogs();
            }
            if (failed || logError || clear)
            {
                LogFeedback.Text = failed ? strings.GetString("error_logs") : "";
                LogFeedback.Visibility = VisibilityFor(failed);
            }
            logError = failed;
        }
        catch (OperationCanceledException) when (stop.IsCancellationRequested) { }
        catch (Exception ex) when (ex is IOException or DllNotFoundException or EntryPointNotFoundException)
        {
            logError = true;
            LogFeedback.Text = strings.GetString("error_logs");
            LogFeedback.Visibility = Visibility.Visible;
        }
        finally
        {
            loadingLogs = false;
            nextLogRead = Environment.TickCount64 + 10000;
            if (!stop.IsCancellationRequested)
            {
                ClearLogs.IsEnabled = RetryLogs.IsEnabled = true;
                EmptyLogsTitle.Text = strings.GetString(logError ? "error_logs" : "no_logs");
            }
        }
    }

    private void RefreshLogs()
    {
        string query = LogSearch.Text.Trim();
        matches = query.Length == 0 ? events : events.Where(line =>
            line.ToString().Contains(query, StringComparison.CurrentCultureIgnoreCase)).ToArray();
        LogRows.ItemsSource = matches;
        EmptyLogs.Visibility = VisibilityFor(events.Length == 0);
        LogCard.Visibility = LogSearch.Visibility = VisibilityFor(events.Length > 0);
        LogActions.Visibility = VisibilityFor(page == Page.Logs && events.Length > 0);
        NoMatches.Visibility = VisibilityFor(matches.Length == 0);
        CopyLogsLabel.Text = strings.GetString(query.Length == 0 ? "copy_all_logs" : "copy_results");
        CopyLogs.IsEnabled = matches.Length > 0;
    }

    private void LogSearch_Changed(object sender, TextChangedEventArgs args)
    {
        LogFeedback.Visibility = Visibility.Collapsed;
        RefreshLogs();
    }

    private void RetryLogs_Click(object sender, RoutedEventArgs args) => _ = LoadLogsAsync();

    private void CopyLogs_Click(object sender, RoutedEventArgs args)
    {
        var data = new DataPackage();
        data.SetText(string.Join("\r\n", matches.Select(line => line.ToString())));
        try { Clipboard.SetContent(data); LogFeedback.Text = strings.GetString("diagnostic_logs_copied"); }
        catch (System.Runtime.InteropServices.COMException) { LogFeedback.Text = strings.GetString("error_logs"); }
        LogFeedback.Visibility = Visibility.Visible;
    }

    private async void ClearLogs_Click(object sender, RoutedEventArgs args)
    {
        var dialog = new ContentDialog
        {
            XamlRoot = Root.XamlRoot, Title = strings.GetString("clear_runtime_logs_title"),
            Content = strings.GetString("clear_runtime_logs_message"),
            PrimaryButtonText = strings.GetString("clear_all_logs"),
            CloseButtonText = strings.GetString("cancel_description"),
            DefaultButton = ContentDialogButton.Close
        };
        if (await dialog.ShowAsync() != ContentDialogResult.Primary || stop.IsCancellationRequested) return;
        await LoadLogsAsync(clear: true);
    }
}
