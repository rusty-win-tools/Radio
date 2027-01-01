using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using System.Text.Json;
using Windows.ApplicationModel.DataTransfer;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly ScrollViewer _importScroll = new() { Visibility = Visibility.Collapsed };
    private readonly StackPanel _review = new() { Spacing = 10 };
    private readonly ContentControl _sources = new() { HorizontalContentAlignment = HorizontalAlignment.Stretch };
    private readonly TextBox _feed = new() { Header = "Public feed or playlist URL", MaxLength = 4097, PlaceholderText = "https://" };
    private readonly TextBox _paste = new() { Header = "Playlist, feed or URLs", MaxLength = 65537, AcceptsReturn = true,
        MinHeight = 90, MaxHeight = 180, TextWrapping = TextWrapping.Wrap };
    private readonly ComboBox _kind = KindBox();
    private readonly TextBox _directTitle = new() { Header = "Name (optional)", MaxLength = 160 };
    private readonly TextBox _directUrl = new() { Header = "Direct public audio URL", MaxLength = 4097, PlaceholderText = "https://" };
    private bool _importBusy;
    private bool HasDirectDraft => _directTitle.Text.Length > 0 || _directUrl.Text.Length > 0;
    private bool HasImportDraft => _review.Children.Count > 0 || HasDirectDraft ||
        _paste.Text.Length > 0 || _feed.Text.Length > 0;

    private Task OpenRadioFormAsync()
    {
        if (!HasImportDraft && !_importBusy) _kind.SelectedIndex = _radioPage == 1 ? 1 : 0;
        GoTo(4);
        if (!_importBusy) _directUrl.Focus(FocusState.Keyboard);
        return Task.CompletedTask;
    }

    private static TextBlock HttpWarning(TextBox input)
    {
        var warning = RadioNote("HTTP is not encrypted. Prefer HTTPS when available.");
        void Update() => warning.Visibility = ShowIf(input.Text.TrimStart().StartsWith("http://", StringComparison.OrdinalIgnoreCase));
        input.TextChanged += (_, _) => Update();
        Update();
        return warning;
    }

    private void EnableRadioDrops()
    {
        Root.AllowDrop = true;
        Root.DragOver += (_, args) =>
        {
            if (!args.DataView.Contains(StandardDataFormats.StorageItems)) return;
            args.AcceptedOperation = _importBusy ? DataPackageOperation.None : DataPackageOperation.Copy;
            args.DragUIOverride.Caption = "Review one feed or playlist";
            args.Handled = true;
        };
        Root.Drop += async (_, args) =>
        {
            if (!args.DataView.Contains(StandardDataFormats.StorageItems)) return;
            args.Handled = true;
            var deferral = args.GetDeferral();
            try
            {
                await GuardAsync(async () =>
                {
                    var files = await args.DataView.GetStorageItemsAsync();
                    await ReviewPlaylistAsync(files.Select(file => file.Path).ToArray());
                });
            }
            finally { deferral.Complete(); }
        };
    }

    private async Task ReviewPlaylistAsync(string[] paths)
    {
        if (paths.Length != 1 || _importBusy || _radioBusy)
            throw new InvalidOperationException("Review one local feed or playlist at a time.");
        await EnsureLibraryAsync();
        string? kind = _radioPage < 2 && !HasImportDraft ? (_radioPage == 1 ? "Episode" : "Station") : null;
        await PreviewImportAsync("file", "", paths, kind);
    }

    private static ComboBox KindBox()
    {
        var box = new ComboBox { Header = "Entry type", HorizontalAlignment = HorizontalAlignment.Stretch };
        box.Items.Add("Station");
        box.Items.Add("Episode");
        box.SelectedIndex = 0;
        return box;
    }

    private FrameworkElement BuildImport()
    {
        var title = _directTitle;
        var address = _directUrl;
        var add = RadioButton("Add to library", async () =>
        {
            string type = (string)_kind.SelectedItem;
            string name = title.Text, url = address.Text;
            await UpdateRadioAsync(new { op = "add", entry = new { title = name, url, kind = type } });
            _search.Text = "";
            if (title.Text == name && address.Text == url) title.Text = address.Text = "";
            GoTo(type == "Station" ? 0 : 1);
            FilterRadio(_library?.Tracks.LastOrDefault()?.Url);
            Notify("Saved locally. Choose Play to connect.", InfoBarSeverity.Success);
        }, true);
        var direct = Card(RadioStack(Heading("Direct stream or episode"),
            RadioNote("Use a direct audio link, not the broadcaster’s web page."),
            address, HttpWarning(address), title, add,
            RustyUi.Inset(RadioNote("Prefer HTTPS. URLs including query strings are saved locally. Do not use private or signed links."))));
        var file = ActionButton("Open local file", async () =>
        {
            string? path = await OpenFileAsync(".rss", ".atom", ".xml", ".m3u", ".m3u8", ".pls", ".txt");
            if (path != null) await ReviewPlaylistAsync([path]);
        });
        var web = ActionButton("Fetch preview", async () =>
        {
            string url = _feed.Text.Trim();
            if (!await ConfirmAsync("Request this document?",
                $"{url}\n\nThe server will receive your network address and URL. Radio does not follow feed redirects or start playback.", "Fetch"))
                return;
            await PreviewImportAsync("web", url);
        });
        var sources = Card(RadioStack(Heading("Podcast or playlist"),
            RadioNote("Fetch a public document or drop one UTF-8 file up to 4 MiB. Review the entries before adding them."),
            _feed, HttpWarning(_feed), RustyUi.Toolbar(web, file), _paste, ActionButton("Preview pasted text", () => PreviewImportAsync("paste", _paste.Text))));
        var typeHint = RadioNote("Entry type applies to direct links, M3U, PLS and URL lists. RSS and Atom audio enclosures always become episodes.");
        typeHint.VerticalAlignment = VerticalAlignment.Bottom;
        _sources.Content = RadioStack(RustyUi.Pair(_kind, typeHint, 480, .5), RustyUi.Pair(direct, sources, 680, .88));
        _importScroll.Content = RadioStack(_review, _sources);
        return _importScroll;
    }

    private async Task PreviewImportAsync(string mode, string source, string[]? paths = null, string? itemKind = null)
    {
        if (_importBusy) return;
        if (_library == null) throw new InvalidOperationException("Load the library before importing.");
        if (_review.Children.Count > 0 && !await ConfirmAsync("Replace this preview?",
            "If the new document opens, the current preview and its selection will be replaced. Library entries won’t change.", "Preview")) return;
        _importBusy = true;
        _sources.IsEnabled = false;
        var previous = _review.Children.OfType<FrameworkElement>().ToArray();
        foreach (var element in previous) element.Visibility = Visibility.Collapsed;
        var running = new ProgressBar { IsIndeterminate = true };
        AutomationProperties.SetName(running, "Preparing import preview");
        var notice = RadioNote("Preparing the preview…");
        var pending = RadioStack(notice, running);
        if (mode == "web")
            pending.Children.Add(ActionButton("Cancel", async () =>
            {
                await CallAsync(new { op = "cancelImport" });
                notice.Text = "Cancelling…";
            }));
        var busyCard = Card(pending);
        _review.Children.Add(busyCard);
        _importScroll.ChangeView(null, 0, null);
        try
        {
            var response = await CallAsync(new { op = "preview", mode, source, paths, kind = itemKind ?? (string)_kind.SelectedItem, consent = mode == "web" });
            while (response.GetProperty("pending").GetBoolean())
            {
                await Task.Delay(180);
                response = await CallAsync(new { op = "pollImport" });
            }
            if (response.TryGetProperty("cancelled", out _))
            {
                Notify("Feed request cancelled.");
                return;
            }
            if (mode == "file" && _radioPage != 4) GoTo(4);
            else if (_radioPage != 4) Notify("Open Add & import to review the result.");
            _review.Children.Clear();
            if (response.TryGetProperty("redirect", out var redirect))
            {
                var destination = redirect.GetString() ?? "";
                _review.Children.Add(Card(RadioStack(Heading("Review redirect"),
                    RadioNote("No request has been made to this destination."), RadioNote(destination),
                    RustyUi.Toolbar(ActionButton("Use this address", () =>
                    {
                        _feed.Text = destination;
                        _review.Children.Clear();
                        _feed.Focus(FocusState.Programmatic);
                        return Task.CompletedTask;
                    }), DismissPreview()))));
                return;
            }
            ShowImport(response, mode, source);
        }
        finally
        {
            if (_review.Children.Contains(busyCard)) _review.Children.Remove(busyCard);
            foreach (var element in previous) element.Visibility = Visibility.Visible;
            running.IsIndeterminate = false;
            _importBusy = false;
            _sources.IsEnabled = true;
        }
    }

    private Button DismissPreview() => ActionButton("Dismiss", () =>
    {
        _review.Children.Clear();
        return Task.CompletedTask;
    });

    private void ShowImport(JsonElement response, string mode, string source)
    {
        ulong ticket = response.GetProperty("ticket").GetUInt64();
        var tracks = response.GetProperty("tracks").Deserialize<Track[]>(JsonSerializerOptions.Web) ?? [];
        var saved = response.GetProperty("savedTracks").Deserialize<Track[]>(JsonSerializerOptions.Web) ?? [];
        var header = Heading($"{tracks.Length:N0} new · {response.GetProperty("existing")} in library · {response.GetProperty("skipped")} skipped");
        header.TextWrapping = TextWrapping.Wrap;
        var heading = RadioStack(header);
        if (saved.Length > 0)
        {
            var duplicates = new ListView { MaxHeight = 180, ItemsSource = saved.Select((t, i) => Listing(t, i, false, t.Kind, true)).ToArray() };
            ConfigureRadioList(duplicates, "Addresses already in this library");
            var detail = RadioNote("Select an entry to read its full address.");
            detail.IsTextSelectionEnabled = true;
            duplicates.SelectionChanged += (_, _) => detail.Text = duplicates.SelectedIndex < 0 ? "" : saved[duplicates.SelectedIndex].Url;
            heading.Children.Add(new Expander { Header = "Already saved · not replaced", Content = RadioStack(duplicates, detail),
                HorizontalAlignment = HorizontalAlignment.Stretch, HorizontalContentAlignment = HorizontalAlignment.Stretch });
        }
        if (tracks.Length == 0)
        {
            _review.Children.Add(Card(RadioStack(heading, RadioNote("No new entries. Existing items were not replaced."), DismissPreview())));
            return;
        }
        var entries = tracks.Select((track, i) => Listing(track, i, true, track.Kind, true)).ToArray();
        var list = new ListView { ItemsSource = entries, SelectionMode = ListViewSelectionMode.Multiple, MaxHeight = 330 };
        ConfigureRadioList(list, "Choose new stations or episodes to add");
        var selection = RadioNote("Select one or more entries to see the complete address.");
        selection.IsTextSelectionEnabled = true;
        var selectedCount = Heading("None selected");
        var add = RadioButton("Add", () => Import(false), true);
        var queue = RadioButton("Add + queue", () => Import(true));
        add.IsEnabled = queue.IsEnabled = false;
        list.SelectionChanged += (_, _) =>
        {
            add.IsEnabled = queue.IsEnabled = list.SelectedItems.Count > 0;
            add.Content = $"Add {list.SelectedItems.Count}";
            selectedCount.Text = $"{list.SelectedItems.Count:N0} selected";
            selection.Text = list.SelectedItems.LastOrDefault() is RadioListing selected
                ? selected.Description : "Select one or more entries to see the complete address.";
        };
        async Task Import(bool queue)
        {
            var indices = list.SelectedItems.Cast<RadioListing>().Select(item => item.Index).Order().ToArray();
            if (indices.Length == 0) throw new InvalidOperationException("Select items to add.");
            await UpdateRadioAsync(new { op = "import", ticket, indices, queue });
            _review.Children.Clear();
            if (mode == "paste" && _paste.Text == source) _paste.Text = "";
            if (mode == "web" && _feed.Text.Trim() == source) _feed.Text = "";
            _search.Text = "";
            GoTo(queue ? 3 : tracks[indices[0]].Kind == "Episode" ? 1 : 0);
            Notify($"Added {indices.Length} entries. Existing items were preserved.", InfoBarSeverity.Success);
        }
        var choices = RustyUi.Toolbar(ActionButton("All new", () => { list.SelectAll(); return Task.CompletedTask; }),
            ActionButton("None", () => { list.SelectedItems.Clear(); return Task.CompletedTask; }));
        var selectedAddress = new ScrollViewer { Content = selection, MaxHeight = 135 };
        AutomationProperties.SetName(selectedAddress, "Last selected entry and full address");
        var review = RustyUi.Inset(RadioStack(selectedCount, RadioNote("Review each address. Adding entries does not start playback."),
            selectedAddress, RustyUi.Toolbar(add, queue, DismissPreview())));
        _review.Children.Add(Card(RadioStack(heading, RustyUi.Pair(RadioStack(choices, list), review, 650, 1.2))));
    }
}
