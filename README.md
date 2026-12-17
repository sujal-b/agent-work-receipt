# Agent Work Receipt — OpenCode Notch

A quiet, local-first **Windows** top-screen notch and work-receipt companion for
[OpenCode](https://opencode.ai). It shows what your OpenCode sessions are doing,
whether their checks were actually observed, and what remains unknown — without
taking over your screen, steering your agent, or sending data anywhere.

**Scope:** the top-screen notch is the only product UI surface
([Decision 0006](docs/decisions/0006-notch-only-surface.md)). Windows-only.

## What it does

- **Top-screen notch strip (native, Direct2D):** a collapsed, always-on-top
  aperture showing the current status (`Waiting for you`, `Updating`,
  `Finished`, `Quiet`, `Unknown`), the evidence line (e.g. `Observed pass`,
  `Agent-claimed pass`, `No check observed`), and queued session count. It
  stays out of the way and does not steal focus.
- **Expanded receipt card (lazy WebView2):** one click or keypress expands the
  notch into a receipt with observed file changes, git diff stats/patches,
  check provenance and freshness (`Stale` after later edits), todos, recent
  activity, unknowns, and copyable handoff/resume notes.
- **Local OpenCode observation (Rust daemon):** tails the redacted OpenCode
  plugin spool, reads OpenCode's local database read-only, corroborates
  workspace changes with read-only `git diff`, and stores receipts in a local
  SQLite journal.
- **OpenCode bridge plugin:** a dependency-free OpenCode V2 plugin that hooks
  tool execution and subscribes to events, redacts secrets, and appends
  bounded records to the local spool. A legacy V1 export is kept for older
  loaders.
- **Honest by construction:** check states are never called `Verified` and
  tasks are never called `Task completed` from observed output alone.
  Connection loss does not fabricate completion or overwrite `Waiting for you`.

All observation is **read-only**: the notch never approves permissions, submits
forms, edits OpenCode configuration, or writes to OpenCode data.

## Requirements

- **Windows 10/11 x64.**
- **Microsoft Edge WebView2 Runtime** for the expanded receipt card (included
  with Windows 11 and most Windows 10 devices). The native notch strip works
  without it.
- [OpenCode](https://opencode.ai) for live session data.
- For building from source: **Node.js 24+** with npm, **Rust stable**
  (`rustfmt`, `clippy`), and **NSIS 3.x** (`makensis`) for the installer.

## Install

Prebuilt installer binaries are not code-signed by default; verify the SHA-256
printed by the build or build from source.

### Build from source

```powershell
npm ci
node scripts/build.mjs                      # builds awr-daemon.exe + awr-notch.exe, stages WebView2Loader.dll
node installer/build.mjs --skip-build       # builds installer/awr-opencode-notch-setup.exe (needs makensis)
.\installer\awr-opencode-notch-setup.exe
```

The installer is per-user (`RequestExecutionLevel user`, no admin rights) and
installs to `%LOCALAPPDATA%\AgentWorkReceipt` by default. It creates Start Menu
and Desktop shortcuts directly to `awr-notch.exe`, plus an **Install OpenCode
Plugin** helper shortcut.

### Install the OpenCode bridge plugin

Choose the optional **OpenCode bridge plugin** component in the installer, or
run `install-opencode-plugin.cmd` from the install directory (or its Start Menu
shortcut). Both copy `awr-bridge.js` to
`%USERPROFILE%\.config\opencode\plugins\awr-bridge.js` and record that path for
the uninstaller. Restart OpenCode afterwards.

To install manually, copy `plugins/opencode/awr-bridge.js` to that location.

### Run without installing

```powershell
node scripts/build.mjs
.\apps\notch\target\release\awr-notch.exe
```

The notch auto-spawns the sibling `awr-daemon.exe`. For normal use, prefer the
installer so the WebView2 loader and profile locations are set up beside the
executables.

## Data, privacy, and uninstall

Everything stays on your machine. There is no telemetry, cloud service,
network listener, or update checker.

| Path | What |
|---|---|
| `%LOCALAPPDATA%\AgentWorkReceipt\journal.sqlite` (+ `-wal`, `-shm`) | Durable receipt journal written by the daemon |
| `%LOCALAPPDATA%\AgentWorkReceipt\opencode-spool.jsonl` | Redacted spool written by the OpenCode bridge (rotates at 16 MiB) |
| `%USERPROFILE%\.config\opencode\plugins\awr-bridge.js` | Plugin copy, only if you chose to install it |
| `<install dir>\webview2-profile\` | Persistent WebView2 profile created the first time the expanded card opens |

- **Redaction** runs in the bridge before spooling and again in the daemon
  before journaling. Output tails, commands, titles, diffs, and payloads are
  bounded. Redaction is best-effort — do not treat it as the only protection
  for secrets in agent context.
- **Uninstall** stops processes under the install directory, removes the
  installed plugin copy only if the installer recorded installing it *and* the
  file is still byte-identical to the bundled copy, removes the WebView2
  profile, and deletes known receipt data files inside the install directory.
  With the default install directory this cleans up local receipt data. If you
  installed to a custom directory, uninstall does **not** touch
  `%LOCALAPPDATA%\AgentWorkReceipt`.
- See [SECURITY.md](SECURITY.md) for the full security model and reporting
  process, and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for environment
  overrides and internals.

## Repository layout

| Path | Contents |
|---|---|
| `apps/notch/` | Rust notch shell (`src/native_notch.rs`, `src/main.rs`), `notch.html`, `shim.js`, and smoke/measurement harnesses |
| `apps/daemon/` | Rust daemon (`src/main.rs`, `adapters.rs`, `watcher.rs`), SQLite journal, named-pipe IPC, OpenCode DB/spool ingestion, git corroboration, redaction |
| `plugins/opencode/` | OpenCode bridge plugin (`awr-bridge.js`) |
| `packages/` | TypeScript contracts (`contracts`), domain reducer (`domain`), OpenCode REST/SSE adapter (`opencode-adapter`), reference storage (`storage`) |
| `fixtures/opencode/v2.5.1/` | Sanitized OpenCode REST/SSE capture fixtures used by tests |
| `tests/security/` | Bridge redaction/burst/lifecycle and Rust daemon stress tests (`opencode-stress.test.ts`) |
| `installer/` | NSIS script (`installer.nsi`), build script, end-to-end installer smoke test |
| `scripts/` | Release build orchestrator (`build.mjs`) |
| `docs/` | Architecture, ADR 0006, notch design/quality docs, OpenCode compatibility notes |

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
conventions. CI runs on Windows (`.github/workflows/ci.yml`).

## Documentation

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

## Known limitations

- Windows-only; there is no macOS or Linux notch.
- Pre-1.0 (`0.1.0`); installer binaries are unsigned by default.
- `--standalone` / `--server` OpenCode sessions do not appear on the shared
  background service's SSE stream; the app does not claim otherwise.
- Live interactive permission (`permission.asked` / `permission.replied`) and
  form reply events are implemented and schema-checked, but not yet captured
  from a live interactive session; see the compatibility doc's verification
  register.
- Accessibility and motion have DOM/ARIA and native-timer evidence, but no
  screen-reader pass or 120 fps frame trace has been recorded.

## License

[MIT](LICENSE) © 2026 Agent Work Receipt contributors.

Third-party components (Microsoft Edge WebView2 SDK loader, Geist/Geist Mono
fonts, SQLite, Rust crates) are listed with license texts in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md), which is also shipped with
the installer.
