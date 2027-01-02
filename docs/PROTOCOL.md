# IPC protocol

Protocol version 1.0

This document describes the interface of the background service (`qldmd`) for client programs. The types are defined in
[`crates/ipc/src/lib.rs`](../crates/ipc/src/lib.rs). Rust programs can use the `Client` type of this crate.

- [Connection](#connection)
- [Message format](#message-format)
- [Versioning](#versioning)
- [Methods](#methods)
- [Downloads](#downloads)
- [Confirmation](#confirmation)
- [Temporary files](#temporary-files)
- [Change notifications](#change-notifications)
- [Videos](#videos)
- [Archives](#archives)
- [Torrents](#torrents)
- [Updates](#updates)
- [Settings](#settings)
- [Error codes](#error-codes)
- [Native messaging](#native-messaging)

## Connection

On Windows, the service listens on a named pipe:

```
\\.\pipe\qldm-<user SID>-<hash of the data folder>
```

On Linux, it listens on the Unix socket `$XDG_RUNTIME_DIR/qldm-<hash of the data folder>.sock`, or `qldmd.sock` in the data folder if the variable is not set.

`qldm_ipc::pipe_name` returns the name. The data folder is `%LOCALAPPDATA%\QLDM` or `~/.local/share/qldm`, or the value of `QLDM_DATA`. Only one service can run per data folder.

The pipe accepts local connections of the same user only, and none from low-integrity processes. Before sending data, a client should verify that the pipe is owned by its
own user and connect with `SECURITY_IDENTIFICATION`. On Linux, both sides check the user of the other side with `SO_PEERCRED`. `Client` does this.

## Message format

Each message consists of a 4-byte little-endian length and UTF-8 encoded JSON. The maximum size is 1 MiB for requests and 16 MiB for responses. The service
closes the connection if a message is too long or malformed.

The client opens the connection with:

```json
{ "protocol": { "major": 1, "minor": 0 }, "client": "my-program 1.2" }
```

The service responds with one of:

```json
{ "welcome": { "protocol": { "major": 1, "minor": 0 }, "daemon": "0.5.0", "pid": 4711 } }
{ "error": { "code": "version", "message": "..." } }
```

Requests are then processed in order. Each response has the `id` of its request:

```json
{ "id": 1, "method": "get", "params": { "id": 12 } }
{ "id": 1, "ok": { "kind": "download", "value": { "id": 12, "state": "running" } } }
{ "id": 1, "error": { "code": "not_found", "message": "download 12 not found" } }
```

## Versioning

Client and service are compatible if `major` is equal. `minor` is incremented when methods or fields are added. Clients must ignore unknown fields. Unknown
methods return `unknown_method`.

## Methods

| Method | Parameters | Response |
|---|---|---|
| `status` | – | `status`. `ending` contains `what` and `at` before the computer is switched off, `remote_error` the reason why other devices cannot connect, `visitor` the device that wants to connect: `id`, `name`, `address`, `pin`, `until` |
| `shutdown` | – | `done`. Saves all downloads and stops the service |
| `add` | See [Downloads](#downloads) | `download` |
| `assign` | `ids`; optional `queue`, `then` (`nothing`, `open`, `sleep`, `hibernate`, `shut_down`) | `done` |
| `list` | `offset`, `limit` (maximum 500) | `downloads` with `total` and `items` |
| `get` | `id` | `download` |
| `changes` | `since`, `wait_ms`, `progress` | `changes`, see [Change notifications](#change-notifications) |
| `pieces` | `id` | `pieces`: list of `start`, `end`, `done`, `active`, `speed`, and `helper` if another device loads the part: its position in `cooperation` |
| `speeds` | `id` | `speeds`: `every` (seconds between two values), `values`, `average` and `peak` in bytes per second |
| `traffic` | `since` (days since 1970-01-01) | `traffic`: list of `day`, `site`, `extension`, `bytes`, `files` |
| `mirrors` | `id`; optional `urls` to replace the mirrors | `mirrors` |
| `play` | `id`; optional `file` (number in a torrent) | `play`: address on this computer that a player can read, also before completion |
| `archive` | `id` | `archive`: files in the ZIP archive of a download, see [Archives](#archives) |
| `links` | `url`; optional `referer`, `user_agent`, `cookie` | `links`: list of `url`, `text` and `picture` (shown as an image on the page) |
| `feed` | `id`; optional `again` to read it from the server | `feed`: `title`, `items`, `read_at`, `error` |
| `take_items` | `id` of the feed, `urls` of the items | `done`. Downloads the items |
| `devices` | – | `devices`: the connected devices with `id`, `name`, `added_at` and `seen_at` |
| `reject` | `id` of the `visitor` in `status` | `done`. Refuses a device that wants to connect |
| `rename_device` | `id`, `name` | `done`. Changes the name that is shown for a connected device |
| `disconnect` | optional `id` | `done`. Ends the access of a device and forgets it. Without `id`, all devices are forgotten, also those for cooperative downloads |
| `cooperate` | `id`; optional `on` to start or end the cooperative download | `cooperation`: `invitation` and `helpers`, see [Cooperative downloads](#cooperative-downloads) |
| `help` | `link` of an invitation, `mobile` to load over mobile data while there is Wi-Fi (only in the Android app) | `done`. Loads parts of a download for another device |
| `helps` | – | `helps`: the downloads of other devices with which this one helps: `id`, `name`, `address`, `state`, `done`, `mobile` |
| `stop_helping` | `id` | `done` |
| `partners` | – | `partners`: the devices known from cooperative downloads: `id`, `name`, `address`, `online`, `seen_at`, and `helps` with the IDs of the downloads that they are helping with, and `device` with the ID in `devices` if the device can also control this one. All of them can be invited. `address` is where this device connected to the other one the last time; without it, the other one connects to this one. Devices that are online are asked whether they still answer, so that `online` is exact if the request is repeated each second |
| `invite` | `id`, `partners` | `done`. Invites known devices to a download that was started with `cooperate`. Those that are already helping are left out. Those that are not online receive the invitation when they connect |
| `decline` | `id` of `invited` | `done`. `help` with the `link` accepts the invitation instead |
| `forget_partner` | `id` | `done`. Also ends the access of the device. If it is online, it forgets this one, too |
| `rename_partner` | `id`, `name` | `done` |
| `meet` | `address` and `key` of a device that this one controls | `partners` with the other device, which can then invite this one without a link |
| `stay` | – | `done`. Cancels switching off the computer, see `ending` in `status` |
| `export` | `path`; optional `prefs` (any JSON) | `count`: number of downloads in the file |
| `import` | Path | `imported`: `added`, `prefs` |
| `pause` | `"all"` or `{ "ids": [1, 2] }` | `done` |
| `resume` | As `pause`. Failed downloads are resumed by ID only | `done` |
| `remove` | `ids`, `delete_file` | `done` |
| `clear_finished` | – | `done` |
| `move` | `id`, `to`: `first`, `last`, `up`, `down` or `{ "before": 7 }` (same priority) | `done` |
| `change` | `id`, `priority`, `rate_limit`, `address`, `place` | `done` |
| `decide` | `id`, `answer`: `download`, `later`, `cancel`; optional `place`, `always`, `files` | `done`, see [Confirmation](#confirmation) |
| `undo` | `id` | `done` |
| `suggest` | `id` | `suggestions` with `folders` and `same` |
| `history` | `id` | `history`: list of `at`, `what`, `detail` |
| `leftovers` | – | `leftovers`, see [Temporary files](#temporary-files) |
| `remove_leftovers` | List of folders | `leftovers` |
| `adopt` | Folder | `download` |
| `read_torrent` | Path of a local `.torrent` file | `contents`, see [Torrents](#torrents) |
| `contents` | `id` | `contents` |
| `swarm` | `id` | `swarm`, see [Torrents](#torrents) |
| `share` | `id`, `on` | `done` |
| `look_up` | `url`; optional `list`, `entries`, `referer`, `user_agent`, `cookie`, `known` | `found`, see [Videos](#videos) |
| `remember` | As `look_up` | `done` |
| `adapters` | – | `adapters`: `name` and `address` of the connected network adapters, and whether it is the detected `vpn` |
| `components` | – | `components`: `name`, `version`, `purpose`, `license`, `site` of the bundled third-party programs |
| `look_for_release` | – | `done`, see [Updates](#updates) |
| `install_release` | – | `done` |
| `settings` | – | `settings` |
| `change_settings` | Settings to change | `settings` |

## Downloads

### `add`

| Field | Description |
|---|---|
| `url` | Required. HTTP, HTTPS or FTP URL, magnet link, or page URL if `video` is set |
| `dir`, `name` | Destination folder (absolute) and file name |
| `category` | Name of a category |
| `referer`, `user_agent`, `cookie`, `authorization` | Request headers |
| `fallback_url` | Alternative URL |
| `mirrors` | Further URLs of the same file |
| `sha256` | Expected checksum |
| `connections`, `rate_limit`, `priority` | Override the settings for this download |
| `queue` | ID of the queue |
| `then` | What happens after completion, as in `assign` |
| `like` | ID of a download with the same URL whose cookies and headers are used |
| `paused` | Adds the download in paused state |
| `at_once` | Starts the download even if `max_active` is reached |
| `ask`, `size` | See [Confirmation](#confirmation) |
| `video`, `list`, `torrent` | See [Videos](#videos), [Playlists](#playlists) and [Torrents](#torrents) |

The download is stored on disk before the response is sent. If the connection fails before the response arrives, check the list before adding the download again.

### `remove`

Deletes the downloads and their unfinished data. Completed files are deleted only if `delete_file` is set. If an ID does not exist, no download is removed.

### `change`

- `address` replaces the URL of an unfinished download and starts it. It contains `url` and optionally `referer`, `user_agent`, `cookie` and `authorization`. Existing data is
  kept if the new URL returns the same version of the file; otherwise the download fails and its data is kept. Credentials of the previous URL are not sent to
  another site. Not available for videos and torrents.
- `place` changes the folder and name, for example `{ "dir": "D:\\Films", "name": "talk.mp4" }`. Completed files are moved immediately, unfinished files on completion; until
  then the new location is returned in `to`. If the name exists, a number is appended. If a file cannot be moved, it remains at its location and `note` contains the reason.

### Fields of a download

| Field | Description |
|---|---|
| `id` | Unique, never reused |
| `state` | `queued`, `running`, `paused`, `done` or `failed` |
| `error` | Reason of the failure. For queued downloads, the reason of the pending retry |
| `retry_at` | Time of the next retry (Unix time in seconds) |
| `position` | Queue position within the same priority |
| `resumable` | Whether the server supports resuming, if known |
| `content_type` | Content type reported by the server |
| `file` | Path of the completed file, also before completion |
| `work` | Temporary folder |
| `moving` | Set while the file is moved to its destination |
| `page` | Page the download was started from |
| `asks` | Set while the download is waiting for confirmation |

Values of `what` in `history`: `added`, `started`, `paused`, `interrupted`, `failed`, `new_address`, `fetched`, `finished`.

## Confirmation

Clients that forward browser downloads set `ask` and, if known, `size`. Depending on the settings, the download then waits for confirmation and `asks` is set. A client
displays the confirmation and sends the result with `decide`.

- Until then, up to `fetch_while_asking` bytes are downloaded to the temporary folder, or the whole file if the server does not support resuming. If the value is 0, only the name
  and size are requested.
- `download` continues the download. `later` pauses it. `place` contains `dir`, `name` or both.
- `cancel` hides the download. It can be restored with `undo` for ten minutes; then its data is deleted.
- `always` adds the site, file type and folder to `ask_except`.
- The state is kept after a restart. `pause` and `resume` do not change it.

`suggest` returns destination folders in order of relevance. `why` contains the reason: `set`, `site`, `category` (with `name`), `usual` or `recent`. `same` is a completed download of the same
file.

## Temporary files

Files are downloaded to a temporary folder (`work`) and moved to `dir` when complete. If moving fails, the state is `failed`. `resume` and `change` with another
`place` try again without a new download.

`leftovers` returns temporary folders without an entry in the download list, with `folder`, `name`, `size` and `since`. `adopt` adds one of them to the list in paused state.

## Change notifications

The service does not send unsolicited messages. Clients use `changes` as a long poll:

```json
{ "id": 1, "method": "changes", "params": { "since": 0, "wait_ms": 30000, "progress": true } }
{ "id": 1, "ok": { "kind": "changes", "value": { "revision": 17, "all": true, "more": false, "items": [], "removed": [], "status": {}, "stopping": false } } }
```

The response is sent when a change occurs or after `wait_ms`.

| Field | Description |
|---|---|
| `since` | `revision` of the previous response, 0 for the first request |
| `progress` | Whether progress counts as a change. Omit it while the client is not visible |
| `all` | The client must discard its list before applying `items` |
| `more` | Further changes are available; send the next request immediately |
| `stopping` | The service was requested to stop. Do not restart it automatically |

A connection is blocked while it waits. Use a second connection for other requests.

## Videos

The types are defined in [`crates/ipc/src/video.rs`](../crates/ipc/src/video.rs).

`look_up` extracts the videos of a page, which can take up to several minutes. Use a separate connection. The response contains `choices`, `subtitles` and `audio` (languages), or
`entries` for a playlist. Choices with `more` are intended for an extended view. If no video is found, the error is `failed`.

`known` contains format information from the player on the page: `seconds`, `formats` (`id`, `mime`, `height`, `bytes` and others) and `subtitles`. The response is then
created from this information, and the extraction continues in the background.

`remember` stores the cookies for a page in memory for 15 minutes. They are used by the next `look_up` or `add` with the same URL.

To download a video, call `add` with the `url` returned by `look_up` and the field `video`:

```json
{ "kind": "video", "title": "A talk", "height": 1080, "ext": "mp4", "formats": ["299", "140"], "subtitles": ["en"], "audio": "fr" }
```

| Field | Description |
|---|---|
| `kind` | `video` or `audio` |
| `formats` | Format IDs of a choice. Used if they are still available |
| `height` | Maximum resolution |
| `ext` | Preferred file type. For `audio`: `mp3`, `m4a` or `opus` |
| `subtitles`, `audio` | Languages |
| `title` | Title, used as file name |
| `part` | Start and end in seconds, to download only this part |
| `member` | A file of a ZIP archive, see [Archives](#archives) |

All fields are optional.

Video downloads have the additional fields `title`, `step` (`looking`, `joining` or `unpacking`), `about` (`total` is an estimate) and `note` (information for the user).

### Playlists

With `list` set, `look_up` returns the playlist if `url` names both a video and a playlist. Each of the `entries` contains `url`, `title`, `number`, and if known `seconds`,
`season`, `episode` and `part` (name of the section). Nested playlists, such as the seasons of a series, are combined into one list.

Some sites do not state titles in their playlists. Such entries are marked `untitled`. To request their details, call `look_up` again with their addresses in
`entries`, up to 25 per call.

Add each selected entry separately, with its `url`, a `video` without `formats`, and the field `list`:

| Field | Description |
|---|---|
| `url`, `title` | Address and title of the playlist. Downloads with the same address belong together |
| `number`, `count` | Position in the playlist, and its length |
| `season`, `episode` | As in the entry. If missing, they are determined when the download starts |
| `folder` | Saves the file in a subfolder of `dir` with the name of the playlist, and in one for the season |
| `numbered` | Adds the number, or season and episode, to the file name |

## Archives

`archive` reads the directory of a ZIP file from the server. The result is a list with `name`, `size`, `packed`, `at`, `deflated` and `crc`. To download one of the files, call `add` with the URL of the archive, `like` with
the ID of the download, and `"video": { "title": "name.txt", "member": { … } }` with the entry of the list. The server must support resuming. Encrypted archives are not supported.

## Torrents

Torrents are added with a magnet link as `url`. `read_torrent` reads a `.torrent` file and returns its magnet link in `link`.

`contents` returns `link`, `hash`, `name`, `size`, `single` (single file without a folder) and `files` with `number`, `path`, `size`, `done` and `wanted`. File numbers are not
necessarily consecutive. The method fails until the metadata is available.

To download selected files only, set `torrent` in `add` to `{ "files": [0, 3] }`, or `files` in `decide`. Until a torrent is confirmed, only its metadata is downloaded. If the torrent is
already in the list, `add` returns `invalid`. Only `dir`, `name`, `category`, `rate_limit`, `priority`, `paused`, `at_once` and `ask` are supported as additional fields.

`swarm` returns the peers and trackers of a torrent. Calling it repeatedly gives current speeds:

| Field | Description |
|---|---|
| `found` | Number of peer addresses found |
| `connected`, `seeders` | Number of connected peers, and of seeders among them |
| `peers` | The 100 fastest connected peers with `address`, `client`, `received`, `sent` (bytes), `down` and `up` (bytes per second) |
| `trackers` | List of `name`, `seeders`, `leechers` and `error`. `name` does not contain the path, which can include a personal key |

Trackers are queried with scrape requests at most every five minutes, and only while the torrent is downloading or seeding. Until a tracker has been contacted, its counts and
`error` are null.

Torrent downloads have the field `torrent`:

| Field | Description |
|---|---|
| `hash` | Info hash |
| `known` | Metadata is available |
| `folder` | `file` is a folder |
| `checking` | Existing data is being verified |
| `waits_for` | `vpn` or `adapter` while the torrent waits for this connection, otherwise null |
| `partly` | Only selected files are downloaded. `total` contains their size |
| `sharing` | Seeding state of completed torrents: `until_enough`, `until_stopped`, `paused` or null |
| `giving`, `given` | Upload speed and total upload in bytes |
| `seeders` | Number of seeders among the connected peers |

`connections` is the number of connected peers. `pause` and `resume` also apply to seeding; `share` starts or stops it. `clear_finished` keeps torrents that are being seeded. Torrent folders
cannot be moved to another drive.

## Cooperative downloads

Other devices in the network load parts of a download and pass them on. Only the device with the download saves them.

`cooperate` with `on` returns an `invitation` such as `/help/<id>#<secret>`. With the address and the port of the control page in front, it is the link for other devices: `qldm://192.168.1.20:8130/help/<id>#<secret>`. A device uses it with `help`. Links with addresses outside of local networks are refused.

After the first help, both devices remember each other by a permanent random ID. While QLDM runs on the helper, it keeps an encrypted connection to the other device (`online`), on which `invite` sends the invitation. If the other device is at none of its known addresses, the helper sends a UDP message to all devices of the local network, to the port of the control page. The message contains 16 random bytes and an HMAC with the common secret, and only the device with the same secret answers.

`helpers` has `name`, `partner` (its `id` in `partners`, if it is known), `is_gone` (removed by ending the cooperative download), `no_gain` (the download is as fast without the device), `standing` (`new`, `good` or `bad` with the reason; after a failed connection, the device gets another chance), `connections`, `done` and `speed` of each device. `cooperate` fails for videos, torrents, completed files, downloads with a user name and password, and while `remote` is off. Cookies are not passed on.

`invited` in the status is the invitation of a known device: `id`, `host`, `name` of the file, and `link`. `state` in `helps` is `connecting`, `active`, `over` or `failed` with the reason.

## Updates

The response to `status` contains `release`:

| Field | Description |
|---|---|
| `can_look` | This build supports update checks |
| `can_install` | Updates can be installed. False for the portable version |
| `looked_at` | Time of the last check (Unix time in seconds) |
| `newer` | Available version with `version`, `notes`, `page` and `size` |
| `step` | `looking`, `fetching` with `done`, or `installing` |
| `error` | Reason of the last failure |

`look_for_release` checks for updates. `install_release` downloads and verifies the installer and starts it, which restarts all programs. Both methods return immediately; the
progress is available in `status`.

## Settings

| Name | Default | Description |
|---|---|---|
| `max_active` | 5 | Maximum active downloads (1–50) |
| `connections` | 0 | Connections per download (maximum 32). 0: automatic |
| `connections_per_host` | 16 | Connections per server for all downloads. 0: unlimited |
| `rate_limit` | 0 | Download limit in bytes per second. 0: unlimited |
| `retries` | 10 | Retries after temporary errors |
| `retry_wait` | 10 | Delay before the first retry in seconds. Doubles with each retry |
| `download_dir` | null | Default folder. Null: the Downloads folder of the user |
| `categories` | See description | List of `name`, `dir` and `extensions`. Default: *Videos*, *Music*, *Images*, *Documents*, *Programs*, *Archives* and *Torrents* in the download folder. When `download_dir` changes, category folders inside it move to the new folder. An empty list turns categories off |
| `ask` | `always` | Confirmation: `always`, `new` (new combinations of site and file type), `large`, `never` |
| `ask_above` | 50 MiB | Minimum size for `large` |
| `ask_except` | [] | Exceptions with the optional fields `site`, `extension` and `dir` |
| `fetch_while_asking` | 256 MiB | Maximum data downloaded before confirmation |
| `work` | `same_drive` | Temporary folder: `same_drive`, `one_folder` or `destination` |
| `work_dir` | null | Folder for `one_folder` |
| `keep_leftovers` | 30 | Days until leftover files are deleted. 0: never |
| `share` | true | Seed completed torrents |
| `share_ratio` | 1 | Seed ratio limit (maximum 1000). 0: unlimited |
| `upload_limit` | 1 MiB | Upload limit in bytes per second for all torrents. 0: unlimited |
| `let_in` | false | Allow incoming connections and request port forwarding |
| `torrent_port` | 0 | Port for incoming connections. 0: automatic |
| `encrypt` | true | Encrypt torrent connections if the peer supports it |
| `torrent_adapter` | null | Name of the only network adapter that torrents use, as shown in the Windows settings. Null: any |
| `torrent_vpn` | false | Torrents wait for a VPN and use only `torrent_adapter` or, if it is null, the detected VPN |
| `torrent_proxy` | null | SOCKS5 proxy for torrents as `host:port` |
| `torrent_proxy_user`, `torrent_proxy_password` | Empty | Login for the proxy. The password is stored encrypted, and answers contain `********` instead |
| `look_for_releases` | true | Check for updates once a day |
| `queues` | [] | List of `id`, `name`, `max_active` (0: no own limit) and `stopped`. The main queue has the ID 0 |
| `schedule` | [] | List of `on`, `days` (seven values, Monday first), `from`, `to` (minutes since midnight) and `does`: `{ "run": <queue> }` or `{ "limit": <bytes per second> }` |
| `when_done` | `nothing` | When all downloads are completed: `sleep`, `hibernate` or `shut_down`. Applies once |
| `sites` | [] | Rules with `site` and optional `dir`, `queue`, `connections`, `rate_limit`, `user_agent` |
| `feeds` | [] | List of `id`, `url`, `name`, `automatic`, `words`, `dir`, `queue`, `height`, `sound` |
| `proxy` | `system` | For everything except torrents: `system`, `none`, `http` or `socks` |
| `proxy_address`, `proxy_user`, `proxy_password` | Empty | As for torrents |
| `chapters_and_cover` | true | Add chapters, cover and artist to videos and audio files |
| `remote` | false | Control from other devices with a web page |
| `remote_port` | 8130 | Port of this page |

## Error codes

`version`, `unknown_method`, `invalid`, `not_found`, `failed`, `internal`. Unknown codes should be treated as `internal`. `message` contains a description in English.

## Native messaging

The browser extension communicates with `qldm-host` through the native messaging interface of the browser. Messages are JSON with a 4-byte length prefix. The maximum size is 256 KiB for
requests and 1 MB for responses. The browser starts the host for each message. Each response contains `ok`, and `error` if it is false.
`look` in a response is the appearance of the application window: `dark`, `glass`, `transparency` in percent and the `colors` of the theme and the accent. It is missing if the theme is unknown.

| `type` | Fields | Response |
|---|---|---|
| `hello` | – | `version`, `running` |
| `add` | `url`; optional `finalUrl`, `name`, `referrer`, `cookie`, `userAgent`, `size`, `held` | `id`; `continued` if an existing download was resumed |
| `drop` | `id` of a download added within the last minute | – |
| `video` | `url`; optional `referrer`, `cookie`, `userAgent` | –. Opens the video window |
| `links` | `page` as in `video`, `links` (list of `url` and `text`); optional `images` | –. Opens the window with the links or images |
| `look` | As `video`, and `title`, `known`, `prepare` (only if the service is running) | `found`: title, duration, choices, languages, subtitles; `folders`: list of `dir` and `name` |
| `take` | `page` as in `look`, `wish` (selected format), `place` (optional `dir`, `name`), `chapters` (optional; each becomes a file) | `id` (the first one) |
| `folder` | – | `folder` selected in the folder dialog, empty if canceled |
| `list` | – | `downloads`: name, state and progress of unfinished downloads |

If `held` is set, `add` responds after the [server has responded](ARCHITECTURE.md#download-capture). `hello` and `list` do not start the service. After `add` and `take`, the host starts
`qldm-desktop`, with `--place <id>` if the download requires confirmation.

The host verifies the extension ID and updates the time stamp of `browsers\<browser>.seen` in the data folder.
