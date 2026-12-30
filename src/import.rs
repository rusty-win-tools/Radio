use crate::{
    library::{Kind, Track, clean},
    network::{self, Response},
};
use anyhow::{Context, Result, bail, ensure};
use roxmltree::Node;
use std::{
    collections::{BTreeMap, HashSet},
    fs::File,
    io::Read,
    path::{Component, PathBuf, Prefix},
    sync::atomic::AtomicBool,
};
use url::Url;

pub const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_PREVIEW: usize = 1000;

pub enum Input {
    Remote(Url),
    File(PathBuf),
    Text(String),
}

pub enum Review {
    Redirect(String),
    List(Preview),
}

#[derive(Default, Debug)]
pub struct Preview {
    pub tracks: Vec<Track>,
    pub skipped: usize,
}

pub fn prepare(input: Input, kind: Kind, cancel: &AtomicBool) -> Result<Review> {
    let (bytes, source) = match input {
        Input::Remote(url) => match network::fetch(&url, cancel)? {
            Response::Redirect(target) => return Ok(Review::Redirect(target)),
            Response::Body(bytes) => (bytes, Some(url)),
        },
        Input::Text(text) => (text.into_bytes(), None),
        Input::File(path) => {
            ensure!(
                matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))),
                "Choose a file on a local drive."
            );
            let file = File::open(path).context("Cannot open this file.")?;
            ensure!(
                file.metadata()?.is_file(),
                "Choose a playlist or feed file."
            );
            let mut bytes = Vec::new();
            file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
            (bytes, None)
        }
    };
    ensure!(
        bytes.len() <= MAX_BYTES,
        "Choose a feed or playlist up to 4 MiB."
    );
    let text = std::str::from_utf8(&bytes)
        .context("Expected UTF-8 text, not a media stream or binary file.")?;
    Ok(Review::List(parse(text, kind, source.as_ref())?))
}

fn parse(text: &str, kind: Kind, base: Option<&Url>) -> Result<Preview> {
    let text = text.trim_start_matches('\u{feff}').trim();
    ensure!(!text.is_empty(), "The document is empty.");
    let mut preview = Preview::default();
    let mut seen = HashSet::new();
    let mut accept = |candidate: Option<Track>| {
        if preview.tracks.len() < MAX_PREVIEW
            && let Some(mut track) = candidate
            && seen.insert(track.url.clone())
        {
            track.source = base.map(ToString::to_string);
            preview.tracks.push(track);
        } else {
            preview.skipped += 1;
        }
    };
    if text.starts_with('<') {
        podcast(text, base, &mut accept)?;
    } else if text
        .lines()
        .next()
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("[playlist]"))
    {
        let mut rows = BTreeMap::<u32, (&str, &str)>::new();
        for line in text.lines() {
            let Some((field, value)) = line.split_once('=') else {
                continue;
            };
            let field = field.trim().to_ascii_lowercase();
            if let Some(index) = field.strip_prefix("file").and_then(|s| s.parse().ok()) {
                rows.entry(index).or_default().0 = value.trim();
            } else if let Some(index) = field.strip_prefix("title").and_then(|s| s.parse().ok()) {
                rows.entry(index).or_default().1 = value.trim();
            }
        }
        for (raw, title) in rows.into_values() {
            accept(candidate(kind, title, raw, base));
        }
    } else {
        let extended = text.starts_with("#EXTM3U");
        let mut title = "";
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            ensure!(
                !line.starts_with("#EXT-X-"),
                "This is an HLS stream, not a station list. Add the manifest URL as a single station instead."
            );
            if let Some(info) = line.strip_prefix("#EXTINF:") {
                title = info.split_once(',').map(|(_, title)| title).unwrap_or("");
            } else if !line.starts_with('#') {
                accept(candidate(
                    kind,
                    title,
                    line,
                    if extended { base } else { None },
                ));
                title = "";
            }
        }
    }
    ensure!(
        !preview.tracks.is_empty(),
        "No playable web addresses found. Check the feed’s audio enclosures or use an M3U, PLS or HTTP(S) URL list."
    );
    Ok(preview)
}

fn candidate(kind: Kind, title: &str, raw: &str, base: Option<&Url>) -> Option<Track> {
    let raw = raw.trim();
    if raw.is_empty() || raw.contains('\\') || raw.contains(char::is_control) {
        return None;
    }
    if let Ok(track) = Track::new(kind, title, raw) {
        return Some(track);
    }
    if raw.contains(':') || raw.starts_with("//") || raw.starts_with('#') {
        return None;
    }
    let resolved = base?.join(raw).ok()?;
    Track::new(kind, title, resolved.as_str()).ok()
}

fn title(node: Node<'_, '_>) -> String {
    let Some(name) = node
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "title")
    else {
        return String::new();
    };
    clean(
        &name
            .descendants()
            .filter(Node::is_text)
            .filter_map(|n| n.text())
            .collect::<String>(),
    )
}

fn podcast(text: &str, base: Option<&Url>, mut accept: impl FnMut(Option<Track>)) -> Result<()> {
    let options = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit: 100_000,
    };
    let doc = roxmltree::Document::parse_with_options(text, options)
        .context("Invalid or too complex XML.")?;
    let root = doc.root_element();
    let (feed, item) = match root.tag_name().name() {
        "rss" => (
            root.children()
                .find(|n| n.has_tag_name("channel"))
                .context("This RSS document has no channel.")?,
            "item",
        ),
        "feed" => (root, "entry"),
        _ => bail!("Expected a podcast RSS or Atom feed, not a web page."),
    };
    let show = title(feed);
    for entry in feed
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == item)
    {
        let name = title(entry);
        let track = entry.children().filter(Node::is_element).find_map(|node| {
            let raw = match node.tag_name().name() {
                "enclosure" | "content" => node.attribute("url")?,
                "link" if node.attribute("rel") == Some("enclosure") => node.attribute("href")?,
                _ => return None,
            };
            let mime = node
                .attribute("type")
                .unwrap_or_default()
                .split(';')
                .next()?
                .trim()
                .to_ascii_lowercase();
            if !(mime.starts_with("audio/")
                || matches!(
                    mime.as_str(),
                    "" | "application/octet-stream"
                        | "application/vnd.apple.mpegurl"
                        | "application/x-mpegurl"
                ))
                || node
                    .attribute("medium")
                    .is_some_and(|s| !s.eq_ignore_ascii_case("audio"))
            {
                return None;
            }
            let mut track = candidate(Kind::Episode, &name, raw, base)?;
            track.collection = show.clone();
            Some(track)
        });
        accept(track);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::address;

    #[test]
    fn rss_uses_only_audio_enclosures_and_resolves_approved_feed_paths() {
        let xml = r#"<rss><channel><title>One &amp; Two</title>
            <item><title><![CDATA[A < B]]></title>
            <enclosure type="image/jpeg" url="https://image.invalid/picture"/>
            <enclosure type="audio/mpeg" url="../episode?a=1&amp;b=2"/></item>
            <item><enclosure url="file:///local.mp3"/></item>
            <item><link>https://page.invalid/</link></item>
            </channel></rss>"#;
        let base = address("https://show.invalid/feed/rss").unwrap();
        let result = parse(xml, Kind::Station, Some(&base)).unwrap();
        assert_eq!(result.skipped, 2);
        let track = &result.tracks[0];
        assert_eq!(track.url, "https://show.invalid/episode?a=1&b=2");
        assert_eq!(track.kind, Kind::Episode);
        assert_eq!(track.collection, "One & Two");
        assert_eq!(track.title, "A < B");
        assert!(parse(xml, Kind::Station, None).is_err());
    }

    #[test]
    fn atom_handles_namespaces_and_skips_duplicates() {
        let xml = r#"<feed xmlns="urn:atom"><title>Sound</title>
            <entry><title>First</title><link href="https://a.invalid/page"/>
            <link rel="enclosure" href="https://a.invalid/1" type="audio/mp4"/></entry>
            <entry><link rel="enclosure" href="https://a.invalid/1#copy"/></entry></feed>"#;
        let result = parse(xml, Kind::Station, None).unwrap();
        assert_eq!(result.tracks.len(), 1);
        assert_eq!(result.tracks[0].title, "First");
        assert_eq!(result.skipped, 1);
    }

    #[test]
    fn preview_limits_rows_and_document_size() {
        let mut text = String::from("#EXTM3U\n");
        for n in 0..MAX_PREVIEW + 3 {
            text.push_str(&format!("https://radio.invalid/station/{n}\n"));
        }
        let cancel = AtomicBool::new(false);
        let Review::List(review) = prepare(Input::Text(text), Kind::Station, &cancel).unwrap()
        else {
            panic!("expected a playlist")
        };
        assert_eq!(review.tracks.len(), MAX_PREVIEW);
        assert_eq!(review.skipped, 3);
        assert_eq!(review.tracks[0].url, "https://radio.invalid/station/0");
        let oversized = Input::Text(" ".repeat(MAX_BYTES + 1));
        assert!(prepare(oversized, Kind::Station, &cancel).is_err());
    }

    #[test]
    fn playlist_order_names_kinds_and_invalid_rows() {
        let pls = "[playlist]\nTitle2=Second\nFile2=http://b.invalid/live\nfile1=https://a.invalid/feed\nTitle1=First\nFile3=C:\\audio.mp3";
        let list = parse(pls, Kind::Station, None).unwrap();
        assert_eq!(list.skipped, 1);
        assert_eq!(list.tracks[0].title, "First");
        assert_eq!(list.tracks[1].title, "Second");
        let m3u = "\u{feff}#EXTM3U\n#EXTINF:-1,One, two\n# comment\nhttps://a.invalid/1\nhttps://a.invalid/2";
        let list = parse(m3u, Kind::Episode, None).unwrap();
        assert_eq!(list.tracks[0].title, "One, two");
        assert_eq!(list.tracks[1].kind, Kind::Episode);
        assert_ne!(list.tracks[1].title, "One, two");
    }

    #[test]
    fn rejects_external_xml_entities_hls_segments_and_web_pages() {
        for text in [
            r#"<!DOCTYPE rss [<!ENTITY bad SYSTEM "file:///local">]><rss><channel><item><enclosure url="https://a.invalid"/></item></channel></rss>"#,
            "#EXTM3U\n#EXT-X-TARGETDURATION:6\nhttps://a.invalid/segment",
            "<html><a>https://a.invalid/</a></html>",
            "<rss><channel>",
            "file:///radio",
        ] {
            assert!(parse(text, Kind::Station, None).is_err());
        }
    }
}
