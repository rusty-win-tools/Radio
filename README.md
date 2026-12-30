![Rusty Radio](docs/images/banner.svg)

# Radio

[Download the latest Windows build](https://github.com/rusty-win-tools/Radio/releases/latest). Extract the ZIP and open `Radio.exe`. No stations, feeds or recordings are included.

## Listen

1. Choose **Add station** or **Add episode**. Enter a direct public HTTP(S) audio URL, optionally give it a name, and choose **Add to library**. Use a stream or audio file, not the broadcaster’s web page.
2. Choose **Play** beside an entry. Use the bottom bar for pause/resume, stop, mute and volume. Selecting a title opens details to change its name, type or address, or remove it. The star adds it to **Favorites**.
3. Choose **Queue** beside more entries. The **Queue** page lets you move items, start a specific one, remove it or clear the list. Items leave the queue when started. A normal end advances to the next item. Live stations may never end; use **Next**. Stop and playback errors leave upcoming items in place.
4. On seekable media, drag the timeline or skip back 15 or forward 30 seconds. For **Episodes** with a known duration and seeking support, Radio remembers whole-second positions, checkpoints during playback and clears the position on completion. **Play** resumes when possible. Stations don’t save positions. If a stream can’t pause, Radio disconnects and offers **Reconnect**, which may rejoin live.

## Import podcasts and playlists

- In **Add & import**, choose **Feed or playlist URL** and **Fetch preview**. Radio requests that document only. If redirected, review the destination and fetch it explicitly. To check for more episodes later, open an imported entry’s details, choose **Reopen import source**, then fetch again.
- Alternatively **Open file**, drop one local file, or paste text. Supported: RSS and Atom audio enclosures, M3U/M3U8 lists, PLS, or one HTTP(S) URL per line. Set the playlist type before previewing. Podcast enclosures are always episodes. Use an HLS manifest URL as a single station, not a list of segments.
- Review the titles and URLs, select the entries you trust or **All new**, then **Add** or **Add + queue**. Importing alone does not start playback. Items queued while listening can play when the current item ends. Existing entries are not replaced.
- Files and fetched documents must be UTF-8, up to 4 MiB. Paste accepts up to 65,536 characters. Preview shows up to 1,000 unique valid entries and reports skips. Local files need absolute web URLs. Local media paths, embedded credentials, non-web schemes and XML DTDs aren’t supported. The library holds 5,000 entries.

## Shortcuts

| Shortcut | Action |
| --- | --- |
| Ctrl+N | Add a URL |
| Ctrl+F | Search the library view |
| Ctrl+Space | Play, pause or resume |
| Ctrl+. | Stop |
| Ctrl+Right | Start next queued item outside text input |
| Ctrl+M | Toggle mute |
| Ctrl+B | Toggle the sidebar; use its theme button for light/dark |

## Privacy and troubleshooting

No automatic network requests or playback at launch. Only use public addresses you’re authorized to access. Prefer HTTPS. Requests expose your network address and the URL to the destination. Feed/playlist retrieval uses Windows WinHTTP without automatic authentication, cookies or redirects. Playback uses Windows MediaPlayer, which can follow server redirects and request media segments. There’s no account, telemetry, directory search, artwork fetch or upload of your library.

`%LOCALAPPDATA%\Radio\library.json` stores normalized media and remote import URLs **including query strings**, titles, favorites, queue, last selection, positions, mute and volume. Don’t enter private or signed links. Appearance is stored separately in the same folder. Back up that file before replacing an unreadable library.

Playback depends on the Windows media components, installed codecs, network and source. No offline downloads, DRM login or guaranteed support for every streaming protocol. If playback fails, check sound output and network, try **Retry**, or edit the URL. Import a playlist rather than playing it as audio. On Windows N, check whether the Microsoft Media Feature Pack is available in Optional features.

## Build

Use recent stable Rust (MSVC), Visual Studio C++ build tools and the Windows SDK. The native interface uses the included `pulse_ui`/egui shell. From this directory:

```powershell
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
.\release.ps1
```

Tests use synthetic documents and playback events, not live requests or an audio device. For ARM64, install the matching MSVC libraries and Rust target and pass `-Architecture arm64` to the release script.
