<p align="center">
  <img src="docs/images/cover.jpg" alt="QLDM: Many connections. One file. The free, open-source download manager for Windows and Linux. Beside it the main window and the window of a download" width="100%">
</p>

<h1 align="center">QaisLaib Download Manager (QLDM)</h1>

<p align="center">
  A free and open-source download manager for Windows and Linux, written in Rust.<br>
  Files, videos, playlists and torrents, with browser integration and resumable downloads.
</p>

<p align="center">
  <img alt="Windows 10 or later, 64-bit" src="https://img.shields.io/badge/Windows-10_or_later,_64--bit-0b3246?labelColor=041620">
  <img alt="Linux, 64-bit: AppImage, deb and tar.gz" src="https://img.shields.io/badge/Linux-AppImage_%7C_deb_%7C_tar.gz-0b3246?labelColor=041620&logo=linux&logoColor=white">
  <a href="CONTRIBUTING.md"><img alt="Rust 1.101 or later" src="https://img.shields.io/badge/Rust-1.101%2B-ff8a2a?labelColor=041620&logo=rust&logoColor=white"></a>
  <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/license-MIT-ff8a2a?labelColor=041620"></a>
  <img alt="Interface built with GPUI" src="https://img.shields.io/badge/interface-GPUI-0b3246?labelColor=041620">
  <a href="docs/GUIDE.md#browser-integration"><img alt="Extension for Chromium-based browsers and Firefox" src="https://img.shields.io/badge/extension-Chromium--based_browsers_%7C_Firefox-0b3246?labelColor=041620"></a>
</p>

<p align="center">
  <a href="../../releases/latest"><img alt="Download for Windows and Linux" src="https://img.shields.io/badge/Download_for_Windows_and_Linux-ff8a2a?style=for-the-badge"></a>
  <a href="docs/GUIDE.md"><img alt="User guide" src="https://img.shields.io/badge/User_guide-041620?style=for-the-badge"></a>
  <a href="https://qldm-app.github.io"><img alt="Website" src="https://img.shields.io/badge/Website-041620?style=for-the-badge"></a>
  <a href="CHANGELOG.md"><img alt="Changelog" src="https://img.shields.io/badge/Changelog-041620?style=for-the-badge"></a>
</p>

<p align="center">
  <a href="#features">Features</a> ·
  <a href="#comparison-with-internet-download-manager">Comparison</a> ·
  <a href="#screenshots">Screenshots</a> ·
  <a href="#installation">Installation</a> ·
  <a href="#command-line">Command line</a> ·
  <a href="#limitations">Limitations</a> ·
  <a href="#building">Building</a> ·
  <a href="#roadmap">Roadmap</a>
</p>

<p align="center">
  <a href="https://www.youtube.com/watch?v=Lw4Tb-3bbD4"><img src="docs/images/film.webp" alt="Play the video about QLDM, 1 minute 29 seconds" width="640"></a><br>
  <sub>Watch the video on <a href="https://www.youtube.com/watch?v=Lw4Tb-3bbD4">YouTube</a> or on the <a href="https://qldm-app.github.io/#film">website</a> (1:29, with sound and English captions)</sub>
</p>

> [!WARNING]
> **Windows SmartScreen shows a warning during installation** because the files are not code-signed yet. Download QLDM only from the
> [releases](../../releases) of this repository and compare the file with `SHA256SUMS.txt`:
> `Get-FileHash QLDM-<version>-setup.exe`

## Features

| Feature | Description |
|---|---|
| **Multi-connection downloads** | Up to 16 connections per file, added automatically as long as the speed increases (up to 32 if set manually) |
| **Pause and resume** | Also after a crash, a restart or an expired link. Resumed parts are compared with the server |
| **Source page** | Right-click a download to open the page it comes from, also after it is completed |
| **Expired links** | Start the download again in the browser, and QLDM continues it with the new link if the file is the same |
| **Browser integration** | Takes over downloads from Chromium-based browsers (Chrome, Edge, Brave, Opera, Vivaldi and others) and Firefox, including those that require a sign-in |
| **Videos** | *Download this video* button on web pages, with a choice of quality, format, audio language and subtitles. Supports HLS, DASH and the sites of yt-dlp |
| **Playlists and series** | Selection by season, range or search, a folder for each season and numbered files |
| **Torrents** | Magnet links and `.torrent` files, with file selection, peer and tracker details, seeding limits, encrypted connections, VPN-only mode and SOCKS5 proxy |
| **Parts of videos** | Downloads a part between two times or single chapters. Adds chapters, cover and artist to the file |
| **Queues and schedule** | Several queues, times for each queue and for speed limits, priorities, categories and automatic retries. Sleep, hibernate or shut down when all downloads are completed |
| **Playback during the download** | Opens videos and music in a player while they are still downloading |
| **Pages and feeds** | Lists all links or images on a page, expands numbered links such as `photo[001-120].jpg`, and downloads new items of podcasts, video channels and torrent feeds |
| **Archives** | Shows the contents of ZIP archives on a server and downloads single files from them |
| **Mirrors and FTP** | Downloads a file from several servers at the same time, and from FTP servers |
| **Control from a phone** | Any browser in the same network can show, add and pause downloads after it was connected with a one-time PIN that the computer shows |
| **Rules and proxy** | Folder, queue, connections and speed limit per site. HTTP or SOCKS5 proxy for all downloads |
| **Statistics** | Downloaded amounts by day, site and file type. Stored only on the computer |
| **Backup** | Export and import of settings and list. Links can also be imported from text files and from IDM |
| **Confirmation** | Asks for the file name and folder while the download is already running. Configurable per site and file type. Canceled downloads can be restored for ten minutes |
| **Notices** | Reports files that were already downloaded, and web pages sent instead of a file. Silent in full-screen mode |
| **Security** | SHA-256 checksums, signed updates, cookies and passwords stored encrypted and deleted after the download. Only your user account can access the download service |
| **Privacy** | No account, ads or tracking |
| **Written in Rust** | The download engine, background service and interface are native programs, without an embedded browser |
| **Languages** | Arabic, Bengali, Chinese (simplified and traditional), English, French, German, Hindi, Japanese, Portuguese (Brazil), Russian, Spanish and Urdu. More are planned |
| **Interface** | Table or list, a window for each download, five themes with accent colors, adjustable glass effect, search field with commands, tray window, mini window, keyboard shortcuts and command line |

## Comparison with Internet Download Manager

| | QLDM | IDM |
|---|---|---|
| Price | Free | 30-day trial, then a license |
| Source code | Open, MIT License | Closed |
| Systems | Windows, Linux | Windows |
| Torrents and magnet links | Yes | No |
| Torrents tied to a VPN adapter | Yes | No |
| Several connections per file | Yes | Yes |
| Resumes after a restart | Yes | Yes |
| Browser integration | Yes | Yes |
| Queues and scheduler | Yes | Yes |
| Download of several files of a page | Yes | Yes |
| Control from a phone | Yes | No |
| RSS and Atom feeds | Yes | No |
| Languages | 14, more planned | More than 30 |

As of December 2026, according to the [feature list](https://www.internetdownloadmanager.com/features2.html) and the
[FAQ](https://www.internetdownloadmanager.com/support/faq.html) of IDM. Internet Download Manager is a product of Tonec.

## Screenshots

![Main window with the list of downloads, their progress, speed and server](docs/images/dark.webp)

| Every connection of a download | Tray window |
|:---:|:---:|
| <img src="docs/images/download.webp" alt="Window of a download with a table of its connections to two servers" width="520"> | <img src="docs/images/tray.webp" alt="Tray window with the active downloads and the speed limit" width="340"> |

| Playlists and series | Torrents | Images of a page |
|:---:|:---:|:---:|
| <img src="docs/images/series.webp" alt="Playlist window with a selection by season" width="270"> | <img src="docs/images/torrent.webp" alt="Torrent window with file selection" width="270"> | <img src="docs/images/images.webp" alt="List of the images on a web page" width="270"> |

| Schedule | Statistics |
|:---:|:---:|
| <img src="docs/images/schedule.webp" alt="Times of the week for queues and speed limits" width="430"> | <img src="docs/images/statistics.webp" alt="Downloaded amounts by day, site and file type" width="430"> |

| Control from a phone | Right-to-left languages |
|:---:|:---:|
| <img src="docs/images/devices.webp" alt="Settings with the QR code for other devices" width="430"> | <img src="docs/images/urdu.webp" alt="Mirrored main window in Urdu" width="430"> |

<details>
<summary>More themes and the confirmation window</summary>

![Main window in the light theme](docs/images/light.webp)

![Main window in the theme Midnight with teal as accent color](docs/images/midnight.webp)

<p align="center"><img src="docs/images/confirmation.webp" alt="Confirmation window with file name and folder" width="450"></p>

</details>

## Installation

| Package | Description |
|---|---|
| `QLDM-<version>-setup.exe` | Installs for the current user. Administrator rights are not required |
| `QLDM-<version>-portable.zip` | Extract to any folder and run `qldm-desktop.exe` |
| `QLDM-<version>-x86_64.AppImage` | Linux. Make the file executable and run it. It updates itself |
| `qldm_<version>_amd64.deb` | Debian, Ubuntu and Linux Mint: `sudo apt install ./qldm_<version>_amd64.deb` |
| `QLDM-<version>-linux-x86_64.tar.gz` | Linux. Extract to any folder and run `qldm-desktop` |

1. Download a package from the [latest release](../../releases/latest) and run it.
2. Open *Settings → Browsers* and follow the steps for your browser. The extension is not in the extension stores yet and must be loaded manually.
3. Start a download in the browser, or copy a link and press <kbd>Ctrl</kbd>+<kbd>V</kbd> in QLDM.

yt-dlp and QuickJS are included. No other software is required, except `ffmpeg` for MP3 files on Linux. The Linux packages require glibc 2.35 or later (Ubuntu 22.04,
Debian 12, Fedora 36). See the [user guide](docs/GUIDE.md#linux) for details.

> [!NOTE]
> Firefox removes manually loaded extensions when it closes. The extension must then be loaded again.

## Command line

The program `qldm` is located in the installation folder. The AppImage runs it with `--cli`.

```
qldm get https://example.com/file.zip --dir Downloads --limit 2M
qldm queue add https://example.com/file.zip --priority 5
qldm video add <page> --quality 1080 --subtitles en
qldm queue list
```

All commands are described in the [user guide](docs/GUIDE.md#command-line).

## Limitations

- Tested on Windows 11 and Ubuntu 24.04. Windows 10 and ARM64 have not been tested.
- On Linux, browsers installed as a Flatpak, and Chromium installed as a Snap, are not supported.
- On GNOME, the tray icon requires an extension, which Ubuntu includes.
- DRM-protected videos are not supported.
- Torrent downloads have been tested only between local peers, not with public swarms.
- The translations were made by machine and have not been reviewed by native speakers.

> [!IMPORTANT]
> Download only content that you are authorized to download. As with every torrent client, other peers can see your IP address unless you [use a VPN or proxy](docs/GUIDE.md#vpn-and-proxy).

## Building

Requirements: Rust 1.101 or later and the Visual Studio C++ Build Tools with the Windows SDK. The installer also requires Node.js 22 and NSIS 3.

```
cargo build --release
powershell -ExecutionPolicy Bypass -File installer\package.ps1
```

On Linux, a C compiler, `pkg-config`, `libfontconfig-dev`, `libxkbcommon-x11-dev` and `libxcb1-dev` are required, and Node.js 22, `unzip` and `squashfs-tools` for the packages:

```
cargo build --release
installer/package.sh
```

The programs are written to `target/release` and the packages to `target/package`. To view the interface with sample data, run
`cargo run -p qldm-window -- --demo`.

## Documentation

| Document | Contents |
|---|---|
| [User guide](docs/GUIDE.md) | Installation, settings, shortcuts and command line |
| [Architecture](docs/ARCHITECTURE.md) | Design, security and known issues |
| [IPC protocol](docs/PROTOCOL.md) | Interface of the background service |
| [Contributing](CONTRIBUTING.md) | Project structure, tests and pull requests |
| [Release process](docs/RELEASING.md) | Versioning, releases and licensing |
| [Security policy](SECURITY.md) | Reporting vulnerabilities |

## Roadmap

- [ ] Code signing
- [ ] Browser extension in the extension stores

Under consideration: macOS support.

## License

Released under the [MIT License](LICENSE). Third-party components are listed in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
