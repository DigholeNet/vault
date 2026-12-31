// SPDX-License-Identifier: MIT
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using System.Text.Json;
using Windows.ApplicationModel.DataTransfer;

namespace Vault.Desktop;

public sealed partial class MainWindow
{
    private CancellationTokenSource? checks;
    private Diagnostics.Snapshot? snapshot;
    private string? checksError, checksContext, report;
    private Diagnostics.Snapshot? displayed;
    private (int Language, ElementTheme Theme, bool Active, string Title, bool Online) displayKey;
    private readonly HashSet<string> expanded = [];

    private string StageName(string stage) => stage switch
    {
        "route" or "gateway" => strings.GetString("tunnel_route"),
        "application" => strings.GetString("check_app"),
        _ => strings.GetString("check_" + stage)
    };

    private static string ContextKey(Status? s) => s is { Connected: true }
        ? $"{s.Endpoint}|{s.TunnelIpv4}|{s.TunnelIpv6}|{s.Mtu}" : s is { Running: false } ? "direct" : "";

    private static string ProbeDetail(Diagnostics.Probe probe)
    {
        var item = probe.Observation;
        var parts = new List<string> { probe.Request.Domain, $"{probe.DurationMs} ms" };
        foreach (var pair in item.EnumerateObject())
        {
            if (pair.Name == "kind" || pair.Value.ValueKind == JsonValueKind.Null) continue;
            parts.Add(pair.Name switch
            {
                "addresses" => string.Join(", ", pair.Value.EnumerateArray().Select(ip => ip.ToString())),
                "tls_duration_ms" => $"TLS {pair.Value} ms",
                "received_bytes" => $"{pair.Value} B",
                "rtt_ms" => $"RTT {pair.Value} ms",
                _ => pair.Value.ToString()
            });
        }
        return string.Join("  ·  ", parts.Where(s => s.Length > 0));
    }

    private static string Measurement(Diagnostics.Check? check) =>
        check == null || check.Attempted == 0 || (check.Stage is "ping" or "ping6" && check.Passed == 0)
            ? "—" : $"{check.DurationMs} ms";

    private string Outcome(string stage, string kind) => strings.GetString(kind switch
    {
        "passed" => "diagnostic_row_passed",
        "failed" => stage == "route" ? "route_mismatch" : "diagnostic_row_failed",
        "incomplete" => stage == "route" ? "route_missing" : "checks_incomplete",
        "running" => "checking_stage", "waiting" => "diagnostic_waiting", _ => "not_measured"
    });

    private void LogChecks(Diagnostics.Snapshot result, bool tunnel)
    {
        if (tunnel)
            LogStore.Append($"{StageName("route")} · issues={result.Routes.Issues.Length} · unavailable={result.Routes.Unavailable.Length}");
        foreach (var check in result.Checks)
        {
            var parts = new List<string> { StageName(check.Stage), Outcome(check.Stage, check.State),
                $"{check.Passed}/{check.Attempted}", Measurement(check) };
            // Persist bounded error categories, never the domain, certificate, or raw response.
            var failures = result.Probes.Where(p => p.Request.Stage == check.Stage && !p.Succeeded)
                .GroupBy(p => LogStore.ProbeFailure(check.Stage, p.Observation));
            parts.AddRange(failures.Select(group => $"{group.Key} × {group.Count()}"));
            LogStore.Append(string.Join(" · ", parts), check.State == "failed");
        }
    }

    private async void RunChecks_Click(object sender, RoutedEventArgs args)
    {
        if (checks != null) { checks.Cancel(); UpdateChecks(current); return; }
        if (current is not { Stopping: false } status || ContextKey(status) == "") return;
        using var source = CancellationTokenSource.CreateLinkedTokenSource(stop.Token);
        checks = source;
        checksContext = ContextKey(status);
        LogStore.Append(strings.GetString("checking") + " · " + strings.GetString(status.Connected ? "vpn_scope" : "direct_scope"));
        snapshot = null;
        checksError = null;
        expanded.Clear();
        UpdateChecks(status);
        string targets = Targets.Text;
        var dispatcher = DispatcherQueue;
        try
        {
            Diagnostics.Snapshot? latest = null;
            int code = await Task.Run(() => Diagnostics.Run(status, targets, source.Token, result =>
            {
                latest = result;
                dispatcher.TryEnqueue(() =>
                {
                    if (checks != source || checksContext != ContextKey(current) || stop.IsCancellationRequested) return;
                    snapshot = result;
                    UpdateChecks(current);
                });
            }));
            if (checksContext == null) return;
            snapshot = latest;
            if (code != 0) checksError = code == 1 ? "error_probe" : "checks_incomplete";
        }
        catch (OperationCanceledException) { checksError = "checks_cancelled"; }
        catch (Exception) { checksError = "checks_incomplete"; }
        finally
        {
            checks = null;
            if (!stop.IsCancellationRequested)
            {
                if (checksContext == null) checksError = null;
                else
                {
                    if (snapshot != null) LogChecks(snapshot, status.Connected);
                    LogStore.Append(strings.GetString(ResultTitle()) + $" · {snapshot?.DurationMs ?? 0} ms",
                        ResultTitle() is "checks_failed" or "checks_incomplete");
                }
                UpdateChecks(current);
            }
        }
    }

    private void UpdateChecks(Status? status)
    {
        string context = ContextKey(status);
        if (checksContext != null && checksContext != context)
        {
            checks?.Cancel();
            checksContext = null;
            snapshot = null;
            checksError = null;
        }
        if (page != Page.Diagnostics) return;
        string T(string key) => strings.GetString(key);
        bool active = checks != null, online = status?.Connected == true;
        Targets.Header = T("probe_domains");
        Targets.IsEnabled = !active;
        Checking.Visibility = VisibilityFor(active);
        Checking.IsIndeterminate = active;
        RunChecks.IsEnabled = active ? !checks!.IsCancellationRequested : context.Length > 0 && status?.Stopping == false;
        RunChecks.Content = T(active ? checks!.IsCancellationRequested ? "checks_cancelling" : "cancel_checks" :
            snapshot != null ? "run_again" : online ? "run_diagnostics" : "diagnostic_start_direct");
        CopyChecks.Content = T("copy_report");
        CopyChecks.Visibility = VisibilityFor(snapshot != null && !active);
        string title = active ? "checking" : ResultTitle();
        var key = (strings.Selected, Root.ActualTheme, active, title, online);
        if (ReferenceEquals(displayed, snapshot) && displayKey == key) return;
        displayed = snapshot;
        displayKey = key;
        ChecksTitle.Text = T(title);
        ChecksHint.Text = T(online ? "vpn_scope" : "direct_scope") + "  ·  " +
            (snapshot == null ? T(online ? "checks_intro" : "diagnostic_offline_detail") :
             string.Join(", ", snapshot.Domains) + $"  ·  {snapshot.DurationMs / 1000.0:F1} s");
        SummaryMark.Children.Clear();
        SummaryMark.Children.Add(Mark(title switch
        {
            "checks_passed" => "passed", "checks_failed" => "failed", "checks_cancelled" => "skipped",
            "checking" => "running", "checks" => "ready", _ => "incomplete"
        }, 26));
        CheckRows.Children.Clear();
        report = null;
        if (snapshot == null) return;
        var lines = new List<string> { ChecksTitle.Text, ChecksHint.Text };
        var stages = snapshot.PlannedChecks.AsEnumerable();
        if (online) stages = stages.Prepend("route");
        foreach (var group in stages.Distinct().GroupBy(stage => stage is "ping" or "ping6").OrderBy(g => g.Key))
        {
            string header = T(group.Key ? "additional_checks" : "checks");
            CheckRows.Children.Add(new TextBlock { Text = header, Style = (Style)Root.Resources["Label"],
                Margin = new Thickness(0, group.Key ? 12 : 0, 0, 0) });
            lines.Add(header);
            foreach (string stage in group)
            {
                var check = snapshot.Checks.FirstOrDefault(c => c.Stage == stage);
                var details = snapshot.Probes.Where(p => p.Request.Stage == stage ||
                    stage == "route" && p.Request.Stage == "gateway").Select(ProbeDetail).ToList();
                string kind = check?.State ?? (!active ? "skipped" :
                    stage == snapshot.ActiveStage ? "running" : "waiting");
                string count = check == null ? "" : $"{check.Passed}/{check.Attempted}";
                string ms = Measurement(check);
                if (stage == "route")
                {
                    details.AddRange(snapshot.Routes.Issues.Concat(snapshot.Routes.Unavailable));
                    kind = snapshot.Routes.Issues.Length > 0 ? "failed" :
                        snapshot.Routes.Unavailable.Length > 0 ? "incomplete" :
                        details.Count > 0 ? "passed" : active ? "running" :
                        snapshot.Cancelled ? "skipped" : "incomplete";
                    ms = "";
                }
                string outcome = Outcome(stage, kind);
                string name = StageName(stage);
                string label = string.Join("  ·  ", new[] { name, count, ms, outcome }.Where(t => t.Length > 0));
                lines.Add(label);
                lines.AddRange(details);
                CheckRows.Children.Add(CheckRow(stage, kind, name, count, ms, outcome, label, details));
            }
            if (group.Key) CheckRows.Children.Add(new TextBlock { Text = T("ping_note"), Style = (Style)Root.Resources["Detail"] });
        }
        report = string.Join("\n", lines);
    }

    private string ResultTitle() => checksError ?? (snapshot switch
    {
        null => "checks", { Cancelled: true } => "checks_cancelled",
        { State: "passed" } => "checks_passed", { State: "failed" } => "checks_failed",
        _ => "checks_incomplete"
    });

    private Microsoft.UI.Xaml.Media.Brush Tone(string kind)
    {
        bool dark = Root.ActualTheme == ElementTheme.Dark;
        return kind switch
        {
            "passed" or "ready" or "running" => Brush(dark ? 0xBCBFFFu : 0x4842BFu),
            "failed" => Brush(dark ? 0xF3A7B7u : 0xA73551u),
            "incomplete" => Brush(dark ? 0xEAC087u : 0x89591Fu),
            _ => ChecksHint.Foreground
        };
    }

    private Grid Mark(string kind, int size)
    {
        var mark = new Grid { Width = size, Height = size, VerticalAlignment = VerticalAlignment.Center };
        // Use geometric coordinates so font fallback and text scaling cannot shift the glyph.
        var ink = Tone(kind);
        double unit = size / 20d;
        var canvas = new Canvas { Width = size, Height = size };
        mark.Children.Add(new Microsoft.UI.Xaml.Shapes.Ellipse { Stroke = ink, StrokeThickness = 1.7 });
        mark.Children.Add(canvas);
        void Line(double x1, double y1, double x2, double y2) =>
            canvas.Children.Add(new Microsoft.UI.Xaml.Shapes.Line
            {
                X1 = unit * x1, Y1 = unit * y1, X2 = unit * x2, Y2 = unit * y2,
                Stroke = ink, StrokeThickness = 1.8 * unit,
                StrokeStartLineCap = Microsoft.UI.Xaml.Media.PenLineCap.Round,
                StrokeEndLineCap = Microsoft.UI.Xaml.Media.PenLineCap.Round
            });
        void Dot(double x, double y)
        {
            var dot = new Microsoft.UI.Xaml.Shapes.Ellipse { Width = 2.2 * unit, Height = 2.2 * unit, Fill = ink };
            Canvas.SetLeft(dot, (x - 1.1) * unit);
            Canvas.SetTop(dot, (y - 1.1) * unit);
            canvas.Children.Add(dot);
        }
        switch (kind)
        {
            case "passed": Line(5.8, 10, 8.7, 13); Line(8.7, 13, 14.2, 7); break;
            case "failed": Line(6.6, 6.6, 13.4, 13.4); Line(13.4, 6.6, 6.6, 13.4); break;
            case "incomplete": Line(10, 5.6, 10, 10.8); Dot(10, 14.2); break;
            case "running": Dot(6, 10); Dot(10, 10); Dot(14, 10); break;
            case "ready": Dot(10, 5.8); Line(10, 9.2, 10, 14.4); break;
            case "skipped": Line(6, 10, 14, 10); break;
        }
        return mark;
    }

    private Border CheckRow(string stage, string kind, string name, string count, string ms, string outcome,
        string label, List<string> details)
    {
        var card = new Border { Style = (Style)Root.Resources["Card"], Padding = new Thickness(0) };
        if (kind == "failed") card.Background = Brush(Root.ActualTheme == ElementTheme.Dark ? 0x392B3Cu : 0xFCF2F5u);
        var stack = new StackPanel();
        card.Child = stack;
        var grid = new Grid { ColumnSpacing = 10, MinHeight = 32 };
        void Cell(FrameworkElement element, double width, bool star = false)
        {
            Grid.SetColumn(element, grid.ColumnDefinitions.Count);
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(width, star ? GridUnitType.Star : GridUnitType.Pixel) });
            element.VerticalAlignment = VerticalAlignment.Center;
            grid.Children.Add(element);
        }
        Cell(Mark(kind, 20), 20);
        Cell(new TextBlock { Text = name, TextWrapping = TextWrapping.Wrap, FontWeight = Microsoft.UI.Text.FontWeights.SemiBold }, 1.5, true);
        Cell(new TextBlock { Text = count, Style = (Style)Root.Resources["Detail"] }, 48);
        Cell(new TextBlock { Text = ms, Style = (Style)Root.Resources["Detail"] }, 80);
        Cell(new TextBlock { Text = outcome, TextWrapping = TextWrapping.Wrap, Foreground = Tone(kind),
            FontWeight = Microsoft.UI.Text.FontWeights.SemiBold }, 1, true);
        if (details.Count == 0)
        {
            grid.Margin = new Thickness(16, 10, 42, 10);
            stack.Children.Add(grid);
            return card;
        }
        var arrow = new FontIcon { FontSize = 12 };
        Cell(arrow, 16);
        var button = new Button { Content = grid, HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Stretch, Padding = new Thickness(16, 10, 16, 10),
            Background = Brush(0, 0), BorderThickness = new Thickness(0) };
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(button, label);
        var text = new TextBlock { Text = string.Join("\n", details), Style = (Style)Root.Resources["Detail"],
            IsTextSelectionEnabled = true, Margin = new Thickness(46, 0, 16, 14) };
        void RenderDetails()
        {
            text.Visibility = VisibilityFor(expanded.Contains(stage));
            arrow.Glyph = expanded.Contains(stage) ? "\uE70E" : "\uE70D";
        }
        RenderDetails();
        button.Click += (_, _) => { if (!expanded.Remove(stage)) expanded.Add(stage); RenderDetails(); };
        stack.Children.Add(button);
        stack.Children.Add(text);
        return card;
    }

    private void CopyChecks_Click(object sender, RoutedEventArgs args)
    {
        if (report == null) return;
        var data = new DataPackage();
        data.SetText(report);
        try { Clipboard.SetContent(data); ChecksHint.Text = strings.GetString("diagnostic_logs_copied"); }
        catch (System.Runtime.InteropServices.COMException) { ChecksHint.Text = strings.GetString("checks_incomplete"); }
    }
}
