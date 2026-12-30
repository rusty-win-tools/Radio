#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod add;
mod import;
mod library;
mod network;
mod player;
mod storage;
mod transport;

use add::Add;
use library::{Kind, Library, MAX_TITLE, Track, clock};
use player::Player;
use pulse_ui::{self as ui, Palette, Shell, eframe, egui::*};
use std::time::{Duration, Instant};
use storage::{Change, Storage};
use transport::{Action, Command, Event as PlaybackEvent, Phase, Transport};

const STATIONS: usize = 0;
const EPISODES: usize = 1;
const FAVORITES: usize = 2;
const QUEUE: usize = 3;
const ADD: usize = 4;
const PAGES: &[(&str, &str)] = &[
    ("\u{e93e}", "Stations"),
    ("\u{e8d6}", "Episodes"),
    ("\u{e734}", "Favorites"),
    ("\u{e8fd}", "Queue"),
    ("\u{e710}", "Add & import"),
];

fn main() {
    ui::run("Radio", |cc, shell| App::new(shell, &cc.egui_ctx));
}

enum Dialog {
    Edit {
        original: String,
        draft: Track,
        issue: String,
    },
    Remove(String),
    EmptyQueue,
    ReplaceFile,
}

enum RowAction {
    Play,
    Edit,
    Favorite,
    Queue,
    Up,
    Down,
    Unqueue,
}

struct App {
    shell: Shell,
    player: Player,
    transport: Transport,
    scrub: Option<u64>,
    storage: Storage,
    library: Library,
    loading: bool,
    load_error: Option<String>,
    save_error: Option<String>,
    deadline: Option<Instant>,
    page: usize,
    filter: String,
    add: Add,
    dialog: Option<Dialog>,
}

impl App {
    fn new(shell: Shell, ctx: &Context) -> Self {
        Self {
            storage: Storage::new(ctx, shell.dir.join("library.json")),
            shell,
            player: Player::new(ctx),
            transport: Transport::default(),
            scrub: None,
            library: Library::default(),
            loading: true,
            load_error: None,
            save_error: None,
            deadline: None,
            page: STATIONS,
            filter: String::new(),
            add: Add::default(),
            dialog: None,
        }
    }

    fn dirty(&mut self) {
        self.deadline = Some(Instant::now() + Duration::from_millis(350));
    }

    fn persist(&mut self) {
        self.deadline = None;
        if self.load_error.is_none() && !self.loading {
            self.save_error = self
                .storage
                .save(&self.library)
                .err()
                .map(|e| e.to_string());
        }
    }

    fn send(&mut self, command: Command) {
        if let Err(e) = self.player.send(command) {
            self.transport.fail(e.to_string());
        }
    }

    fn dispatch(&mut self, action: Action) {
        if let Some(command) = self.transport.request(&mut self.library, action) {
            self.scrub = None;
            self.send(command);
            self.dirty();
        }
    }

    fn receive(&mut self) {
        match self.storage.take() {
            Some(Change::Loaded(result)) => {
                self.loading = false;
                match result {
                    Ok(lib) => {
                        if !lib.tracks.is_empty()
                            && lib.tracks.iter().all(|t| t.kind == Kind::Episode)
                        {
                            self.page = EPISODES;
                        }
                        self.library = lib;
                    }
                    Err(error) => self.load_error = Some(error),
                }
            }
            Some(Change::Saved(result)) => self.save_error = result.err(),
            None => {}
        }
        if let Some(packet) = self.player.take() {
            match &packet.event {
                PlaybackEvent::Update(reading) => {
                    if reading.phase == Phase::Paused {
                        self.dirty();
                    } else if reading.seekable
                        && self.deadline.is_none()
                        && self
                            .library
                            .current()
                            .is_some_and(|t| t.kind == Kind::Episode)
                    {
                        self.deadline = Some(Instant::now() + Duration::from_secs(10));
                    }
                }
                _ => {
                    self.scrub = None;
                    self.dirty();
                }
            }
            if let Some(command) = self.transport.receive(&mut self.library, packet) {
                self.send(command);
            }
        }
        if self.add.poll() && self.page != ADD {
            self.shell.notice("Open Add & import to review the result.");
        }
    }

    fn inputs(&mut self, ctx: &Context) {
        if self.dialog.is_some() || self.loading {
            return;
        }
        let ctrl = |key| ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, key));
        if ctrl(Key::Space) {
            self.dispatch(Action::Toggle);
        }
        if ctrl(Key::Period) {
            self.dispatch(Action::Stop);
        }
        if !ctx.wants_keyboard_input() && ctrl(Key::ArrowRight) {
            self.dispatch(Action::Next);
        }
        if ctrl(Key::M) {
            self.library.muted = !self.library.muted;
            self.send(Command::Volume(self.library.level()));
            self.dirty();
        }
        if ctrl(Key::N) {
            self.open_add(false);
        }
        let files = ui::dropped(ctx);
        if !files.is_empty() {
            if files.len() != 1 || self.add.busy() {
                self.shell.notice("Review one feed or playlist at a time.");
            } else {
                self.add.file(ctx, files[0].clone());
                self.page = ADD;
            }
        }
    }

    fn open_add(&mut self, web: bool) {
        let kind = if self.page == EPISODES {
            Kind::Episode
        } else {
            Kind::Station
        };
        self.add.start(kind, web.then(String::new));
        self.page = ADD;
    }

    fn edit(&mut self, url: &str) {
        if let Some(track) = self.library.track(url) {
            self.dialog = Some(Dialog::Edit {
                original: url.to_owned(),
                draft: track.clone(),
                issue: String::new(),
            });
        }
    }

    fn player_bar(&mut self, ctx: &Context) {
        let t = self.shell.t;
        let reading = self.transport.status.clone();
        let phase = reading.phase;
        let waiting = matches!(phase, Phase::Connecting | Phase::Buffering);
        let queue = self.library.queue.len();
        let mut action = None;
        let before = (self.library.volume, self.library.muted);
        TopBottomPanel::bottom("transport")
            .frame(
                Frame::NONE
                    .fill(t.panel)
                    .inner_margin(Margin::symmetric(20, 12)),
            )
            .show(ctx, |u| {
                u.spacing_mut().item_spacing.y = 6.;
                u.horizontal(|u| {
                    if waiting {
                        u.spinner();
                    }
                    ui::badge(u, t, phase.label());
                    u.with_layout(Layout::right_to_left(Align::Center), |u| {
                        if u.button(format!("Queue  {queue}")).clicked() {
                            self.page = QUEUE;
                        }
                        u.with_layout(Layout::left_to_right(Align::Center), |u| {
                            if let Some(track) = self.library.current() {
                                let suffix = if !phase.active() && track.resume > 0 {
                                    format!("  •  Resume {}", clock(track.resume))
                                } else if phase.active()
                                    && reading.duration == 0
                                    && reading.position > 0
                                {
                                    format!("  •  {}", clock(reading.position))
                                } else {
                                    String::new()
                                };
                                let title = format!("{}{suffix}", track.title);
                                u.add(Label::new(ui::section(title)).truncate())
                                    .on_hover_text(&track.url);
                            } else {
                                u.add(
                                    Label::new(ui::small(
                                        t,
                                        "Choose Play on a station or episode.",
                                    ))
                                    .truncate(),
                                );
                            }
                        });
                    });
                });
                u.horizontal_wrapped(|u| {
                    let can_play = !waiting && (self.library.last.is_some() || queue > 0);
                    u.add_enabled_ui(can_play, |u| {
                        if ui::primary(u, t, phase.button())
                            .on_hover_text("Play or pause  •  Ctrl+Space")
                            .clicked()
                        {
                            action = Some(Action::Toggle);
                        }
                    });
                    if u.add_enabled(phase != Phase::Stopped, Button::new("Stop"))
                        .on_hover_text("Ctrl+.")
                        .clicked()
                    {
                        action = Some(Action::Stop);
                    }
                    if u.add_enabled(queue > 0, Button::new("Next"))
                        .on_hover_text("Start next queued item  •  Ctrl+Right")
                        .clicked()
                    {
                        action = Some(Action::Next);
                    }
                    u.add_space(8.);
                    u.label("Volume");
                    u.spacing_mut().slider_width = 124.;
                    u.add(Slider::new(&mut self.library.volume, 0..=100).suffix("%"));
                    u.checkbox(&mut self.library.muted, "Mute")
                        .on_hover_text("Ctrl+M");
                });
                if reading.seekable {
                    u.horizontal(|u| {
                        if u.button("−15 s").clicked() {
                            action = Some(Action::Seek(reading.position.saturating_sub(15)));
                        }
                        let mut value = self.scrub.unwrap_or(reading.position);
                        u.label(clock(value));
                        u.spacing_mut().slider_width = (u.available_width() - 170.).max(100.);
                        let response =
                            u.add(Slider::new(&mut value, 0..=reading.duration).show_value(false));
                        if response.dragged() {
                            self.scrub = Some(value);
                        } else if response.changed() || response.drag_stopped() {
                            action = Some(Action::Seek(value));
                        }
                        u.label(clock(reading.duration));
                        if u.button("+30 s").clicked() {
                            action = Some(Action::Seek(reading.position + 30));
                        }
                    });
                }
                if let Some(message) = &reading.message {
                    u.add(
                        Label::new(RichText::new(message).size(ui::CAPTION).color(t.warning))
                            .wrap(),
                    );
                }
            });
        if before != (self.library.volume, self.library.muted) {
            self.send(Command::Volume(self.library.level()));
            self.dirty();
        }
        if let Some(action) = action {
            self.dispatch(action);
        }
    }

    fn library_view(&mut self, u: &mut Ui) {
        let t = self.shell.t;
        let page = self.page;
        ui::header(u, PAGES[page].1, |u| {
            if ui::primary(
                u,
                t,
                if page == EPISODES {
                    "Add episode"
                } else {
                    "Add station"
                },
            )
            .clicked()
            {
                self.open_add(false);
            }
            if u.button("Import…").clicked() {
                self.open_add(true);
            }
        });
        let mut filter = ui::TextFilter::new(&self.filter);
        let rows: Vec<_> = self
            .library
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, track)| {
                let included = match page {
                    STATIONS => track.kind == Kind::Station,
                    EPISODES => track.kind == Kind::Episode,
                    FAVORITES => track.favorite,
                    _ => false,
                };
                included
                    && (filter.matches(&track.title)
                        || filter.matches(&track.collection)
                        || filter.matches(&track.url))
            })
            .map(|(index, _)| index)
            .collect();
        ui::filter_bar(
            u,
            t,
            &mut self.filter,
            "Search titles, feeds and addresses  •  Ctrl+F",
            &rows.len().to_string(),
        );
        if rows.is_empty() {
            let (title, hint) = if !self.filter.is_empty() {
                ("No matching entries", "Change or clear the search above.")
            } else if page == STATIONS {
                (
                    "Tune in to a station",
                    "Add a direct stream address or import an M3U or PLS list. Nothing plays until you choose Play.",
                )
            } else if page == EPISODES {
                (
                    "Bring a podcast",
                    "Import an RSS or Atom feed, then select the audio episodes you want to keep.",
                )
            } else {
                (
                    "No favorites yet",
                    "Select the star beside a station or episode to keep it here.",
                )
            };
            ui::empty(u, t, PAGES[page].0, title, hint);
            return;
        }
        let mut action = None;
        ScrollArea::vertical().id_salt(("library", page)).show_rows(
            u,
            62.,
            rows.len(),
            |u, range| {
                for i in range {
                    let index = rows[i];
                    let track = &self.library.tracks[index];
                    let queued = self.library.queue.contains(&track.url);
                    let current = self.library.last.as_ref() == Some(&track.url);
                    if let Some(cmd) = row(u, t, track, current, queued, None) {
                        action = Some((index, cmd));
                    }
                }
            },
        );
        if let Some((index, cmd)) = action {
            let url = self.library.tracks[index].url.clone();
            match cmd {
                RowAction::Play => self.dispatch(Action::Play(url)),
                RowAction::Edit => self.edit(&url),
                RowAction::Favorite => {
                    self.library.tracks[index].favorite ^= true;
                    self.dirty();
                }
                RowAction::Queue => {
                    self.library.enqueue(&url);
                    self.dirty();
                }
                _ => {}
            }
        }
    }

    fn queue_view(&mut self, u: &mut Ui) {
        let t = self.shell.t;
        ui::header(u, "Queue", |u| {
            u.add_enabled_ui(!self.library.queue.is_empty(), |u| {
                if ui::primary(u, t, "Play next").clicked() {
                    self.dispatch(Action::Next);
                }
                if u.button("Clear…").clicked() {
                    self.dialog = Some(Dialog::EmptyQueue);
                }
            });
        });
        let size = self.library.queue.len();
        if size == 0 {
            ui::empty(
                u,
                t,
                PAGES[QUEUE].0,
                "Nothing up next",
                "Use Queue beside an entry or add several items from an import preview.",
            );
            return;
        }
        u.label(ui::small(t, "Plays in order after the current item ends. Use Next to leave a live station. Stop keeps this list."));
        let mut action = None;
        ScrollArea::vertical()
            .id_salt("queue")
            .show_rows(u, 62., size, |u, range| {
                for i in range {
                    if let Some(track) = self.library.track(&self.library.queue[i])
                        && let Some(cmd) = row(u, t, track, false, true, Some((i, size)))
                    {
                        action = Some((i, cmd));
                    }
                }
            });
        if let Some((i, cmd)) = action {
            match cmd {
                RowAction::Play => self.dispatch(Action::Play(self.library.queue[i].clone())),
                RowAction::Edit => self.edit(&self.library.queue[i].clone()),
                RowAction::Up if i > 0 => self.library.queue.swap(i, i - 1),
                RowAction::Down if i + 1 < size => self.library.queue.swap(i, i + 1),
                RowAction::Unqueue => {
                    self.library.queue.remove(i);
                }
                _ => {}
            }
            self.dirty();
        }
    }

    fn content(&mut self, u: &mut Ui) {
        let t = self.shell.t;
        if let Some(error) = &self.load_error {
            u.horizontal_wrapped(|u| {
                u.colored_label(
                    t.warning,
                    format!("Temporary library only. Cannot load library.json: {error}"),
                );
                if u.button("Enable saving…").clicked() {
                    self.dialog = Some(Dialog::ReplaceFile);
                }
            });
        }
        if let Some(error) = &self.save_error {
            let text = format!("Library not saved: {error}");
            u.horizontal_wrapped(|u| {
                u.colored_label(t.warning, text);
                if u.button("Retry save").clicked() {
                    self.persist();
                }
            });
        }
        match self.page {
            ADD => {
                if let Some(added) = self.add.show(u, t, &mut self.library) {
                    self.page = if added.queued {
                        QUEUE
                    } else if added.kind == Kind::Station {
                        STATIONS
                    } else {
                        EPISODES
                    };
                    self.filter.clear();
                    self.shell
                        .notice(format!("Added {} to your library.", added.count));
                    self.dirty();
                }
            }
            QUEUE => self.queue_view(u),
            _ => self.library_view(u),
        }
    }

    fn dialog(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let t = self.shell.t;
        let title = match &dialog {
            Dialog::Edit { .. } => "Entry details",
            Dialog::Remove(_) => "Remove from library?",
            Dialog::EmptyQueue => "Clear the queue?",
            Dialog::ReplaceFile => "Replace library.json?",
        };
        let close = ui::dialog(ctx, t, title, |u| {
            let mut submit = false;
            let mut cancel = false;
            let confirm = match &mut dialog {
                Dialog::Edit {
                    original,
                    draft,
                    issue,
                } => {
                    u.add(
                        TextEdit::singleline(&mut draft.title)
                            .hint_text("Name")
                            .char_limit(MAX_TITLE)
                            .desired_width(f32::INFINITY),
                    );
                    add::url_field(u, &mut draft.url);
                    add::kind_field(u, &mut draft.kind, "Save as");
                    u.label(ui::small(t, "Changing the URL or type resets the resume point and stops this entry if playing."));
                    if let Some(url) = &draft.source
                        && u.add_enabled(!self.add.busy(), Button::new("Reopen import source…"))
                            .on_hover_text(url)
                            .clicked()
                    {
                        self.add.start(draft.kind, Some(url.clone()));
                        self.page = ADD;
                        return true;
                    }
                    if !issue.is_empty() {
                        u.colored_label(t.warning, &*issue);
                    }
                    if u.button("Remove from library…").clicked() {
                        self.dialog = Some(Dialog::Remove(original.clone()));
                        return true;
                    }
                    "Save"
                }
                Dialog::Remove(url) => {
                    if let Some(track) = self.library.track(url) {
                        u.add(Label::new(&track.title).truncate());
                    }
                    u.label("Removes this entry, its saved position and queue link. Playback of this entry will stop.");
                    "Remove"
                }
                Dialog::EmptyQueue => {
                    u.label("This removes queued items, not library entries. Current playback will continue.");
                    "Clear queue"
                }
                Dialog::ReplaceFile => {
                    u.label("Replace the unreadable library with this session’s entries? Back up the original file first if you need it.");
                    "Replace file"
                }
            };
            u.horizontal(|u| {
                submit = ui::primary(u, t, confirm).clicked();
                cancel = u.button("Cancel").clicked();
            });
            if !submit {
                return cancel;
            }
            match &mut dialog {
                Dialog::Edit {
                    original,
                    draft,
                    issue,
                } => {
                    let previous = self.library.current().map(|t| (t.kind, t.url.clone()));
                    if let Err(e) =
                        self.library
                            .edit(original, &draft.title, &draft.url, draft.kind)
                    {
                        *issue = e.to_string();
                        return false;
                    }
                    if previous != self.library.current().map(|t| (t.kind, t.url.clone())) {
                        self.dispatch(Action::Stop);
                    }
                }
                Dialog::Remove(url) => {
                    if self.library.last.as_ref() == Some(url) {
                        self.dispatch(Action::Stop);
                    }
                    self.library.remove(url);
                }
                Dialog::EmptyQueue => self.library.queue.clear(),
                Dialog::ReplaceFile => self.load_error = None,
            }
            self.dirty();
            true
        });
        if !close {
            self.dialog = Some(dialog);
        }
    }
}

fn row(
    u: &mut Ui,
    t: Palette,
    track: &Track,
    current: bool,
    queued: bool,
    queue: Option<(usize, usize)>,
) -> Option<RowAction> {
    let mut action = None;
    u.horizontal(|u| {
        let width = u.available_width() - if queue.is_some() { 214. } else { 246. };
        u.allocate_ui_with_layout(vec2(width, 62.), Layout::top_down(Align::Min), |u| {
            if ui::item(u, t, &track.title, &track.detail(), current)
                .on_hover_text(format!("{}\n{}\nOpen details", track.title, track.url))
                .clicked()
            {
                action = Some(RowAction::Edit);
            }
        });
        u.with_layout(Layout::right_to_left(Align::Center), |u| {
            if let Some((index, size)) = queue {
                if ui::glyph_button(u, "\u{e711}", "Remove from queue").clicked() {
                    action = Some(RowAction::Unqueue);
                }
                u.add_enabled_ui(index + 1 < size, |u| {
                    if ui::glyph_button(u, "\u{e74b}", "Move down").clicked() {
                        action = Some(RowAction::Down);
                    }
                });
                u.add_enabled_ui(index > 0, |u| {
                    if ui::glyph_button(u, "\u{e74a}", "Move up").clicked() {
                        action = Some(RowAction::Up);
                    }
                });
            } else {
                if ui::glyph_button(u, "\u{e70f}", "Edit or remove").clicked() {
                    action = Some(RowAction::Edit);
                }
                let (glyph, hint) = if track.favorite {
                    ("\u{e735}", "Remove favorite")
                } else {
                    ("\u{e734}", "Add favorite")
                };
                let star = RichText::new(glyph)
                    .font(ui::symbol(16.))
                    .color(if track.favorite { t.accent } else { t.ink });
                if u.add_sized([36., 36.], Button::new(star))
                    .on_hover_text(hint)
                    .clicked()
                {
                    action = Some(RowAction::Favorite);
                }
                if u.add_enabled(
                    !queued,
                    Button::new(if queued { "Queued" } else { "Queue" }),
                )
                .clicked()
                {
                    action = Some(RowAction::Queue);
                }
            }
            if ui::primary(u, t, "Play").clicked() {
                action = Some(RowAction::Play);
            }
        });
    });
    action
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.receive();
        self.inputs(ctx);
        self.shell.nav(
            ctx,
            &mut self.page,
            PAGES,
            "Ctrl+Space   Play / pause\nCtrl+N   Add URL\nCtrl+M   Mute",
        );
        if self.loading {
            ui::body(self.shell.t).show(ctx, |u| {
                u.spinner();
                u.label("Opening your library…");
            });
            return;
        }
        self.player_bar(ctx);
        ui::body(self.shell.t).show(ctx, |u| self.content(u));
        self.dialog(ctx);
        if let Some(deadline) = self.deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                self.persist();
            } else {
                ctx.request_repaint_after(remaining);
            }
        }
        self.shell.finish(ctx);
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.player.send(Command::Stop);
        if self.deadline.is_some() {
            self.persist();
        }
    }
}
