# Release process

Releases are built, tested and published by GitHub Actions (`.github/workflows/release.yml`). Each release contains the Windows installer, the portable archive, the
Linux packages (AppImage, `.deb`, `.tar.gz`), the macOS disk image, the Android packages, `SHA256SUMS.txt`, the source code of yt-dlp (`yt-dlp-sources.zip`) and the signed update information (`update.json`).

## Versioning

| Change | Example |
|---|---|
| Bug fixes, updates of yt-dlp or QuickJS | 0.5.0 → 0.5.1 |
| New features | 0.5.1 → 0.6.0 |

## Creating a release

Add changes to the [changelog](../CHANGELOG.md) during development:

```
node tools/release.mjs add "Added a download scheduler."
```

To release a new version:

```
git fetch --tags
node tools/components.mjs update
node tools/release.mjs version minor        # or: patch
cargo test --workspace
git commit -am "Version 0.6.0"
git tag v0.6.0
git push origin main v0.6.0
```

The tag starts the workflow. The changelog section of the version is used as the release notes and displayed in the application.

## Automatic releases

The workflow checks daily for new releases of yt-dlp and QuickJS. If one is available, it updates the component in the latest release tag, increments the patch version, runs all
tests and publishes the release. If a test fails, nothing is published. To start it manually, use *Actions → Release → Run workflow*.

- yt-dlp releases must be signed by the yt-dlp project. The public key is included in `tools/openpgp.mjs`.
- QuickJS releases are not signed. They are used after seven days, with the hash provided by GitHub.

GitHub disables scheduled workflows after 60 days without activity. The workflow re-enables itself on each run.

## Licensing

As of December 2026. This section is not legal advice.

QLDM is released under the [MIT License](../LICENSE). Allowed licenses for dependencies are defined in [deny.toml](../deny.toml) and checked in continuous integration.

### Components

| Component | License | Requirements for binary releases |
|---|---|---|
| HyperDownload (engine) | MIT | Copyright notice and license text |
| Most Rust crates | MIT or Apache-2.0 | License text and copyright notice |
| `icu_*`, `zerovec`, `yoke` | Unicode-3.0 | License text |
| `rustls-webpki`, `untrusted` | ISC | License text |
| `subtle` | BSD-3-Clause | License text |
| `arrayref` | BSD-2-Clause | License text |
| `aws-lc-rs`, `aws-lc-sys` | ISC, Apache-2.0, MIT, BSD-3-Clause | Complete `LICENSE` file |
| `gpui`, `gpui-component` | Apache-2.0 | License text (unmodified) |
| `librqbit` | Apache-2.0 | License text and copyright notice (unmodified) |
| `librqbit-dualstack-sockets` | Apache-2.0 | License text and notice of the changes (modified, see `crates/sockets`) |
| `option-ext` | MPL-2.0 | License text and location of the source code (unmodified) |
| `xxhash-rust`, `notify`, `enum-iterator` | BSL-1.0, CC0-1.0, 0BSD | None |
| Archivo font | OFL-1.1 | [License text](../crates/window/assets/Archivo-OFL.txt) |
| SQLite | Public domain | None |
| Rust standard library | MIT or Apache-2.0 | Notices of the toolchain |
| yt-dlp (Windows, Linux and macOS builds) | GPL-3.0-or-later as a whole, source under the Unlicense | License texts and complete source code |
| QuickJS-ng | MIT | License text |
| Python with OpenSSL, SQLite and other libraries (Android) | PSF-2.0, Apache-2.0 and other permissive licenses | License texts |
| AndroidX and Kotlin (Android) | Apache-2.0 | License text |

No dependency contains a `NOTICE` file. The MPL-2.0 applies only to the files of `option-ext`, which is an explicit exception in `deny.toml`.

### yt-dlp

yt-dlp is distributed unmodified as a separate program and started as a child process. It is not linked with QLDM, so the GPL does not apply to QLDM.

The GPL requires the complete source code to be offered with the binary. `node tools/components.mjs sources <folder>` creates `yt-dlp-sources.zip`, which contains the source code of
yt-dlp, its Python packages, PyInstaller and Python for all systems, and GNU Readline, which is part of the Linux build. It must be attached to every release.

### AppImage runtime

The AppImage begins with the [type 2 runtime](https://github.com/AppImage/type2-runtime) (MIT), which contains libfuse (LGPL-2.1), squashfuse (BSD-2-Clause), zlib, Zstandard and musl. It is
unmodified; `installer/package.sh` defines its version and hash.

### macOS application

The bundle has an ad-hoc signature (`codesign --sign -`). A signature that Gatekeeper accepts requires a paid Apple Developer account and notarization.

### Android packages

`installer/package-android.sh` creates a package for each type of processor, and the workflow signs them with the key in the secrets `QLDM_ANDROID_KEY` (Base64) and `QLDM_ANDROID_KEY_PASSWORD`.
Android installs an update only if it has the same signature as the installed version. The app contains yt-dlp as Python files under the Unlicense, not the build that falls under the GPL.

### Libraries

The AppImage and the `.tar.gz` archive contain `libxkbcommon`, `libxkbcommon-x11` and `libxcb-xkb` (MIT) of Ubuntu with their license texts in the `lib` folder.

### License files

The packaging scripts run `tools/licenses.mjs`, which creates:

| File | Contents |
|---|---|
| `licenses.txt` | QLDM, HyperDownload, QuickJS, Archivo and all linked crates |
| `licenses-rust.html` | Rust standard library |
| `extension/LICENSE.txt` | Browser extension |

All packages include these files and `THIRD-PARTY-NOTICES.md`. The script fails if a license text is missing. Texts of crates that were published without one are located in
[tools/licenses](../tools/licenses/README.md).
