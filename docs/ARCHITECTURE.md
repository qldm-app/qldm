# Architecture

- [Overview](#overview)
- [Download engine](#download-engine)
- [Background service](#background-service)
- [Storage](#storage)
- [User interface](#user-interface)
- [Browser integration](#browser-integration)
- [Videos](#videos)
- [Torrents](#torrents)
- [Android app](#android-app)
- [Updates](#updates)
- [Security](#security)
- [Testing](#testing)
- [Limitations](#limitations)

## Overview

```
browser ── extension ── native messaging ── qldm-host ──┐
qldm-desktop, qldm-window ────────────────────────────┼── pipe or socket ── qldmd ─┬─ HTTP engine
qldm (command line) ────────────────────────────────────┘                              ├─ librqbit
                                                                                         ├─ muxer
                                                                                         └─ yt-dlp (child process)
```

| Program | Purpose |
|---|---|
| `qldmd` | Background service. Owns all downloads, the database and the settings |
| `qldm-desktop` | Tray icon, notifications, autostart |
| `qldm-window` | User interface |
| `qldm-host` | Native messaging host for the browser extension |
| `qldm` | Command line |

Design principles:

- All downloads run in a single background service, so closing the window or the browser does not interrupt them.
- Clients communicate with the service through a named pipe on Windows and a Unix socket on macOS and Linux, which only the current user can access. No network port is opened. See [PROTOCOL.md](PROTOCOL.md).
- Every state change is written to disk before it takes effect, so a crash or power failure does not lose or corrupt downloads.
- Network requests are limited to downloads requested by the user and one optional update check per day.

## Download engine

`crates/engine` is derived from [HyperDownload](../THIRD-PARTY-NOTICES.md). It uses one control thread per download, one worker thread per connection, and
`ureq` over HTTP/1.1. HTTP/2 is not used because it would multiplex all ranges over a single TCP connection.

### Segmentation

A file is divided into segments of at least 1 MiB. A worker that completes its segment keeps the connection and takes the next free segment. If none is left,
it splits the segment with the longest remaining time. Segments without progress for five seconds are reassigned.

In automatic mode, a download starts with up to 8 connections and adds more, up to 16, as long as the throughput increases. The effective number is cached per
host for 30 minutes. If a server rejects connections with HTTP 403 or 503, the accepted number applies to all downloads from that host for five minutes. An
optional limit per host is shared evenly between downloads.

### Consistency checks

- Each range response must match the size, `ETag` and `Last-Modified` of the first response.
- When a segment is resumed, its last 16 KiB are downloaded again and compared.
- If the server provides neither `ETag` nor `Last-Modified`, each connection reads 4 KiB past the end of its segment and compares them with the next segment.
- If the file has changed, the download restarts. After a second change it uses a single connection; after a third it fails.
- If a SHA-256 checksum is given, it is verified before the file is moved to its destination.

### Redirects and expired links

Redirect targets are cached. If a target rejects a request, the original URL is resolved again. An expired URL can be replaced; existing data is kept if the
new URL returns the same version of the file.

### Speed limits

The global limit and the limit of each download are token buckets shared by all connections.

## Background service

`crates/daemon` stores the requested state of each download and a scheduler thread applies it to the engine. After a crash, the service reads the
requested states and continues. A lock file ensures a single instance per data folder.

Temporary errors, such as network failures and busy servers, are retried with increasing delays. Permanent errors, such as HTTP 404 or a checksum mismatch,
require user action.

Download confirmation is a state of the download in the service. Unconfirmed downloads run in the temporary folder up to a configurable size and are not
moved to the destination until they are confirmed.

**Mirrors:** Before a mirror is used, its size and samples of its content are compared with the first server. Every server gets at least two connections to measure its speed. The others move to the server on which a connection is clearly faster.

**Cooperative downloads:** For the engine, each device that helps is a further source with its own connections, which is compared with the file like a mirror. `crew.rs` connects the devices: the helper opens connections to the control page of the other device, which assigns a range of the file to each of them. The helper passes the data on while it receives it and saves nothing. On a phone, its requests can go over mobile data (`route.rs` of the engine) while Wi-Fi connects the devices. `partners.rs` stores a common secret after the first help; with it, a helper keeps a connection open on which both devices send invitations. A device that controls this one gets the secret with the key from its PIN. Invitations are repeated after a reconnection until they are answered. `search.rs` finds a known device at a new address. Connections without a sign of life for some seconds are replaced, because a phone that changes its network does not close them.
`channel.rs` encrypts these connections with ChaCha20-Poly1305. The keys come from an X25519 exchange and the secret in the link, so that only devices with the link can connect or read the data. Cookies and passwords are never sent to other devices.

**Feeds:** `feeds.rs` reads the feeds every 30 minutes and remembers their items in the database. At the first time, all items count as known, so that only later ones are downloaded automatically.

**Archives:** `zip.rs` in `crates/video` reads the directory at the end of a ZIP file and then only the range of the selected file. The size and the CRC-32 of the result are verified.

**Control page:** `web.rs` is a small HTTP server without further dependencies. It sends files to media players, waiting where data is missing, and the control page to other devices. A device asks to connect, and `qldm-desktop` opens a window with a PIN. The device sends this PIN together with the secret of its request and receives its own random key.
The database contains only the SHA-256 of the key. The Android app uses the same requests to control other devices.

## Storage

### Database

The download list, history and settings are stored in SQLite with write-ahead logging, flushed on every change. Migrations run in a single transaction after a
backup of the database. Damaged databases and databases of newer versions are not opened or modified.

### Journal

Data is written to `<name>.qlpart`. The progress is stored in `<name>.qlpart.json`, which is updated every two to eight seconds:

1. Flush the data file.
2. Write and flush a temporary journal file.
3. Replace the journal by renaming.

The journal is sufficient to resume a download if the database is lost. Disk space is allocated when the download starts.

### Temporary folders

Each download has its own temporary folder. By default it is located on the destination drive (`.qldm-<number>` in the root folder, accessible only to the
user), so that completed files can be renamed instead of copied. Network drives, removable drives and drives without write access use a hidden folder in the
destination. This includes most Linux file systems other than the home folder, because their root folder belongs to the administrator.

### Completion

1. Flush the data and verify the checksum.
2. Add the Mark of the Web (Windows) or the quarantine attribute (macOS).
3. Record the final name in the journal.
4. Rename the file without overwriting existing files.
5. Update the database and delete the journal.

After a crash at any step, the journal shows whether the file was complete.

## User interface

`crates/window` uses [GPUI](https://www.gpui.rs/) for rendering. It runs as a separate process that exits 20 seconds after the last window is closed, which keeps the
memory usage of the permanently running tray process low. A rendering failure does not affect downloads.

- Each program runs once per data folder. A second instance forwards its arguments to the first.
- The interface addresses downloads by ID and receives paths only from the service.
- Bidirectional control characters are removed from file names, so that a file cannot disguise its extension.
- Animations stop when the window is hidden, when battery saver is on, or when animations are turned off in the system or in the settings.
- `crates/system` contains all platform-specific code.

### macOS

- **Application:** One bundle (`QLDM.app`) contains all programs for both processor types. `qldm-desktop` is its main program and has no Dock icon; `qldm-window` shows one while a window is open.
- **Menu bar:** `qldm-window` provides the menus. *Quit* ends all programs.
- **Links and files:** macOS sends magnet links, torrent files and dropped files to the running application as events, not as arguments.
- **Browsers:** The host is registered in the folder of each browser. Browsers start it directly from the bundle.
- **Pictures** of files are created with Quick Look.
- **Signature:** The bundle has an ad-hoc signature, which Macs with Apple silicon require. It does not identify the developer, so Gatekeeper asks before the first start.

### Linux

- **Window system:** GPUI supports Wayland and X11. Applications cannot place their windows on Wayland, so the window in the corner uses the layer shell protocol. GNOME does not support it;
  notifications are shown instead.
- **Glass effect:** On Linux, QLDM asks the Wayland desktop whether it blurs the background of windows, as KDE Plasma does. Elsewhere the interface paints a soft gradient behind the translucent surfaces.
- **Tray icon:** StatusNotifierItem over D-Bus. If the desktop has no tray, closing the window still keeps the application running, and the settings contain a button to quit.
- **Files** are moved to the trash according to the freedesktop.org specification, shown with the `FileManager1` interface and opened with `xdg-open`.
- **Desktop entry:** The AppImage and the archive create an entry and an icon in the home folder at every start, so that they stay correct if the program is moved.
- **AppImage:** Its files are only available while it runs. Browsers therefore start a script in the data folder that runs the AppImage with `--host`, and the browser
  extension is copied to the data folder.

### Settings

Interface settings are stored in `desktop.json`. On Windows, the following registry keys under `HKEY_CURRENT_USER` are used:

| Key | Purpose |
|---|---|
| `Software\<browser>\NativeMessagingHosts\qldm.host` | Browser integration |
| `Software\Classes\AppUserModelId\QLDM.Desktop` | Notifications |
| `Software\Microsoft\Windows\CurrentVersion\Run` | Start with Windows |
| `Software\Classes\QLDM.Torrent`, `Software\Classes\QLDM.Magnet`, `Software\QLDM\Capabilities`, `Software\RegisteredApplications` | Default app for torrents |

## Browser integration

`extension` is a Manifest V3 extension for Chromium-based browsers and Firefox. For each message, the browser starts `qldm-host`, which forwards it to the
service and exits. See [Native messaging](PROTOCOL.md#native-messaging) for the message format.

### Download capture

1. The browser starts a download. In Chromium the extension pauses it before the file name is determined. In Firefox it continues in parallel.
2. The host adds the download to the service, which starts it immediately.
3. The host waits up to ten seconds for the response of the server.
4. If the service receives the same file, the extension cancels the browser's download. Otherwise the service discards its copy and the browser continues.

A download is therefore not lost if the service is unavailable or a link can be used only once.

The following downloads are not captured:

- Files from excluded sites and files below the minimum size (1 MB by default)
- Downloads started with Alt pressed or with *Save link as*
- Direct responses to form submissions, web pages, and URLs other than HTTP and HTTPS
- Downloads in private windows

If a link has expired, starting the same download again in the browser updates the link of the existing download.

### Video button

`video.js` responds to media and pointer events and adds a button to video players, including players in frames and shadow roots. It is not shown for small
videos, silent loops without controls, DRM-protected videos, or in full-screen mode.

- The button and its panel are located in a closed shadow root and accept only trusted input events.
- URLs are determined by the background script. The content script only sends the index of the selected option. For a playlist it sends the address of its
  page, which must have the origin of the sender and name a playlist of a known site.
- Cookies are sent only for the site of the page.
- On sites listed in `sites.js`, the format list is read from the player on the page. It is treated as untrusted input and used only for display.

### Permissions

| Permission | Purpose |
|---|---|
| Host permission for all sites | Reading cookies for downloads, detecting form submissions and media, running content scripts |
| `cookies` | Downloads that require a sign-in. Only cookies for the download URL are read |
| `webRequest` | Detecting form submissions (URL only, kept for two minutes) and media requests (URL, type and size, kept until the page changes) |
| `scripting` | Updating content scripts in open pages, reading the format list of a player |
| `downloads`, `nativeMessaging`, `contextMenus`, `storage` | Core functionality |

The extension sends no network requests and communicates only with the native messaging host.

## Videos

| Component | Purpose |
|---|---|
| `crates/video` | Detects videos and selects formats |
| `crates/engine` | Downloads the streams |
| `crates/mux` | Combines video, audio and subtitles into one file |
| yt-dlp, QuickJS | Extract videos from sites without a standard format |

HLS, DASH, direct media files and pages with standard metadata (`<video>`, `og:video`, JSON-LD) are handled without yt-dlp.

### yt-dlp and QuickJS

Both are included as separate programs. `installer/components.json` defines their versions and hashes. They are started

- without a shell or window, with low priority, a time limit of two minutes and an output limit;
- without configuration files or plug-ins;
- with cookies passed through a pipe.

yt-dlp is used only to extract information. The files are downloaded by the engine, so that speed limits, progress and resuming work as for other downloads.

To reduce the delay, the extraction starts when the pointer is over the button, and runs first without the scripts of the player. The full extraction runs
only if the resulting URLs are rejected or the selected format is missing. If the URLs of a running download expire, they are extracted again.

### Playlists and series

yt-dlp first lists the entries without opening them. If the entries are themselves playlists, as for the seasons of many series, up to 40 of them are expanded
in a second run. The window requests missing titles in the background, for up to 300 entries.

Many sites state season and episode only on the page of the episode. The folder and the file name are therefore completed when the download starts.

### Format selection

For each resolution, the best H.264 format and the best alternative format are offered. All formats are available on request. The container depends on the codecs:

| Video codec | Container | Audio codec |
|---|---|---|
| H.264, H.265, AV1 | MP4 | AAC |
| VP8, VP9 | WebM | Opus, Vorbis |
| Other combinations | MKV | Any |

If the selected format is no longer available, the closest one is used.

### Muxing

`crates/mux` reads MP4, WebM, Matroska, MPEG-TS, AAC, MP3 and AC-3 and writes MP4, M4A, WebM, Matroska, Ogg Opus and MP3. Streams are copied without
re-encoding. It contains no `unsafe` code and validates all lengths. The conversion to MP3 runs in a separate process, with the encoder of Windows, or with `ffmpeg` on macOS and Linux.

### Recovery

An unfinished video has its own folder, `<name>.qlpart`, with a journal (`job.json`) in addition to the journals of the engine. Segmented streams are written
in order, and the number of flushed segments is recorded.

## Torrents

`crates/torrent` uses [librqbit](https://github.com/ikatson/rqbit) for the BitTorrent protocol and implements storage, resume data and encryption.

- **Storage:** Torrents are written directly to the destination, with the extension `.qlpart` until they are complete. Data of deselected files that belongs to
  shared pieces is stored in the data folder.
- **Resume data** is written every ten seconds after the files have been flushed.
- **File names** are sanitized, and paths cannot leave the torrent folder.
- **Encryption:** librqbit does not support Message Stream Encryption. Outgoing connections are therefore routed through an internal SOCKS proxy on the loopback
  interface, protected with a random password, which encrypts them. If a peer does not support encryption, the connection is unencrypted.
  Incoming connections are not encrypted.
- **Incoming connections** are turned off by default. If they are turned on, the port is opened through UPnP.
- **Listener workaround:** librqbit 9.1 stops processing pending connections after an invalid handshake. The service connects to its own listener once per second to
  prevent this.
- **Trackers:** librqbit announces to trackers but does not report their seeder and leecher counts. `tracker.rs` reads them with scrape requests over UDP (BEP 15) and HTTP (BEP 48)
  while the details of an active torrent are shown.
- **Network adapter:** If an adapter is selected, all torrent sockets are bound to it with `IP_UNICAST_IF` and `IPV6_UNICAST_IF`. Windows then sends their data only through this adapter
  and reports an error if it is not connected. librqbit supports this only on other systems; `crates/sockets` is a copy of its socket library with the Windows implementation.
  Linux uses `SO_BINDTODEVICE`, macOS `IP_BOUND_IF`.
  The adapter is checked every second, and the session restarts if its address changes.
- **VPN:** With `torrent_vpn`, the adapter is detected: it must own the address that connections to the internet start from, and be a virtual adapter, a tunnel, or named like a VPN. Dial-up (PPP)
  adapters are not detected, because internet providers use them too. While no adapter fits, the queue does not start torrents, and they take no place of other downloads.
- **SOCKS5 proxy:** The internal proxy forwards all connections to the proxy of the user, including host names of trackers. DHT, UDP trackers and incoming connections are turned off, because they
  would bypass it.
- **Changes** of these two settings restart the session at once.
- **Lifetime:** The session starts with the first torrent and stops one minute after the last.

## Android app

The app in `android` is written in Kotlin with Jetpack Compose. The background service, the engine and the database are the same as on a computer: `crates/android` contains them as a library, which the app calls with the
requests of [PROTOCOL.md](PROTOCOL.md) instead of a pipe.

**Running in the background:** `Keeper.kt` keeps the process alive while there are active downloads, with a user-initiated job since Android 14 and a foreground service on older versions. An exact alarm wakes the app at the times of the schedule.

**yt-dlp:** Android does not allow starting downloaded programs. The package therefore contains Python as libraries, and `libytdlp.so`, a small program that runs the unmodified Python files of yt-dlp (`android/video`). It is a separate process, as on the other systems.

**Network:** Android does not let apps read the network adapters. The app passes the connected networks to the library, which binds the sockets of torrents to the VPN if *Only with VPN* is selected.

**Control of other devices:** `Remote.kt` sends the requests of the control page. These connections are not encrypted, so the app permits HTTP. The address and key of each device are stored in the private folder of the app, which is excluded from backups.

## Updates

Releases are installed as a complete package. Each release contains `update.json` with the version, release notes, and the URL, size and SHA-256 hash of the installer, the AppImage and the disk image. It is
signed with Ed25519; the public key (`installer/update.pub`) is compiled into the program.

The service checks for updates once a day. It ignores files with an invalid signature and versions that are not newer. The installer is downloaded and
verified like any other file and started after the user confirms. On Linux, the new AppImage replaces the old one by renaming and then restarts the application. On macOS, the bundle is copied
from the disk image, its signature is checked, and it is exchanged with the installed one in a single step. Other Linux packages show the release page.

Builds without `QLDM_UPDATES` do not check for updates. See [RELEASING.md](RELEASING.md).

## Security

| Threat | Mitigation |
|---|---|
| Corrupted files | Consistency checks, checksums, crash tests |
| Malicious file names and paths | Sanitizing of device names, separators and control characters |
| Malicious media files | Bounds-checked parser without `unsafe`; MP3 conversion in a separate process with a time limit |
| Credential leaks | Cookies are sent only to their origin, encrypted at rest (see below), deleted after completion, and never logged |
| Access by other users or web pages | Named pipe with an access list for the current user, or a Unix socket with mode 0600 and a check of the user; data folder with mode 0700. A server for media players listens on the loopback address only, with a random key in the address |
| Access through the control page for other devices | Turned off by default; every request needs the random key of a device, which is compared in constant time; a device receives it for a PIN that only this computer shows, for each request a new one, which works once, only for the device that asked, and for five minutes; five wrong PINs or a rejection exclude the address for ten minutes; requests of other web sites are refused; devices can be disconnected; the page cannot read files or folders other than completed downloads |
| Access by other extensions | Allow list in the native messaging manifest, verified by the host |
| Misuse of the video button | Closed shadow root, trusted events only, URLs determined outside the page |
| Command injection | No shell; arguments are passed as a list |
| Compromised yt-dlp or QuickJS release | Pinned version and hash, signature check for yt-dlp, seven-day delay for QuickJS |
| Manipulated update | Signature, hash and version check |

Windows encrypts cookies and passwords with DPAPI. On macOS and Linux they are encrypted with AES-256-GCM and a random key in `secrets.key` in the data folder, which only the user can read. The
Secret Service of the desktop is not used, because it is not available on all systems and can ask for a password while downloads run in the background. The key protects a copied
database, but not a copy of the whole data folder.

Neither method protects against programs that run under the same user. Download URLs are stored in plain text; the log contains only host names.

## Testing

- **Crash tests:** Test builds can terminate at defined points (`QLDM_FAULT`). The suffix `:power` also corrupts data written since the last flush, to simulate a
  power failure. Release builds do not contain these points; this is verified in continuous integration.
- **Network tests:** `crates/testkit` provides a server that drops connections, changes files and expires links.
- **End-to-end tests:** `tests/desktop` controls the user interface on Windows and tests the Linux packages on a virtual screen and the macOS application, and `tests/extension` runs real browsers.

See [CONTRIBUTING.md](../CONTRIBUTING.md#tests).

## Limitations

**Downloads**

- If a server provides neither `ETag` nor `Last-Modified` and replaces a file with another of the same size during the download, the change may not be
  detected without a checksum.
- Cookies set during a redirect are not kept.
- `Retry-After` is supported in seconds only.
- Proxy auto-configuration (PAC) scripts are not supported.
- Categories are assigned by URL or file name, not by the content type.

**Browser integration**

- Cookies are sent only to the site of the original link. If a redirect leads to another site that requires a sign-in, the browser keeps the download.
- `blob:` URLs cannot be captured.

**Videos**

- Encrypted streams are supported with AES-128 only. RTMP and WebSocket formats are not supported.
- Sizes are estimated if the site does not provide them.
- Segments of a stream are kept in memory until they are written.
- Playlists are limited to 1,000 videos.
- Parts of a video begin at the key frame before the selected time.

**Torrents**

- With a selected network adapter, tracker names are still resolved by Windows, which can use the DNS server of another adapter.
- BitTorrent v2-only torrents are not supported.
- Unfinished torrents cannot be moved to another drive.
