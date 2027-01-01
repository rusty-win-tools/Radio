using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private sealed record Track(string Kind, string Title, string Url, string Collection, string? Source, bool Favorite, long Resume)
    {
        public string Summary => $"{(Favorite ? "★  " : "")}{Title}  ·  {(Collection.Length == 0 ? Kind : Collection)}"
            + (Resume > 0 ? $"  ·  Resume {RadioTime(Resume)}" : "");
    }
    private sealed record RadioLibrary(Track[] Tracks, string[] Queue, string? Last, int Volume, bool Muted);
    private sealed record RadioState(RadioLibrary? Library, string Phase, bool Active, string Button,
        bool Waiting, long Position, long Duration, bool Seekable, string? Message, string? Target, string? Title,
        string? Temporary, string? SaveError, bool Unsaved, int Remaining);
    private sealed record EntryDraft(string Title, string Url, string Kind);
    private readonly Dictionary<string, EntryDraft> _drafts = [];
    private readonly Grid _radio = new() { RowSpacing = 12 };
    private readonly Grid _browser = new() { RowSpacing = 10 };
    private readonly RadioRows _radioRows = new();
    private readonly ListView _tracks = new() { SelectionMode = ListViewSelectionMode.Single };
    private readonly ScrollViewer _emptyLibrary = new() { Visibility = Visibility.Collapsed };
    private Grid? _libraryPanes;
    private readonly StackPanel _detail = new() { Spacing = 10 };
    private readonly TextBox _search = new() { PlaceholderText = "Search titles, feeds and addresses" };
    private readonly TextBlock _count = Caption("");
    private readonly TextBlock _phase = RustyUi.Cell("Stopped", muted: true);
    private readonly TextBlock _now = Label("No playback");
    private readonly ProgressRing _waiting = new() { Width = 20, Height = 20, IsActive = false, Visibility = Visibility.Collapsed };
    private readonly TextBlock _status = RadioNote("");
    private readonly InfoBar _storageWarning = new() { Severity = InfoBarSeverity.Warning, IsClosable = false };
    private readonly TextBlock _elapsed = RustyUi.Cell("", numeric: true);
    private readonly TextBlock _level = RustyUi.Cell("Volume", numeric: true, muted: true);
    private readonly Slider _volume = new() { Maximum = 100, StepFrequency = 1, Value = 45 };
    private readonly Slider _seek = new() { Minimum = 0, Maximum = 1, StepFrequency = 1 };
    private readonly CheckBox _autoplay = new() { Content = "Continue through queue" };
    private readonly StackPanel _transport = new() { Spacing = 5 };
    private readonly StackPanel _seekTools = new() { Spacing = 4, Visibility = Visibility.Collapsed };
    private readonly DispatcherTimer _radioTimer = new() { Interval = TimeSpan.FromMilliseconds(400) };
    private readonly DispatcherTimer _sliderTimer = new() { Interval = TimeSpan.FromMilliseconds(180) };
    private Button? _toggle, _mute, _clearQueue, _queueLink, _next, _stop;
    private RadioLibrary? _library;
    private RadioState? _reading;
    private Track[] _filtered = [];
    private int _radioPage;
    private bool _radioBusy, _readingTick, _settingSeek, _seeking, _draggingSeek, _volumePending, _filtering;
    private Task? _libraryLoad;

    private static TextBlock RadioNote(string message)
    {
        var note = Caption(message);
        note.TextWrapping = TextWrapping.Wrap;
        note.TextTrimming = TextTrimming.None;
        return note;
    }

    private static StackPanel RadioStack(params UIElement[] children)
    {
        var panel = new StackPanel { Spacing = 8 };
        foreach (var element in children) panel.Children.Add(element);
        return panel;
    }

    private void ConfigureRadioList(ListView list, string label)
    {
        list.ItemContainerStyle = StyleFor("ResultItem");
        list.ItemTemplate = (DataTemplate)_radioRows["RadioEntry"];
        AutomationProperties.SetName(list, label);
    }

    private static RadioListing Listing(Track track, int index, bool numbered, string status, bool showAddress = false)
    {
        string number = numbered ? $"{index + 1:N0}" : "";
        string collection = track.Collection.Length == 0 ? track.Kind : track.Collection;
        string subtitle = track.Url;
        if (!showAddress && Uri.TryCreate(track.Url, UriKind.Absolute, out var address)) subtitle = $"{collection} · {address.Host}";
        string description = (numbered ? $"{number}. " : "") + track.Summary
            + (status.Length > 0 && status != collection ? $" · {status}" : "") + $"\n{track.Url}";
        return new(index, number, (track.Favorite ? "★  " : "") + track.Title, subtitle, status,
            track.Resume > 0 ? $"Resume {RadioTime(track.Resume)}" : "", description);
    }

    private static string RadioTime(long seconds) => seconds >= 3600
        ? $"{seconds / 3600}:{seconds / 60 % 60:00}:{seconds % 60:00}" : $"{seconds / 60}:{seconds % 60:00}";

    private Button RadioButton(string text, Func<Task> run, bool primary = false) =>
        ActionButton(text, () => RadioWorkAsync(run), primary);

    private async Task RadioWorkAsync(Func<Task> run)
    {
        if (_radioBusy) return;
        _radioBusy = true;
        try { await run(); }
        finally
        {
            _radioBusy = false;
            DispatcherQueue.TryEnqueue(UpdateRadioActions);
        }
    }

    private void UpdateRadioActions()
    {
        if (_reading == null || _library == null) return;
        bool queued = _library.Queue.Length > 0;
        if (_next != null) _next.IsEnabled = queued;
        if (_clearQueue != null) _clearQueue.IsEnabled = queued;
        if (_toggle != null) _toggle.IsEnabled = !_reading.Waiting && (_reading.Target != null || queued);
        if (_stop != null) _stop.IsEnabled = _reading.Phase != "Stopped";
    }

    private void BuildPages()
    {
        ReceivePathsAsync = ReviewPlaylistAsync;
        EnableRadioDrops();
        _radio.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        _radio.RowDefinitions.Add(new RowDefinition());
        _radio.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        _radio.Children.Add(_storageWarning);
        _browser.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        _browser.RowDefinitions.Add(new RowDefinition());
        ConfigureRadioList(_tracks, "Radio library");
        AutomationProperties.SetName(_search, "Search titles, feeds and addresses");
        ToolTipService.SetToolTip(_search, "Search the current library view (Ctrl+F)");
        _clearQueue = RadioButton("Clear queue", async () =>
        {
            if (await ConfirmAsync("Clear upcoming items?", "Your library and current playback are unchanged.", "Clear"))
                await UpdateRadioAsync(new { op = "clear", consent = true });
        });
        var queueHelp = RadioNote("Items leave the queue when started. Choose Next to leave a live station.");
        _count.VerticalAlignment = VerticalAlignment.Center;
        _browser.Children.Add(Row(_count, new Grid { Children = { _search, queueHelp } }, _clearQueue));
        _search.TextChanged += (_, _) => FilterRadio();
        var library = Card(_tracks);
        library.Padding = new Thickness(4);
        var scroll = new ScrollViewer { Content = _detail };
        _tracks.SelectionChanged += (_, _) =>
        {
            if (_filtering) return;
            ShowRadioDetail();
            scroll.ChangeView(null, 0, null, true);
        };
        var panes = RustyUi.Cells((library, 1.22), (scroll, 1));
        _libraryPanes = panes;
        panes.RowDefinitions.Add(new RowDefinition());
        panes.RowDefinitions.Add(new RowDefinition { Height = new GridLength(0) });
        panes.SizeChanged += (_, args) =>
        {
            bool stacked = args.NewSize.Width < 675;
            if (stacked == (Grid.GetRow(scroll) == 1)) return;
            Grid.SetColumnSpan(library, stacked ? 2 : 1);
            Grid.SetColumnSpan(scroll, stacked ? 2 : 1);
            Grid.SetColumn(scroll, stacked ? 0 : 1);
            Grid.SetRow(scroll, stacked ? 1 : 0);
            panes.RowDefinitions[1].Height = stacked ? new GridLength(1, GridUnitType.Star) : new GridLength(0);
            panes.RowSpacing = stacked ? 10 : 0;
        };
        Grid.SetRow(panes, 1);
        _browser.Children.Add(panes);
        Grid.SetRow(_emptyLibrary, 1);
        _browser.Children.Add(_emptyLibrary);
        Grid.SetRow(_browser, 1);
        _radio.Children.Add(_browser);
        var import = BuildImport();
        Grid.SetRow(import, 1);
        _radio.Children.Add(import);
        var player = BuildTransport();
        Grid.SetRow(player, 2);
        _radio.Children.Add(player);
        string[] titles = ["Stations", "Episodes", "Favorites", "Queue", "Add & import"];
        string[] icons = ["\uE93E", "\uE8D6", "\uE734", "\uE8FD", "\uE710"];
        for (int i = 0; i < titles.Length; i++)
        {
            int index = i;
            var slot = new Grid();
            var button = index == 4 ? null : ActionButton("Add & import", OpenRadioFormAsync, true);
            AddPage(titles[i], icons[i], slot, async () =>
            {
                if (_radio.Parent is Panel parent) parent.Children.Remove(_radio);
                slot.Children.Add(_radio);
                _radioPage = index;
                _browser.Visibility = ShowIf(index != 4);
                _importScroll.Visibility = ShowIf(index == 4);
                _clearQueue.Visibility = ShowIf(index == 3);
                queueHelp.Visibility = ShowIf(index == 3);
                _search.Visibility = ShowIf(index != 3);
                await EnsureLibraryAsync();
                FilterRadio();
            }, button);
        }
        _radioTimer.Tick += async (_, _) => await GuardAsync(RadioTickAsync);
        _sliderTimer.Tick += async (_, _) =>
        {
            if (_radioBusy || _readingTick || hostClosing || hostCheckingClose || hostDialog) return;
            _sliderTimer.Stop();
            await GuardAsync(() => RadioWorkAsync(async () =>
            {
                if (_volumePending && _library != null) await VolumeAsync(_library.Muted);
                if (_seeking && !_draggingSeek) await SeekAsync((long)_seek.Value);
            }));
        };
        AddAccelerator(VirtualKey.N, VirtualKeyModifiers.Control, async () => await GuardAsync(OpenRadioFormAsync));
        AddAccelerator(VirtualKey.F, VirtualKeyModifiers.Control, () =>
        {
            if (_radioPage >= 3) GoTo(0);
            _search.Focus(FocusState.Keyboard);
        });
        AddAccelerator(VirtualKey.Space, VirtualKeyModifiers.Control, async () =>
            await GuardAsync(() => RadioWorkAsync(ToggleRadioAsync)));
        AddAccelerator((VirtualKey)0xBE, VirtualKeyModifiers.Control, async () =>
        {
            if (_reading?.Active == true)
                await GuardAsync(() => RadioWorkAsync(() => UpdateRadioAsync(new { op = "stop" })));
        });
        AddAccelerator(VirtualKey.Right, VirtualKeyModifiers.Control, async () =>
        {
            if (FocusManager.GetFocusedElement(Root.XamlRoot) is not TextBox)
                await GuardAsync(() => RadioWorkAsync(PlayNextAsync));
        });
        AddAccelerator(VirtualKey.M, VirtualKeyModifiers.Control, async () =>
        {
            if (_library != null) await GuardAsync(() => RadioWorkAsync(() => VolumeAsync(!_library.Muted)));
        });
        CanClosePreviewAsync = async () =>
        {
            if (_importBusy)
            {
                await CallAsync(new { op = "cancelImport" });
                Notify("Cancelling the import. Close again when it finishes.");
                return false;
            }
            if (_radioBusy) return false;
            if ((_drafts.Count > 0 || HasImportDraft) && !await ConfirmAsync("Discard unfinished changes?",
                "Entry edits and import drafts are not saved automatically. Close without keeping them?", "Discard")) return false;
            if (_volumePending && _library != null) await VolumeAsync(_library.Muted);
            if (_reading?.Active == true)
            {
                try { await UpdateRadioAsync(new { op = "stop" }); }
                catch (PreviewException error)
                {
                    return await ConfirmAsync("Could not save the last position", $"{error.Message}\nClose without saving it?", "Close");
                }
            }
            if (_reading is { Unsaved: true }) return await ConfirmAsync("Close without saving the library?",
                "This session’s library changes haven’t been written to disk. Retry saving before closing to keep them.", "Discard");
            return true;
        };
    }

    private async Task EnsureLibraryAsync()
    {
        if (_library != null) return;
        _status.Text = "Opening Radio’s local library…";
        bool initial = _libraryLoad == null;
        try
        {
            await (_libraryLoad ??= UpdateRadioAsync(new { op = "library" }));
            if (initial && _radioPage == 0 && _library is { Tracks.Length: > 0 } library &&
                library.Tracks.All(t => t.Kind == "Episode")) GoTo(1);
        }
        catch
        {
            _status.Text = "Could not load the local library. Switch pages to retry.";
            _libraryLoad = null;
            throw;
        }
    }

    partial void OnPreviewClosed()
    {
        _radioTimer.Stop();
        _sliderTimer.Stop();
    }

    private void FilterRadio(string? preferred = null)
    {
        if (_library == null || _radioPage == 4 || _libraryPanes == null) return;
        string? selected = preferred ?? SelectedTrack()?.Url;
        if (_radioPage == 3)
        {
            var map = _library.Tracks.ToDictionary(t => t.Url);
            _filtered = _library.Queue.Where(map.ContainsKey).Select(url => map[url]).ToArray();
        }
        else
        {
            string query = _search.Text.Trim();
            _filtered = _library.Tracks.Where(item => _radioPage switch
            {
                0 => item.Kind == "Station",
                1 => item.Kind == "Episode",
                _ => item.Favorite
            }).Where(item => $"{item.Title} {item.Collection} {item.Url}".Contains(query, StringComparison.CurrentCultureIgnoreCase)).ToArray();
        }
        var queued = _library.Queue.ToHashSet();
        _filtering = true;
        try
        {
            _tracks.ItemsSource = _filtered.Select((t, i) => Listing(t, i, _radioPage == 3,
                t.Url == _library.Last ? "Current" : _radioPage != 3 && queued.Contains(t.Url) ? "Queued" : "")).ToArray();
            _tracks.SelectedIndex = _filtered.Length == 0 ? -1 : Math.Max(0, Array.FindIndex(_filtered, t => t.Url == selected));
            if ((preferred != null || _radioPage == 3) && _tracks.SelectedItem != null)
                _tracks.ScrollIntoView(_tracks.SelectedItem);
        }
        finally { _filtering = false; }
        _count.Text = _filtered.Length == 1 ? "1 item" : $"{_filtered.Length:N0} items";
        _libraryPanes.Visibility = ShowIf(_filtered.Length > 0);
        _emptyLibrary.Visibility = ShowIf(_filtered.Length == 0);
        if (_filtered.Length == 0) _emptyLibrary.Content = EmptyRadioView();
        ShowRadioDetail();
    }

    private FrameworkElement EmptyRadioView()
    {
        if (_radioPage != 3 && !string.IsNullOrWhiteSpace(_search.Text))
            return RadioStack(RustyUi.Empty("\uE721", "No matching entries", "Search by title, collection or address."),
                ActionButton("Clear search", () =>
                {
                    _search.Text = "";
                    _search.Focus(FocusState.Keyboard);
                    return Task.CompletedTask;
                }));
        return _radioPage switch
        {
            3 => RustyUi.Empty("\uE8FD", "Queue is empty",
                "Queue stations or episodes from your library. Before playing, choose Continue through queue to review the upcoming addresses."),
            2 => RustyUi.Empty("\uE734", "No favorites yet", "Choose Favorite on a station or episode to find it here."),
            1 => RustyUi.Empty("\uE8D6", "No episodes yet", "Use Add & import to preview a podcast feed or add a direct audio address. Nothing plays automatically."),
            _ => RustyUi.Empty("\uE93E", "No stations yet", "Use Add & import to save a public stream address, or drop a local playlist here to review it.")
        };
    }

    private Track? SelectedTrack() => _tracks.SelectedIndex >= 0 && _tracks.SelectedIndex < _filtered.Length
        ? _filtered[_tracks.SelectedIndex] : null;

    private void ShowRadioDetail()
    {
        _detail.Children.Clear();
        if (_library == null) return;
        if (SelectedTrack() is not { } item)
        {
            if (_filtered.Length > 0)
                _detail.Children.Add(RustyUi.Empty("\uE768", "Choose an entry", "Select a title to inspect its address and playback options."));
            return;
        }
        var title = Heading(item.Title);
        title.TextWrapping = TextWrapping.Wrap;
        title.TextTrimming = TextTrimming.None;
        var address = RadioNote(item.Url);
        address.IsTextSelectionEnabled = true;
        var commands = new List<UIElement>
        {
            RadioButton(item.Resume > 0 ? "Resume" : "Play", () => PlayRadioAsync(item), true),
            RadioButton(item.Favorite ? "Unfavorite" : "Favorite", () => UpdateRadioAsync(new { op = "favorite", target = item.Url }))
        };
        if (_radioPage != 3)
        {
            bool queued = _library.Queue.Contains(item.Url);
            var queue = RadioButton(queued ? "Queued" : "Queue", () => UpdateRadioAsync(new { op = "enqueue", target = item.Url }));
            queue.IsEnabled = !queued;
            commands.Add(queue);
        }
        var detail = RadioStack(title, RadioNote(item.Kind + (item.Collection.Length > 0 ? $"  ·  {item.Collection}" : "")),
            RustyUi.Toolbar([.. commands]));
        if (item.Resume > 0) detail.Children.Add(RadioNote($"Resume at {RadioTime(item.Resume)} if supported."));
        if (_radioPage == 3)
        {
            var up = RadioButton("Move up", () => UpdateRadioAsync(new { op = "up", target = item.Url }));
            var down = RadioButton("Move down", () => UpdateRadioAsync(new { op = "down", target = item.Url }));
            up.IsEnabled = _tracks.SelectedIndex > 0;
            down.IsEnabled = _tracks.SelectedIndex + 1 < _filtered.Length;
            detail.Children.Add(RustyUi.Toolbar(up, down, RadioButton("Unqueue", () => UpdateRadioAsync(new { op = "dequeue", target = item.Url }))));
        }
        var urlView = new ScrollViewer { Content = address, MaxHeight = 100 };
        AutomationProperties.SetName(urlView, "Direct audio address");
        detail.Children.Add(RustyUi.Inset(urlView));
        if (item.Source != null)
        {
            var reopen = ActionButton("Reopen import source", async () =>
            {
                if (_importBusy) throw new InvalidOperationException("Wait for the current import to finish.");
                if (_feed.Text.Length > 0 && _feed.Text != item.Source &&
                    !await ConfirmAsync("Replace the feed address?", "Your current feed address would be replaced. Nothing will be requested.", "Replace")) return;
                _feed.Text = item.Source;
                if (!HasDirectDraft) _kind.SelectedIndex = item.Kind == "Episode" ? 1 : 0;
                GoTo(4);
                _feed.Focus(FocusState.Programmatic);
            });
            ToolTipService.SetToolTip(reopen, item.Source);
            detail.Children.Add(reopen);
        }
        var current = new EntryDraft(item.Title, item.Url, item.Kind);
        var draft = _drafts.GetValueOrDefault(item.Url) ?? current;
        var name = new TextBox { Header = "Title", MaxLength = 160, Text = draft.Title };
        var url = new TextBox { Header = "Direct web address", MaxLength = 4097, Text = draft.Url };
        var kind = KindBox();
        kind.SelectedIndex = draft.Kind == "Episode" ? 1 : 0;
        void Remember()
        {
            var edit = new EntryDraft(name.Text, url.Text, (string)kind.SelectedItem);
            if (edit == current) _drafts.Remove(item.Url);
            else _drafts[item.Url] = edit;
        }
        name.TextChanged += (_, _) => Remember();
        url.TextChanged += (_, _) => Remember();
        kind.SelectionChanged += (_, _) => Remember();
        var save = RadioButton("Save", async () =>
        {
            bool replace = url.Text.Trim() != item.Url || (string)kind.SelectedItem != item.Kind;
            if (replace && !await ConfirmAsync("Change entry?",
                "Changing the address or kind resets its resume position and stops this entry if playing.", "Change")) return;
            await UpdateRadioAsync(new { op = "edit", target = item.Url, consent = replace,
                entry = new { title = name.Text, url = url.Text, kind = (string)kind.SelectedItem } });
            _drafts.Remove(item.Url);
            FilterRadio(url.Text.Trim());
            Notify("Entry updated.", InfoBarSeverity.Success);
        });
        var remove = RadioButton("Remove", async () =>
        {
            if (await ConfirmAsync("Remove this entry?", $"{item.Title}\nThis removes its position and queue link, and stops this entry if playing.", "Remove"))
            {
                await UpdateRadioAsync(new { op = "remove", target = item.Url, consent = true });
                _drafts.Remove(item.Url);
            }
        });
        var reset = ActionButton("Reset", () =>
        {
            _drafts.Remove(item.Url);
            ShowRadioDetail();
            return Task.CompletedTask;
        });
        _detail.Children.Add(Card(detail));
        _detail.Children.Add(new Expander { Header = "Edit or remove", HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Stretch, IsExpanded = draft != current,
            Content = RadioStack(name, url, HttpWarning(url), kind, RustyUi.Toolbar(save, reset, remove)) });
    }

    private FrameworkElement BuildTransport()
    {
        AutomationProperties.SetName(_volume, "Radio volume percent");
        AutomationProperties.SetName(_seek, "Playback position in seconds");
        _level.MinWidth = 80;
        _volume.ValueChanged += (_, _) =>
        {
            _level.Text = $"Volume {(int)_volume.Value}%";
            _volumePending = _library != null && (int)_volume.Value != _library.Volume;
            if (_volumePending && !_sliderTimer.IsEnabled) _sliderTimer.Start();
        };
        _seek.ValueChanged += (_, _) =>
        {
            if (_settingSeek || _reading?.Seekable != true) return;
            _seeking = true;
            _elapsed.Text = $"Seek to {RadioTime((long)_seek.Value)}";
            _sliderTimer.Stop();
            _sliderTimer.Start();
        };
        _seek.AddHandler(UIElement.PointerPressedEvent, new PointerEventHandler((_, _) => _draggingSeek = true), true);
        void ReleaseSeek(object sender, PointerRoutedEventArgs args)
        {
            _draggingSeek = false;
            if (_seeking) _sliderTimer.Start();
        }
        _seek.AddHandler(UIElement.PointerReleasedEvent, new PointerEventHandler(ReleaseSeek), true);
        _seek.AddHandler(UIElement.PointerCaptureLostEvent, new PointerEventHandler(ReleaseSeek), true);
        _seek.AddHandler(UIElement.PointerCanceledEvent, new PointerEventHandler(ReleaseSeek), true);
        _toggle = RadioButton("Play", ToggleRadioAsync, true);
        _stop = RadioButton("Stop", () => UpdateRadioAsync(new { op = "stop" }));
        _next = RadioButton("Next", PlayNextAsync);
        _mute = RadioButton("Mute", () => VolumeAsync(_library?.Muted != true));
        _toggle.MinWidth = 86;
        _mute.MinWidth = 84;
        ToolTipService.SetToolTip(_toggle, "Play, pause or resume (Ctrl+Space)");
        ToolTipService.SetToolTip(_stop, "Stop playback (Ctrl+.)");
        ToolTipService.SetToolTip(_next, "Play the next queued item (Ctrl+Right)");
        ToolTipService.SetToolTip(_mute, "Toggle mute (Ctrl+M)");
        ToolTipService.SetToolTip(_autoplay, "Review upcoming addresses before playback. New queue entries are never approved automatically.");
        _queueLink = ActionButton("Queue", () => { GoTo(3); return Task.CompletedTask; });
        _autoplay.Click += async (_, _) =>
        {
            if (_reading is not { Active: true, Remaining: > 0 }) return;
            await GuardAsync(() => RadioWorkAsync(() => UpdateRadioAsync(new { op = "stopAuto" })));
        };
        var commands = RustyUi.Toolbar(_toggle, _stop, _next, _queueLink);
        var phase = RustyUi.Inset(_phase);
        phase.Padding = new Thickness(8, 3, 8, 3);
        _autoplay.HorizontalAlignment = HorizontalAlignment.Right;
        var playing = Row(phase, _now, _waiting);
        _transport.Children.Add(RustyUi.Pair(playing, _autoplay, 655, 1.45));
        _status.IsTextSelectionEnabled = true;
        _transport.Children.Add(new ScrollViewer { Content = _status, MaxHeight = 60 });
        _transport.Children.Add(RustyUi.Pair(commands, Row(_level, _volume, _mute), 650, 1.2));
        var back = RadioButton("−15 s", () => SeekAsync((_reading?.Position ?? 0) - 15));
        var forward = RadioButton("+30 s", () => SeekAsync((_reading?.Position ?? 0) + 30));
        AutomationProperties.SetName(back, "Skip back 15 seconds");
        AutomationProperties.SetName(forward, "Skip forward 30 seconds");
        _elapsed.MinWidth = 105;
        _seekTools.Children.Add(Row(RustyUi.Toolbar(back, forward), _seek, _elapsed));
        _transport.Children.Add(_seekTools);
        var player = Card(_transport);
        player.Padding = new Thickness(14, 8, 14, 8);
        return player;
    }

    private async Task VolumeAsync(bool muted)
    {
        _volumePending = false;
        try { await UpdateRadioAsync(new { op = "volume", volume = (int)_volume.Value, muted }); }
        catch
        {
            if (!_volumePending && _library != null) _volume.Value = _library.Volume;
            throw;
        }
    }

    private async Task ToggleRadioAsync()
    {
        if (_reading?.Waiting == true) return;
        if (_reading is { Active: true } current)
            await UpdateRadioAsync(new { op = "toggle", target = current.Target });
        else if (_library?.Tracks.FirstOrDefault(t => t.Url == _library.Last) is { } last) await PlayRadioAsync(last);
        else await PlayNextAsync();
    }

    private Task SeekAsync(long seconds)
    {
        _seeking = false;
        return UpdateRadioAsync(new { op = "seek", seconds = Math.Max(0, seconds), target = _reading?.Target });
    }

    private async Task PlayNextAsync()
    {
        if (_library?.Queue.FirstOrDefault() is not { } url) throw new InvalidOperationException("Choose an entry or add one to the queue first.");
        await PlayRadioAsync(_library.Tracks.First(t => t.Url == url));
    }

    private async Task PlayRadioAsync(Track item)
    {
        string[] approved = _autoplay.IsChecked == true && _library != null ? _library.Queue : [];
        string[] upcoming = approved.Where(url => url != item.Url).ToArray();
        if (!await ConfirmPlaybackAsync(item, upcoming)) return;
        await UpdateRadioAsync(new { op = "play", target = item.Url, approved, consent = true });
    }

    private async Task<bool> ConfirmPlaybackAsync(Track item, string[] upcoming)
    {
        if (hostDialog || hostClosing || hostCheckingClose || _library is not { } library) return false;
        hostDialog = true;
        try
        {
            var details = RadioStack(RadioNote(item.Title), RadioNote(item.Url),
                RadioNote("Use your Windows default output. Media servers can see your IP and requests. Windows may follow redirects. HTTP is not encrypted."));
            if (upcoming.Length == 0) details.Children.Add(RadioNote("Only this item will play."));
            else
            {
                details.Children.Add(RadioNote($"Allow automatic playback of these {upcoming.Length} addresses in order. New items are not included."));
                var map = library.Tracks.ToDictionary(t => t.Url);
                var list = new ListView
                {
                    MaxHeight = 190, ItemsSource = upcoming.Select((url, i) => Listing(map[url], i, true, map[url].Kind, true)).ToArray()
                };
                ConfigureRadioList(list, "Reviewed queue addresses");
                var selected = RadioNote(upcoming[0]);
                selected.IsTextSelectionEnabled = true;
                list.SelectionChanged += (_, _) => selected.Text = list.SelectedIndex < 0 ? "" : upcoming[list.SelectedIndex];
                list.SelectedIndex = 0;
                details.Children.Add(list);
                details.Children.Add(selected);
            }
            var dialog = new ContentDialog
            {
                XamlRoot = Root.XamlRoot, RequestedTheme = Root.RequestedTheme, Title = "Connect and play?",
                Content = new ScrollViewer { Content = details, MaxHeight = 370 },
                PrimaryButtonText = "Play", CloseButtonText = "Cancel", DefaultButton = ContentDialogButton.Close
            };
            return await dialog.ShowAsync() == ContentDialogResult.Primary;
        }
        finally { hostDialog = false; }
    }

    private async Task RadioTickAsync()
    {
        if (_radioBusy || _readingTick) return;
        _readingTick = true;
        try { await UpdateRadioAsync(new { op = "tick" }); }
        finally { _readingTick = false; }
    }

    private async Task UpdateRadioAsync(object request)
    {
        var state = (await CallAsync(request)).Deserialize<RadioState>(JsonSerializerOptions.Web)
            ?? throw new InvalidDataException("No response from the player.");
        if (_reading?.Target != state.Target || !state.Seekable) _seeking = _draggingSeek = false;
        bool storageChanged = state.Temporary != _reading?.Temporary || state.SaveError != _reading?.SaveError;
        _reading = state;
        if (storageChanged)
        {
            bool temporary = state.Temporary != null;
            _storageWarning.IsOpen = temporary || state.SaveError != null;
            _storageWarning.Title = temporary ? "Temporary library only" : "Library not saved";
            _storageWarning.Message = state.Temporary ?? state.SaveError ?? "";
            _storageWarning.ActionButton = RadioButton(temporary ? "Enable saving" : "Retry save", async () =>
            {
                if (temporary && !await ConfirmAsync("Keep this temporary library?",
                    "Preserve the unreadable file in Radio’s local folder under a backup name, then save this session as the new Radio library.", "Enable saving")) return;
                await UpdateRadioAsync(new { op = temporary ? "recover" : "retrySave", consent = true });
            });
        }
        if (state.Library != null)
        {
            bool volumeChanged = _library?.Volume != state.Library.Volume;
            bool listChanged = _library == null || _library.Last != state.Library.Last ||
                !_library.Tracks.SequenceEqual(state.Library.Tracks) || !_library.Queue.SequenceEqual(state.Library.Queue);
            _library = state.Library;
            if (volumeChanged && !_volumePending) _volume.Value = _library.Volume;
            _level.Text = $"Volume {(int)_volume.Value}%";
            if (_mute != null) _mute.Content = _library.Muted ? "Unmute" : "Mute";
            if (_queueLink != null) _queueLink.Content = $"Queue · {_library.Queue.Length}";
            if (listChanged) FilterRadio();
        }
        string elapsed = state.Active && !state.Seekable && state.Position > 0 ? $"{RadioTime(state.Position)}  ·  " : "";
        _phase.Text = state.Phase;
        _now.Text = $"{elapsed}{state.Title ?? "Select a station or episode"}";
        ToolTipService.SetToolTip(_now, state.Target == null ? null : $"{state.Title}\n{state.Target}");
        _status.Text = state.Message ?? "";
        _status.Visibility = ShowIf(_status.Text.Length != 0);
        _waiting.IsActive = state.Waiting;
        _waiting.Visibility = ShowIf(state.Waiting);
        if (_toggle != null) _toggle.Content = state.Button;
        UpdateRadioActions();
        _autoplay.IsEnabled = !state.Active || state.Remaining > 0;
        if (state.Active) _autoplay.IsChecked = state.Remaining > 0;
        _autoplay.Content = state.Remaining > 0 ? $"Continue through {state.Remaining} approved items" : "Continue through queue";
        _seekTools.Visibility = ShowIf(state.Seekable);
        if (state.Seekable && !_seeking)
        {
            _settingSeek = true;
            _seek.Maximum = Math.Max(1, state.Duration);
            _seek.Value = state.Position;
            _elapsed.Text = $"{RadioTime(state.Position)} / {RadioTime(state.Duration)}";
            _settingSeek = false;
        }
        if (state.Active)
        {
            if (!_radioTimer.IsEnabled) _radioTimer.Start();
        }
        else _radioTimer.Stop();
    }
}
