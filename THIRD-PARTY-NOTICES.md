# Third-party notices

## HyperDownload

`crates/engine` is derived from `crates/hd-engine` of [HyperDownload](https://github.com/gelenmedya/hyperdownload),
revision `dac7d90ec48bd9166a71e2929445bfcee40b7989`.

The browser extension (`extension`) and the native messaging host (`crates/host`) are based on `extension`, `host.rs` and
`register.rs` of the same revision.

```
MIT License

Copyright (c) 2026 Özer Güzel (gelenmedya)

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## yt-dlp and QuickJS

The `video` folder of the installation contains two unmodified third-party programs, which QLDM runs as separate processes. Their versions are listed in
[installer/components.json](installer/components.json) and under *Settings → About*.

- [yt-dlp](https://github.com/yt-dlp/yt-dlp), official builds for Windows, macOS and Linux. The source code is released under the Unlicense. The build contains components licensed under the
  GNU General Public License, version 3 or later, which applies to the build as a whole. The complete source code is attached to every release of QLDM as
  `yt-dlp-sources.zip`. The license texts are located in `video/yt-dlp/_internal/THIRD_PARTY_LICENSES.txt`.
- The Android app contains the release of yt-dlp that consists of Python files, and the official build of [Python](https://www.python.org/) for Android with OpenSSL and SQLite.
  The files were compiled to Python's own format and are otherwise unmodified. They are licensed under the Unlicense, the Python license and other permissive licenses. Their
  texts are shown in the app under *Settings → About → Licenses*.
- [QuickJS-ng](https://github.com/quickjs-ng/quickjs), official build:

```
The MIT License (MIT)
 
Copyright (c) 2017-2026 Fabrice Bellard
Copyright (c) 2017-2024 Charlie Gordon
Copyright (c) 2023-2026 Ben Noordhuis
Copyright (c) 2023-2026 Saúl Ibarra Corretgé

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL
THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```

## Archivo

`crates/window/assets` contains fixed instances of the Archivo variable font with a reduced character set, named "Archivo QLDM".
Copyright 2020 The Archivo Project Authors. Licensed under the
[SIL Open Font License 1.1](crates/window/assets/Archivo-OFL.txt).

## Countries of servers

`crates/countries/data` contains:

- IP address ranges of [IP to Country Lite by DB-IP](https://db-ip.com), licensed under the [Creative Commons Attribution 4.0 International License](https://creativecommons.org/licenses/by/4.0/),
  converted to a smaller format.
- Names of countries of the [Unicode CLDR](https://cldr.unicode.org), Copyright © 1991-2026 Unicode, Inc., licensed under the [Unicode License v3](https://www.unicode.org/license.txt).
- Flags of [flag-icons](https://github.com/lipis/flag-icons), Copyright (c) 2013 Panayiotis Lipiridis, MIT License, combined into one picture.

## Rust crates

All dependencies and their versions are listed in `Cargo.lock`. The license texts are included in the packages as `licenses.txt`. Notable components:

| Component | License |
|---|---|
| [GPUI](https://www.gpui.rs/) (Zed Industries) | Apache-2.0 |
| [gpui-component](https://github.com/longbridge/gpui-component) (Longbridge) | Apache-2.0 |
| [librqbit](https://github.com/ikatson/rqbit) (Igor Katson) | Apache-2.0 |
| [librqbit-dualstack-sockets](https://github.com/ikatson/librqbit-dualstack-sockets) (Igor Katson), modified | Apache-2.0 |
| AWS-LC (`aws-lc-sys`) | ISC, Apache-2.0, MIT and BSD-3-Clause |
| SQLite (`libsqlite3-sys`) | Public domain |

`crates/sockets` is a modified copy of `librqbit-dualstack-sockets` 0.7.0: the selection of a network adapter was added for Windows, and the tests were replaced. The license is in
[crates/sockets/LICENSE](crates/sockets/LICENSE).

`option-ext` 0.2.0 (Simon Ochsenreither) is licensed under the Mozilla Public License 2.0 and included unmodified. Its source code is available at
<https://crates.io/crates/option-ext/0.2.0> and <https://github.com/soc/option-ext>.

See [docs/RELEASING.md](docs/RELEASING.md#licensing) for the license requirements of all components.
