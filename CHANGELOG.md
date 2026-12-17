# Changelog

All notable changes to **Agent Work Receipt — OpenCode Notch** are documented in
this file.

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
