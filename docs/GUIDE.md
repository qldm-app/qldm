# QaisLaib Download Manager user guide

- [Installation](#installation)
- [Main window](#main-window)
- [Queues and schedule](#queues-and-schedule)
- [Several files at once](#several-files-at-once)
- [Feeds](#feeds)
- [Control from other devices](#control-from-other-devices)
- [Android app](#android-app)
- [Download confirmation](#download-confirmation)
- [Browser integration](#browser-integration)
- [Videos](#videos)
- [Torrents](#torrents)
- [Network](#network)
- [Temporary files](#temporary-files)
- [Export and import](#export-and-import)
- [Updates](#updates)
- [Keyboard shortcuts](#keyboard-shortcuts)
- [Command line](#command-line)
- [File locations](#file-locations)
- [Known limitations](#known-limitations)

## Installation

| Package | Description |
|---|---|
| `QLDM-<version>-setup.exe` | Installs for the current user. No administrator rights required |
| `QLDM-<version>-portable.zip` | Extract to any folder and run `qldm-desktop.exe` |
| `QLDM-<version>.dmg` | macOS, for Apple silicon and Intel. Updates itself |
| `QLDM-<version>-x86_64.AppImage` | Linux. A single file that updates itself |
| `qldm_<version>_amd64.deb` | Debian, Ubuntu, Linux Mint and other distributions based on them |
| `QLDM-<version>-linux-x86_64.tar.gz` | Linux. Extract to any folder and run `qldm-desktop` |
| `QLDM-<version>-android-arm64-v8a.apk` | Android phones and tablets |
| `QLDM-<version>-android-armeabi-v7a.apk` | Android devices with a 32-bit processor. Without the sites that need yt-dlp |
| `QLDM-<version>-android-x86_64.apk` | Android on Intel and AMD processors, such as Chromebooks and emulators |

### Windows

Requires Windows 10 or later, 64-bit. The files are not code-signed yet, so Windows SmartScreen shows a warning.

For unattended installation, run the installer with `/S`. The installation folder is set with `/D=C:\Folder`, which must be the last argument. The
uninstaller accepts `/S`, and `/PURGE` to also delete the download list and settings.

### macOS

Requires macOS 12 or later. The application runs on Macs with Apple silicon and Intel processors.

1. Open `QLDM-<version>.dmg` and drag QLDM into the *Applications* folder.
2. Open QLDM. The application is not notarized by Apple yet, so macOS blocks the first start. Close the message.
3. Open *System Settings → Privacy & Security*, scroll down and click *Open Anyway* next to QLDM. Confirm with your password.

This is necessary only once. Updates within QLDM do not require it.

To convert downloads to MP3, install `ffmpeg`, for example with Homebrew (`brew install ffmpeg`). All other features work without it.

To remove QLDM, turn off *Start at login* in the settings, quit the application and move it to the Trash. The download list and settings remain in
`~/Library/Application Support/QLDM`.

### Linux

Requires a 64-bit x86 system with glibc 2.35 or later (Ubuntu 22.04, Debian 12, Fedora 36), and X11 or Wayland.

**AppImage:** Move the file to its permanent location, then make it executable and start it:

```
chmod +x QLDM-<version>-x86_64.AppImage
./QLDM-<version>-x86_64.AppImage
```

QLDM adds itself to the application menu. The AppImage requires FUSE, which most distributions include (`fuse3`).

**Debian package:**

```
sudo apt install ./qldm_<version>_amd64.deb
```

To convert downloads to MP3, install `ffmpeg`. All other features work without it.

To remove QLDM, turn off *Start at login* in the settings and quit the application. Then uninstall the package or delete its files. The download list and
settings are located in `~/.local/share/qldm`. The AppImage and the archive also create `~/.local/share/applications/qldm.desktop`.

## Main window

![Main window](images/dark.webp)

**Downloads** lists all downloads: active, queued, paused, failed and completed. The graph shows the download speed of the last minute, divided
by download. The buttons above the list select the view and its columns. Drag the border of a column to change its width, and click its title to sort. Double-click a download to
open its window with the connections, the speed graph, the server, limits and the history.

*Resume all* and *Pause all* at the top apply to all downloads. To pause, resume or remove only some of them, select them with the check boxes in front of the names and use the buttons above the list. The check box in the title row selects all downloads that are shown; `Shift` and a click select a range.

The time under the speed is the sum of the remaining times of all active downloads. Downloads that run at the same time can be completed earlier.

**Completed** lists all completed files by date, with filters by file type.

**Queues**, **Schedule** and **Feeds** are described below. **Statistics** shows the downloaded amounts by day, site and file type. They are stored only on the computer.

**Settings** contains all options.

*Settings → Appearance* sets the theme, the accent color, the row height, the mini window and the *Glass effect*, which makes the windows translucent. The video button and the popup in the browser use the same appearance.
*Transparency* controls how much of the background shows through; above 50 %, text can be hard to read on some backgrounds. Windows turns transparency off in
battery saver mode or when *Transparency effects* are disabled under *Personalization → Colors*. QLDM then uses its normal colors. On Linux, the background is
visible through the window only if the desktop can blur it, such as KDE Plasma with Wayland. Other desktops show a colored background instead.

### Adding downloads

- Paste a link anywhere in the window with Ctrl+V.
- Drag a link or a `.torrent` file onto the window.
- Paste a link with a range of numbers or letters, such as `https://example.org/photo[001-120].jpg`, to add all of them.
- Select *New download with options…* in the search field to set the file name, folder, sign-in, checksum, number of connections or speed limit.

The search field also finds downloads and runs commands such as `pause`, `limit 2` or `limit none`.

### Managing downloads

Right-click a download to open its menu.

| Command | Description |
|---|---|
| *Open*, *Show in folder* | Opens a completed file or its folder |
| *Open source page* | Opens the web page that the download or video comes from |
| *Copy link* | Copies the download address |
| *Details* | Progress, connections and history |
| *Play* | Opens a video, music or picture in the default player, also while downloading. Playback waits where data is missing |
| *Show contents…* | Lists the files of a ZIP archive on the server, to download only some of them |
| *Rename or move…* | Changes the file name or folder, also while downloading |
| *Update link…* | Replaces an expired link. The download resumes if the file is the same |
| *Speed limit…* | Limits this download |
| *Queue*, *When completed* | Selects the queue, and what happens after this download |
| *Move to top*, *Move to bottom* | Changes the queue order. Queued downloads can also be dragged |
| *Download again* | Downloads a completed file again |
| *Start seeding*, *Stop seeding* | For completed torrents |
| *Remove from list*, *Delete file* | Removes the entry, or also deletes the file. QLDM asks first. When an entry is removed, the file is only deleted if *Also delete from the disk* is selected |

### Tray icon

Closing the window keeps QLDM running in the tray. Click the tray icon for the current status, *Pause all* and the speed limit. Select *Quit* in its
menu to exit. Unfinished downloads resume at the next start.

On macOS, the icon is in the menu bar. QLDM is shown in the Dock only while a window is open. <kbd>Command</kbd>+<kbd>Q</kbd> quits it completely.

On Linux, a click opens the main window and a right-click opens the menu. GNOME shows tray icons only with an extension such as *AppIndicator*, which Ubuntu
includes. Without a tray icon, open QLDM again from the application menu and quit it in the settings.

## Queues and schedule

Each queue on the page *Queues* has its own number of simultaneous downloads and can be stopped and started. The maximum number of active downloads in the settings applies to all queues together.
*When all downloads are completed* lets the computer sleep, hibernate or shut down. A window with a countdown of 60 seconds allows you to prevent it.

The page *Schedule* contains rules for the days and times of the week. A queue with such a rule runs only at these times. Other rules change the speed limit. The computer must be on.

## Several files at once

*List the links on this page* and *List the images on this page* in the menu of a page or of the extension open a list with filters. Images are listed in the largest size that the page offers, without
icons. *List the selected links* appears if text is selected. Without the extension, paste the address of the page into the main window and select *List the links on this page*.

## Feeds

The page *Feeds* reads RSS and Atom feeds every 30 minutes: podcasts, video channels and torrent sites offer them. With *Download new items automatically*, everything that is published from then on is
downloaded. Items that were already in the feed can be downloaded one by one.

| Option | Description |
|---|---|
| *Words in the title* | Only for automatic downloads. `-word` excludes items, `one\|two` accepts either word |
| *Folder*, *Queue* | For all downloads of this feed |
| *Quality of videos* | For feeds whose items are pages with a video |

## Control from other devices

Turn on *Settings → Other devices → Control from other devices*. Then connect the device:

1. Scan the QR code with a phone or tablet in the same network, or open the address in its browser. Android devices use the [app](#android-app): select *Open in the QLDM app* on the page, or scan the code under *Settings → Other devices → Control another device*.
2. Select *Connect* on the device. The computer shows a window with the name and address of the device and a PIN.
3. Enter the PIN on the device.

The page shows the downloads, adds links, pauses and resumes. Completed videos and music can be played on the device, and the button next to *Play* saves the file there. The device stays connected until you disconnect it in the same settings. The button with the pencil changes its name in the list.

To use the page on Android without the app, turn on *Desktop site* in the menu of the browser.

The QR code contains only the address, so it gives no access by itself. A PIN is valid for five minutes, works once, and only for the device that asked for it. If you do not know the device, select *Reject*. It
cannot ask again for ten minutes.

The connection is not encrypted, so use it only in networks that you trust. Windows may ask whether QLDM may accept connections from the network.

## Cooperative download

Several devices can load one file together. Each of them loads other parts and passes them on immediately, and only the device with the download saves the file. The download becomes faster if the internet provider or the network limits the speed of each device, or if the devices have different internet connections. For example, if a mobile network gives each phone 2 Mbit/s, several phones with their own SIM cards can add their speeds together. Devices that use the same connection of a router share its speed and, for most servers, one address. If that connection is already fully used, or the server limits the speed of each address, more devices do not help.

1. Right-click an active download and select *Cooperative download…*. *Control from other devices* must be turned on.
2. On a phone or tablet, scan the code with the app under *Settings → Other devices → Control another device → Scan QR code*, or with the camera. On a computer, copy the link, and paste it into the field at the top of QLDM.

The next time, no code is necessary: known devices are in the menu under *Cooperative download*. Select one of them or *All devices*; *Add new device…* opens the window with the list of devices, where *Add new device* shows the code. A phone that already controls this computer with the app is known without a code. Each device asks its user for permission first. If QLDM is not open there, the invitation waits until it is opened.

The window lists each device once. *Connected* means that the device has just answered; otherwise, *Not connected* is shown within a few seconds. *Invite* asks a device for help, and the cross removes it. In another network, known devices find each other again on their own, if both are in the same network. If a network blocks messages between devices, scan the code once more; the device keeps its entry and its name.

All known devices are under *Settings → Other devices*, with what they are used for. A device that is removed there can no longer control this one, and has to be added again for cooperative downloads. Devices added for a cooperative download cannot control this computer; that always requires a PIN.

A phone can use its own internet connection for this: turn on *Use mobile data* when the app asks whether to help. It then loads its parts over mobile data and passes them on over Wi-Fi. This counts towards the data plan, and is off unless it is selected.

A phone or tablet can also ask other devices for help: tap the download in the app and select *Cooperative download…*. *Control from other devices* must be turned on there too.

Each device has its own color in the progress bar, and the details of the download show how much it loaded. Devices can join and leave at any time. Parts that they have already passed on are kept.

The link gives access to this one download until it is completed or the cooperative download is ended. The parts are encrypted on their way between the devices. Cookies and passwords stay on the device with the download, so other devices cannot help if the server requires a sign-in. Videos and torrents cannot be shared yet.

A device that helps adds speed if the provider limits each device separately. If all devices share one limit, more devices do not make the download faster. QLDM measures this: it then uses only a few connections of the other device, so that this one keeps its speed, and shows a note. If the server limits the connections from one network, the other devices give way too.

## Android app

Requires Android 8 or later.

1. Open `QLDM-<version>-android-arm64-v8a.apk` on the device.
2. Android asks whether the browser or file manager may install apps. Allow it for this installation.

On Huawei phones, AppGallery can show *Threat detected* and that the app "does not meet Huawei quality and security standards". On a phone with EMUI 16, the same message appeared for empty test apps, while the virus scan of the phone found nothing in QLDM. *Install* continues the installation.

The app downloads files, videos, playlists and torrents on the device itself, with the same queues, schedule, feeds and rules for sites as on a computer. To add a download, tap *+*, or use *Share* in the browser
or another app and select QLDM. Files are saved in the folder *Download* of the device, or on an SD card with Android 11 and later.

Downloads continue while the app is closed; a notification shows their progress. Some manufacturers stop apps in the background to save power. If downloads stop, allow QLDM to run in the background in the battery settings of the system.

**Control another device:** The app shows and adds the downloads of QLDM on a computer, phone or tablet in the same network.

1. On the other device, turn on *Settings → Other devices → Control from other devices*.
2. In the app, select *Settings → Other devices → Control another device → Scan QR code*, or enter the address that the other device shows, such as `192.168.1.20:8130`.
3. Enter the PIN that the other device shows.

The camera app of the phone opens the same code in the browser. Select *Open in the QLDM app* there to continue in the app.

After that, the button next to the search opens the connected devices. Their names can be changed under *Settings → Other devices*. *Save to this device* copies a completed file to the phone. Playlists can only be added on the device itself.

## Download confirmation

![Confirmation window](images/confirmation.webp)

When a browser starts a download, QLDM asks for the file name and folder. The download runs in the background in the meantime.

| Option | Description |
|---|---|
| *Download* | Saves the file to the selected folder |
| *Download later* | Adds the download to the list in paused state |
| *Cancel* | Cancels the download. This can be undone for ten minutes |

Under *Settings → Confirmation*, choose whether to confirm all downloads, new sites and file types only, large files only, or none. Exceptions for sites and
file types are listed on the same page.

## Categories

Files are saved to a subfolder of the default folder according to their type: *Videos*, *Music*, *Images*, *Documents*, *Programs*, *Archives* or *Torrents*.
All other files are saved to the default folder. Under *Settings → General*, categories can be edited, added or turned off.

## Browser integration

The extension works with Chrome, Edge, Brave, Opera, Vivaldi, Chromium, Firefox, LibreWolf, Waterfox and Zen. Safari is partially supported, without the extension: copy the link and paste it into QLDM.

QLDM offers the extension in the window *Add QLDM to your browser* until one browser has it. There are two ways to install it:

- **From the [Chrome Web Store](https://chromewebstore.google.com/detail/ghlifgbdhkmfchhljihgakigiafiemih)**, with one click, in Chrome, Edge, Brave, Opera, Vivaldi and Chromium. The browser keeps it up to date. Some browsers ask first whether extensions from this store are allowed. This version does not show the video button on all sites; where it is missing, copy the link and paste it into QLDM.
- **Manually**, from the installation folder. *Settings → Browsers* shows the steps for each installed browser. For Firefox, this is the only way until its store has reviewed the extension.

If both versions are installed in a browser, the manual one passes its settings on and removes itself.

**Chrome, Edge, Brave, Opera, Vivaldi and Chromium, manually**

1. Open `chrome://extensions`.
2. Turn on *Developer mode*.
3. Click *Load unpacked* and select the `extension` folder in the QLDM installation folder. On Linux this is `/usr/lib/qldm/extension` for the Debian package
   and `~/.local/share/qldm/extension` for the AppImage. On macOS it is `/Applications/QLDM.app/Contents/Resources/extension`; press
   <kbd>Command</kbd>+<kbd>Shift</kbd>+<kbd>G</kbd> in the dialog to enter it.

**Firefox, LibreWolf, Waterfox and Zen**

1. Open `about:debugging` and select *This Firefox*.
2. Click *Load Temporary Add-on…* and select `extension/manifest.json`.

Firefox removes temporary add-ons when it closes. For downloads that require a sign-in, allow access to all websites in the add-on's permissions.

Once connected, browser downloads are sent to QLDM automatically. The browser keeps a download if QLDM cannot download the same file.

- To download a single link with the browser, hold Alt while clicking it.
- To exclude a site or set a minimum file size, click the extension icon.

Downloads in private windows are not captured.

On Linux, browsers installed as a Flatpak, and Chromium installed as a Snap, cannot start other programs and are not supported. Firefox installed
as a Snap asks for permission to start QLDM; this has not been tested.

## Videos

A *Download this video* button appears on video players in the browser. It offers quality, audio-only formats, a part of the video, audio language,
subtitles, file name and folder. The button and its menu use the theme of the application. Alternatively, paste the address of the page into the main window. If no video is detected automatically, select *Find videos on this page*.

- *All formats* lists every format provided by the site.
- *Part* downloads only the part between two times, one of the chapters, or each chapter as a file. Videos are cut at the nearest key frame before the start.
- Chapters, cover and artist are added to the files. This can be turned off under *Settings → Videos*.
- MP3 files are converted from the site's audio at 192 kbit/s. On macOS and Linux, this requires `ffmpeg`. All other formats are saved without re-encoding.
- Live streams can be downloaded after they end.
- DRM-protected videos are not supported.

Site support depends on yt-dlp, which is included. If a site stops working, check for updates.

### Playlists and series

Some video sites have a *Download this playlist* button on their playlist pages. For a video that belongs to a playlist, select *Entire playlist…* in its menu. For
playlists and series on other sites, paste the address into the main window.

| Option | Description |
|---|---|
| Checkboxes | Select single videos or a season. Videos that are already in QLDM are marked and not selected |
| *Search*, *Range* | Filters the list, or selects numbers such as `1-20, 25` or `30-` |
| *Quality*, *Subtitles* | Apply to all selected videos. The closest quality is used if a video does not have it |
| *Folder for the playlist* | Saves the files in a folder with the name of the playlist, and series in a folder for each season |
| *Number the files* | Adds the number to the file name: `01 - Title.mp4`, or `S01E03 - Title.mp4` for series |

The downloads of a playlist are shown as one row with the total progress and the number of completed videos, in the list, in the table, on the page
*Completed* and on other devices. Click the arrow, or double-click the row, to show the individual videos, sorted by season. Selecting the row selects all
of them. A search in the table shows only the matching videos. In the list, active videos and those paused halfway are always shown.

Seasons and episodes are detected if the site states them. Playlists are limited to 1,000 videos.

Download only content that you are authorized to download.

## Torrents

Paste a magnet link or open a `.torrent` file, then select the files to download. An unfinished torrent has the extension `.qlpart` in its destination
folder.

Completed torrents are seeded up to the ratio set under *Settings → Torrents* (1.0 by default), with at most 1 MB/s. To stop earlier, select *Stop seeding* in the download's
menu. The same page contains the upload limit, encryption, incoming connections (off by default) and the option to set QLDM as the default app for magnet links.

The details of a torrent (Ctrl+D) have a *Peers* tab with the number of seeders and leechers, the status of the trackers, and the connected peers with their client and speeds. The
total number of seeders and leechers is reported by the trackers. Some trackers do not provide it.

### VPN and proxy

As with every torrent client, other peers can see your IP address. Encryption prevents some networks from blocking BitTorrent traffic, but does not hide the address. To hide it, use a
VPN or a proxy under *Settings → Torrents*:

- **Only with VPN:** Off by default, and also offered in the first setup. When it is on, torrents wait until a VPN is connected and use only the VPN. If it is disconnected, they stop, never switch to
  your normal connection, and resume when the VPN is back. Other downloads are not affected.
- **VPN adapter:** QLDM detects a VPN that carries the internet traffic of the computer. If yours is not detected, for example because it was set up in the Windows settings, select its adapter here.
- **Network adapter:** Without *Only with VPN*, torrents can be limited to any other adapter in the same way.
- **SOCKS5 proxy:** Enter host and port and, if required, a user name and password. All torrent connections and tracker requests go through the proxy. DHT, UDP trackers and incoming connections are
  turned off, because most proxies do not support them, so fewer peers may be found.

These settings apply to torrents only, not to other downloads and not to the download of `.torrent` files from websites. With a VPN adapter, the names of trackers are resolved with the DNS server
configured in the system.

## Network

*Settings → Network* contains the speed limit, the number of connections, a proxy for files and videos (*System default*, *HTTP* or *SOCKS5*), and rules for single sites: folder, queue, connections, speed
limit and user agent. Torrents have their own proxy setting, see [VPN and proxy](#vpn-and-proxy).

FTP addresses are supported, also with a user name and password in the address. If a server sends the file faster together with others, add their addresses as *Mirrors* on the page *Server* of the
download. QLDM compares the files before it uses a mirror.

## Temporary files

Unfinished downloads are stored in a temporary folder and moved to their destination when complete. The location is set under *Settings → Storage*:

| Location | Description |
|---|---|
| *Same drive as the destination* (default) | Completed files are moved without copying |
| *Custom folder* | Files for other drives are copied when complete |
| *Destination folder* | Uses a hidden subfolder of the destination |

Leftover files of downloads that are no longer in the list are deleted after 30 days. They can be reviewed on the same page.

## Export and import

*Settings → General → Backup* saves the settings and the list to a file. Passwords, cookies and completed torrents are not included. The import adds the downloads that are missing and pauses the
unfinished ones. Folders that do not exist on the computer are replaced with the default folder.

*Import…* also reads links from text files, and from the files that IDM exports (`.ef2`).

## Updates

QLDM checks for updates once a day and shows a notification when one is available. Updates are installed only after confirmation. Downloads are paused
during the update and resume afterwards. To check manually or turn off automatic checks, open *Settings → About*.

The portable version, the Debian package and the `.tar.gz` archive do not update themselves; they link to the download page. Downgrading is not supported.

In the Android app, a dot at *Settings* shows that a new version is available, and the first row there opens the download page. Android installs the new package over the old version, and the downloads and settings are kept.

## Keyboard shortcuts

| Shortcut | Action |
|---|---|
| Ctrl+V | Add the copied link |
| Ctrl+N | Add a link |
| Ctrl+K, Ctrl+F | Focus the search field |
| Ctrl+1 / Ctrl+2 / Ctrl+, | Open Downloads / Completed / Settings |
| Space | Pause or resume |
| Enter | Open the file, or the details of an unfinished download |
| Ctrl+D | Show details |
| Ctrl+E | Show in folder |
| Ctrl+A, Shift+Arrow | Select all, extend the selection |
| Delete | Remove |
| Ctrl+W | Close the window |

## Command line

The program `qldm` is located in the installation folder. The Debian package adds it to the path. The AppImage runs it with
`--cli`, or if it is started through a link with the name `qldm`:

```
ln -s ~/Applications/QLDM-<version>-x86_64.AppImage ~/.local/bin/qldm
```

Run `qldm --help` or `qldm <command> --help` for all options.

```
qldm get https://example.com/file.zip --dir Downloads --limit 2M --sha256 <hash>
qldm queue add https://example.com/file.zip --priority 5
qldm queue list
qldm queue settings max_active 5
qldm cooperate start <id>
qldm cooperate join <link>
qldm video look <page>
qldm video add <page> --quality 1080 --subtitles en
qldm video add <playlist> --flat
qldm torrent files file.torrent
qldm queue add file.torrent --files 1,2
qldm update
```

`qldm get` downloads a file without the background service. Press Ctrl+C to pause; run the same command to resume. All other commands use the
download list of the application.

| Exit code | Meaning |
|---|---|
| 0 | Completed |
| 1 | Failed |
| 2 | Invalid arguments |
| 3 | Paused |

`qldm-desktop` opens the main window. It accepts links as arguments, `--tray` to start minimized, and `--quit` to exit.

## File locations

**Windows**

| Path | Contents |
|---|---|
| `%LOCALAPPDATA%\Programs\QLDM` | Program files |
| `%LOCALAPPDATA%\QLDM` | Download list (`qldm.db`), log (`qldmd.log`), interface settings (`desktop.json`), temporary files |
| `<drive>:\.qldm-<number>` | Temporary files on other drives (hidden) |

**macOS**

| Path | Contents |
|---|---|
| `/Applications/QLDM.app` | Program files |
| `~/Library/Application Support/QLDM` | Download list, logs, interface settings, temporary files, encryption key |
| `~/Library/LaunchAgents/io.github.qldm-app.qldm.plist` | *Start at login* |
| `NativeMessagingHosts/qldm.host.json` in the browser's folder in `~/Library/Application Support` | Browser integration |

**Linux**

| Path | Contents |
|---|---|
| `/usr/lib/qldm` | Program files of the Debian package |
| `~/.local/share/qldm` | Download list, logs, interface settings, temporary files, encryption key |
| `~/.config/autostart/qldm.desktop` | *Start at login* |
| `NativeMessagingHosts/qldm.host.json` in the browser's configuration folder | Browser integration |

Cookies and passwords are stored encrypted and deleted when the download is completed or removed. Download addresses are stored in plain text.

## Known limitations

- The translations were made by machine and have not been reviewed by native speakers.
- Tested on Windows 11 and Ubuntu 24.04. Not tested: Windows 10, ARM64, Remote Desktop, several monitors with different scaling, and screen readers.
- On GNOME with Wayland, applications cannot place their windows. Completed downloads are therefore shown as notifications instead of a window in the corner.
- Files generated by a page (`blob:` URLs) are downloaded by the browser.
- Downloads restart from the beginning if the server does not support resuming.
- BitTorrent v2-only torrents are not supported. The file selection cannot be changed after a torrent has started.
- Torrent downloads have been tested only between local peers, not with public swarms.
