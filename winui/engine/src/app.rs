use anyhow::{Context, Result, anyhow, bail, ensure};
use rusty_radio_engine::{
    import::{self, Input, Review},
    library::{self, Kind, Library, Track},
    player::Player,
    transport::{Action, Command, Packet, Phase, Transport},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs::File,
    io::{ErrorKind, Read},
    path::{Component, Path, PathBuf, Prefix},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct Engine {
    session: Option<File>,
    library: Library,
    saved: Option<Library>,
    temporary: Option<String>,
    save_error: Option<String>,
    player: Player,
    transport: Transport,
    approved: Vec<String>,
    last_checkpoint: Option<Instant>,
    review: Vec<Track>,
    ticket: u64,
    fetch: Option<Fetch>,
}

struct Fetch {
    cancel: Arc<AtomicBool>,
    worker: JoinHandle<Result<Review>>,
}

impl Drop for Engine {
    fn drop(&mut self) {
        if let Some(fetch) = self.fetch.take() {
            fetch.cancel.store(true, Ordering::Release);
            let _ = fetch.worker.join();
        }
    }
}

#[derive(Deserialize)]
struct Entry {
    title: String,
    url: String,
    kind: Kind,
}

fn lock_session(path: &Path) -> Result<File> {
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    file.try_lock()
        .context("Another Radio preview is open. Use its window or close it first.")?;
    Ok(file)
}

fn read_library(path: &Path) -> Result<Library> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Library::default()),
        Err(e) => return Err(e.into()),
    };
    const LIMIT: u64 = 96 * 1024 * 1024;
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= LIMIT, "Library exceeds 96 MiB.");
    Library::decode(&bytes)
        .context("Cannot read the local Radio library. The file has not been replaced.")
}

fn local_drive(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
    matches!(
        unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(root.as_ptr()) },
        2 | 3 | 5 | 6
    )
}

fn playlist_file(request: &Value) -> Result<Input> {
    let input = if let Some(paths) = request.get("paths") {
        let [path] = paths
            .as_array()
            .context("Choose a feed or playlist.")?
            .as_slice()
        else {
            bail!("Review one local feed or playlist at a time.");
        };
        path
    } else {
        &request["source"]
    };
    let path = PathBuf::from(input.as_str().context("Choose a local document.")?);
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    ensure!(
        ["rss", "atom", "xml", "m3u", "m3u8", "pls", "txt"]
            .iter()
            .any(|e| ext.eq_ignore_ascii_case(e)),
        "Choose a playlist, feed or text file."
    );
    ensure!(
        crate::store::local(&path)
            && !path.components().any(|c| c == Component::ParentDir)
            && local_drive(&path)
            && local_drive(&path.canonicalize()?),
        "Choose a file on a local drive."
    );
    let metadata = path.symlink_metadata()?;
    ensure!(
        metadata.is_file() && metadata.len() <= import::MAX_BYTES as u64,
        "Choose a UTF-8 playlist or feed file up to 4 MiB."
    );
    Ok(Input::File(path))
}

fn target(request: &Value) -> Result<&str> {
    request["target"]
        .as_str()
        .context("Select a station or episode.")
}

fn consent(request: &Value) -> Result<()> {
    ensure!(
        request["consent"] == true,
        "Review the address and confirm this action."
    );
    Ok(())
}

fn change(library: &mut Library, op: &str, request: &Value) -> Result<()> {
    match op {
        "add" | "edit" => {
            let entry: Entry = serde_json::from_value(request["entry"].clone())?;
            if op == "add" {
                library.add(
                    vec![Track::new(entry.kind, &entry.title, &entry.url)?],
                    false,
                )?;
            } else {
                let url = target(request)?;
                let original = library.track(url).context("Entry no longer available.")?;
                if original.kind != entry.kind || library::address(&entry.url)?.as_str() != url {
                    consent(request)?;
                }
                library.edit(url, &entry.title, &entry.url, entry.kind)?;
            }
        }
        "remove" => {
            consent(request)?;
            library.remove(target(request)?);
        }
        "favorite" => {
            let url = target(request)?;
            let item = library
                .tracks
                .iter_mut()
                .find(|t| t.url == url)
                .context("Entry no longer available.")?;
            item.favorite = !item.favorite;
        }
        "enqueue" => {
            let url = target(request)?;
            ensure!(library.track(url).is_some(), "Entry no longer available.");
            ensure!(
                !library.queue.iter().any(|q| q == url),
                "Already in the queue."
            );
            library.enqueue(url);
        }
        "up" | "down" | "dequeue" => {
            let url = target(request)?;
            let index = library
                .queue
                .iter()
                .position(|q| q == url)
                .context("Item is not in the queue.")?;
            match op {
                "up" if index > 0 => library.queue.swap(index, index - 1),
                "down" if index + 1 < library.queue.len() => library.queue.swap(index, index + 1),
                "dequeue" => {
                    library.queue.remove(index);
                }
                _ => bail!("This item cannot move any further."),
            }
        }
        "clear" => {
            consent(request)?;
            library.queue.clear();
        }
        "volume" => {
            let level: u8 = serde_json::from_value(request["volume"].clone())?;
            ensure!(level <= 100, "Volume must be 0–100%.");
            library.volume = level;
            library.muted = request["muted"].as_bool().context("Choose a mute state.")?;
        }
        _ => bail!("Unknown library command."),
    }
    Ok(())
}

fn playback_changed(before: &Library, after: &Library) -> bool {
    let Some(previous) = before.current() else {
        return false;
    };
    after
        .current()
        .is_none_or(|next| previous.url != next.url || previous.kind != next.kind)
}

impl Engine {
    fn save(&mut self, next: Library) -> Result<()> {
        let saved = self.saved.as_ref().context("Load the library first.")?;
        if self.temporary.is_none() && *saved != next {
            let path = crate::data_dir()?.join("library.json");
            ensure!(
                read_library(&path)? == *saved,
                "The library was changed in another window. Restart Radio to reload it."
            );
            crate::store::save(&path, serde_json::to_vec(&next)?)?;
            self.saved = Some(next.clone());
        }
        self.library = next;
        self.save_error = None;
        self.last_checkpoint = Some(Instant::now());
        Ok(())
    }

    fn recover(&mut self, request: &Value) -> Result<Value> {
        consent(request)?;
        ensure!(self.temporary.is_some(), "This library is not temporary.");
        let path = crate::data_dir()?.join("library.json");
        if path.try_exists()? {
            let metadata = path.symlink_metadata()?;
            ensure!(
                metadata.is_file() && read_library(&path).is_err(),
                "The original library changed. It will not be replaced."
            );
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_millis();
            let backup = path.with_file_name(format!("library.unreadable-{stamp}.json"));
            std::fs::hard_link(&path, &backup)
                .context("Could not preserve the original. No changes made.")?;
            ensure!(
                read_library(&path).is_err(),
                "The original library changed. Restart Radio."
            );
        }
        crate::store::save(&path, serde_json::to_vec(&self.library)?)?;
        self.saved = Some(self.library.clone());
        self.temporary = None;
        self.save_error = None;
        Ok(self.state(true))
    }

    fn state(&self, full: bool) -> Value {
        let status = &self.transport.status;
        let phase = status.phase;
        json!({
            "library": full.then_some(&self.library),
            "phase": phase.label(), "active": phase.active(), "button": phase.button(),
            "waiting": matches!(phase, Phase::Connecting | Phase::Buffering),
            "position": status.position, "duration": status.duration,
            "seekable": status.seekable, "message": status.message,
            "temporary":self.temporary,"saveError":self.save_error,
            "unsaved":self.saved.as_ref().is_some_and(|saved| saved != &self.library),
            "remaining":self.approved.len(),
            "target": self.library.last,
            "title": self.library.current().map(|t| t.title.as_str())
        })
    }

    fn preview(&mut self, review: Review) -> Value {
        self.ticket += 1;
        self.review.clear();
        match review {
            Review::Redirect(url) => json!({"pending":false, "redirect":url}),
            Review::List(list) => {
                let existing: HashSet<_> = self.library.tracks.iter().map(|t| &t.url).collect();
                let (new, saved): (Vec<_>, Vec<_>) = list
                    .tracks
                    .into_iter()
                    .partition(|t| !existing.contains(&t.url));
                self.review = new;
                json!({"pending":false, "ticket":self.ticket, "tracks":self.review,
                    "existing":saved.len(), "savedTracks":saved, "skipped":list.skipped})
            }
        }
    }

    fn start_preview(&mut self, request: &Value) -> Result<Value> {
        ensure!(
            self.fetch.is_none(),
            "Wait for the current import or cancel it."
        );
        let kind: Kind = serde_json::from_value(request["kind"].clone())?;
        let source = || {
            request["source"]
                .as_str()
                .context("Choose a playlist or feed.")
        };
        let input = match request["mode"].as_str() {
            Some("paste") => {
                let source = source()?;
                ensure!(
                    source.chars().count() <= 65_536,
                    "Paste up to 65,536 characters."
                );
                Input::Text(source.to_owned())
            }
            Some("file") => playlist_file(request)?,
            Some("web") => {
                consent(request)?;
                Input::Remote(library::address(source()?)?)
            }
            _ => bail!("Choose an import method."),
        };
        if matches!(input, Input::Remote(_)) {
            let cancel = Arc::new(AtomicBool::new(false));
            let flag = cancel.clone();
            let worker = thread::Builder::new()
                .name("Radio feed".into())
                .spawn(move || import::prepare(input, kind, &flag))?;
            self.fetch = Some(Fetch { cancel, worker });
            return Ok(json!({"pending":true}));
        }
        Ok(self.preview(import::prepare(input, kind, &AtomicBool::new(false))?))
    }

    fn poll_import(&mut self) -> Result<Value> {
        let task = self.fetch.as_ref().context("No import in progress.")?;
        if !task.worker.is_finished() {
            return Ok(json!({"pending":true}));
        }
        let task = self.fetch.take().context("Import has finished.")?;
        let result = task
            .worker
            .join()
            .map_err(|_| anyhow!("Import was interrupted."))?;
        if task.cancel.load(Ordering::Acquire) {
            return Ok(json!({"pending":false, "cancelled":true}));
        }
        Ok(self.preview(result?))
    }

    fn imported(&self, request: &Value) -> Result<Library> {
        ensure!(
            request["ticket"] == self.ticket,
            "Preview the document again."
        );
        let indices: Vec<usize> = serde_json::from_value(request["indices"].clone())?;
        ensure!(
            !indices.is_empty()
                && indices.len() <= self.review.len()
                && indices.windows(2).all(|pair| pair[0] < pair[1]),
            "Select entries from this preview."
        );
        let count = indices.len();
        let tracks = indices
            .into_iter()
            .map(|i| self.review.get(i).cloned().context("Preview changed."))
            .collect::<Result<Vec<_>>>()?;
        let mut next = self.library.clone();
        ensure!(
            next.add(tracks, request["queue"] == true)? == count,
            "The library changed. Preview this document again before adding entries."
        );
        Ok(next)
    }

    fn receive(&mut self, packet: Packet) -> Option<Command> {
        // The original transport advances on natural completion. Only the items
        // actually reviewed at Play time may make another connection.
        let blocked = self.approved.is_empty() || !self.library.queue.starts_with(&self.approved);
        let held = blocked.then(|| std::mem::take(&mut self.library.queue));
        let command = self.transport.receive(&mut self.library, packet);
        if let Some(queue) = held {
            self.library.queue = queue;
        }
        if let Some(Command::Open { .. }) = &command {
            self.approved.remove(0);
        } else if !self.transport.status.phase.active() {
            self.approved.clear();
        }
        command
    }

    fn send(&mut self, command: Command) {
        if let Err(e) = self.player.send(command) {
            self.transport.fail(e.to_string());
        }
    }

    fn tick(&mut self) -> Result<Value> {
        let mut full = false;
        if let Some(packet) = self.player.take() {
            let previous = self.library.last.clone();
            if let Some(command) = self.receive(packet) {
                self.send(command);
            }
            full = previous != self.library.last || !self.transport.status.phase.active();
            let checkpoint = full
                || self.transport.status.phase == Phase::Paused
                || self
                    .last_checkpoint
                    .is_none_or(|at| at.elapsed() >= Duration::from_secs(10));
            if checkpoint && let Err(error) = self.save(self.library.clone()) {
                self.save_error = Some(error.to_string());
                self.last_checkpoint = Some(Instant::now());
            }
        }
        Ok(self.state(full))
    }

    fn playback(&mut self, op: &str, request: &Value) -> Result<Value> {
        let action = match op {
            "play" => {
                consent(request)?;
                let url = target(request)?;
                ensure!(
                    self.library.track(url).is_some(),
                    "Select an entry from your library."
                );
                let approved: Vec<String> = serde_json::from_value(request["approved"].clone())?;
                ensure!(
                    approved.is_empty() || approved == self.library.queue,
                    "The queue changed. Review it again before playback."
                );
                self.approved = approved.into_iter().filter(|item| item != url).collect();
                Action::Play(url.into())
            }
            "stop" => {
                self.approved.clear();
                Action::Stop
            }
            "toggle" | "seek" => {
                ensure!(
                    self.library.last.as_deref() == Some(target(request)?)
                        && matches!(self.transport.status.phase, Phase::Playing | Phase::Paused),
                    "Playback changed. Review the current item first."
                );
                if op == "seek" {
                    Action::Seek(
                        request["seconds"]
                            .as_u64()
                            .context("Choose a playback time.")?,
                    )
                } else {
                    Action::Toggle
                }
            }
            _ => bail!("Unknown player action."),
        };
        let mut next = self.library.clone();
        let command = self
            .transport
            .request(&mut next, action)
            .context("Action unavailable on this source.")?;
        if matches!(command, Command::Stop) {
            self.approved.clear();
            self.send(command);
            if let Err(error) = self.save(next) {
                self.save_error = Some(error.to_string());
            }
        } else {
            if let Err(e) = self.save(next) {
                self.approved.clear();
                self.send(Command::Stop);
                self.transport.fail("Could not save playback state.".into());
                self.save_error = Some(e.to_string());
                return Ok(self.state(true));
            }
            self.send(command);
        }
        Ok(self.state(true))
    }

    pub fn handle(&mut self, request: &Value) -> Result<Value> {
        let op = request["op"].as_str().context("Choose a Radio command.")?;
        match op {
            "library" => {
                if self.saved.is_none() {
                    let directory = crate::data_dir()?;
                    self.session = Some(lock_session(&directory.join("session.lock"))?);
                    match read_library(&directory.join("library.json")) {
                        Ok(library) => self.library = library,
                        Err(error) => self.temporary = Some(error.to_string()),
                    }
                    self.saved = Some(self.library.clone());
                }
                return Ok(self.state(true));
            }
            "preview" => return self.start_preview(request),
            "pollImport" => return self.poll_import(),
            "cancelImport" => {
                if let Some(task) = &self.fetch {
                    task.cancel.store(true, Ordering::Release);
                }
                return Ok(json!(true));
            }
            _ => ensure!(self.saved.is_some(), "Load the library first."),
        }
        match op {
            "tick" => self.tick(),
            "recover" => self.recover(request),
            "retrySave" => {
                self.save(self.library.clone())?;
                Ok(self.state(true))
            }
            "stopAuto" => {
                self.approved.clear();
                Ok(self.state(false))
            }
            "play" | "stop" | "toggle" | "seek" => self.playback(op, request),
            "import" => {
                let next = self.imported(request)?;
                self.save(next)?;
                self.review.clear();
                Ok(self.state(true))
            }
            _ => {
                let mut next = self.library.clone();
                change(&mut next, op, request)?;
                let stop = playback_changed(&self.library, &next);
                self.save(next)?;
                if stop {
                    self.approved.clear();
                    if let Some(command) = self.transport.request(&mut self.library, Action::Stop) {
                        self.send(command);
                    }
                }
                if !self.library.queue.starts_with(&self.approved) {
                    self.approved.clear();
                }
                if op == "volume" {
                    self.send(Command::Volume(self.library.level()));
                }
                Ok(self.state(true))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusty_radio_engine::transport::Event;

    #[test]
    fn valid_handoff_creates_a_review_without_adding_or_playing() -> Result<()> {
        use std::io::Write;
        let path =
            std::env::current_dir()?.join(format!("radio-review-{}.m3u", std::process::id()));
        let mut file = File::create_new(&path)?;
        let mut radio = Engine::default();
        let result = (|| -> Result<Value> {
            writeln!(file, "#EXTM3U\n#EXTINF:-1,Test\nhttps://music.invalid/live")?;
            drop(file);
            radio.start_preview(&json!({"mode":"file","paths":[path],"kind":"Station"}))
        })();
        std::fs::remove_file(path)?;
        assert_eq!(result?["tracks"][0]["title"], "Test");
        assert!(radio.library.tracks.is_empty() && radio.fetch.is_none());
        assert_eq!(radio.transport.status.phase, Phase::Stopped);
        Ok(())
    }

    #[test]
    fn reviewed_import_adds_only_selected_new_entries_in_order() -> Result<()> {
        let mut radio = Engine::default();
        radio.library.add(
            vec![Track::new(
                Kind::Station,
                "Original",
                "https://music.invalid/one",
            )?],
            false,
        )?;
        let result = radio.start_preview(&json!({
            "mode":"paste","kind":"Episode",
            "source":"https://music.invalid/one\nhttps://music.invalid/two\nhttps://music.invalid/three\nfile:///bad"
        }))?;
        assert_eq!(result["existing"], 1);
        assert_eq!(result["savedTracks"][0]["url"], "https://music.invalid/one");
        assert_eq!(result["skipped"], 1);
        let updated =
            radio.imported(&json!({"ticket":result["ticket"],"indices":[1],"queue":true}))?;
        assert_eq!(updated.queue, ["https://music.invalid/three"]);
        assert_eq!(updated.tracks[0].title, "Original");
        assert!(radio.imported(&json!({"ticket":0,"indices":[0]})).is_err());
        for indices in [json!([0, 0]), json!([1, 0])] {
            assert!(
                radio
                    .imported(&json!({"ticket":result["ticket"],"indices":indices}))
                    .is_err()
            );
        }
        radio.library = updated;
        assert!(
            radio
                .imported(&json!({"ticket":result["ticket"],"indices":[0,1]}))
                .is_err()
        );
        assert_eq!(radio.library.tracks.len(), 2);
        assert!(!radio.transport.status.phase.active());
        Ok(())
    }

    #[test]
    fn active_renames_keep_playback_but_confirmed_replacements_stop_it() -> Result<()> {
        let url = "https://music.invalid/original";
        let mut radio = Engine::default();
        radio
            .library
            .add(vec![Track::new(Kind::Episode, "Title", url)?], true)?;
        radio.saved = Some(radio.library.clone());
        radio.temporary = Some("synthetic".into());
        radio.transport.request(&mut radio.library, Action::Next);
        radio.library.set_resume(37);
        let mut edit = json!({"op":"edit","target":url,"entry":{"kind":"Episode","url":url,"title":"New name"}});
        assert_eq!(radio.handle(&edit)?["active"], true);
        assert_eq!(radio.library.current().unwrap().resume, 37);
        edit["entry"]["kind"] = json!("Station");
        assert!(radio.handle(&edit).is_err());
        assert_eq!(radio.library.current().unwrap().kind, Kind::Episode);
        assert!(radio.transport.status.phase.active());
        edit["consent"] = json!(true);
        assert_eq!(radio.handle(&edit)?["active"], false);
        assert_eq!(radio.library.current().unwrap().resume, 0);
        Ok(())
    }

    #[test]
    fn consent_is_required_for_both_web_paths() {
        let mut radio = Engine::default();
        let request = json!({"mode":"web","source":"https://feed.invalid/test","kind":"Station"});
        assert!(radio.start_preview(&request).is_err());
        assert!(radio.playback("play", &request).is_err());
        assert!(radio.fetch.is_none());
    }

    #[test]
    fn invalid_handoff_keeps_the_previous_import_review() -> Result<()> {
        let mut radio = Engine::default();
        let preview = radio.start_preview(&json!({
            "mode":"paste", "source":"https://music.invalid/station", "kind":"Station"
        }))?;
        for paths in [
            json!([]),
            json!([r"C:\one.rss", r"C:\two.pls"]),
            json!([r"C:\file.exe"]),
            json!([r"\\remote\file.xml"]),
            json!([r"C:\file.txt:part.txt"]),
        ] {
            assert!(
                radio
                    .start_preview(&json!({"mode":"file","paths":paths, "kind":"Station"}))
                    .is_err()
            );
        }
        assert_eq!(
            radio
                .imported(&json!({"ticket":preview["ticket"],"indices":[0]}))?
                .tracks
                .len(),
            1
        );
        assert!(radio.fetch.is_none() && radio.library.tracks.is_empty());
        Ok(())
    }

    #[test]
    fn playback_approval_cannot_be_reordered_or_extended() -> Result<()> {
        let mut radio = Engine::default();
        let rows = ["one", "two", "three"].map(|name| {
            Track::new(
                Kind::Episode,
                name,
                &format!("https://music.invalid/{name}"),
            )
            .unwrap()
        });
        radio.library.add(rows.into(), true)?;
        let Some(Command::Open { id, .. }) =
            radio.transport.request(&mut radio.library, Action::Next)
        else {
            bail!("expected simulated start")
        };
        radio.approved = radio.library.queue.clone();
        radio.library.queue.swap(0, 1);
        assert!(
            radio
                .receive(Packet {
                    id,
                    event: Event::Ended
                })
                .is_none()
        );
        assert!(radio.approved.is_empty());
        assert_eq!(radio.library.queue.len(), 2);
        Ok(())
    }

    #[test]
    fn natural_end_does_not_connect_to_unreviewed_queue_entries() -> Result<()> {
        let mut radio = Engine::default();
        let first = Track::new(Kind::Episode, "One", "https://example.invalid/a")?;
        let second = Track::new(Kind::Episode, "Two", "https://example.invalid/b")?;
        radio.library.add(vec![first, second], true)?;
        let Some(Command::Open { id, .. }) =
            radio.transport.request(&mut radio.library, Action::Next)
        else {
            bail!("expected simulated open");
        };
        assert!(
            radio
                .receive(Packet {
                    id,
                    event: Event::Ended
                })
                .is_none()
        );
        assert_eq!(radio.library.queue, ["https://example.invalid/b"]);
        assert_eq!(radio.transport.status.phase, Phase::Stopped);
        Ok(())
    }
}
