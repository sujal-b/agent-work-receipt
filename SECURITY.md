# Security Policy

Agent Work Receipt is a local-only Windows application that observes OpenCode
sessions. We take the privacy of local coding data and the integrity of the
receipt record seriously.

## Reporting a vulnerability

Please **do not** open a public issue for a security or privacy problem.
Report it privately through the repository's **GitHub Security Advisories**
(**Security → Report a vulnerability**). Include:

- A description of the issue and its impact.
- Steps to reproduce (OpenCode version, Windows version, WebView2 version).
- Affected version/commit and component (`awr-notch`, `awr-daemon`,
  `awr-bridge.js`, installer, or TypeScript packages).
- Any suggested fix.

You should receive an acknowledgement within a few days. Please give us a
reasonable window to ship a fix before public disclosure. Good-faith research
that follows this policy will not be pursued or reported.

## Supported versions

| Version | Supported |
|---|---|
| 0.1.x (pre-1.0) | Yes — latest `main` and tagged releases |

## Security and privacy model

### Data boundary

- **Local only.** There is no cloud service, telemetry, analytics, update
  checker, or network listener. IPC uses a Windows named pipe
  (`\\.\pipe\agent-work-receipt` by default) created with
  `PIPE_REJECT_REMOTE_CLIENTS` and a DACL restricted to the current user.
- **Read-only observation.** The daemon reads `opencode.db` read-only, runs
  read-only `git diff` corroboration, and tails the local spool. Neither the
  app nor its IPC exposes generic execute, read-file, or approval methods.
  The notch never approves permissions, submits forms, or modifies OpenCode
  configuration or data.
- **Local data written:**
  - `%LOCALAPPDATA%\AgentWorkReceipt\journal.sqlite` (+ WAL/SHM) — receipt
    journal.
  - `%LOCALAPPDATA%\AgentWorkReceipt\opencode-spool.jsonl` — redacted bridge
    spool (rotated at 16 MiB).
  - `%USERPROFILE%\.config\opencode\plugins\awr-bridge.js` — only when the
    user chooses to install the plugin (installer component or
    `install-opencode-plugin.cmd`).
  - `webview2-profile\` beside an installed executable — persistent WebView2
    profile created on first expansion of the receipt card. Dev/test launches
    use a temporary profile.
- **Uninstall:** stops processes under the install directory, removes the
  installed plugin copy only if the installer recorded writing it *and* the
  file is still byte-identical to the bundled copy, removes the WebView2
  profile, and deletes known receipt data files inside the install directory.
  For the default install directory (`%LOCALAPPDATA%\AgentWorkReceipt`) this
  removes local receipt data. For a **custom** install directory, uninstall
  does not touch `%LOCALAPPDATA%\AgentWorkReceipt`; delete it manually if
  desired.

### Secret handling

- **Redaction before persistence.** The OpenCode bridge redacts credentials
  and secret patterns before appending to the spool. The daemon sanitizes and
  redacts again before writing to the journal. Covered patterns include
  private key blocks, bearer/basic tokens, common API key formats, URL
  credentials, and password/secret key-value pairs. Sensitive payload keys
  are stripped from fixture/storage paths.
- **Bounded storage.** Tool output tails, command strings, titles, diffs, and
  event payloads are capped before storage and rendering.
- **Redaction is best-effort.** It is a defense-in-depth control, not a
  guarantee that every conceivable secret format is caught. Do not rely on
  this tool as the only protection for secrets in prompts, tool output, or
  files; keep credentials out of agent context where possible.

### WebView2 hardening

When the expanded receipt card initializes WebView2, the shell:

- disables context menus, script dialogs, host objects, browser accelerator
  keys, zoom controls, status bar, built-in error pages, autofill/password
  autosave, pinch zoom, and swipe navigation;
- leaves DevTools disabled except in test mode with `AWR_SHELL_DEVTOOLS=1`;
- blocks navigation away from the local notch origin, blocks new windows and
  downloads, denies WebView2 permission requests, and filters subresource
  requests (only the notch origin and `data:` URIs);
- serves the page with a restrictive Content-Security-Policy
  (`default-src 'none'`, no connections, no external resources).

### Installer and binaries

- Per-user NSIS installer with `RequestExecutionLevel user`; no admin rights
  or machine-wide registry writes.
- **Code signing:** release builds are not Authenticode-signed by default.
  Verify a download against the SHA-256 printed by `node installer/build.mjs`
  or build from source before trusting an installer binary.

## Known limitations and out of scope

- A user who can run code as you (or an already-compromised OpenCode process
  or local account) can read your local data; this project is not a sandbox
  or an endpoint protection product.
- OpenCode plugin loading requires copying a file into your OpenCode config
  directory; that directory is user-managed and may be modified at any time.
- `--standalone`/`--server` OpenCode sessions are not visible in the shared
  OpenCode background service's SSE stream; live permission/form reply
  events are not yet covered by live capture (see
  `docs/engineering/opencode/OPENCODE_COMPATIBILITY.md`).
- The automated tests isolate test mode; production behavior on every DPI,
  multi-monitor, and screen-reader configuration has not been exhaustively
  validated.

## Dependency and vulnerability management

- `npm audit --audit-level=moderate` is part of the verification routine.
- Rust dependencies are pinned in the two `Cargo.lock` files and built with
  `--locked`.
- Third-party components and licenses are listed in
  [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
