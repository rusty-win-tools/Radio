use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use url::Url;

pub const MAX_ADDRESS: usize = 4096;
pub const MAX_TITLE: usize = 160;
const CAPACITY: usize = 5000;

pub fn address(input: &str) -> Result<Url> {
    let input = input.trim();
    let (scheme, rest) = input
        .split_once("://")
        .context("Enter a complete HTTP or HTTPS address.")?;
    ensure!(
        (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
            && !rest.starts_with('/')
            && !input.contains('\\')
            && !input.contains(char::is_control)
            && input.len() <= MAX_ADDRESS,
        "Use an HTTP or HTTPS address of up to {MAX_ADDRESS} bytes, not a local path."
    );
    let mut url = Url::parse(input).context("Check the host name and port.")?;
    ensure!(url.port() != Some(0), "Choose a port between 1 and 65535.");
    ensure!(
        url.has_host()
            && url.username().is_empty()
            && url.password().is_none()
            && !rest
                .split(['/', '?', '#'])
                .next()
                .is_some_and(|s| s.contains('@')),
        "Supply an address without a username or password."
    );
    url.set_fragment(None);
    ensure!(
        url.as_str().len() <= MAX_ADDRESS,
        "The encoded address is too long."
    );
    Ok(url)
}

pub fn clean(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(MAX_TITLE)
        .collect()
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    #[default]
    Station,
    Episode,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Station => "Station",
            Self::Episode => "Episode",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    pub url: String,
    pub title: String,
    pub kind: Kind,
    #[serde(default)]
    pub collection: String,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub resume: u64,
}

impl Track {
    pub fn new(kind: Kind, title: &str, input: &str) -> Result<Self> {
        let url = address(input)?;
        let mut title = clean(title);
        if title.is_empty() {
            title = clean(&format!(
                "{}{}",
                url.host_str().unwrap_or_default(),
                url.path()
            ));
        }
        Ok(Self {
            kind,
            title,
            url: url.into(),
            collection: String::new(),
            source: None,
            favorite: false,
            resume: 0,
        })
    }

    pub fn detail(&self) -> String {
        let group = if self.collection.is_empty() {
            self.kind.label()
        } else {
            &self.collection
        };
        let host = self.url.split('/').nth(2).unwrap_or_default();
        if self.resume > 0 {
            format!("Resume {}  •  {group}  •  {host}", clock(self.resume))
        } else {
            format!("{group}  •  {host}")
        }
    }
}

pub fn clock(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours == 0 {
        format!("{minutes}:{seconds:02}")
    } else {
        format!("{hours}:{minutes:02}:{seconds:02}")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub tracks: Vec<Track>,
    pub queue: Vec<String>,
    pub last: Option<String>,
    pub volume: u8,
    pub muted: bool,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            tracks: vec![],
            queue: vec![],
            last: None,
            volume: 45,
            muted: false,
        }
    }
}

impl Library {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut library: Self = serde_json::from_slice(bytes)?;
        ensure!(
            library.tracks.len() <= CAPACITY,
            "Library is larger than supported."
        );
        let mut known = HashSet::new();
        for track in &mut library.tracks {
            ensure!(
                address(&track.url)?.as_str() == track.url && known.insert(&track.url),
                "Invalid or duplicate address."
            );
            if let Some(source) = &track.source {
                address(source)?;
            }
            track.title = clean(&track.title);
            track.collection = clean(&track.collection);
            if track.kind != Kind::Episode {
                track.resume = 0;
            }
        }
        let mut queued = HashSet::new();
        library
            .queue
            .retain(|url| known.contains(url) && queued.insert(url.clone()));
        library.last = library.last.filter(|url| known.contains(url));
        library.volume = library.volume.min(100);
        Ok(library)
    }

    pub fn track(&self, url: &str) -> Option<&Track> {
        self.tracks.iter().find(|t| t.url == url)
    }

    pub fn current(&self) -> Option<&Track> {
        self.track(self.last.as_deref()?)
    }

    pub fn set_resume(&mut self, seconds: u64) -> bool {
        let Some(track) = self
            .tracks
            .iter_mut()
            .find(|t| self.last.as_ref() == Some(&t.url))
        else {
            return false;
        };
        if track.kind != Kind::Episode || track.resume == seconds {
            return false;
        }
        track.resume = seconds;
        true
    }

    pub fn level(&self) -> u8 {
        if self.muted { 0 } else { self.volume }
    }

    pub fn add(&mut self, tracks: Vec<Track>, queue: bool) -> Result<usize> {
        let mut known: HashSet<_> = self.tracks.iter().map(|t| t.url.clone()).collect();
        let new: Vec<_> = tracks
            .into_iter()
            .filter(|t| known.insert(t.url.clone()))
            .collect();
        ensure!(
            !new.is_empty(),
            "These addresses are already in your library."
        );
        ensure!(
            self.tracks.len() + new.len() <= CAPACITY,
            "Choose fewer items. The library holds {CAPACITY} entries."
        );
        if queue {
            self.queue.extend(new.iter().map(|t| t.url.clone()));
        }
        let count = new.len();
        self.tracks.extend(new);
        Ok(count)
    }

    pub fn edit(&mut self, old: &str, title: &str, input: &str, kind: Kind) -> Result<()> {
        let mut replacement = Track::new(kind, title, input)?;
        let changed = replacement.url != old;
        ensure!(
            !changed || self.track(&replacement.url).is_none(),
            "That address is already in the library."
        );
        let entry = self
            .tracks
            .iter_mut()
            .find(|t| t.url == old)
            .context("The entry no longer exists.")?;
        replacement.favorite = entry.favorite;
        if !changed {
            replacement.collection = entry.collection.clone();
            replacement.source = entry.source.clone();
            if entry.kind == kind {
                replacement.resume = entry.resume;
            }
        } else {
            for key in self.queue.iter_mut().chain(self.last.iter_mut()) {
                if key == old {
                    *key = replacement.url.clone();
                }
            }
        }
        *entry = replacement;
        Ok(())
    }

    pub fn remove(&mut self, url: &str) {
        self.tracks.retain(|t| t.url != url);
        self.queue.retain(|s| s != url);
        if self.last.as_deref() == Some(url) {
            self.last = None;
        }
    }

    pub fn enqueue(&mut self, url: &str) {
        if self.track(url).is_some() && !self.queue.iter().any(|s| s == url) {
            self.queue.push(url.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_web_addresses_not_paths_credentials_or_other_schemes() {
        for bad in [
            "file:///music.mp3",
            "javascript:1",
            "https:///host",
            "bad",
            r"\\host\file",
            "https://user:pass@example.invalid/",
            "https://name@example.invalid",
            "https://a.invalid/\r\nx",
        ] {
            assert!(address(bad).is_err(), "{bad}");
        }
        assert_eq!(
            address(" HTTPS://EXAMPLE.invalid:443/a?q=1#part ")
                .unwrap()
                .as_str(),
            "https://example.invalid/a?q=1"
        );
    }

    #[test]
    fn reimport_preserves_favorites_progress_and_queue_identity() {
        let mut library = Library::default();
        let first = Track::new(Kind::Episode, "Original", "https://a.invalid/1").unwrap();
        let next = Track::new(Kind::Station, "FM", "https://a.invalid/2").unwrap();
        library.add(vec![first.clone()], true).unwrap();
        library.tracks[0].favorite = true;
        library.last = Some(first.url.clone());
        library.set_resume(244);
        assert_eq!(
            library
                .add(vec![first.clone(), next.clone()], true)
                .unwrap(),
            1
        );
        library.enqueue(&first.url);
        assert_eq!(library.queue.len(), 2);
        assert_eq!(library.current().unwrap().resume, 244);
        assert!(
            library
                .edit(&first.url, "other", &next.url, Kind::Episode)
                .is_err()
        );
        assert_eq!(library.current().unwrap().title, "Original");
        library
            .edit(&first.url, "Moved", "https://a.invalid/3", Kind::Episode)
            .unwrap();
        let updated = library.current().unwrap();
        assert!(updated.favorite);
        assert_eq!(updated.resume, 0);
        assert_eq!(library.queue[0], updated.url);
        let mut restored = Library::decode(&serde_json::to_vec(&library).unwrap()).unwrap();
        assert_eq!(restored, library);
        restored.remove("https://a.invalid/3");
        assert!(restored.current().is_none());
        assert_eq!(restored.queue, [next.url]);
    }
}
