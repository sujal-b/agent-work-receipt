<div align="center">

# OpenCode Notch — Agent Work Receipt

**A quiet, local-first Windows top-screen notch and work-receipt companion for [OpenCode](https://opencode.ai).**

<p>
  Know when an OpenCode CLI session needs approval, whether tests actually ran or went stale after later edits, and expand a structured receipt with git diffs and copyable handoff notes — without terminal switching, steering your agent, or sending anything off your machine.
</p>

<p>
  <a href="https://github.com/sujal-b/agent-work-receipt/releases/latest"><img src="https://img.shields.io/badge/Download_for_Windows-2ea44f?style=for-the-badge&logo=windows&logoColor=white" alt="Download for Windows"></a>
</p>

<p>
  <a href="INSTALL.md"><img src="https://img.shields.io/badge/Windows-10%2F11%20x64-0c0c0e?style=flat-square&logo=windows&logoColor=f4f4f5&labelColor=18181b" alt="Windows 10/11 x64"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-0c0c0e?style=flat-square&labelColor=18181b" alt="MIT License"></a>
  <a href="docs/ARCHITECTURE.md"><img src="https://img.shields.io/badge/Stack-Rust%20%C2%B7%20Direct2D%20%C2%B7%20WebView2-0c0c0e?style=flat-square&labelColor=18181b" alt="Rust, Direct2D, WebView2"></a>
  <a href="docs/decisions/0006-notch-only-surface.md"><img src="https://img.shields.io/badge/Surface-Notch--only%20%C2%B7%20Read--only-0c0c0e?style=flat-square&labelColor=18181b" alt="Notch-only and Read-only"></a>
</p>

<p>
  <a href="#at-a-glance">At a glance</a> &nbsp;·&nbsp;
  <a href="#what-it-does">What it does</a> &nbsp;·&nbsp;
  <a href="#install">Install</a> &nbsp;·&nbsp;
  <a href="docs/ARCHITECTURE.md">Architecture</a> &nbsp;·&nbsp;
  <a href="docs/decisions/0006-notch-only-surface.md">Decision 0006</a>
</p>

</div>

<br>

| | |
|---|---|
| **Who it's for** | Developers running [OpenCode](https://opencode.ai) CLI tasks in the background or across multiple repos who want lightweight peripheral awareness and honest, observed check evidence instead of trusting an agent's `"Done!"` summary. |
| **Hard boundary** | **Read-only & local-only.** Never approves permissions, edits OpenCode configuration, or sends anything off your machine. The top-screen notch is the sole product UI surface ([Decision 0006](docs/decisions/0006-notch-only-surface.md)); Windows 10/11 x64 only. |

---

## At a glance

Real unedited captures from the native Direct2D strip and lazy WebView2 receipt
card:

### Live status strips (native Direct2D, ~12 MiB idle)

| State | Strip |
|---|---|
| Working | ![Working strip](docs/assets/strip-working.png) |
| Blocked on you | ![Needs approval strip](docs/assets/strip-waiting.png) |
| Check failed | ![Agent-claimed failure strip](docs/assets/strip-failure.png) |
| Finished | ![Finished strip](docs/assets/strip-finished.png) |

### Expanded receipt cards (lazy WebView2 on click)

| Needs approval (read-only guard) | Agent-claimed check pass |
|---|---|
| ![Needs approval receipt card](docs/assets/card-waiting.png) | ![Agent-claimed pass receipt card](docs/assets/card-finished.png) |

| Agent-claimed failure | Stale check after later edit |
|---|---|
| ![Agent-claimed failure receipt card](docs/assets/card-failure.png) | ![Stale check receipt card](docs/assets/card-stale.png) |

### First-run onboarding diagnostics

![Empty state diagnostics](docs/assets/card-onboarding.png)

---

## What it does

- **Top-screen notch strip (native Direct2D):** a collapsed, always-on-top
  aperture showing the current status (`Needs approval`, `Input required`,
  `Working`, `Retrying`, `Compacting`, `Finished`, `Failed`, `Stopped`, `Ready`,
  `Quiet`, `Unknown`), the evidence readout (`Observed pass`,
  `Observed failure`, `Agent-claimed pass`, `Agent-claimed failure`, `Stale`,
  `No check observed`, `Unclear`), and queued session count. Does not steal
  focus.
- **Expanded receipt card (lazy WebView2):** one click or keypress opens the
  receipt with observed file changes, git diff stats/patches, check provenance
  and freshness (`Stale` after later edits), todos, recent activity, unknowns,
  and one-click **Copy Resume** / **Receipt** handoff notes. WebView2 unloads
  automatically after collapse idle so background RAM stays minimal.
- **Controls right inside the notch:** right-click the strip (or click `•••` in
  the expanded card) to **Mute pop-up alerts**, **Tuck when idle**, **Tuck to
  top edge** (for screen shares), toggle **Start with Windows**, install/check
  the **OpenCode bridge plugin**, or **Quit** cleanly.
- **Local OpenCode observation (Rust daemon):** tails the redacted OpenCode
  plugin spool, reads OpenCode's local database read-only, corroborates
  workspace changes with read-only `git diff`, and stores receipts in a local
  SQLite journal.
- **OpenCode bridge plugin:** a dependency-free OpenCode V2 plugin that hooks
  tool execution and subscribes to events, redacts secrets, and appends bounded
  records to the local spool. A legacy V1 export is kept for older loaders.
- **Honest by construction:** check states are never called `Verified` and
  tasks are never called `Task completed` from observed output alone.
  Connection loss never fabricates completion or overwrites a waiting state.

All observation is **read-only**: the notch never approves permissions, submits
forms, edits OpenCode configuration, or writes to OpenCode data.

---

## Install

Complete install, update, flag, and uninstall reference: [INSTALL.md](INSTALL.md).

### Install on Windows 10/11 x64

1. Download `AgentWorkReceipt-Setup.exe` from the latest GitHub release:
   [github.com/sujal-b/agent-work-receipt/releases/latest](https://github.com/sujal-b/agent-work-receipt/releases/latest).
   Release assets are attached when a release is published.
2. Run it. Setup is per-user (no administrator rights) and uses a two-screen
   express flow (options → install): choose the optional pieces, then install.
   It auto-launches the notch when finished; you can also start it later from
   the Start Menu. There is no blocking WebView2 popup.
3. Tick **OpenCode bridge plugin** if you want live sessions (it is pre-ticked
   when OpenCode is detected), then **restart OpenCode**. The plugin can also be
   added later from the Start Menu.

The default install directory is `%LOCALAPPDATA%\AgentWorkReceipt`. To choose
another directory from a terminal, pass `/D=<dir>` to the installer (last
argument) or use `setup.ps1 -FromRelease -InstallDir <dir>`.

Scripted or AI-agent install from this repo:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\setup.ps1 -Silent -FromRelease
```

Add `-Plugin`, `-Startup`, and/or `-Launch` only when you explicitly want
those. `-FromRelease` downloads the installer and `SHA256SUMS.txt`, verifies the
SHA-256, and runs it without installing Node.js, Rust, MSVC, the Windows SDK,
or NSIS.

**Checksum (optional audit):** release assets include `SHA256SUMS.txt`. Verify
with `Get-FileHash .\AgentWorkReceipt-Setup.exe -Algorithm SHA256` and compare
the hash, or use `setup.ps1 -FromRelease`, which verifies it automatically.

**Signing:** the app binaries and installer are Authenticode-signed when the
release signing secrets are configured, and unsigned otherwise. Unsigned
builds may trigger a Windows SmartScreen warning; verify the checksum and
choose **More info → Run anyway** only if you trust the download.

**Winget:** a winget manifest is prepared under `packaging/winget/` but is not
yet published to `microsoft/winget-pkgs`. This page will note it once
`winget install` is available.

### Contributors: build from source

Only needed to develop or build the repository; end users should use the
release installer above.

Requires **Windows 10/11 x64**, **Node.js 24+**, **Rust stable** (`cargo`,
`rustc`, `rustfmt`, `clippy`), **MSVC C++ build tools** plus the **Windows
10/11 SDK**, and **NSIS 3.x** (`makensis`).

```powershell
# Interactive human setup (checks tools, builds, installs, asks about plugin, launches):
.\setup.cmd

# Check install / plugin / daemon / spool health:
.\setup.cmd -Check

# Silent uninstall:
.\setup.cmd -Uninstall
```

`npm ci` is only needed for contributor checks/tests, not for the install
itself: `scripts/build.mjs` and `installer/build.mjs` use Node built-ins.

Using an AI coding assistant? See the conservative unattended flow in
[INSTALL.md](INSTALL.md#unattended-setup-for-ai-agents)
(`scripts\setup.ps1 -Silent -FromRelease`).

### Run without installing (contributors)

```powershell
node scripts/build.mjs
.\apps\notch\target\release\awr-notch.exe
```

The notch auto-spawns the companion daemon built at
`apps\daemon\target\release\awr-daemon.exe`. For normal use, prefer the
installer or `.\setup.cmd` so WebView2 loader, Start Menu helpers, and clean
uninstall are set up.

---

## Requirements

- **Windows 10/11 x64.**
- **Microsoft Edge WebView2 Runtime** for the expanded receipt card (included
  with Windows 11 and most Windows 10 devices). The native notch strip works
  without it.
- [OpenCode](https://opencode.ai) for live session data.
- For building from source: **Node.js 24+**, **Rust stable**, **MSVC C++
  build tools** plus the **Windows 10/11 SDK**, and **NSIS 3.x** (`makensis`).

---

## Data, privacy, and uninstall

Everything stays on your machine. There is no telemetry, cloud service,
network listener, or update checker.

| Path | What |
|---|---|
| `%LOCALAPPDATA%\AgentWorkReceipt\journal.sqlite` (+ `-wal`, `-shm`) | Durable receipt journal written by the daemon |
| `%LOCALAPPDATA%\AgentWorkReceipt\opencode-spool.jsonl` | Redacted spool written by the OpenCode bridge (rotates at 16 MiB) |
| `%LOCALAPPDATA%\AgentWorkReceipt\notch-prefs.json` | Notch preferences (`mute_peeks`, `tuck_when_idle`, `tucked_manual`), created on first run and updated when preferences are toggled |
| `%USERPROFILE%\.config\opencode\plugins\awr-bridge.js` | Plugin copy, only if you chose to install it |
| `<install dir>\webview2-profile\` | Persistent WebView2 profile created the first time the expanded card opens |

- **Redaction** runs in the bridge before spooling and again in the daemon
  before journaling. Output tails, commands, titles, diffs, and payloads are
  bounded. Redaction is best-effort — do not treat it as the only protection
  for secrets in agent context.
- **Uninstall** (`.\setup.cmd -Uninstall`, **Settings → Apps**, or Start Menu)
  stops processes under the install directory, removes the installed plugin copy
  only if the installer recorded installing it *and* the file is still
  byte-identical to the bundled copy, removes the WebView2 profile and startup
  entry, and deletes known receipt data files inside the install directory. If
  you installed to a custom directory, uninstall does **not** touch
  `%LOCALAPPDATA%\AgentWorkReceipt`.
- See [SECURITY.md](SECURITY.md) for the full security model and reporting
  process, and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for environment
  overrides and internals.

---

## Repository layout

| Path | Contents |
|---|---|
| `apps/notch/` | Rust notch shell (`src/native_notch.rs`, `src/main.rs`), `notch.html`, `shim.js`, and smoke/visual harnesses |
| `apps/daemon/` | Rust daemon (`src/main.rs`, `adapters.rs`, `watcher.rs`), SQLite journal, named-pipe IPC, OpenCode DB/spool ingestion, git corroboration, redaction |
| `plugins/opencode/` | OpenCode bridge plugin (`awr-bridge.js`) |
| `packages/` | TypeScript contracts (`contracts`), domain reducer (`domain`), OpenCode REST/SSE adapter (`opencode-adapter`), reference storage (`storage`) |
| `fixtures/opencode/v2.5.1/` | Sanitized OpenCode REST/SSE capture fixtures used by tests |
| `tests/security/` | Bridge redaction/burst/lifecycle and Rust daemon stress tests (`opencode-stress.test.ts`) |
| `installer/` | NSIS script (`installer.nsi`), build script, end-to-end installer smoke test |
| `scripts/` | Release build orchestrator (`build.mjs`) and one-command setup (`setup.ps1`) |
| `tools/` | OpenCode bridge plugin install/status/remove helper (`awr-opencode.ps1`) |
| `docs/` | Architecture, ADR 0006, notch design/quality docs, OpenCode compatibility notes, real UI captures (`docs/assets/`) |

---

## Development and verification

```powershell
npm ci
npm run typecheck
npm run lint
npm run format:check
npm run audit
npm test                                   # Node 24 built-in test runner (TypeScript type-stripping)

cargo fmt --manifest-path apps/daemon/Cargo.toml --check
cargo fmt --manifest-path apps/notch/Cargo.toml --check
cargo clippy --manifest-path apps/daemon/Cargo.toml --all-targets --locked -- -D warnings
cargo clippy --manifest-path apps/notch/Cargo.toml --all-targets --locked -- -D warnings
cargo test --manifest-path apps/daemon/Cargo.toml --locked
cargo test --manifest-path apps/notch/Cargo.toml --locked

node scripts/build.mjs
node installer/build.mjs --skip-build
node installer/smoke-installer.mjs
node apps/daemon/smoke-opencode-spool.mjs
node apps/notch/smoke-notch.mjs
node apps/notch/smoke-native-notch.mjs
node apps/notch/smoke-native-peek.mjs
node apps/notch/smoke-single-instance.mjs
```

Some GUI smoke tests require an interactive Windows desktop and WebView2
Runtime; see [CONTRIBUTING.md](CONTRIBUTING.md) for test data-safety rules and
conventions. CI runs on Windows ([ci.yml](.github/workflows/ci.yml)) and
tagged releases build via [release.yml](.github/workflows/release.yml).

---

## Documentation

- [Install & uninstall guide](INSTALL.md) — prebuilt installer,
  `setup.ps1 -FromRelease`, contributor source build, AI-agent unattended
  flags, plugin helper, troubleshooting
- [Architecture](docs/ARCHITECTURE.md) — components, data flow, storage,
  environment overrides, copy rules
- [Decision 0006: Notch-only surface](docs/decisions/0006-notch-only-surface.md)
- [OpenCode compatibility](docs/engineering/opencode/OPENCODE_COMPATIBILITY.md) —
  plugin API, event shapes, capture findings, unverified live paths
- [Notch design](docs/engineering/NOTCH_DESIGN.md) and
  [Notch quality bar](docs/engineering/NOTCH_QUALITY.md) — design rationale and
  self-assessment protocol
- [Security policy](SECURITY.md), [Contributing](CONTRIBUTING.md),
  [Code of Conduct](CODE_OF_CONDUCT.md)

---

## Known limitations

- Windows-only; there is no macOS or Linux notch.
- Pre-1.0 (`0.1.0`); the app binaries and installer are Authenticode-signed
  only when release signing is configured, and unsigned otherwise.
- `--standalone` / `--server` OpenCode sessions do not appear on the shared
  background service's SSE stream; the app does not claim otherwise.
- Live interactive permission (`permission.asked` / `permission.replied`) and
  form reply events are implemented and schema-checked, but not yet captured
  from a live interactive session; see the compatibility doc's verification
  register.
- Accessibility and motion have DOM/ARIA and native-timer evidence, but no
  screen-reader pass or 120 fps frame trace has been recorded.

---

## License

[MIT](LICENSE) © 2026 Agent Work Receipt contributors.

Third-party components (Microsoft Edge WebView2 SDK loader, Geist/Geist Mono
fonts, SQLite, Rust crates) are listed with license texts in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md), which is also shipped with
the installer.
