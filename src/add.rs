use crate::{
    import::{self, Input, Preview, Review},
    library::{Kind, Library, MAX_ADDRESS, MAX_TITLE, Track, address},
};
use anyhow::{Result, ensure};
use pulse_ui::{self as ui, Latest, Palette, egui::*};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

const PASTE_LIMIT: usize = 65_536;

#[derive(Default, PartialEq)]
enum Mode {
    #[default]
    Direct,
    Web,
    Paste,
}

struct Job {
    result: Arc<Latest<Result<Review, String>>>,
    cancel: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(worker) = self.thread.take() {
            let _ = worker.join();
        }
    }
}

#[derive(Default)]
pub struct Add {
    mode: Mode,
    kind: Kind,
    title: String,
    url: String,
    paste: String,
    issue: Option<String>,
    job: Option<Job>,
    review: Option<Review>,
    selected: Vec<bool>,
}

pub struct Added {
    pub count: usize,
    pub kind: Kind,
    pub queued: bool,
}

pub fn url_field(u: &mut Ui, url: &mut String) {
    u.add(
        TextEdit::singleline(url)
            .hint_text("https://")
            .char_limit(MAX_ADDRESS + 1)
            .desired_width(f32::INFINITY),
    );
    if url.trim_start().to_ascii_lowercase().starts_with("http://") {
        u.colored_label(
            u.visuals().warn_fg_color,
            "HTTP is not encrypted. Prefer HTTPS when available.",
        );
    }
}

pub fn kind_field(u: &mut Ui, kind: &mut Kind, label: &str) {
    u.horizontal_wrapped(|u| {
        u.label(label);
        u.radio_value(kind, Kind::Station, "Station");
        u.radio_value(kind, Kind::Episode, "Episode");
    });
}

impl Add {
    pub fn busy(&self) -> bool {
        self.job.is_some() || self.review.is_some()
    }

    pub fn start(&mut self, kind: Kind, source: Option<String>) {
        if self.busy() {
            return;
        }
        self.kind = kind;
        self.issue = None;
        if let Some(url) = source {
            self.mode = Mode::Web;
            self.url = url;
        } else {
            self.mode = Mode::Direct;
        }
    }

    pub fn file(&mut self, ctx: &Context, path: PathBuf) {
        if !self.busy() {
            self.prepare(ctx, Input::File(path));
        }
    }

    fn prepare(&mut self, ctx: &Context, input: Input) {
        self.issue = None;
        let result = Latest::new(ctx);
        let cancel = Arc::new(AtomicBool::new(false));
        let notify = result.clone();
        let cancelled = cancel.clone();
        let kind = self.kind;
        match thread::Builder::new()
            .name("Radio import".into())
            .spawn(move || {
                notify.post(import::prepare(input, kind, &cancelled).map_err(|e| format!("{e:#}")));
            }) {
            Ok(thread) => {
                self.job = Some(Job {
                    result,
                    cancel,
                    thread: Some(thread),
                })
            }
            Err(e) => self.issue = Some(format!("Cannot begin import: {e}")),
        }
    }

    pub fn poll(&mut self) -> bool {
        let Some(job) = &self.job else { return false };
        let Some(result) = job.result.take() else {
            return false;
        };
        let cancelled = job.cancel.load(Ordering::Relaxed);
        self.job = None;
        if cancelled {
            return false;
        }
        match result {
            Ok(review) => {
                if let Review::List(list) = &review {
                    self.selected = vec![false; list.tracks.len()];
                }
                self.review = Some(review);
            }
            Err(e) => self.issue = Some(e),
        }
        true
    }

    pub fn show(&mut self, u: &mut Ui, t: Palette, lib: &mut Library) -> Option<Added> {
        ui::header(u, "Add & import", |_| {});
        if let Some(job) = &self.job {
            ui::panel(u, t, |u| {
                u.horizontal(|u| {
                    u.spinner();
                    if job.cancel.load(Ordering::Relaxed) {
                        u.label("Cancelling…");
                    } else {
                        u.label("Preparing preview…");
                        if u.button("Cancel").clicked() {
                            job.cancel.store(true, Ordering::Relaxed);
                        }
                    }
                });
                u.label(ui::small(
                    t,
                    "You can return to your library while this finishes.",
                ));
            });
            return None;
        }
        if let Some(issue) = &self.issue {
            u.colored_label(t.warning, issue);
        }
        let result = match &self.review {
            None => {
                ScrollArea::vertical()
                    .id_salt("add-form")
                    .show(u, |u| self.form(u, t, lib))
                    .inner
            }
            Some(Review::Redirect(url)) => {
                let target = url.clone();
                ScrollArea::vertical().show(u, |u| ui::panel(u, t, |u| {
                    u.label(ui::section("The server returned a redirect"));
                    u.label("No request has been made to this destination. Review it before fetching.");
                    u.add(Label::new(&target).wrap());
                    u.horizontal(|u| {
                        if u.button("Use this address").clicked() {
                            self.url = target;
                            self.review = None;
                        }
                        if u.button("Back").clicked() { self.review = None; }
                    });
                }));
                None
            }
            Some(Review::List(preview)) => {
                let mut back = false;
                let result = preview_rows(u, t, preview, &mut self.selected, lib, &mut back);
                if back {
                    self.review = None;
                    self.issue = None;
                }
                result
            }
        };
        match result {
            Some(Ok(added)) => {
                *self = Self::default();
                Some(added)
            }
            Some(Err(e)) => {
                self.issue = Some(e.to_string());
                u.ctx().request_repaint();
                None
            }
            None => None,
        }
    }

    fn form(&mut self, u: &mut Ui, t: Palette, lib: &mut Library) -> Option<Result<Added>> {
        let mut result = None;
        ui::panel(u, t, |u| {
            u.horizontal_wrapped(|u| {
                for (mode, name) in [
                    (Mode::Direct, "One URL"),
                    (Mode::Web, "Feed or playlist URL"),
                    (Mode::Paste, "Paste list or XML"),
                ] {
                    if u.selectable_value(&mut self.mode, mode, name).changed() {
                        self.issue = None;
                    }
                }
            });
            u.separator();
            match self.mode {
                Mode::Direct => {
                    u.label("Direct audio or stream address");
                    url_field(u, &mut self.url);
                    u.add(
                        TextEdit::singleline(&mut self.title)
                            .hint_text("Name (optional)")
                            .char_limit(MAX_TITLE)
                            .desired_width(f32::INFINITY),
                    );
                    kind_field(u, &mut self.kind, "Save as");
                    if ui::primary(u, t, "Add to library").clicked() {
                        result = Some(Track::new(self.kind, &self.title, &self.url).and_then(
                            |track| {
                                let count = lib.add(vec![track], false)?;
                                Ok(Added {
                                    count,
                                    kind: self.kind,
                                    queued: false,
                                })
                            },
                        ));
                    }
                }
                Mode::Web => {
                    u.label("RSS, Atom, M3U or PLS address");
                    url_field(u, &mut self.url);
                    kind_field(u, &mut self.kind, "Playlist items");
                    u.label(ui::small(t, "Fetch contacts this address once. You’ll review entries before adding them. Feeds always add episodes."));
                    if ui::primary(u, t, "Fetch preview").clicked() {
                        match address(&self.url) {
                            Ok(url) => self.prepare(u.ctx(), Input::Remote(url)),
                            Err(e) => self.issue = Some(e.to_string()),
                        }
                    }
                }
                Mode::Paste => {
                    ScrollArea::vertical()
                        .id_salt("pasted-source")
                        .max_height(132.)
                        .show(u, |u| {
                            u.add(
                                TextEdit::multiline(&mut self.paste)
                                    .hint_text(
                                        "RSS / Atom XML, M3U, PLS or one web address per line",
                                    )
                                    .desired_rows(4)
                                    .char_limit(PASTE_LIMIT + 1)
                                    .desired_width(f32::INFINITY),
                            );
                        });
                    kind_field(u, &mut self.kind, "Playlist items");
                    if ui::primary(u, t, "Preview pasted text").clicked() {
                        if self.paste.chars().count() > PASTE_LIMIT {
                            self.issue = Some(
                                "Paste limit reached. Choose the file instead (up to 4 MiB)."
                                    .into(),
                            );
                        } else {
                            self.prepare(u.ctx(), Input::Text(self.paste.clone()));
                        }
                    }
                }
            }
            u.label(ui::small(t, "Use only public URLs you trust. Saved links include query strings. Windows may follow playback redirects and load media segments."));
        });
        u.horizontal_wrapped(|u| {
            if u.button("Open file…").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter(
                        "Podcast or playlist",
                        &["xml", "rss", "atom", "m3u", "m3u8", "pls", "txt"],
                    )
                    .pick_file()
            {
                self.file(u.ctx(), path);
            }
            u.label(ui::small(
                t,
                format!(
                    "Or drop a UTF-8 file • 4 MiB max • Lists use {} mode",
                    self.kind.label()
                ),
            ));
        });
        result
    }
}

fn preview_rows(
    u: &mut Ui,
    t: Palette,
    list: &Preview,
    selection: &mut [bool],
    lib: &mut Library,
    back: &mut bool,
) -> Option<Result<Added>> {
    let known: HashSet<_> = lib.tracks.iter().map(|t| t.url.as_str()).collect();
    let existing = |track: &Track| known.contains(track.url.as_str());
    let duplicates = list.tracks.iter().filter(|t| existing(t)).count();
    let count = selection.iter().filter(|s| **s).count();
    let kind = match list.tracks.first()?.kind {
        Kind::Station => "station",
        Kind::Episode => "episode",
    };
    let mut commit = None;
    u.horizontal_wrapped(|u| {
        *back = u.button("Back").clicked();
        u.label(ui::section(format!(
            "Review {} {kind} links",
            list.tracks.len()
        )));
        u.label(ui::small(
            t,
            format!("{} already saved • {} skipped", duplicates, list.skipped),
        ));
    });
    u.label(ui::small(t, "Check each URL before adding it. Hover for the full address. Queued items play after the current item ends."));
    u.horizontal_wrapped(|u| {
        if u.button("All new").clicked() {
            for (flag, track) in selection.iter_mut().zip(&list.tracks) {
                *flag = !existing(track);
            }
        }
        if u.button("None").clicked() {
            selection.fill(false);
        }
        u.add_enabled_ui(count > 0, |u| {
            if ui::primary(u, t, &format!("Add {count}")).clicked() {
                commit = Some(false);
            }
            if u.button("Add + queue").clicked() {
                commit = Some(true);
            }
        });
    });
    ScrollArea::vertical().id_salt("preview-rows").show_rows(
        u,
        62.,
        list.tracks.len(),
        |u, range| {
            for i in range {
                let track = &list.tracks[i];
                let saved = existing(track);
                u.horizontal(|u| {
                    u.add_enabled(!saved, Checkbox::without_text(&mut selection[i]));
                    let name = if saved {
                        format!("Saved  •  {}", track.title)
                    } else {
                        track.title.clone()
                    };
                    let item =
                        ui::item(u, t, &name, &track.url, selection[i]).on_hover_text(&track.url);
                    if item.clicked() && !saved {
                        selection[i] = !selection[i];
                    }
                });
            }
        },
    );
    commit.map(|queued| {
        let tracks: Vec<_> = list
            .tracks
            .iter()
            .zip(selection)
            .filter(|(_, yes)| **yes)
            .map(|(t, _)| t.clone())
            .collect();
        ensure!(!tracks.is_empty(), "Select at least one address.");
        let kind = tracks[0].kind;
        Ok(Added {
            count: lib.add(tracks, queued)?,
            kind,
            queued,
        })
    })
}
