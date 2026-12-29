# QaisLaib Download Manager user guide

- [Installation](#installation)
- [Main window](#main-window)
- [Download confirmation](#download-confirmation)
- [Browser integration](#browser-integration)
- [Videos](#videos)
- [Torrents](#torrents)
- [Temporary files](#temporary-files)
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

Requires Windows 10 or later, 64-bit. The files are not code-signed yet, so Windows SmartScreen shows a warning.

For unattended installation, run the installer with `/S`. The installation folder is set with `/D=C:\Folder`, which must be the last argument. The
uninstaller accepts `/S`, and `/PURGE` to also delete the download list and settings.

## Main window

![Main window](images/dark.webp)

**Downloads** lists active, queued, paused and failed downloads and those completed today. The graph shows the download speed of the last minute, divided
by download.

**Completed** lists all completed files by date, with filters by file type.

**Settings** contains all options.

*Settings → Appearance* sets the theme, the row height and the *Glass effect*, which makes the windows translucent.
*Transparency* controls how much of the background shows through; above 50 %, text can be hard to read on some backgrounds. Windows turns transparency off in
battery saver mode or when *Transparency effects* are disabled under *Personalization → Colors*. QLDM then uses its normal colors.

### Adding downloads

- Paste a link anywhere in the window with Ctrl+V.
- Drag a link or a `.torrent` file onto the window.
- Select *New download with options…* in the search field to set the file name, folder, sign-in, checksum, number of connections or speed limit.

The search field also finds downloads and runs commands such as `pause`, `limit 2` or `limit none`.

### Managing downloads

Right-click a download to open its menu.

| Command | Description |
|---|---|
| *Details* | Progress, connections and history |
| *Rename or move…* | Changes the file name or folder, also while downloading |
| *Update link…* | Replaces an expired link. The download resumes if the file is the same |
| *Speed limit…* | Limits this download |
| *Move to top*, *Move to bottom* | Changes the queue order. Queued downloads can also be dragged |

### Tray icon

Closing the window keeps QLDM running in the tray. Click the tray icon for the current status, *Pause all* and the speed limit. Select *Quit* in its
menu to exit. Unfinished downloads resume at the next start.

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

The extension supports Chrome, Edge, Brave, Firefox and other Chromium-based browsers. It is not available in the extension stores yet and must be loaded
manually. *Settings → Browsers* shows the steps for each installed browser.

**Chrome, Edge, Brave**

1. Open `chrome://extensions`.
2. Turn on *Developer mode*.
3. Click *Load unpacked* and select the `extension` folder in the QLDM installation folder.

**Firefox**

1. Open `about:debugging` and select *This Firefox*.
2. Click *Load Temporary Add-on…* and select `extension/manifest.json`.

Firefox removes temporary add-ons when it closes. For downloads that require a sign-in, allow access to all websites in the add-on's permissions.

Once connected, browser downloads are sent to QLDM automatically. The browser keeps a download if QLDM cannot download the same file.

- To download a single link with the browser, hold Alt while clicking it.
- To exclude a site or set a minimum file size, click the extension icon.

Downloads in private windows are not captured.

## Videos

A *Download this video* button appears on video players in the browser. It offers quality, audio-only formats, audio language, subtitles, file name and
folder. The button and its menu use the theme of the application. Alternatively, paste the address of the page into the main window. If no video is detected automatically, select *Find videos on this page*.

- *All formats* lists every format provided by the site.
- MP3 files are converted from the site's audio at 192 kbit/s. All other formats are saved without re-encoding.
- Live streams can be downloaded after they end.
- DRM-protected videos are not supported.

Site support depends on yt-dlp, which is included. If a site stops working, check for updates.

### Playlists and series

On YouTube, playlist pages have a *Download this playlist* button. For a video that belongs to a playlist, select *Entire playlist…* in its menu. For
playlists and series on other sites, paste the address into the main window.

| Option | Description |
|---|---|
| Checkboxes | Select single videos or a season. Videos that are already in QLDM are marked and not selected |
| *Search*, *Range* | Filters the list, or selects numbers such as `1-20, 25` or `30-` |
| *Quality*, *Subtitles* | Apply to all selected videos. The closest quality is used if a video does not have it |
| *Folder for the playlist* | Saves the files in a folder with the name of the playlist, and series in a folder for each season |
| *Number the files* | Adds the number to the file name: `01 - Title.mp4`, or `S01E03 - Title.mp4` for series |

The downloads of a playlist are shown as one row with the total progress. Click the arrow, or double-click the row, to show the individual videos.
Active videos and those paused halfway are always shown.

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

- **Network adapter:** Select the adapter of your VPN. Torrents then use only this adapter. If the VPN is disconnected, they stop and never switch to your normal connection. QLDM retries until the
  number of retries in the settings is reached.
- **SOCKS5 proxy:** Enter host and port and, if required, a user name and password. All torrent connections and tracker requests go through the proxy. DHT, UDP trackers and incoming connections are
  turned off, because most proxies do not support them, so fewer peers may be found.

Both settings apply to torrents only, not to other downloads and not to the download of `.torrent` files from websites. With a VPN adapter, the names of trackers are resolved with the DNS server
configured in Windows.

## Temporary files

Unfinished downloads are stored in a temporary folder and moved to their destination when complete. The location is set under *Settings → Storage*:

| Location | Description |
|---|---|
| *Same drive as the destination* (default) | Completed files are moved without copying |
| *Custom folder* | Files for other drives are copied when complete |
| *Destination folder* | Uses a hidden subfolder of the destination |

Leftover files of downloads that are no longer in the list are deleted after 30 days. They can be reviewed on the same page.

## Updates

QLDM checks for updates once a day and shows a notification when one is available. Updates are installed only after confirmation. Downloads are paused
during the update and resume afterwards. To check manually or turn off automatic checks, open *Settings → About*.

The portable version does not update itself; it links to the download page. Downgrading is not supported.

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

`qldm.exe` is located in the installation folder. Run `qldm --help` or `qldm <command> --help` for all options.

```
qldm get https://example.com/file.zip --dir Downloads --limit 2M --sha256 <hash>
qldm queue add https://example.com/file.zip --priority 5
qldm queue list
qldm queue settings max_active 5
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

| Path | Contents |
|---|---|
| `%LOCALAPPDATA%\Programs\QLDM` | Program files |
| `%LOCALAPPDATA%\QLDM` | Download list (`qldm.db`), log (`qldmd.log`), interface settings (`desktop.json`), temporary files |
| `<drive>:\.qldm-<number>` | Temporary files on other drives (hidden) |

Cookies and passwords are stored encrypted and deleted when the download is completed or removed. Download addresses are stored in plain text.

## Known limitations

- Windows and English only.
- Tested on Windows 11 only. Not tested: Windows 10, ARM64, Remote Desktop, several monitors with different scaling, and screen readers.
- Files generated by a page (`blob:` URLs) are downloaded by the browser.
- Downloads restart from the beginning if the server does not support resuming.
- BitTorrent v2-only torrents are not supported. The file selection cannot be changed after a torrent has started.
- Torrent downloads have been tested only between local peers, not with public swarms.
