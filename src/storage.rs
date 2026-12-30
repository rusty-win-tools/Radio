use crate::library::Library;
use anyhow::{Result, ensure};
use pulse_ui::{Latest, egui};
use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
};

pub enum Change {
    Loaded(Result<Library, String>),
    Saved(Result<(), String>),
}

pub struct Storage {
    updates: Arc<Latest<Change>>,
    sender: Option<mpsc::Sender<Library>>,
    worker: Option<thread::JoinHandle<()>>,
}

fn read(path: &Path) -> Result<Library> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Library::default()),
        Err(e) => return Err(e.into()),
    };
    const LIMIT: u64 = 96 * 1024 * 1024;
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= LIMIT, "Library file is too large.");
    Library::decode(&bytes)
}

fn write(path: &Path, library: &Library) -> Result<()> {
    pulse_ui::save(path, serde_json::to_vec(library)?)?;
    Ok(())
}

impl Storage {
    pub fn new(ctx: &egui::Context, path: PathBuf) -> Self {
        let updates = Latest::new(ctx);
        let notify = updates.clone();
        let (tx, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("Radio library".into())
            .spawn(move || {
                notify.post(Change::Loaded(read(&path).map_err(|e| e.to_string())));
                while let Ok(first) = rx.recv() {
                    let newest = rx.try_iter().last().unwrap_or(first);
                    notify.post(Change::Saved(
                        write(&path, &newest).map_err(|e| e.to_string()),
                    ));
                }
            })
            .map_err(|e| updates.post(Change::Loaded(Err(e.to_string()))))
            .ok();
        Self {
            updates,
            sender: Some(tx),
            worker,
        }
    }

    pub fn take(&self) -> Option<Change> {
        self.updates.take()
    }

    pub fn save(&self, library: &Library) -> Result<()> {
        ensure!(
            self.sender
                .as_ref()
                .is_some_and(|s| s.send(library.clone()).is_ok()),
            "The library writer is not available."
        );
        Ok(())
    }
}

impl Drop for Storage {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
