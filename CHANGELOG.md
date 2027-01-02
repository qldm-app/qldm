# Changelog

## 0.8.12

- Cooperative download: several computers, phones and tablets load one file together. They join with a QR code or a link, and can be selected from a list the next time. The list shows the color, speed and share of each device, and whether it is connected.
- Known devices find each other again in another network, also during a cooperative download.
- Phones can start a cooperative download, and can load their parts over mobile data and pass them on over Wi-Fi.
- *Settings → Other devices* shows each known device once, with what it is used for. A phone that controls a computer with the app can be invited without a code.
- *Remove from list* always asks first. With *Also delete from the disk*, the files are deleted too.

## 0.8.0

- QLDM is available for Android 8 and later. The app downloads files, videos, playlists and torrents, and it can control QLDM on a computer or another device in the same network.
- Connected devices can be renamed under *Settings → Other devices*.
- On Android, the page for other devices opens the app. Turn on *Desktop site* in the browser to use the page itself.

## 0.7.1

- The available qualities of a video are shown sooner.
- Playlists and series are one row in the table, on the page *Completed* and on other devices, too. The row shows the total progress and opens the list of its videos.
- Linux: Updated the D-Bus libraries `zbus` and `zgvariant` because of security vulnerabilities (RUSTSEC-2026-0751, RUSTSEC-2026-0752).

## 0.7.0

- Added support for macOS 12 and later on Apple silicon and Intel processors (`.dmg`). The application is not notarized by Apple, so macOS asks for confirmation at the first start; see the guide.
- The window *Add QLDM to your browser* lists the installed browsers and offers the extension until one of them has it.
- Opera, Vivaldi, Chromium, LibreWolf, Waterfox and Zen are detected.
- The application and the browser extension are available in Arabic, Bengali, Chinese (simplified and traditional), English, French, German, Hindi, Japanese, Portuguese (Brazil), Russian, Spanish and Urdu. They follow the system; *Settings → General → Language* changes it. Right-to-left languages mirror the window.
- The downloads are shown in a table with columns that can be selected, sorted and resized, among them *Speed (down)* and *Speed (up)*. The previous view is available as *List*.
- *Resume all* and *Pause all* are always visible at the top, and check boxes in the table select single downloads or all of them.
- Every download can be opened in its own window with its connections, speed graph, server, limits and history. The country of the server is shown with its flag.
- Queues with their own number of simultaneous downloads, and a schedule for queues and speed limits.
- The computer can sleep, hibernate or shut down when a download or all downloads are completed.
- *List the links on this page* and *List the images on this page* download several files of a web page. Links with numbers such as `photo[001-120].jpg` are expanded.
- Files can be downloaded from several servers at the same time (mirrors), and from FTP servers.
- Videos, music and pictures can be played while they are downloaded.
- Videos: a part between two times, or single chapters as files, also with the video button in the browser. Chapters, cover and artist are added to video and audio files.
- ZIP archives on a server can be opened to download single files from them.
- Feeds: downloads new items of RSS and Atom feeds, such as podcasts, video channels and torrents.
- Control from other devices: a phone or tablet in the same network shows and adds downloads in its browser. A completed file is saved on the phone or tablet with one tap, next to *Play*. Each device is connected with a one-time PIN, which the computer shows when the device asks, and can be disconnected.
- Torrents can be limited to a VPN: they wait until it is connected and stop when it is disconnected.
- Proxy for all downloads, rules for single sites, and statistics by day, site and file type.
- Export and import of the settings and the list. Links can be imported from text files and from IDM.
- New themes *Paper*, *Midnight* and *Black*, accent colors, sounds, and a mini window that stays in front of others. The video button in the browser uses the same theme and color.

## 0.6.1

- The *Downloads* page lists all completed downloads instead of the last five.
- Lists and windows with more content than fits show a scroll bar.
- Linux: Updated the D-Bus library `zbus` because of a security vulnerability (RUSTSEC-2026-0740).

## 0.6.0

- Added support for Linux (64-bit x86): AppImage, `.deb` and `.tar.gz`.
- *Add download…* in the menu of the tray icon opens the window with the input field.
- The progress window no longer lists a playlist twice when several of its videos finish at the same time.
- Firefox: Fixed files sent in response to a form sometimes being requested again without the form.

## 0.5.0

Initial release.
