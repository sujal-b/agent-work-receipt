# Changelog

All notable changes to **Agent Work Receipt — OpenCode Notch** are documented in
this file.

## [0.1.2] - 2026-12-29

### Fixed
- Custom-directory uninstall now preserves unrelated files when `$INSTDIR`
  differs from `$LOCALAPPDATA\AgentWorkReceipt`.
- Plugin helper (`tools/awr-opencode.ps1`) no longer claims ownership of a
  pre-existing byte-identical plugin copy it did not install.
- Daemon retries rejected spool and OpenCode SQLite journal writes without
  dropping lines, duplicating events, or advancing cursors before persistence.
- Bridge (`plugins/opencode/awr-bridge.js`) stops synthesizing missing shell
  exit codes, batches subscription spool writes with backpressure and atomic
  `.rotlock` rotation, and pins each instance to its setup-time spool path.
- Check classification requires complete leading executable tokens without shell
  control operators, and `session.tool.failed` SSE events preserve explicit
  integer `exit`/`exitCode` metadata without fabricating missing exit codes.
- Git corroboration and stale-check freshness are scoped to individual
  sessions' observed edits, and truncated snapshots (>200 unique paths) are
  flagged in receipts, handoffs, and resume prompts.
- Notch pipe normalization handles Unicode, short, and mixed-case Windows pipe
  prefixes without panicking.
- Eliminated click-blocking padding, window jitter, black-card redraws, and
  card polling flicker; added Per-Monitor DPI V2 sizing, layered shadow window,
  adaptive overflow containment, fullscreen auto-hide, key-patched DOM updates,
  and tightened UI copy.
- Replaced recursive data-dir watching with filtered coalesced watching,
  detached Git corroboration with backoff, normalized JSON-encoded model IDs,
  and added conservative idle-only SQLite pruning and bounded LRU projection
  caching.

## [0.1.1] - 2026-12-26

### Fixed
- Daemon retries unread rotated `opencode-spool.jsonl.1` tails after read
  errors instead of skipping them, preserving offset and file identity until
  the tail drains.
- Installer smoke guard uses Windows PowerShell 5.1-compatible probes and
  canonical shortcut target paths, and aligns its setup cycle with the real
  user profile while keeping OpenCode data isolated.
- Bridge redaction and spool ingest covered by deterministic fuzz tests,
  real-entrypoint orchestration tests, and concurrent-rotation tests.

## [0.1.0] - 2026-12-18

### Added
- Native Windows Direct2D/DirectComposition top-screen notch strip (`awr-notch.exe`)
  with lazy WebView2 receipt card (`notch.html`) that unloads on idle.
- Local read-only Rust observer daemon (`awr-daemon.exe`) with SQLite receipt
  journal, current-user DACL named-pipe IPC, read-only OpenCode SQLite and
  `git diff` corroboration, and secret redaction.
- Dependency-free OpenCode V2 bridge plugin (`plugins/opencode/awr-bridge.js`)
  with bounded redacted spooling (`opencode-spool.jsonl`) and legacy V1 export.
- Right-click native context menu and inline `•••` card controls (**Mute pop-up
  alerts**, **Tuck when idle**, **Tuck to top edge**, **Start with Windows**,
  **OpenCode bridge plugin** install/update/remove, and **Quit**), plus live
  first-run plugin/spool diagnostics.
- Per-user NSIS installer (`AgentWorkReceipt-Setup.exe`), one-command source
  setup (`setup.cmd` / `scripts/setup.ps1`) with AI-agent unattended mode, and
  safe plugin helper (`tools/awr-opencode.ps1`).
- Windows CI verification (`.github/workflows/ci.yml`) and tagged release
  packaging with `SHA256SUMS.txt` (`.github/workflows/release.yml`).
