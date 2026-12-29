# Architecture

Agent Work Receipt is a **Windows-only, local-first** work-receipt companion for
[OpenCode](https://opencode.ai). It puts a quiet top-screen notch on the desktop, shows what
your OpenCode sessions are doing (including waiting prompts, file changes, and observed check
runs), and keeps every receipt on your machine.

The product surface is the top-screen notch only ([Decision 0006](decisions/0006-notch-only-surface.md)).
There is no browser UI, windowed inbox, cloud service, telemetry, or network listener.

## Runtime components

| Component | Path | Responsibility |
|---|---|---|
| Notch shell | `apps/notch/` | Win32 borderless top-center overlay. The collapsed strip is drawn natively with Direct2D / DirectWrite / DirectComposition (`src/native_notch.rs`). On demand the shell expands into a WebView2 card (`notch.html`, `shim.js`) showing the receipt. A single-instance guard prevents duplicate strips. The shell auto-spawns `awr-daemon.exe` as a child job object. |
| Rust daemon | `apps/daemon/` | Local observer and IPC server. Owns the SQLite journal, tails the OpenCode spool, reads OpenCode's local database read-only, corroborates workspace changes with read-only `git diff`, and serves JSON-lines requests on a named pipe. |
| OpenCode bridge | `plugins/opencode/awr-bridge.js` | OpenCode V2 plugin (`export default { id: "awr-bridge", setup(ctx) }`). Hooks `execute.before` / `execute.after`, subscribes to the event stream, redacts secrets, and appends bounded JSON lines to the local spool. A legacy V1 plugin function is exported for older loaders. |
| TypeScript packages | `packages/` | Shared contracts (`contracts`), pure receipt projection/domain logic (`domain`), OpenCode REST/SSE adapter (`opencode-adapter`), and reference SQLite storage (`storage`). |
| Installer | `installer/` | Per-user NSIS installer (no admin rights) that packages the notch, daemon, WebView2 loader, bridge payload, and an optional plugin-install helper. |

## Data flow

```text
OpenCode session
  ├─ tools: execute.before / execute.after hooks ──┐
  └─ events: session/tool/permission/form stream ──┤
                                                    ▼
                         plugins/opencode/awr-bridge.js
                         (redact → bound → spool file)
                                                    │
                                                    ▼
                 %LOCALAPPDATA%\AgentWorkReceipt\opencode-spool.jsonl
                                                    │
  OpenCode local DB (read-only) ────────────────────┤
  workspace git diff (read-only) ───────────────────┤
                                                    ▼
                                     apps/daemon (awr-daemon.exe)
                         SQLite journal (WAL) + named-pipe JSON-lines IPC
                                                    │
                                                    ▼
                                 apps/notch (awr-notch.exe)
                    native strip (Direct2D) + lazy WebView2 receipt card
```

All observation is **read-only**. The notch can open the OpenCode UI; it never approves
permissions, answers forms, edits OpenCode configuration, or writes to OpenCode data.

## Truthfulness and copy

- The UI never claims a check is "Verified" or that a task is "Task completed" from observed
  output alone. Check states are phrased conservatively: `Observed pass`, `Observed failure`,
  `Agent-claimed pass`, `Agent-claimed failure`, `Stale`, `No check observed`, `Unclear`.
- A check becomes `Stale` when a workspace edit is observed after the check started.
- Commands that do not match a recognized check runner at the leading executable/argument tokens,
  contain newlines or shell control operators (`|`, `&`, `;`, `` ` ``, `$(`), or mask failure
  (`|| true`, `|| :`, `; true`, `; exit 0`, `&& true`, etc.), never produce `Observed pass` or
  `"Running tests"` activity labels.
- Shell tool completions without an explicit integer exit code emit `null` (never a synthesized
  `0` or `1`) and produce no check result; in the TypeScript reducer, they clear only a matching
  running check while keeping the activity and earlier independent checks intact.
- Lifecycle, connection state, and evidence are separate state machines. Losing the daemon or
  event stream never fabricates completion or overwrites a known `Needs approval` /
  `Input required` waiting state.
- Child sessions (`parentID`) keep the parent active or waiting while a child is running.
- On a transient journal write failure during spool ingestion, SQLite insert batches roll back without invalidating caches, the spool cursor stays immediately before the failed line (keeping rotated tails ahead of the replacement file), and session-start/title/workspace/metadata updates wait until a later watcher poll succeeds. Permanent validation rejections count errors without pinning the cursor.
- On a transient journal write failure during OpenCode database ingestion (either `session_v2` or legacy `session`), the failed row's cursor and that database's file stamp are not updated, and failed already-selected cold-start IDs are retained per database for retry on the next poll even when `journal.is_cold_empty()` becomes false or the source database timestamp is unchanged. Pending cold-start IDs clear after success, dismissal, source deletion, or spool takeover.
- Git corroboration (`git_delta`) intersects detected repository changes with each session's own previously observed non-Git edit paths and emits the matched original session path spelling. Receipt projection keeps `git_delta` out of `changed_paths` and applies its freshness timestamp only when a delta path matches earlier independent evidence.
- When `git status` yields more than 200 distinct valid paths, the snapshot stays capped at 200 paths and marks truncation explicitly (propagated to nonempty scoped sessions with unresolved paths, and surfaced in both handoff and resume exports even when zero files matched).
- OpenCode `--standalone` sessions do not appear on the shared background service's SSE stream;
  they appear only in local history/database reads. The UI does not claim otherwise.

## Storage and data locations

Default per-user data directory: `%LOCALAPPDATA%\AgentWorkReceipt\`

- `journal.sqlite` (+ `-wal`, `-shm`) — durable receipt journal written by the daemon.
- `opencode-spool.jsonl` — redacted bridge spool; rotated to `opencode-spool.jsonl.1` when it
  reaches 16 MiB.
- `webview2-profile/` — persistent WebView2 browser state created beside the installed
  executable the first time the expanded card is opened (only when running an installed copy).
  Dev/test launches use a temporary profile.

The OpenCode bridge writes under `%USERPROFILE%\.config\opencode\plugins\awr-bridge.js` only
when the user explicitly copies it there (installer option or **Install OpenCode Plugin**
helper). OpenCode loads the plugin from that location.

### Environment overrides

| Variable | Used by | Effect |
|---|---|---|
| `AWR_RUST_JOURNAL` | daemon | Journal path (default `%LOCALAPPDATA%\AgentWorkReceipt\journal.sqlite`). |
| `AWR_RUST_JOURNAL_BACKEND` | daemon | `sqlite` or `jsonl`; inferred from the path extension when unset (`.sqlite`/`.db` → SQLite, otherwise JSONL). SQLite is enabled by default in release builds. |
| `AWR_RUST_PIPE_NAME` | daemon, shell | Named-pipe name (default `\\.\pipe\agent-work-receipt`). |
| `AWR_OPENCODE_SPOOL` | daemon, bridge | Spool path; `off` disables spool ingestion in the daemon. |
| `AWR_SHELL_LOG` | notch shell | Write diagnostic logs to this file. Without it the shell logs only to stdout/stderr and does not create log files. |
| `WEBVIEW2_USER_DATA_FOLDER` | notch shell | Explicit WebView2 user-data directory; overrides the default profile location. |
| `AWR_SHELL_TEST` | notch shell / tests | Enables isolated test-mode behavior (temp profile, `AWR_DAEMON_EXE` override, test logging paths). Not for normal use. |

## Security and privacy boundaries

- **Redaction before persistence.** The bridge redacts secrets before spooling; the daemon
  sanitizes and redacts again before journaling. Private keys, bearer/basic tokens, common API
  key formats, URL credentials, and password/secret key-value patterns are replaced with
  `[REDACTED…]` markers. Output tails, command strings, and titles are bounded.
- **No network exposure.** IPC uses a Windows named pipe, with a DACL restricted to the current
  user, rather than a TCP port. There is no generic execute/read-file/approve IPC method.
- **No elevation.** Installer and app run per user; no admin rights or machine-wide registry
  writes.
- **Uninstall data safety.** The uninstaller stops processes under the install directory,
  removes the installed OpenCode plugin copy only if the installer recorded placing it *and*
  the file is still byte-identical to the bundled copy, removes the persistent WebView2
  profile, and deletes known receipt data files inside the install directory (the default
  install directory is `%LOCALAPPDATA%\AgentWorkReceipt`, so default installs clean up local
  receipt data). If you installed to a custom directory, uninstall does not touch receipt data
  under `%LOCALAPPDATA%\AgentWorkReceipt`. See [SECURITY.md](../SECURITY.md) for the full model.

## OpenCode compatibility

The bridge targets the OpenCode V2 plugin API (verified against OpenCode CLI `2.6.0` and
`@opencode/plugin` `2.6.1` type definitions) while keeping a legacy V1 export. Event and REST
contract details, sanitized capture fixtures (`fixtures/opencode/v2.5.1/`), and known
unverified paths (such as live interactive permission and form replies) are documented in
[OpenCode compatibility](engineering/opencode/OPENCODE_COMPATIBILITY.md).

## Repository layout

| Path | Contents |
|---|---|
| `apps/daemon/` | Rust daemon (`src/main.rs`, `adapters.rs`, `watcher.rs`), Cargo manifest, and spool smoke test |
| `apps/notch/` | Rust notch shell (`src/main.rs`, `src/native_notch.rs`), `notch.html`, `shim.js`, smoke/measurement harnesses |
| `plugins/opencode/` | OpenCode bridge plugin (`awr-bridge.js`) |
| `packages/` | `contracts`, `domain`, `opencode-adapter`, `storage` (TypeScript, Node 24 type-stripping) |
| `fixtures/opencode/v2.5.1/` | Sanitized REST and SSE capture fixtures |
| `tests/security/` | Bridge redaction/burst/lifecycle and daemon stress tests |
| `installer/` | NSIS script, installer build script, end-to-end installer smoke test |
| `scripts/` | Release build orchestrator (`build.mjs`) and one-command source setup (`setup.ps1`) |
| `tools/` | OpenCode bridge plugin lifecycle helper (`awr-opencode.ps1`) |
| `docs/` | Architecture, installer, OpenCode compatibility, notch design/quality docs, ADR |
