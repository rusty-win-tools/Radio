use crate::library::Library;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Stopped,
    Connecting,
    Buffering,
    Playing,
    Paused,
    Disconnected,
    Failed,
}

impl Phase {
    pub fn active(self) -> bool {
        matches!(
            self,
            Self::Connecting | Self::Buffering | Self::Playing | Self::Paused
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Stopped => "Stopped",
            Self::Connecting => "Connecting",
            Self::Buffering => "Buffering",
            Self::Playing => "Playing",
            Self::Paused => "Paused",
            Self::Disconnected => "Paused • disconnected",
            Self::Failed => "Unavailable",
        }
    }

    pub fn button(self) -> &'static str {
        match self {
            Self::Playing => "Pause",
            Self::Paused => "Resume",
            Self::Disconnected => "Reconnect",
            Self::Failed => "Retry",
            _ => "Play",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    pub phase: Phase,
    pub position: u64,
    pub duration: u64,
    pub seekable: bool,
    pub can_pause: bool,
    pub message: Option<String>,
}

pub enum Action {
    Play(String),
    Next,
    Toggle,
    Stop,
    Seek(u64),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Open {
        id: u64,
        url: String,
        resume: u64,
        volume: u8,
    },
    Pause,
    Resume,
    Stop,
    Seek(u64),
    Volume(u8),
}

pub enum Event {
    Update(Reading),
    Ended,
    Failed(String),
}

pub struct Packet {
    pub id: u64,
    pub event: Event,
}

#[derive(Default)]
pub struct Transport {
    id: u64,
    pub status: Reading,
}

impl Transport {
    fn reset(&mut self, phase: Phase) {
        // Retiring an open also invalidates late completion events from its callbacks.
        self.id = self.id.wrapping_add(1);
        self.status = Reading {
            phase,
            ..Default::default()
        };
    }

    pub fn fail(&mut self, message: String) {
        self.reset(Phase::Failed);
        self.status.message = Some(message);
    }

    pub fn request(&mut self, lib: &mut Library, action: Action) -> Option<Command> {
        let url = match action {
            Action::Play(url) => url,
            Action::Next => lib.queue.first()?.clone(),
            Action::Toggle => match self.status.phase {
                Phase::Playing if self.status.can_pause => return Some(Command::Pause),
                Phase::Playing => {
                    self.reset(Phase::Disconnected);
                    self.status.message = Some(
                        "This source cannot pause in place. Reconnect to listen again.".into(),
                    );
                    return Some(Command::Stop);
                }
                Phase::Paused => return Some(Command::Resume),
                Phase::Connecting | Phase::Buffering => return None,
                _ => lib.last.as_ref().or_else(|| lib.queue.first())?.clone(),
            },
            Action::Stop => {
                self.reset(Phase::Stopped);
                return Some(Command::Stop);
            }
            Action::Seek(position) => {
                let status = &self.status;
                if !status.seekable || status.duration == 0 {
                    return None;
                }
                return Some(Command::Seek(position.min(status.duration - 1)));
            }
        };
        let resume = lib.track(&url)?.resume;
        self.reset(Phase::Connecting);
        lib.queue.retain(|queued| *queued != url);
        lib.last = Some(url.clone());
        Some(Command::Open {
            id: self.id,
            url,
            resume,
            volume: lib.level(),
        })
    }

    pub fn receive(&mut self, lib: &mut Library, packet: Packet) -> Option<Command> {
        if packet.id != self.id || !self.status.phase.active() {
            return None;
        }
        match packet.event {
            Event::Update(reading) => {
                if reading.seekable
                    && matches!(reading.phase, Phase::Playing | Phase::Paused)
                    && (reading.position != 0 || self.status.position > 0)
                {
                    lib.set_resume(reading.position);
                }
                self.status = reading;
            }
            Event::Failed(message) => self.fail(message),
            Event::Ended => {
                lib.set_resume(0);
                self.reset(Phase::Stopped);
                return self.request(lib, Action::Next);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{Kind, Track};

    fn queued() -> (Library, Transport) {
        let mut library = Library {
            muted: true,
            ..Default::default()
        };
        let items = [
            (Kind::Episode, "One", "https://feed.invalid/1"),
            (Kind::Station, "Two", "https://radio.invalid/stream"),
        ]
        .map(|(kind, title, url)| Track::new(kind, title, url).unwrap());
        library.add(items.into(), true).unwrap();
        (library, Transport::default())
    }

    fn playing(seconds: u64) -> Event {
        Event::Update(Reading {
            phase: Phase::Playing,
            position: seconds,
            duration: 150,
            seekable: true,
            can_pause: true,
            message: None,
        })
    }

    #[test]
    fn stop_preserves_position_and_ignores_stale_completion() {
        let (mut lib, mut transport) = queued();
        let start = transport.request(&mut lib, Action::Next);
        assert!(matches!(start, Some(Command::Open { volume: 0, .. })));
        let id = transport.id;
        transport.receive(
            &mut lib,
            Packet {
                id,
                event: playing(55),
            },
        );
        assert_eq!(
            transport.request(&mut lib, Action::Seek(300)),
            Some(Command::Seek(149))
        );
        assert_eq!(
            transport.request(&mut lib, Action::Toggle),
            Some(Command::Pause)
        );
        assert_eq!(
            transport.request(&mut lib, Action::Stop),
            Some(Command::Stop)
        );
        assert!(
            transport
                .receive(
                    &mut lib,
                    Packet {
                        id,
                        event: Event::Ended
                    }
                )
                .is_none()
        );
        assert_eq!(lib.queue.len(), 1);
        let mut restored = Library::decode(&serde_json::to_vec(&lib).unwrap()).unwrap();
        let retry = transport.request(&mut restored, Action::Toggle);
        assert!(matches!(retry, Some(Command::Open { resume: 55, .. })));
    }

    #[test]
    fn only_completion_clears_resume_and_advances_the_queue() {
        let (mut lib, mut transport) = queued();
        transport.request(&mut lib, Action::Next);
        let id = transport.id;
        transport.receive(
            &mut lib,
            Packet {
                id,
                event: playing(33),
            },
        );
        let result = transport.receive(
            &mut lib,
            Packet {
                id,
                event: Event::Failed("offline".into()),
            },
        );
        assert!(result.is_none());
        assert_eq!(transport.status.phase, Phase::Failed);
        assert_eq!(lib.current().unwrap().resume, 33);
        transport.request(&mut lib, Action::Toggle);
        let next = transport.receive(
            &mut lib,
            Packet {
                id: transport.id,
                event: Event::Ended,
            },
        );
        assert!(matches!(next, Some(Command::Open { .. })));
        assert!(lib.queue.is_empty());
        assert_eq!(lib.current().unwrap().title, "Two");
        assert_eq!(lib.tracks[0].resume, 0);
        let id = transport.id;
        transport.receive(
            &mut lib,
            Packet {
                id,
                event: playing(11),
            },
        );
        assert_eq!(lib.current().unwrap().resume, 0);
    }

    #[test]
    fn nonseekable_streams_disconnect_instead_of_faking_pause() {
        let (mut lib, mut transport) = queued();
        transport.request(&mut lib, Action::Next);
        let id = transport.id;
        let stream = Reading {
            phase: Phase::Playing,
            position: 30,
            ..Default::default()
        };
        transport.receive(
            &mut lib,
            Packet {
                id,
                event: Event::Update(stream),
            },
        );
        assert!(transport.request(&mut lib, Action::Seek(10)).is_none());
        assert_eq!(
            transport.request(&mut lib, Action::Toggle),
            Some(Command::Stop)
        );
        assert_eq!(transport.status.phase, Phase::Disconnected);
        assert_eq!(lib.current().unwrap().resume, 0);
        assert!(matches!(
            transport.request(&mut lib, Action::Toggle),
            Some(Command::Open { .. })
        ));
    }
}
