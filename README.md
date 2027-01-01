<p align="center"><img src="docs/images/banner.svg" width="100%" alt="Rusty Radio: Organize and listen to radio and podcasts"></p>
<h1 align="center"><img src="docs/images/icon.svg" width="40" height="40" align="middle" alt=""> Rusty Radio</h1>
<p align="center">
  <a href="https://github.com/rusty-win-tools/Radio/actions/workflows/windows.yml"><img src="https://github.com/rusty-win-tools/Radio/actions/workflows/windows.yml/badge.svg?branch=main" alt="Windows CI and release"></a>
  <a href="https://github.com/rusty-win-tools/Radio/actions/workflows/security.yml"><img src="https://github.com/rusty-win-tools/Radio/actions/workflows/security.yml/badge.svg?branch=main" alt="Repository security"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>
<p align="center"><a href="#windows-downloads">Install</a> &middot; <a href="#listen">Listen</a> &middot; <a href="#shortcuts">Shortcuts</a> &middot; <a href="#privacy-and-troubleshooting">Privacy</a> &middot; <a href="#build">Build</a> &middot; <a href="https://github.com/rusty-win-tools/Radio/blob/main/docs/images/icon.ico?raw=true">Windows icon</a></p>

Listen to radio streams and podcast episodes on Windows. Add a stream URL or preview a feed, then queue the episodes you want. No stations, feeds or recordings are included.

## Windows downloads

Choose the download that matches **Settings > System > About > System type**. No GitHub account is required.

| Your PC | Installer | Portable |
| --- | --- | --- |
| Intel or AMD (x64) | [Install x64](https://github.com/rusty-win-tools/Radio/releases/latest/download/Radio-windows-x64.msi) | [x64 ZIP](https://github.com/rusty-win-tools/Radio/releases/latest/download/Radio-windows-x64.zip) |
| Windows on Arm (ARM64) | [Install ARM64](https://github.com/rusty-win-tools/Radio/releases/latest/download/Radio-windows-arm64.msi) | [ARM64 ZIP](https://github.com/rusty-win-tools/Radio/releases/latest/download/Radio-windows-arm64.zip) |

- **Installer:** Close the app before updating. Run the MSI, then open **Rusty Radio** from Start. It installs for your account only. Uninstall in **Settings > Apps** without removing your data or portable copies.
- **Portable:** Extract the **entire ZIP** into a new folder and run `Radio.exe`. Keep `rusty-radio-engine.exe`, the runtime, resources and subfolders together.

Both formats contain the WinUI 3 app, its local Rust engine, .NET and the Windows App SDK.
`Radio.exe` alone is not a portable copy. To check the download in PowerShell, run
`Get-FileHash .\Radio-windows-x64.msi -Algorithm SHA256`, replacing the filename with your MSI or ZIP.
Compare the hash with the entry in [SHA256SUMS.txt](https://github.com/rusty-win-tools/Radio/releases/latest/download/SHA256SUMS.txt) from the same release.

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

No automatic playback or media requests at launch. Only use public addresses you’re authorized to access. Prefer HTTPS. Requests expose your network address and the URL to the destination. Feed/playlist retrieval uses Windows WinHTTP without automatic authentication, cookies or redirects. Playback uses Windows MediaPlayer, which can follow server redirects and request media segments. There’s no account, telemetry, directory search, artwork fetch or upload of your library.

`%LOCALAPPDATA%\Rusty\Radio.WinUI\library.json` stores normalized media and remote import URLs **including query strings**, titles, favorites, queue, last selection, positions, mute and volume. Don’t enter private or signed links. Appearance is stored separately in the same folder. Back up that file before replacing an unreadable library.

Playback depends on the Windows media components, installed codecs, network and source. No offline downloads, DRM login or guaranteed support for every streaming protocol. If playback fails, check sound output and network, try **Retry**, or edit the URL. Import a playlist rather than playing it as audio. On Windows N, check whether the Microsoft Media Feature Pack is available in Optional features.

## App updates

**App updates > Check for updates** compares this copy with the latest stable release on GitHub.
Turn on **Check automatically** for daily checks while the app is open and an in-app notice for each new version.
Checks are optional and off by default. They request only this app's public release address, never upload
your files or install anything. Check preferences and results are saved locally.

## Worksets and offline guide

Open **Worksets** from the sidebar or press **Ctrl+Alt+J**. Search page names,
saved worksets and the built-in guide. Press Enter to open the first matching page.
Choose **Build**, add pages in the order you use them, rearrange the steps and
save a named workset. Reopen it under **Saved** and choose a step to go there.
Press **Ctrl+Alt+J** again to pick up at the next step. A step changes the view;
it never automatically runs a command. Up to 24 worksets are stored locally in
`worksets.txt` alongside appearance settings.

To reuse inputs, drop them into the app first. **Attach last drop** adds up to
64 local paths to a draft. Saving records the paths in plain text, not the files
or unsaved changes. Review the list and use **Open inputs in this view** to send
it through the normal drop handler. Existing format and item limits still apply.
Removing a workset never removes source files.

From Hub or a shortcut, `Radio.exe --handoff "C:\Example\input"` routes local
paths through the same import flow at startup. Use supported input types only.

## WinUI 3 and local builds

The Windows downloads use WinUI 3 and a local Rust engine. Settings and
Worksets live in `%LOCALAPPDATA%\Rusty\Radio.WinUI`, separate from the classic app.

For a framework-dependent build, use the .NET 10 SDK, Windows App Runtime 2, stable Rust
for MSVC, Visual C++ tools and the Windows SDK:

```powershell
dotnet build .\winui\RustyRadio.csproj -c Release -r win-x64 -p:Platform=x64
cargo test --locked --release --manifest-path .\winui\engine\Cargo.toml
```

Open `Radio.exe` in the build output. Keep `rusty-radio-engine.exe` and
the other output files beside it. Press **Ctrl+Alt+J** for Worksets and help.

For a self-contained build, run `.\release.ps1` from the repository root.
It checks the Rust engine, publishes the WinUI project and verifies the ZIP
under `dist`. The root Cargo project also contains the classic interface.
GitHub Actions builds x64 and ARM64, checks the installers against the ZIPs,
and publishes both formats and checksums only for the PR merge at the tip of `main`.

## Build

Use recent stable Rust (MSVC), Visual Studio C++ build tools and the Windows SDK. The native interface uses the included `pulse_ui`/egui shell. From this directory:

```powershell
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
.\release.ps1
```

Tests use synthetic documents and playback events, not live requests or an audio device. For ARM64, install the matching MSVC libraries and Rust target and pass `-Architecture arm64` to the release script.

### Build the Windows installer

From the repository root in PowerShell 7.3 or later, with the .NET 10 SDK:

```powershell
.\release.ps1 -Architecture x64
.\installer\build.ps1 -Architecture x64
```

Use `arm64` in both commands for Windows on Arm. The installer script restores WiX 5.0.2
in a temporary folder and checks every installed file against the ZIP before writing
the MSI to `dist`.
