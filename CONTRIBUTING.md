# Contributing

Please open an issue before starting work on a large change. Planned features are listed in the [roadmap](README.md#roadmap).

## Requirements

- Rust 1.101 or later
- Node.js 22 (packages, desktop and extension tests)
- **Windows** 10 or later: Visual Studio C++ Build Tools with the Windows SDK, and NSIS 3 for the installer
- **macOS:** the Xcode command line tools
- **Linux:** a C compiler, `pkg-config`, `libfontconfig-dev`, `libxkbcommon-x11-dev` and `libxcb1-dev`, and `unzip`, `squashfs-tools` and `dpkg` for the packages
- **Android:** JDK 17 or later, Python 3.14, and the Android SDK with the NDK version of `android/app/build.gradle.kts`

If the build cannot find `fxc.exe`, set `GPUI_FXC_PATH` to its location in the Windows SDK.

## Project structure

| Path | Contents |
|---|---|
| `crates/engine` | HTTP download engine |
| `crates/video` | Video detection, format selection and downloads |
| `crates/mux` | Media container parsing and muxing |
| `crates/torrent` | BitTorrent downloads, based on `librqbit` |
| `crates/sockets` | Sockets of `librqbit` with network adapter selection on Windows |
| `crates/daemon` | Background service (`qldmd`): queue, database, updates |
| `crates/ipc` | IPC protocol and client |
| `crates/countries` | Countries of IP addresses and their flags. `tools/countries.mjs` creates the data |
| `crates/language`, `crates/language-macro` | Translations: the macros `t!` and `n!` |
| `languages` | One file per language: English text → translation |
| `crates/window` | User interface (`qldm-window`) |
| `crates/desktop` | Tray icon and notifications (`qldm-desktop`) |
| `crates/system` | Integration into Windows, Linux (`src/linux`) and macOS (`src/mac`) |
| `crates/host` | Native messaging host (`qldm-host`) |
| `crates/cli` | Command line (`qldm`) |
| `crates/testkit` | Test servers |
| `crates/android` | The background service as a library for the Android app |
| `android` | Android app |
| `extension` | Browser extension |
| `installer`, `tools` | Packaging and release scripts |
| `tests/desktop`, `tests/extension`, `tests/android` | End-to-end tests |

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the design.

## Running a development build

```
cargo build --workspace
target/debug/qldm-desktop
```

To run it next to an installed copy, set `QLDM_DATA` to a separate folder. To view the interface with sample data, run
`cargo run -p qldm-window -- --demo`.

Downloads from most video sites require yt-dlp and QuickJS:

```
node tools/components.mjs fetch target/debug/video
```

## Tests

```
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
node --test "tools/tests/*.test.mjs"
```

End-to-end tests use the built programs and real browsers:

```
cargo build --workspace --bins --examples
node tests/desktop/run.mjs [GROUP ...] [--only=TEXT] [--pictures]
node tests/extension/run.mjs [BROWSER ...] [--shown] [--only=TEXT]
node tests/extension/store.mjs [BROWSER] [--shown]
dbus-run-session -- xvfb-run -a -s "-screen 0 1400x900x24" node tests/desktop/linux.mjs PROGRAM [--pictures]
node tests/desktop/mac.mjs APPLICATION [--pictures FOLDER]
node tests/android/run.mjs PACKAGE [--only=TEXT]
```

- `tests/desktop/run.mjs` runs on Windows and controls the interface through UI Automation. Every control needs an accessible name. `--pictures` saves screenshots to
  `target\desktop-pictures`.
- `tests/desktop/install.mjs` tests the installer. It does not run on a computer where QLDM is installed.
- `tests/desktop/linux.mjs` tests a Linux package on a virtual screen. `PROGRAM` is the AppImage or `qldm-desktop`.
- `tests/desktop/mac.mjs` tests the macOS application. It uses the home folder and therefore requires `--here` outside continuous integration.
- `tests/extension/run.mjs` tests all installed browsers with temporary profiles. `tests/extension/store.mjs` tests the version for the extension stores,
  which `node tools/stores.mjs` creates. It lacks the support for single sites in `sites.js` and `site-page.js`.
- `tests/android/run.mjs` tests a signed package on an emulator. It removes QLDM and its downloads from the device, so do not use it with your own phone.
- Desktop and extension tests cannot run at the same time.

`installer/package-android.sh x86_64` creates the package for the emulator.

Additional tests, run manually or before a release:

```
QLDM_ROUNDS=3000 cargo test --release -p qldm-mux --test join damaged
QLDM_COMPONENTS=<folder> cargo test -p qldm-video --test real -- --ignored
```

Torrent tests do not access the network. `QLDM_TORRENT_PEERS` restricts the service to the given local peers. `QLDM_REMOTE_ADDRESS` sets the
address on which the control page for other devices listens; tests use `127.0.0.1`, so that the firewall does not ask for permission.

## Translations

`languages/<code>.json` maps the English texts to the translations. Texts with a number are lists, one entry per plural form. Text after `|` in a key is a note
for the translator. `node tools/languages.mjs` sorts the files, checks the placeholders and writes the texts of the browser extension;
`node tools/languages.mjs --missing <code>` lists the missing texts. Languages of `crates/language/src/list.rs` without a file are shown as *coming soon*. To add one,
create the file; missing texts are shown in English.

## Pull requests

- Add a test that fails without the change. Changes to file handling, the journal or the database also need a crash test (see `crates/daemon/tests/crash.rs`).
- Support performance claims with measurements.
- Update the documentation if behavior or the protocol changes.
- Add user-visible changes to the changelog with `node tools/release.mjs add "..."`.

## Licensing

Contributions are licensed under the [MIT License](LICENSE). List code from other projects in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) and keep its
copyright notices. GPL code cannot be accepted. The licenses allowed for dependencies are listed in [deny.toml](deny.toml).

Code that circumvents DRM will not be accepted.
