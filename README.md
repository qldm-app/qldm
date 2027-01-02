<p align="center">
  <img src="docs/images/cover.jpg" alt="QLDM: Many connections. One file. The free, open-source download manager for Windows, macOS and Linux. Beside it the main window and the window of a download" width="100%">
</p>

<h1 align="center">QaisLaib Download Manager (QLDM)</h1>

<p align="center">
  <b>One free and open-source program for files, videos, playlists, torrents and feeds.</b><br>
  For Windows, macOS, Linux and Android, written in Rust. No account, no ads, no tracking.
</p>

<p align="center">
  <img alt="Windows 10 or later, 64-bit" src="https://img.shields.io/badge/Windows-10_or_later,_64--bit-0b3246?labelColor=041620">
  <img alt="macOS 12 or later, Apple silicon and Intel" src="https://img.shields.io/badge/macOS-12_or_later,_Apple_silicon_%7C_Intel-0b3246?labelColor=041620&logo=apple&logoColor=white">
  <img alt="Linux, 64-bit: AppImage, deb and tar.gz" src="https://img.shields.io/badge/Linux-AppImage_%7C_deb_%7C_tar.gz-0b3246?labelColor=041620&logo=linux&logoColor=white">
  <img alt="Android 8 or later" src="https://img.shields.io/badge/Android-8_or_later-0b3246?labelColor=041620&logo=android&logoColor=white">
  <a href="CONTRIBUTING.md"><img alt="Rust 1.101 or later" src="https://img.shields.io/badge/Rust-1.101%2B-ff8a2a?labelColor=041620&logo=rust&logoColor=white"></a>
  <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/license-MIT-ff8a2a?labelColor=041620"></a>
  <img alt="Interface built with GPUI" src="https://img.shields.io/badge/interface-GPUI-0b3246?labelColor=041620">
  <a href="docs/GUIDE.md#browser-integration"><img alt="Extension for Chrome, Edge, Brave, Opera, Vivaldi, Firefox and others" src="https://img.shields.io/badge/browsers-Chrome_%7C_Edge_%7C_Brave_%7C_Opera_%7C_Firefox_and_more-0b3246?labelColor=041620"></a>
</p>

<p align="center">
  <a href="../../releases/latest"><img alt="Download for Windows, macOS, Linux and Android" src="https://img.shields.io/badge/Download_for_Windows,_macOS,_Linux_and_Android-ff8a2a?style=for-the-badge"></a>
  <a href="docs/GUIDE.md"><img alt="User guide" src="https://img.shields.io/badge/User_guide-041620?style=for-the-badge"></a>
  <a href="https://qldm-app.github.io"><img alt="Website" src="https://img.shields.io/badge/Website-041620?style=for-the-badge"></a>
  <a href="CHANGELOG.md"><img alt="Changelog" src="https://img.shields.io/badge/Changelog-041620?style=for-the-badge"></a>
</p>

<p align="center">
  <a href="#at-a-glance">At a glance</a> ·
  <a href="#features">Features</a> ·
  <a href="#comparison-with-internet-download-manager">Comparison</a> ·
  <a href="#installation">Installation</a> ·
  <a href="#command-line">Command line</a> ·
  <a href="#limitations">Limitations</a> ·
  <a href="#building">Building</a> ·
  <a href="#roadmap">Roadmap</a>
</p>

<p align="center">
  <a href="https://qldm-app.github.io/#film"><img src="docs/images/film.webp" alt="Play the video about QLDM, 2 minutes 6 seconds" width="640"></a><br>
  <sub>Watch the video on the <a href="https://qldm-app.github.io/#film">website</a> (2:06, with sound and English captions)</sub>
</p>

> [!WARNING]
> **Windows SmartScreen shows a warning during installation** because the files are not code-signed yet. Download QLDM only from the
> [releases](../../releases) of this repository and compare the file with `SHA256SUMS.txt`:
> `Get-FileHash QLDM-<version>-setup.exe`

## Works with your browser

<p align="center">
  <img src="docs/images/browsers/chrome.svg" alt="Chrome" width="112">
  <img src="docs/images/browsers/edge.svg" alt="Edge" width="112">
  <img src="docs/images/browsers/brave.svg" alt="Brave" width="112">
  <img src="docs/images/browsers/opera.svg" alt="Opera" width="112">
  <img src="docs/images/browsers/vivaldi.svg" alt="Vivaldi" width="112">
  <img src="docs/images/browsers/firefox.svg" alt="Firefox" width="112">
  <img src="docs/images/browsers/librewolf.svg" alt="LibreWolf" width="112">
  <img src="docs/images/browsers/zen.svg" alt="Zen" width="112">
  <img src="docs/images/browsers/safari.svg" alt="Safari: partial support" width="112">
  <img src="docs/images/browsers/android.svg" alt="Android: any browser" width="112">
</p>

The [browser extension](docs/GUIDE.md#browser-integration) sends downloads and videos to QLDM. It works with Chrome, Edge, Brave, Opera, Vivaldi, Chromium, Firefox, LibreWolf, Waterfox and Zen on Windows, macOS and Linux.

> [!IMPORTANT]
> **The extension is in the [Chrome Web Store](https://chromewebstore.google.com/detail/ghlifgbdhkmfchhljihgakigiafiemih).** Chrome, Edge, Brave, Opera, Vivaldi and Chromium can install it there with one click.
> Some of them ask first whether extensions from this store are allowed. Install QLDM as well, because the extension passes the downloads on to it. The version for Firefox is still in review;
> until then, *Settings → Browsers* in QLDM shows the steps.

- **Videos:** the version in the Chrome Web Store does not show the video button on all sites. Where it is missing, copy the link and paste it into QLDM.
- **Safari:** partial support, without the extension. Copy the link and paste it into QLDM.
- **Android:** use *Share* in any browser and select QLDM.

<sub>Names and logos are trademarks of their owners. Android robot by Google, CC BY 3.0.</sub>

## At a glance

![Main window with the list of downloads, their progress, speed and server](docs/images/dark.webp)

<table>
<tr>
<td width="33%" valign="top"><b><a href="#fast-and-resumable-downloads">Up to 16 connections per file</a></b><br>Added automatically as long as the speed increases</td>
<td width="33%" valign="top"><b><a href="#fast-and-resumable-downloads">Resumes after interruptions</a></b><br>Pauses, crashes, restarts and expired links</td>
<td width="33%" valign="top"><b><a href="#videos-and-music">A button on videos</a></b><br>Quality, audio language and subtitles</td>
</tr>
<tr>
<td width="33%" valign="top"><b><a href="#parts-and-chapters">Parts of videos</a></b><br>From one time to another, or chapter by chapter</td>
<td width="33%" valign="top"><b><a href="#playlists-and-series">Playlists and seasons</a></b><br>With folders and numbered files</td>
<td width="33%" valign="top"><b><a href="#torrents">Torrents</a></b><br>Optionally only while a VPN is connected</td>
</tr>
<tr>
<td width="33%" valign="top"><b><a href="#control-from-a-phone">Control from a phone</a></b><br>Connected with a QR code and a one-time PIN</td>
<td width="33%" valign="top"><b><a href="#queues-schedule-and-automation">Queues and schedule</a></b><br>Shuts the computer down when all is completed</td>
<td width="33%" valign="top"><b><a href="#whole-pages-and-feeds">Links, images and feeds</a></b><br>Everything on a page, and new podcast episodes</td>
</tr>
<tr>
<td width="33%" valign="top"><b><a href="#fast-and-resumable-downloads">Several servers at once</a></b><br>Mirrors, FTP and single files from ZIP archives</td>
<td width="33%" valign="top"><b><a href="#appearance">Themes and glass</a></b><br>Five themes, eight accent colors, 14 languages and more than 100 coming soon</td>
<td width="33%" valign="top"><b><a href="#security-and-privacy">Private by design</a></b><br>Signed updates and encrypted sign-ins</td>
</tr>
</table>

## Features

- [Fast and resumable downloads](#fast-and-resumable-downloads)
- [Browser integration](#browser-integration)
- [Videos and music](#videos-and-music): [parts and chapters](#parts-and-chapters), [playlists and series](#playlists-and-series)
- [Torrents](#torrents)
- [Control from a phone](#control-from-a-phone)
- [Android app](#android-app)
- [Cooperative download](#cooperative-download)
- [Whole pages and feeds](#whole-pages-and-feeds)
- [Queues, schedule and automation](#queues-schedule-and-automation)
- [Managing downloads](#managing-downloads)
- [Network and statistics](#network-and-statistics)
- [Appearance](#appearance)
- [Security and privacy](#security-and-privacy)

### Fast and resumable downloads

| Every connection, with its server and country | Speed of the last minutes |
|:---:|:---:|
| <img src="docs/images/download.webp" alt="Window of a download with a table of its connections to two servers" width="430"> | <img src="docs/images/speed.webp" alt="Window of a download with a graph of its speed" width="430"> |

- **Up to 16 connections per file**, added automatically as long as the speed increases, or up to 32 if set manually. A connection that finishes its part helps with the slowest one.
- **Pause and resume**, also after a crash or a restart of the computer. The end of each part is compared with the server before it continues.
- **Expired links:** start the download again in the browser, and QLDM continues it with the new link if the file is the same.
- **Mirrors:** one file from several servers at the same time. QLDM compares the files before it uses a mirror.
- **FTP servers**, also with a user name and password.
- **ZIP archives:** shows the files in an archive on a server and downloads only those you select.
- **Playback during the download:** opens videos, music and pictures while they are still downloading.
- **Automatic retries** after connection errors, with an increasing delay.
- **SHA-256 checksums** to verify a file.
- **Notices** if a file was already downloaded, or if a server sends a web page instead of the file.

### Browser integration

![Button "Download this video" on a video in the browser, with a choice of quality, part of the video, audio, name and folder](docs/images/browser.webp)

- **Takes over downloads** from Chrome, Edge, Brave, Opera, Vivaldi, Chromium, Firefox, LibreWolf, Waterfox and Zen, including those that require a sign-in.
- **Button on videos** in the web page, in the theme and accent color of the application. It can be turned off for single sites.
- **You decide what is taken over:** exclude sites, set a minimum file size, or hold <kbd>Alt</kbd> while clicking to download with the browser.
- **Menu commands** for a link, selected links, all links, all images and all videos of a page.
- **Popup** with the videos found on the page, the active downloads and the recent activity.
- **Falls back to the browser** if QLDM cannot download the same file. Private windows are left alone.

### Videos and music

- **Qualities** as offered by the site, with their format and size. *All formats* lists every single one.
- **MP4, MKV, WebM, MP3, M4A and Opus**, as video or audio only.
- **Audio language and subtitles** of your choice.
- **HLS and DASH streams**, and the sites supported by yt-dlp, which is included.
- **Chapters, cover and artist** are added to the files.

#### Parts and chapters

<img align="right" src="docs/images/parts.webp" alt="Video window with the choice between the whole video, a selected time, each chapter as a file, and single chapters" width="330">

Instead of the whole video, you can download a part of it, with the button in the browser or in the window of QLDM:

- **Selected time:** only the part between two times, such as `1:20` and `3:45`.
- **One chapter** from the list of chapters.
- **Each chapter as a file**, for concerts, lectures and audiobooks.

Only the data of the selected part is downloaded, as far as the site allows it. Videos are cut at the nearest key frame before the start, without re-encoding.

<br clear="right">

#### Playlists and series

<img align="right" src="docs/images/series.webp" alt="Playlist window with a selection by season" width="330">

- **Entire playlists** with up to 1,000 videos.
- **Select** single videos, a season, a range such as `1-20, 25`, or by search.
- **Quality and subtitles** for all selected videos at once.
- **Folders** for the playlist and for each season.
- **Numbered files** such as `01 - Title.mp4` or `S01E03 - Title.mp4`.
- **Already downloaded** videos are marked and not selected.
- **One row** in the list with the total progress, which can be expanded.

<br clear="right">

### Torrents

<img align="right" src="docs/images/torrent.webp" alt="Torrent window with file selection" width="330">

- **Magnet links and `.torrent` files** in the same list as all other downloads.
- **File selection** before the download starts.
- **Only with VPN:** torrents wait until your VPN is connected, stop when it is disconnected, and never switch to the normal connection. This is optional.
- **SOCKS5 proxy**, or a fixed network adapter.
- **Encrypted connections** where the peers support them.
- **Details:** seeders, leechers, trackers, and every connected peer with its client and speeds.
- **Seeding** up to a ratio that you set, with an upload limit.
- **Default app** for magnet links and `.torrent` files, if you want.

<br clear="right">

### Control from a phone

![The computer shows a PIN for a phone that wants to connect, and the phone shows the downloads](docs/images/phone.webp)

1. Turn on *Control from other devices* and scan the QR code with a phone or tablet in the same network. An iPhone, iPad or computer only needs its browser. On Android, the page opens the [app](#android-app).
2. Select *Connect* on the phone. The computer shows which device is asking, and a PIN.
3. Enter the PIN. The device stays connected until you disconnect it.

From the phone you can **add links and videos, pause, resume and remove downloads, change the speed limit, watch videos and play music, and save completed files to the phone with one tap**. It works the same way on a tablet or another computer. The files
go straight through your own network, without a cloud.

The QR code contains only the address and gives no access by itself. Each PIN works once, for five minutes, and only for the device that asked. Unknown devices can be rejected, and each connected device can be
disconnected separately.

<p align="center"><img src="docs/images/devices.webp" alt="Settings with the QR code and the connected devices" width="640"></p>

### Android app

![The app in the dark theme: the list of downloads, the options for a video, and the downloads of a computer](docs/images/android.webp)

The app uses the same download engine as the desktop versions and works without a computer.

- **Files, videos, playlists and torrents**, with several connections, pause and resume, mirrors, and single files from ZIP archives.
- **Add downloads** with *Share* in the browser or another app, or paste links.
- **Queues, schedule, feeds and rules for sites**, as on the desktop. Downloads can wait for Wi-Fi.
- **Continues in the background** and shows the progress in a notification.
- **Controls QLDM on other devices:** scan the QR code of a computer, enter the PIN, and add, pause or remove its downloads in the app. Completed files can be saved to the phone.
- **The same themes, accent colors and 14 languages**, with an optional glass effect.

The app is not in an app store. Android asks for permission to install it, and the app shows when a new version is available. See the [user guide](docs/GUIDE.md#android-app).

### Cooperative download

![The window of a cooperative download: a ring with the share of each device, and the list of this computer, a phone and a laptop](docs/images/cooperative.webp)

Several devices load one file together. Each of them loads other parts and passes them on immediately, and only the device with the download saves the file.

- **Computers, phones and tablets** join with a QR code or a link. The next time, select them from a list; each one asks its user first.
- **Each device has its own color** in the progress bar, with its speed and its share of the file.
- **Devices can join and leave at any time.** Interrupted connections are restored, and known devices find each other again in another network.
- **Phones can use mobile data** for their parts and pass them on over Wi-Fi, if you turn it on.
- **Encrypted** between the devices. Cookies and passwords stay on the device with the download.

The download becomes faster if the provider or the network limits the speed of each device, or if the devices have different internet connections. Devices that share one connection that is already fully used do not make it faster. See the
[user guide](docs/GUIDE.md#cooperative-download).

### Whole pages and feeds

| All links of a page | All images of a page |
|:---:|:---:|
| <img src="docs/images/links.webp" alt="List of the links on a web page with filters by type" width="330"> | <img src="docs/images/images.webp" alt="List of the images on a web page" width="330"> |

- **Links and images of a page** in a list with filters by type and name. Images are listed in the largest size that the page offers.
- **Numbered links:** `photo[001-120].jpg` adds 120 downloads.
- **RSS and Atom feeds:** podcasts, video channels and torrent feeds are read every 30 minutes, and new items are downloaded automatically if you want. Words in the title include or exclude items.

![Page with two feeds and the episodes of a podcast](docs/images/feeds.webp)

### Queues, schedule and automation

| Queues | Schedule |
|:---:|:---:|
| <img src="docs/images/queues.webp" alt="Two queues with their downloads and the number of simultaneous downloads" width="430"> | <img src="docs/images/schedule.webp" alt="Times of the week for queues and speed limits" width="430"> |

- **Several queues**, each with its own number of simultaneous downloads. Change the order by dragging.
- **Schedule** for the days and times of the week, for queues and for speed limits.
- **When completed:** open the file, or let the computer sleep, hibernate or shut down, after one download or after all of them. A countdown allows you to cancel.
- **Categories** save videos, music, images, documents, programs and archives to their own folders. They can be edited and extended.
- **Start at login** resumes unfinished downloads.

### Managing downloads

| Confirmation while the download already runs | Tray window |
|:---:|:---:|
| <img src="docs/images/confirmation.webp" alt="Confirmation window with file name and folder" width="430"> | <img src="docs/images/tray.webp" alt="Tray window with the active downloads and the speed limit" width="360"> |

- **Confirmation** of the name and folder, for all downloads, new sites, large files or none. The download already runs in the background, so that no time is lost and one-time links do not expire.
- **Undo:** a canceled download can be restored for ten minutes.
- **Table or list:** select, sort, move and resize the columns, or use the list with a graph for each download.
- **A window for each download** with its connections, speed graph, server, limits and history.
- **Source page:** opens the page that a file or video comes from, also after it is completed.
- **Rename or move** files, also while they are downloading.
- **Search field with commands:** finds downloads and runs commands such as `pause` or `limit 2`.
- **Tray window** for the current status and the speed limit, and a **mini window** that stays in front and takes links by drag and drop.
- **Completed files** by date and type, as a grid or a list.
- **Notifications and sounds**, which are held back while you play or watch in full-screen mode.
- **Backup:** export and import of the settings and the list. Links can also be imported from text files and from IDM.
- **Temporary files** on the same drive, in a custom folder or in the destination. Leftover files are found and can be restored or deleted.
- **Keyboard shortcuts** for all common actions, and a [command line](#command-line).

![Search field with the commands for the speed limit](docs/images/commands.webp)

### Network and statistics

| Network settings and rules for sites | Statistics |
|:---:|:---:|
| <img src="docs/images/network.webp" alt="Settings for connections, retries, proxy and rules for two sites" width="430"> | <img src="docs/images/statistics.webp" alt="Downloaded amounts by day, site and file type" width="430"> |

- **Speed limits** for everything, for a single download, for a site and by schedule.
- **Rules for sites:** folder, queue, connections, speed limit and user agent.
- **Proxy:** system settings, HTTP or SOCKS5, with a separate setting for torrents.
- **Server details:** country with its flag, address, encryption and software of the server.
- **Statistics** by day, site and file type. They are stored only on your computer.

### Appearance

| Dark with glass effect | Light |
|:---:|:---:|
| <img src="docs/images/dark.webp" alt="Main window in the dark theme" width="430"> | <img src="docs/images/light.webp" alt="Main window in the light theme" width="430"> |
| **Midnight, accent color teal** | **Paper, accent color violet** |
| <img src="docs/images/midnight.webp" alt="Main window in the theme Midnight with teal as accent color" width="430"> | <img src="docs/images/paper.webp" alt="Main window in the theme Paper with violet as accent color" width="430"> |
| **Black, accent color green** | **Right-to-left languages** |
| <img src="docs/images/black.webp" alt="Main window in the theme Black with green as accent color" width="430"> | <img src="docs/images/urdu.webp" alt="Mirrored main window in Urdu" width="430"> |

- **Five themes** (Light, Paper, Dark, Midnight and Black) or that of the system, and **eight accent colors**.
- **Glass effect** with adjustable transparency.
- **14 languages:** Arabic, Bengali, Chinese (simplified and traditional), English, French, German, Hindi, Japanese, Portuguese (Brazil), Russian, Spanish (Spain and Latin America) and Urdu. More than 100 languages are coming soon.
- **Compact rows** and **reduced motion**, if you prefer.

<p align="center"><img src="docs/images/appearance.webp" alt="Settings for theme, accent color, glass effect and transparency" width="640"></p>

### Security and privacy

- **No account, ads or tracking.** Apart from your downloads and feeds, QLDM contacts only GitHub to check for updates, which can be turned off.
- **Signed updates** are verified before the installation and installed only after you confirm.
- **Cookies and passwords** are stored encrypted and deleted when the download is completed.
- **Only your user account** can access the download service.
- **Written in Rust:** the download engine, the background service and the interface are native programs, without an embedded browser.
- **Open source** under the MIT License.

## Comparison with Internet Download Manager

### Speed

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/compare-speed-dark.svg">
  <img src="docs/images/compare-speed-light.svg" alt="Download speed of QLDM and IDM. Limited per connection: 30.1 and 14.1 MB/s. Distant server: 47.6 and 21.5 MB/s. Unstable connection: 39.4 and 20.5 MB/s. No limit: 542 and 298 MB/s." width="100%">
</picture>

Very small files finish in under a quarter of a second in both programs; IDM is slightly quicker there (256 KB:
0.07 s, QLDM 0.23 s). Results depend on the server and the connection.

### Memory and processor

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/compare-load-dark.svg">
  <img src="docs/images/compare-load-light.svg" alt="Memory in the tray, idle: QLDM 8 MB, IDM 26 MB. Memory while downloading, highest value, in the tray: QLDM 20 MB, IDM 34 MB. Processor time, 100 MB from a distant server: QLDM 0.16 s, IDM 0.86 s." width="100%">
</picture>

<details>
<summary>How this was measured</summary>

Measured on December 31, 2026, with a pre-release build of QLDM 0.7.0 and IDM 6.43 build 21 on Windows 11 (Intel Core
Ultra 7 155H), with a test server on the same computer. Default settings: up to 16 connections in QLDM, 8 in IDM. Each
value is the median of 7 downloads, and every file was checked by its SHA-256 checksum. The time runs from the first
request to the finished file. Both programs ran in the tray.

</details>

### Features

| | <img src="crates/desktop/assets/icon.svg" alt="" width="24" align="center"> QLDM | <img src="docs/images/idm.webp" alt="" width="24" align="center"> IDM |
|---|---|---|
| Free, no registration | ✅ | ❌ 30-day trial, then a license |
| Open source | ✅ MIT License | ❌ |
| Windows | ✅ | ✅ |
| Linux | ✅ | ❌ |
| macOS | ✅ | ❌ |
| Android | ✅ | ❌ |
| iPhone and iPad | 🕓 On the way | ❌ |
| Several connections per file | ✅ | ✅ |
| Resumes after a restart or crash | ✅ | ✅ |
| New address for an expired link | ✅ | ✅ |
| Queues and scheduler | ✅ | ✅ |
| Speed limits and categories | ✅ | ✅ |
| Browser integration and video button | ✅ | ✅ |
| Links and images of a page | ✅ | ✅ |
| Proxy, FTP and command line | ✅ | ✅ |
| Dark theme | ✅ | ✅ |
| Import of `.ef2` lists | ✅ | ✅ |
| Torrents and magnet links | ✅ | ❌ |
| Torrents only with a VPN | ✅ | ❌ |
| Several mirrors for one file | ✅ | ❌ |
| Playlists and seasons | ✅ | ❌ |
| Part of a video, chapters as files | ✅ | ❌ |
| Podcast, video and torrent feeds | ✅ | ❌ |
| Control from a phone | ✅ | ❌ |
| Cooperative download with several devices | ✅ | ❌ |
| Statistics | ✅ | ❌ |
| Country of the server | ✅ | ❌ |
| Portable version | ✅ | ❌ |
| Speed limit by time of the week | ✅ | ❌ |
| Undo for a cancelled download | ✅ | ❌ |
| Glass effect with adjustable transparency | ✅ | ❌ |
| Commands in the search field | ✅ | ❌ |
| Extension in the browser stores | ✅ [Chrome Web Store](https://chromewebstore.google.com/detail/ghlifgbdhkmfchhljihgakigiafiemih), others 🕓 coming soon | ✅ |
| Download of whole websites | 🕓 Coming soon | ✅ |
| Virus scan after the download | 🕓 Coming soon | ✅ |
| Download quotas | 🕓 Coming soon | ✅ |
| Languages | 14 available, more than 100 🕓 coming soon | More than 30 |

According to the [feature list](https://www.internetdownloadmanager.com/features2.html) and the
[FAQ](https://www.internetdownloadmanager.com/support/faq.html) of IDM, December 2026. ❌ means that the documentation of IDM does
not mention the feature. Internet Download Manager is a product of Tonec. Its name and icon are trademarks of their owner and only identify the product here.

## Installation

| Package | Description |
|---|---|
| `QLDM-<version>-setup.exe` | Installs for the current user. Administrator rights are not required |
| `QLDM-<version>-portable.zip` | Extract to any folder and run `qldm-desktop.exe` |
| `QLDM-<version>.dmg` | macOS 12 or later, Apple silicon and Intel. See [the first start](docs/GUIDE.md#macos) |
| `QLDM-<version>-x86_64.AppImage` | Linux. Make the file executable and run it. It updates itself |
| `qldm_<version>_amd64.deb` | Debian, Ubuntu and Linux Mint: `sudo apt install ./qldm_<version>_amd64.deb` |
| `QLDM-<version>-linux-x86_64.tar.gz` | Linux. Extract to any folder and run `qldm-desktop` |
| `QLDM-<version>-android-arm64-v8a.apk` | Android 8 or later, for most phones and tablets |
| `QLDM-<version>-android-armeabi-v7a.apk` | Android 8 or later, for older devices with a 32-bit system. Without the sites that need yt-dlp |
| `QLDM-<version>-android-x86_64.apk` | Android 8 or later, for devices and emulators with an Intel or AMD processor |

1. Download a package from the [latest release](../../releases/latest) and run it.
2. Open *Settings → Browsers* and follow the steps for your browser. For Chrome and other browsers based on Chromium, the extension is also in the [Chrome Web Store](https://chromewebstore.google.com/detail/ghlifgbdhkmfchhljihgakigiafiemih).
3. Start a download in the browser, or copy a link and press <kbd>Ctrl</kbd>+<kbd>V</kbd> in QLDM.

yt-dlp and QuickJS are included. No other software is required, except `ffmpeg` for MP3 files on macOS and Linux. The Linux packages require glibc 2.35 or later (Ubuntu 22.04,
Debian 12, Fedora 36). See the [user guide](docs/GUIDE.md#linux) for details.

> [!NOTE]
> Firefox removes manually loaded extensions when it closes. The extension must then be loaded again.

## Command line

The program `qldm` is located in the installation folder. The AppImage runs it with `--cli`.

```
qldm get https://example.com/file.zip --dir Downloads --limit 2M
qldm queue add https://example.com/file.zip --priority 5
qldm video add <page> --quality 1080 --subtitles en
qldm torrent files file.torrent
qldm queue list
```

All commands are described in the [user guide](docs/GUIDE.md#command-line).

## Limitations

- Tested on Windows 11 and Ubuntu 24.04. Windows 10 and ARM64 have not been tested.
- The Android app has been tested on Android 10, 12 and 16. Other versions from Android 8 have not been tested.
- Cooperative downloads have been tested with Windows computers and Android phones. Linux and macOS have only been tested with automatic tests. Videos and torrents cannot be shared yet.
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

On macOS, the Xcode command line tools and Node.js 22 are required, and both Rust targets (`aarch64-apple-darwin` and `x86_64-apple-darwin`) for the disk image:

```
installer/package-mac.sh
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

- [ ] Tutorial for new users, and a summary of the changes after each update
- [ ] Code signing
- [ ] Browser extension in the stores for Firefox and Edge (in review or preparation)
- [ ] iPhone and iPad app
- [ ] Download of whole websites
- [ ] Virus scan after the download
- [ ] Download quotas
- [ ] More than 100 languages

## License

Released under the [MIT License](LICENSE). Third-party components are listed in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
