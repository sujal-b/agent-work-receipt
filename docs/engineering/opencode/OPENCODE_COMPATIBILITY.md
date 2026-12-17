# OpenCode Integration Compatibility

**Status:** Compatibility record for OpenCode CLI `2.5.1` (sanitized live capture) and `2.6.0`
(installed binary + `@opencode/plugin` `2.6.1` type definitions).
**Product boundary:** Read-only observation. The bridge never replies to permissions, submits
forms, or issues mutating HTTP requests. The daemon reads OpenCode's local data read-only.
**Platform:** Windows-first (Win32 Direct2D/DirectComposition notch in `apps/notch/src/native_notch.rs`);
the domain/adapter packages are platform-independent.
**TypeScript contract:** [opencode-v2.ts](../../../packages/contracts/src/opencode-v2.ts)
**Sanitized fixtures:** [fixtures/opencode/v2.5.1/](../../../fixtures/opencode/v2.5.1/)

---

## 1. Plugin API (v2.6.0 verified)

OpenCode V2 loads a default-exported plugin object with an `id` and `setup(ctx)`:

```js
export default {
  id: "awr-bridge",
  async setup(ctx) {
    // register hooks, subscribe to events, optionally return a cleanup function
    return () => controller.abort()
  },
}
```

`plugins/opencode/awr-bridge.js` implements this shape. It:

- registers `ctx.tool.hook("execute.before", fn)` and `ctx.tool.hook("execute.after", fn)`;
- subscribes with `ctx.event.subscribe({ types, signal })` using an `AbortController`;
- returns a cleanup function that aborts the subscription when the plugin unloads;
- retains the legacy V1 export `AwrBridgePlugin` for older loaders; V2 ignores it.

### Tool hook shapes (`@opencode/plugin` 2.6.1)

`execute.before` receives:

```ts
{
  tool: string
  sessionID: string
  id: string          // tool call ID
  input: unknown      // tool arguments
  // plus agent, messageID, codemode, optional info
}
```

`execute.after` receives the same base fields plus either:

```ts
{ status: "completed"; result: Tool.Result } // output?: unknown; content?: string | Content[]; metadata?: Record<string, unknown>
// or
{ status: "error"; error: Tool.Error }       // Error with .message (and optional metadata)
```

The bridge reads `event.tool`, `event.sessionID`, `event.id`, `event.input`, `event.status`,
`event.result`, `event.error`, and `result.metadata.exit` when present.

### Event subscription shapes

`ctx.event.subscribe({ types, signal })` returns an async iterable of events. Unknown type
names are filtered out by the server with a log entry; the bridge passes only valid V2 event
types. The subscribed set is:

`session.created`, `session.forked`, `session.renamed`, `session.status`, `session.idle`,
`session.inbox.enqueued`, `session.execution.started`, `session.execution.succeeded`,
`session.execution.failed`, `session.execution.interrupted`, `session.retry.scheduled`,
`session.compaction.started`, `session.step.started`, `session.tool.input.started`,
`session.tool.called`, `session.tool.success`, `session.tool.failed`, `permission.asked`,
`permission.replied`, `form.created`, `form.replied`, `form.cancelled`,
`session.text.ended`, `session.usage.updated`.

Event payload fields verified against the `2.6.1` schema (names stable since the `2.5.1`
capture):

| Event | Fields used by the bridge |
|---|---|
| `session.created` / `session.forked` | `data.info` (or `data`) with `sessionID`/`id`, `parentID`, `title`, `location.directory`, `agent`, `model.{id,providerID}` |
| `session.renamed` | `data.sessionID`, `data.title` |
| `session.status` | `data.sessionID`, `data.status.type` (`busy`, `retry`, `idle`) |
| `session.idle` | `data.sessionID` |
| `session.inbox.enqueued` | `data.sessionID`, `data.item.type === "user"`, `data.item.payload.text` |
| `session.execution.started` / `.succeeded` / `.interrupted` | `data.sessionID` |
| `session.execution.failed` | `data.sessionID`, `data.error.message` |
| `session.tool.input.started` | `data.sessionID`, `data.id`, `data.name` (only event carrying the tool name) |
| `session.tool.called` | `data.sessionID`, `data.id`, `data.input` (no tool name) |
| `session.tool.success` / `.failed` | `data.sessionID`, `data.id` |
| `permission.asked` | `data.sessionID`, `data.action`, `data.resources` |
| `permission.replied` | `data.sessionID` |
| `form.created` | `data.form.sessionID`, `data.form.title`, `data.form.fields[]` |
| `form.replied` / `form.cancelled` | `data.sessionID`, `data.id` |
| `session.text.ended` | `data.sessionID`, `data.text` / `data.content` |
| `session.usage.updated` | `data.sessionID`, token counts |

---

## 2. Live capture profile (`2.5.1`, retained fixtures)

| Surface | Observed behavior in `2.5.1` | Adapter / bridge requirement |
|---|---|---|
| Service bind & auth | `opencode service status` → `http://0.0.0.0:28894`; `opencode service get` → `{"remote":{},"remoteAccepted":true,"hostname":"0.0.0.0"}`. Direct unauthenticated HTTP to `http://127.0.0.1:28894/api/info` returns **HTTP 401**. `opencode api` authenticates transparently. | Connect only via loopback (`127.0.0.1:<port>`) or `opencode api` authenticated transport. Never assume unauthenticated localhost access. Warn in diagnostics when `hostname === "0.0.0.0"` or tunnel URLs are present. |
| Active sessions (`GET /api/session/active`) | Returns a **map keyed by `sessionID`** (`{"data":{}}` when idle; `{"data":{"ses_...":{"type":"running"}}}` when active), **never an array**. | Parse as `Record<string, { type: string }>`, never `Array.isArray(...)`. |
| Session listing (`GET /api/session`) | Cursor-paginated (`limit`, `cursor.previous`, `cursor.next`). Invalid `limit=0` or invalid cursor returns HTTP 400. Each `Session.Info` includes `id`, `projectID`, optional `parentID`, `agent`, `model: { id, providerID, variant }`, `outcome`, `time`, `title`, `location: { directory }`. | Reconcile from `GET /api/session` + `GET /api/session/active` on every connect/reconnect. |
| Diffs (`GET /api/session/{id}/diff`) | In a git repo: coalesced per-file unified diffs (`file`, `patch`, `additions`, `deletions`, `status`). In a non-git temp dir: `{"data":[]}` even after `edit` tool runs. | Treat the diff endpoint as authoritative when non-empty; fall back to observed `edit`/`write` tool-call file paths, labelled as tool-observed (not a snapshot diff), in non-git workspaces. |
| Messages (`GET /api/session/{id}/message`) | Returns `user`, `assistant`, `idle`, plus historical `model-switched`, `location-switched`, `compaction`, `system`, `synthetic`. Assistant `content[]` holds `reasoning`, `text`, and `tool` blocks (tool names e.g. `shell`, `read`, `edit`, `subagent`, `question`, `execute` — not `bash`/`task`). | Map `shell` → bash, `subagent` → delegate/task, `question` → form/question, `execute` → code-mode execution. Inspect `state.metadata.exit` on `shell` tools because non-zero exits still carry `state.status === "completed"`. |
| Permissions & forms (`GET /api/session/{id}/permission`, `/form`) | Both return HTTP 200 `{"data":[]}` when empty. Non-interactive `opencode run` auto-cancels `question` forms (`form.created` → `form.cancelled` + `session.tool.failed`). | Poll/reconcile both independently on connect/reconnect; never reply or mutate. |
| SSE stream (`GET /api/event`) | Emits `server.connected`, then JSON envelopes `{ id, created?, type, location?, metadata?, durable?: { aggregateID, seq, version }, data }`, plus SSE comment `: heartbeat` every ~15,000 ms (measured 15,006 ms / 14,995 ms). | Deduplicate by `id`; order durable session events by `(durable.aggregateID, durable.seq)` rather than arrival order. Treat `session.execution.started` / `.succeeded` / `.failed` as primary lifecycle signals. |

### Observed live vs. not yet captured live

Observed live on `/api/event` in `2.5.1`:

- **Transport & workspace:** `server.connected`, `: heartbeat` (~15 s), `project.updated`,
  `worktree.resolved`, `vcs.branch.updated`.
- **Session lifecycle:** `session.created` (includes `parentID`, `model`, `location`),
  `session.renamed`, `session.archived`, `session.inbox.enqueued`,
  `session.inbox.delivered`, `session.instructions.updated`, `session.execution.started`,
  `session.execution.succeeded`, `session.execution.failed`, `session.usage.updated`.
- **Step & stream:** `session.step.started` (includes `agent`, `model`,
  `assistantMessageID`), `session.step.first-token`, `session.step.streamed`,
  `session.step.ended` (`finish`, `tokens`, `cost`), `session.reasoning.started`,
  `session.reasoning.ended`, `session.text.started`, `session.text.delta`,
  `session.text.ended`.
- **Tool lifecycle:** `session.tool.input.started` (only event carrying tool `name`),
  `session.tool.input.ended`, `session.tool.called` (`input`, no `name`),
  `session.tool.progress`, `session.tool.success`, `session.tool.failed` (does not fail the
  execution unless the turn aborts), `shell.created`, `shell.exited` (no `sessionID`; join via
  `shell.created.info.id`), `experimental.job.updated`.
- **Forms:** `form.created` (`data.form`), `form.cancelled` (`data.id`, `data.sessionID`).

**Present in the `2.6.0` binary/schema, but not yet captured from a live interactive session**
(keep in the verification register until a live prompt is observed):

1. `permission.asked` / `permission.replied` with a live non-empty permission prompt.
2. `form.replied` and a live non-empty `GET /api/session/{id}/form` payload.
3. `session.execution.interrupted` (killing the `opencode run` client did not abort the
   server-side execution; a server-side abort or interrupt is required).
4. `session.retry.scheduled` and live `session.compaction.started` events.
5. Live `session.status` / `session.idle` transitions (types exist in `2.6.0`; the `2.5.1`
   capture observed `session.execution.*` instead).

---

## 3. Multi-session, sub-agent & standalone findings

1. **Concurrent sessions:** Two concurrent `opencode run` processes produced both sessions in
   `GET /api/session/active` and interleaved their events cleanly on `/api/event`.
2. **Sub-agent lifecycle:** The parent spawns a child via tool `subagent`; the parent's first
   execution can succeed while the child is still running. When the child completes, OpenCode
   enqueues a `subagent` inbox item into the parent and runs another execution. The domain/UI
   keeps the parent active (or shows child activity nested under it) while any descendant is
   active.
3. **Standalone visibility:** A `--standalone` session does **not** appear in the shared
   service's `/api/event` stream or `/api/session/active`, but it does appear in local history
   (`opencode.db`). The UI/docs must never claim machine-wide live coverage for
   `--standalone`/`--server` sessions.

---

## 4. Security & reliability notes

- **Secret exposure:** Real historical `execute` tool payloads contained literal API keys and
  bearer tokens. Redaction runs in the bridge before spooling and again in the daemon before
  journaling; handoff/receipt rendering reads only redacted stored data.
- **Mid-tool reconnect gap:** `session.tool.called`, `session.tool.progress`,
  `session.tool.success`, and `session.tool.failed` omit the tool name. A consumer joining
  mid-call reconciles names from `GET /api/session/{id}/message` or prior
  `session.tool.input.started` events.
- **Disconnect detection:** `/api/event` heartbeats every ~15 s. Transport error/EOF or missed
  heartbeats (~35–40 s) transition `ConnectionState` (`connected` → `reconnecting` →
  `disconnected`) without overwriting `Lifecycle` (for example, preserving `waiting`), followed
  by REST reconciliation on reconnect.
- **Spool hygiene:** Bridge output is bounded/truncated, redacted before bounding, rotated at
  16 MiB, and written with user-only file permissions where supported.
- **Fixtures:** `fixtures/opencode/v2.5.1/` uses sanitized synthetic values (`dev-host`,
  `C:\Users\dev\...`, example model `opencode/muse-ember-1.1-free`); no real credentials,
  prompts, or user paths are included.
