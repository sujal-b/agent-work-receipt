# Third-Party Notices

Agent Work Receipt is licensed under the MIT License (see `LICENSE`). The
distribution also contains or embeds the third-party components listed below.
Each component remains under its own license; the notices and license texts
required for redistribution are reproduced here.

The installer ships this file and `LICENSE` in the installation directory.

## Bundled with the installed application

| Component | Where it is used | License |
|---|---|---|
| Microsoft Edge WebView2 SDK (`WebView2Loader.dll` 1.0.3800.47) | Shipped beside `awr-notch.exe`; loaded only when the expanded receipt card initializes WebView2 | BSD-3-Clause (Microsoft Corporation) |
| Geist Sans and Geist Mono fonts | Embedded as WOFF2 data URIs in `apps/notch/notch.html` | SIL Open Font License 1.1 |
| SQLite (bundled through `rusqlite` / `libsqlite3-sys`) | Embedded in `awr-daemon.exe` for the local receipt journal | Public domain |

### Microsoft Edge WebView2 SDK — `WebView2Loader.dll`

Copyright (C) Microsoft Corporation. All rights reserved.

```text
Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

   * Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
   * Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following disclaimer
in the documentation and/or other materials provided with the
distribution.
   * The name of Microsoft Corporation, or the names of its contributors
may not be used to endorse or promote products derived from this
software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

The WebView2 Runtime itself is a separate Microsoft Edge component installed
and updated by Microsoft; it is not bundled with this project.

### Geist Sans and Geist Mono

Embedded in `apps/notch/notch.html` (font files from `geist`).

```text
Copyright 2026 The Geist Project Authors (https://github.com/vercel/geist-font)
Copyright (c) 2023 Vercel, in collaboration with basement.studio

This Font Software is licensed under the SIL Open Font License, Version 1.1.
This license is copied below, and is also available with a FAQ at:
https://openfontlicense.org


-----------------------------------------------------------
SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007
-----------------------------------------------------------

PREAMBLE
The goals of the Open Font License (OFL) are to stimulate worldwide
development of collaborative font projects, to support the font creation
efforts of academic and linguistic communities, and to provide a free and
open framework in which fonts may be shared and improved in partnership
with others.

The OFL allows the licensed fonts to be used, studied, modified and
redistributed freely as long as they are not sold by themselves. The
fonts, including any derivative works, can be bundled, embedded,
redistributed and/or sold with any software provided that any reserved
names are not used by derivative works. The fonts and derivatives,
however, cannot be released under any other type of license. The
requirement for fonts to remain under this license does not apply
to any document created using the fonts or their derivatives.

DEFINITIONS
"Font Software" refers to the set of files released by the Copyright
Holder(s) under this license and clearly marked as such. This may
include source files, build scripts and documentation.

"Reserved Font Name" refers to any names specified as such after the
copyright statement(s).

"Original Version" refers to the collection of Font Software components as
distributed by the Copyright Holder(s).

"Modified Version" refers to any derivative made by adding to, deleting,
or substituting -- in part or in whole -- any of the components of the
Original Version, by changing formats or by porting the Font Software to a
new environment.

"Author" refers to any designer, engineer, programmer, technical
writer or other person who contributed to the Font Software.

PERMISSION & CONDITIONS
Permission is hereby granted, free of charge, to any person obtaining
a copy of the Font Software, to use, study, copy, merge, embed, modify,
redistribute, and sell modified and unmodified copies of the Font
Software, subject to the following conditions:

1) Neither the Font Software nor any of its individual components,
in Original or Modified Versions, may be sold by itself.

2) Original or Modified Versions of the Font Software may be bundled,
redistributed and/or sold with any software, provided that each copy
contains the above copyright notice and this license. These can be
included either as stand-alone text files, human-readable headers or
in the appropriate machine-readable metadata fields within text or
binary files as long as those fields can be easily viewed by the user.

3) No Modified Version of the Font Software may use the Reserved Font
Name(s) unless explicit written permission is granted by the corresponding
Copyright Holder. This restriction only applies to the primary font name as
presented to the users.

4) The name(s) of the Copyright Holder(s) or the Author(s) of the Font
Software shall not be used to promote, endorse or advertise any
Modified Version, except to acknowledge the contribution(s) of the
Copyright Holder(s) and the Author(s) or with their explicit written
permission.

5) The Font Software, modified or unmodified, in part or in whole,
must be distributed entirely under this license, and must not be
distributed under any other license. The requirement for fonts to
remain under this license does not apply to any document created
using the Font Software.

TERMINATION
This license becomes null and void if any of the above conditions are
not met.

DISCLAIMER
THE FONT SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO ANY WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT
OF COPYRIGHT, PATENT, TRADEMARK, OR OTHER RIGHT. IN NO EVENT SHALL THE
COPYRIGHT HOLDER BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
INCLUDING ANY GENERAL, SPECIAL, INDIRECT, INCIDENTAL, OR CONSEQUENTIAL
DAMAGES, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
FROM, OUT OF THE USE OR INABILITY TO USE THE FONT SOFTWARE OR FROM
OTHER DEALINGS IN THE FONT SOFTWARE.
```

### SQLite

SQLite is in the public domain (<https://www.sqlite.org/copyright.html>).
It is compiled into `awr-daemon.exe` by the `libsqlite3-sys` crate.

## Rust crates compiled into `awr-daemon.exe` and `awr-notch.exe`

Exact versions are pinned in `apps/daemon/Cargo.lock` and
`apps/notch/Cargo.lock`. All crates are permissively licensed; the project
takes dual-licensed crates under their MIT option.

| License | Crates |
|---|---|
| MIT OR Apache-2.0 | `ahash`, `bitflags`, `block-buffer`, `bumpalo`, `cc`, `cfg-if`, `cpufeatures`, `crypto-common`, `digest`, `find-msvc-tools`, `getrandom`, `hashbrown`, `hashlink`, `itoa`, `js-sys`, `libc`, `once_cell`, `pkg-config`, `proc-macro2`, `quote`, `rustversion`, `serde`, `serde_core`, `serde_derive`, `serde_json`, `sha2`, `shlex`, `smallvec`, `syn`, `thiserror`, `thiserror-impl`, `typenum`, `wasm-bindgen*`, `windows`, `windows-collections`, `windows-core`, `windows-future`, `windows-implement`, `windows-interface`, `windows-link`, `windows-numerics`, `windows-result`, `windows-strings`, `windows-sys`, `windows-targets`, `windows-threading`, and the `windows_*` target crates |
| Apache-2.0 OR MIT | `equivalent`, `indexmap` |
| MIT | `fallible-streaming-iterator`, `generic-array`, `libsqlite3-sys`, `rusqlite`, `webview2-com`, `webview2-com-macros`, `webview2-com-sys`, `zmij` |
| MIT/Apache-2.0 | `fallible-iterator`, `vcpkg`, `version_check` |
| BSD-2-Clause OR Apache-2.0 OR MIT | `zerocopy`, `zerocopy-derive` |
| MIT OR Apache-2.0 AND Unicode-3.0 | `unicode-ident` (Unicode License v3: <https://www.unicode.org/license.txt>) |
| Unlicense OR MIT | `memchr` |
| Zlib | `foldhash` (Zlib license: <https://zlib.net/zlib_license.html>) |
| MIT OR Apache-2.0 OR LGPL-2.1-or-later | `r-efi` (only a transitive UEFI-target dependency; not compiled for Windows; used under MIT) |

The full text of each crate's license is available from its crates.io
release and from the `LICENSE*` files vendored in the Cargo registry.

## Development-only dependencies (not shipped)

The npm workspace (`package-lock.json`) is used for typechecking, linting,
formatting, and tests only. It is not included in the installer:

- `eslint`, `@eslint/js`, `typescript-eslint` — MIT
- `prettier` — MIT
- `typescript` — Apache-2.0
- `@types/node` — MIT
- `zod` — MIT (used by TypeScript contracts workspace)

After `npm ci`, the exact license text for each package is available under
`node_modules/<package>/LICENSE*`.
