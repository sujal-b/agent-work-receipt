# AGENTS.md — instructions for AI coding agents

This repo is **Agent Work Receipt — OpenCode Notch**: a Windows-only top-screen
notch and local work-receipt companion for [OpenCode](https://opencode.ai).
The notch is the sole product UI surface. Everything is local; there is no
network service, telemetry, or account.

Humans: start with [README.md](README.md) and [INSTALL.md](INSTALL.md).

## Fast path for agents

You do not need to read the whole repo to install it. From the repo root in
PowerShell, check first, then use the prebuilt release:

```powershell
# Check whether the app is already installed (exit 0 = ok):
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\setup.ps1 -Check

# Install the latest published release for the current user:
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\setup.ps1 -Silent -FromRelease

# Opt in explicitly to the optional pieces, then launch:
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\setup.ps1 -Silent -FromRelease -Plugin -Startup -Launch

# Remove the app:
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\setup.ps1 -Silent -Uninstall
```

- `-FromRelease` downloads `AgentWorkReceipt-Setup.exe` and
  `SHA256SUMS.txt` from the latest GitHub release
  (`https://github.com/sujal-b/agent-work-receipt/releases/latest`), verifies
  the SHA-256, and runs the installer. It needs no Node.js, Rust, MSVC/Visual
  Studio Build Tools, Windows SDK, or NSIS.
- **Do not install Rust, MSVC/Visual Studio Build Tools, the Windows SDK,
  Node.js, or NSIS just to install this app for an end user.** Those are
  contributor build tools only.
- If the release is unavailable (404, not published yet, or offline), stop and
  report "release unavailable" to the user. Do not fall back to a source build
  unless the user explicitly asked for a contributor/source build.
- Call `scripts\setup.ps1` directly with arguments instead of `setup.cmd`:
  `setup.cmd` with no arguments pauses at the end when double-clicked.
- In unattended/silent mode the safe defaults are: **no** OpenCode plugin
  without `-Plugin`, **no** startup entry without `-Startup`, **no** launch
  without `-Launch`. A Desktop shortcut is created unless `-NoShortcut` is
  passed. In interactive/new-user setup the user chooses about the plugin;
  unattended setup never copies it without `-Plugin`.
- `-Silent` suppresses step chatter but still prints final status lines.
  Machine-readable markers: `SETUP_RESULT=ok|failed|uninstalled|cancelled`
  (or `missing-prerequisites`), `SETUP_FAILED <reason>`, `SETUP_CHECK=ok|not-installed`.
  The plugin helper prints `AWR_OPENCODE_PLUGIN=installed|missing|removed` and
  `AWR_PLUGIN_ERROR <reason>`.
- Full flag and helper reference: [INSTALL.md](INSTALL.md).

Only run setup when the user asked you to install or modify this machine. If
you are reviewing or changing the code, use the build/test commands below.

## Contributor/source build (not for end-user installs)

Only use this path when the user explicitly asked to build from source or
develop the repo. Requirements: Windows 10/11 x64, Node.js 24+, Rust stable
(`cargo`/`rustc`), MSVC C++ build tools plus the Windows 10/11 SDK, and NSIS
3.x (`makensis`).

```powershell
# Build from source and install per-user, no prompts, no plugin, no startup, no launch:
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\setup.ps1 -Silent

# Reuse an existing installer\AgentWorkReceipt-Setup.exe:
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\setup.ps1 -Silent -SkipBuild
```

`scripts/build.mjs` and `installer/build.mjs` use only Node built-ins, so a
normal source install does not need `npm ci`; run `npm ci` only for the
contributor checks/tests below.

## Hard rules: protect real user data

Never point tests, experiments, or manual runs at real user data on this
machine or any user's machine:

- `%LOCALAPPDATA%\AgentWorkReceipt` (journal, spool, WebView2 profile)
- `%USERPROFILE%\.config\opencode` (especially `plugins\awr-bridge.js`)
- `%USERPROFILE%\.local\share\opencode\opencode.db`
- Real Start Menu/Desktop shortcuts or `HKCU\Software\AgentWorkReceipt`
  entries (only the installer/uninstaller/helper touch these, or the isolated
  smoke tests that snapshot and clean up after themselves)

Use isolated temp directories and the documented overrides
(`AWR_RUST_JOURNAL`, `AWR_RUST_JOURNAL_BACKEND`, `AWR_RUST_PIPE_NAME`,
`AWR_OPENCODE_SPOOL`, `AWR_SHELL_LOG`, `AWR_SHELL_TEST`,
`WEBVIEW2_USER_DATA_FOLDER`) or throwaway `USERPROFILE`/`LOCALAPPDATA` env
vars. `installer/smoke-installer.mjs` already snapshots real data and fails if
anything changed — keep that property.

Do not edit or delete `%USERPROFILE%\.config\opencode\...` or
`%LOCALAPPDATA%\AgentWorkReceipt` when working on this repo.

## Product rules that must not regress

- **Notch-only surface** ([Decision 0006](docs/decisions/0006-notch-only-surface.md)):
  the top-screen notch (`apps/notch`, native strip + lazy WebView2 card) is the
  only UI. Do not add browser UIs, tray windows, or other surfaces.
- **Read-only boundary:** the notch, daemon, and bridge never approve
  permissions, submit forms/answers, edit OpenCode configuration, or write to
  OpenCode data. The bridge only appends redacted, bounded JSON lines to the
  local spool. Uninstall only removes a plugin copy it recorded installing
  *and* that is still byte-identical to the bundled copy.
- **Honest copy:** never use `Verified` or `Task completed`. Canonical status
  word is `Needs approval` (permission prompt), `Input required`
  (form/question), `Working` (live verbs, `Retrying`, `Compacting`),
  `Finished` (sub-states `Failed`, `Stopped`), `Ready` (idle), `Quiet`
  (stalled active / archive-only), `Unknown`. Check words: `Observed pass`,
  `Observed failure`, `Agent-claimed pass`, `Agent-claimed failure`, `Stale`,
  `No check observed`, `Unclear`. Connection loss never fabricates completion
  or overwrites a waiting state.
- **Windows-only, per-user, local-only:** no admin rights in the installer or
  app, named-pipe IPC with a current-user DACL, no network listener, no
  telemetry/cloud/update checker.

## Repo conventions

- **PowerShell/CMD files must be ASCII-only** (`scripts/setup.ps1`,
  `tools/awr-opencode.ps1`, `setup.cmd`, generated
  `install-opencode-plugin.cmd`). Windows PowerShell 5.1 reads BOM-less UTF-8
  as ANSI and breaks saved scripts. User-facing Markdown is UTF-8.
- `.gitattributes` enforces LF for text files (`* text=auto eol=lf`).
- **TypeScript packages** run directly on Node 24 type-stripping. Use erasable
  TS only (no enums/namespaces/parameter properties), ESM with explicit
  extensions, `import type` for types. `npm run typecheck` is strict.
- **JavaScript** (`plugins/opencode/awr-bridge.js`, `*.mjs` harnesses) is plain
  ESM. The bridge is loaded by OpenCode and must stay dependency-free.
- **Rust** crates are pinned with `--locked`, formatted with `rustfmt`, and
  must pass `clippy -D warnings`. Do not add dependencies casually.
- **Formatting:** Prettier (`.prettierrc.json`), ESLint
  (`eslint.config.mjs`), `cargo fmt`. `*.md`, `apps/notch/notch.html`,
  `apps/notch/shim.js`, and `plugins/opencode/awr-bridge.js` are skipped by
  Prettier on purpose.
- **Installer flags:** NSIS ignores `/COMPONENTS` section names; unattended
  optional components are controlled by `/AWR_DESKTOP`, `/AWR_PLUGIN`,
  `/AWR_STARTUP`. `/D=<dir>` must be the last installer argument.
- **Images/assets:** binaries and images are ignored by default
  (`.gitignore`); only `docs/assets/` (real UI captures for docs) is exempt.
  Do not add mock or edited UI screenshots; if you recapture, use the real
  WebView2/native shell via `apps/notch/macro-visual.mjs`.
- Update [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) when adding a
  vendored asset or dependency, and keep Markdown relative links valid.

## Build and verification

```powershell
npm ci
npm run typecheck
npm run lint
npm run format:check
npm run audit
npm test

cargo fmt --manifest-path apps/daemon/Cargo.toml --check
cargo fmt --manifest-path apps/notch/Cargo.toml --check
cargo clippy --manifest-path apps/daemon/Cargo.toml --all-targets --locked -- -D warnings
cargo clippy --manifest-path apps/notch/Cargo.toml --all-targets --locked -- -D warnings
cargo test --manifest-path apps/daemon/Cargo.toml --locked
cargo test --manifest-path apps/notch/Cargo.toml --locked

node scripts/build.mjs                  # release binaries; embeds notch.html
node installer/build.mjs --skip-build   # installer/AgentWorkReceipt-Setup.exe
node installer/smoke-installer.mjs      # end-to-end installer + setup.ps1 + helper
node apps/daemon/smoke-opencode-spool.mjs
node apps/notch/smoke-notch.mjs
node apps/notch/smoke-native-notch.mjs
node apps/notch/smoke-native-peek.mjs
node apps/notch/smoke-single-instance.mjs
```

`awr-notch.exe` embeds `notch.html` at compile time and the installer embeds
the release binaries, so rebuild (`node scripts/build.mjs`) before rebuilding
the installer or running GUI smokes after any source change. GUI smokes and
`macro-visual.mjs` need an interactive Windows desktop with WebView2 Runtime;
run them on a machine with a real logged-in desktop, not a headless service.

Also keep PowerShell parse-clean and ASCII-only (CI checks both):

```powershell
$errs = $null
[System.Management.Automation.Language.Parser]::ParseFile("$PWD\scripts\setup.ps1", [ref]$null, [ref]$errs) | Out-Null
if ($errs) { $errs; exit 1 }
```

## Where to look

- [README.md](README.md) — product overview, real screenshots, quick start
- [INSTALL.md](INSTALL.md) — human and AI install/uninstall/helper reference
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — components, data flow, storage,
  environment overrides
- [docs/decisions/0006-notch-only-surface.md](docs/decisions/0006-notch-only-surface.md)
- [docs/engineering/opencode/OPENCODE_COMPATIBILITY.md](docs/engineering/opencode/OPENCODE_COMPATIBILITY.md)
- [docs/engineering/NOTCH_DESIGN.md](docs/engineering/NOTCH_DESIGN.md),
  [docs/engineering/NOTCH_QUALITY.md](docs/engineering/NOTCH_QUALITY.md)
- [SECURITY.md](SECURITY.md), [CONTRIBUTING.md](CONTRIBUTING.md)

## Commits and PRs

- Keep changes focused; include test evidence and docs updates.
- Do not commit `installer/AgentWorkReceipt-Setup.exe`, `target/`, logs, temp
  captures, or any real user data.
- Never include secrets, tokens, or raw private session content in commits,
  fixtures, issues, or screenshots. Use the sanitized fixtures in
  `fixtures/opencode/v2.5.1/`.
