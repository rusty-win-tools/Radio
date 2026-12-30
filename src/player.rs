use crate::{
    library::address,
    transport::{Command, Event, Packet, Phase, Reading},
};
use anyhow::{Context, Result, ensure};
use pulse_ui::{Latest, egui};
use std::{
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};
use windows::{
    Foundation::{TimeSpan, TypedEventHandler, Uri},
    Media::{
        Core::MediaSource,
        Playback::{
            MediaPlaybackSession, MediaPlaybackState, MediaPlayer, MediaPlayerError,
            MediaPlayerFailedEventArgs,
        },
    },
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::{HSTRING, IInspectable},
};

pub struct Player {
    sender: Option<mpsc::Sender<Command>>,
    worker: Option<thread::JoinHandle<()>>,
    updates: Arc<Latest<Packet>>,
}

impl Player {
    pub fn new(ctx: &egui::Context) -> Self {
        Self {
            sender: None,
            worker: None,
            updates: Latest::new(ctx),
        }
    }

    pub fn take(&self) -> Option<Packet> {
        self.updates.take()
    }

    pub fn send(&mut self, command: Command) -> Result<()> {
        if self.sender.is_none() {
            if !matches!(command, Command::Open { .. }) {
                return Ok(());
            }
            let (tx, rx) = mpsc::channel();
            let updates = self.updates.clone();
            self.worker = Some(
                thread::Builder::new()
                    .name("Radio playback".into())
                    .spawn(move || run(rx, updates))?,
            );
            self.sender = Some(tx);
        }
        if self
            .sender
            .as_ref()
            .is_some_and(|tx| tx.send(command).is_err())
        {
            self.sender = None;
            anyhow::bail!("The playback worker stopped. Retry to reconnect.");
        }
        Ok(())
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn run(commands: mpsc::Receiver<Command>, updates: Arc<Latest<Packet>>) {
    let init = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let mut active: Option<Stream> = None;
    let mut id = 0;
    loop {
        let cmd = if active.is_some() {
            match commands.recv_timeout(Duration::from_millis(120)) {
                Ok(cmd) => Some(cmd),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            let Ok(cmd) = commands.recv() else { break };
            Some(cmd)
        };
        let response = match cmd {
            Some(Command::Open {
                id: generation,
                url,
                resume,
                volume,
            }) => {
                id = generation;
                active.take();
                if let Err(e) = &init {
                    updates.post(Packet {
                        id,
                        event: Event::Failed(format!("Cannot initialize Windows media: {e}")),
                    });
                    continue;
                }
                Stream::open(&url, resume, volume).map(|stream| {
                    active = Some(stream);
                    None
                })
            }
            Some(Command::Stop) => {
                active.take();
                continue;
            }
            cmd => {
                let Some(stream) = active.as_mut() else {
                    continue;
                };
                stream.advance(cmd)
            }
        };
        let event = match response {
            Ok(None) => continue,
            Ok(Some(event)) => event,
            Err(e) => Event::Failed(format!("{e:#}")),
        };
        if !matches!(event, Event::Update(_)) {
            active.take();
        }
        updates.post(Packet { id, event });
    }
    drop(active);
    if init.is_ok() {
        unsafe { RoUninitialize() };
    }
}

enum Signal {
    Failed(String),
    Ended,
    Seeked,
}

struct Stream {
    player: MediaPlayer,
    source: MediaSource,
    signals: mpsc::Receiver<Signal>,
    resume: u64,
    seeking: Option<Instant>,
    last_ready: Instant,
    message: Option<String>,
    previous: Reading,
}

impl Stream {
    fn open(url: &str, resume: u64, volume: u8) -> Result<Self> {
        let url = address(url)?;
        let uri =
            Uri::CreateUri(&HSTRING::from(url.as_str())).context("Windows rejected this URL.")?;
        let (tx, signals) = mpsc::channel();
        let stream = Self {
            player: MediaPlayer::new().context(
                "Windows media playback is unavailable. Check the Media Feature Pack on Windows N.",
            )?,
            source: MediaSource::CreateFromUri(&uri)
                .context("Windows could not open this source. Check the audio URL.")?,
            signals,
            resume,
            seeking: None,
            last_ready: Instant::now(),
            message: None,
            previous: Reading::default(),
        };
        let player = &stream.player;
        player.SetAutoPlay(false)?;
        player.SetVolume(f64::from(volume) / 100.)?;
        player.SetIsMuted(resume > 0)?;
        let ended = tx.clone();
        player.MediaEnded(&TypedEventHandler::<MediaPlayer, IInspectable>::new(
            move |_, _| {
                let _ = ended.send(Signal::Ended);
                Ok(())
            },
        ))?;
        let failed = tx.clone();
        player.MediaFailed(&TypedEventHandler::<MediaPlayer, MediaPlayerFailedEventArgs>::new(move |_, args| {
            let reason = match args.as_ref().and_then(|e| e.Error().ok()) {
                Some(MediaPlayerError::NetworkError) => "Connection failed. Check the address and network, then retry.",
                Some(MediaPlayerError::DecodingError | MediaPlayerError::SourceNotSupported) => "Unsupported audio or invalid source. Use a direct audio URL or import the playlist.",
                _ => "Playback failed. Check Windows sound output and the source, then retry.",
            };
            let code = args.as_ref().and_then(|e| e.ExtendedErrorCode().ok())
                .map(|hr| format!(" (0x{:08X})", hr.0)).unwrap_or_default();
            let _ = failed.send(Signal::Failed(format!("{reason}{code}")));
            Ok(())
        }))?;
        player.SetSource(&stream.source)?;
        if resume > 0 {
            player
                .PlaybackSession()?
                .SeekCompleted(
                    &TypedEventHandler::<MediaPlaybackSession, IInspectable>::new(move |_, _| {
                        let _ = tx.send(Signal::Seeked);
                        Ok(())
                    }),
                )?;
        }
        player
            .Play()
            .context("Check the stream format, Windows sound output and network.")?;
        Ok(stream)
    }

    fn advance(&mut self, command: Option<Command>) -> Result<Option<Event>> {
        for signal in self.signals.try_iter() {
            match signal {
                Signal::Failed(reason) => return Ok(Some(Event::Failed(reason))),
                Signal::Ended => return Ok(Some(Event::Ended)),
                Signal::Seeked if self.seeking.take().is_some() => self.player.SetIsMuted(false)?,
                Signal::Seeked => {}
            }
        }
        let session = self.player.PlaybackSession()?;
        match command {
            Some(Command::Pause) => self.player.Pause()?,
            Some(Command::Resume) => self.player.Play()?,
            Some(Command::Volume(level)) => self.player.SetVolume(f64::from(level) / 100.)?,
            Some(Command::Seek(seconds)) => {
                self.message = session
                    .SetPosition(span(seconds))
                    .err()
                    .map(|_| "Windows could not seek in this source.".into());
            }
            _ => {}
        }
        let mut phase = match session.PlaybackState()? {
            MediaPlaybackState::Playing => Phase::Playing,
            MediaPlaybackState::Paused => Phase::Paused,
            MediaPlaybackState::Buffering => Phase::Buffering,
            _ => Phase::Connecting,
        };
        if matches!(phase, Phase::Playing | Phase::Paused) {
            self.last_ready = Instant::now();
        }
        ensure!(
            self.last_ready.elapsed() < Duration::from_secs(45),
            "Connection timed out. Check the stream address or retry."
        );
        let duration = session.NaturalDuration().map(seconds).unwrap_or(0);
        let duration = if duration > 365 * 86400 { 0 } else { duration };
        let position = session
            .Position()
            .map(seconds)
            .unwrap_or(self.previous.position);
        let seekable = duration > 0 && session.CanSeek().unwrap_or(false);
        if self.resume != 0 && phase == Phase::Playing {
            let saved = std::mem::take(&mut self.resume);
            if seekable && saved < duration && session.SetPosition(span(saved)).is_ok() {
                self.seeking = Some(Instant::now());
            } else {
                self.message = Some(
                    "This episode cannot resume at the saved position. Playing from the beginning."
                        .into(),
                );
                self.player.SetIsMuted(false)?;
            }
        }
        // Never play the beginning aloud while the initial resume seek is pending.
        if let Some(start) = self.seeking {
            if start.elapsed() > Duration::from_secs(4) {
                self.seeking = None;
                self.player.SetIsMuted(false)?;
                self.message =
                    Some("Windows did not confirm the resume point. Check the timeline.".into());
            } else {
                phase = Phase::Buffering;
            }
        }
        let reading = Reading {
            phase,
            position,
            duration,
            can_pause: session.CanPause().unwrap_or(false),
            seekable: seekable && matches!(phase, Phase::Playing | Phase::Paused),
            message: self.message.clone(),
        };
        if reading == self.previous {
            return Ok(None);
        }
        self.previous = reading.clone();
        Ok(Some(Event::Update(reading)))
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.player.Close();
        let _ = self.source.Close();
    }
}

fn seconds(span: TimeSpan) -> u64 {
    span.Duration.max(0) as u64 / 10_000_000
}

fn span(seconds: u64) -> TimeSpan {
    TimeSpan {
        Duration: (seconds * 10_000_000) as i64,
    }
}
