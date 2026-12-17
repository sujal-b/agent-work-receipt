import { appendFileSync, mkdirSync, renameSync, rmSync, statSync } from "node:fs"
import { homedir } from "node:os"
import { dirname, join } from "node:path"

const boot = Date.now()
let seq = 0
let dirReadyFor = ""
let spoolBytes = -1
let writeFailures = 0

const MAX_META_ENTRIES = 512
const MAX_CALL_NAMES = 1024
const MAX_SPOOL_BYTES = 16 * 1024 * 1024
const REDACT_WHOLE_LIMIT = 64 * 1024
const REDACT_EDGE = 8192

const EVENTS_V2 = [
  "session.created",
  "session.forked",
  "session.renamed",
  "session.status",
  "session.idle",
  "session.inbox.enqueued",
  "session.execution.started",
  "session.execution.succeeded",
  "session.execution.failed",
  "session.execution.interrupted",
  "session.retry.scheduled",
  "session.compaction.started",
  "session.step.started",
  "session.tool.input.started",
  "session.tool.called",
  "session.tool.success",
  "session.tool.failed",
  "permission.asked",
  "permission.replied",
  "form.created",
  "form.replied",
  "form.cancelled",
  "session.text.ended",
  "session.usage.updated",
]

const cut = (s, n) => (typeof s === "string" && s.length > n ? s.slice(0, n) : s)
const ends = (s, n) =>
  typeof s === "string" && s.length > n
    ? s.slice(0, n / 2) + "\n… (" + (s.length - n) + " characters cut) …\n" + s.slice(-n / 2)
    : s

const setBounded = (map, key, val, max) => {
  if (map.has(key)) map.delete(key)
  map.set(key, val)
  while (map.size > max) {
    const oldest = map.keys().next().value
    if (oldest === undefined) break
    map.delete(oldest)
  }
}

const logError = (message, err) => {
  try {
    const code =
      err && typeof err === "object" && "code" in err && err.code != null
        ? " (" + String(err.code) + ")"
        : ""
    console.error("[awr-bridge] " + message + code)
  } catch {
    // Logging must never break the host application.
  }
}

const redactBounded = (s) =>
  s
    .replace(
      /-----BEGIN [A-Z0-9 ]{1,32}PRIVATE KEY-----[\s\S]{0,8192}?(?:-----END [A-Z0-9 ]{1,32}PRIVATE KEY-----|$)/g,
      "[REDACTED_PRIVATE_KEY]",
    )
    .replace(/-----BEGIN [A-Z0-9 ]{1,32}PRIVATE KEY-----[\s\S]{0,4096}/g, "[REDACTED_PRIVATE_KEY]")
    .replace(
      /\b(Authorization\s*[:=]\s*(?:Bearer|Basic|Token)\s+)[^\s"'`\\]{1,512}/gi,
      "$1[REDACTED]",
    )
    .replace(
      /\b(\\?["']?Authorization\\?["']?\s*[:=]\s*\\?["'](?:Bearer|Basic|Token)\s+)[^"'`\\\r\n]{1,512}/gi,
      "$1[REDACTED]",
    )
    .replace(/\b(Bearer\s+)[A-Za-z0-9._~+/=-]{8,512}/gi, "$1[REDACTED]")
    .replace(
      /([a-zA-Z][a-zA-Z0-9+.-]{0,16}:\/\/[^/\s:@"'`]{1,64}):([^@\s"'`]{1,256})@/g,
      "$1:[REDACTED]@",
    )
    .replace(
      /([?&](?:api_?key|token|access_token|refresh_token|id_token|secret|password|passwd|auth|authorization|sig|signature|key)=)[^&\s"'`#]{1,512}/gi,
      "$1[REDACTED]",
    )
    .replace(
      /((?:\\?["'])[A-Za-z0-9_.-]{0,40}(?:apiKey|api_key|token|secret|password|passwd|authHeader|authorization)(?:\\?["'])\s*:\s*\\?["'])[^"'\r\n]{1,512}?(\\?["'])/gi,
      "$1[REDACTED]$2",
    )
    .replace(
      /\b([A-Za-z0-9_]*(?:KEY|TOKEN|SECRET|PASSWORD|PASSWD|PWD|AUTH)[A-Za-z0-9_]{0,16}\s*[=:]\s*)("[^"\r\n]{1,512}"|'[^'\r\n]{1,512}')/gi,
      '$1"[REDACTED]"',
    )
    .replace(
      /\b([A-Za-z0-9_]*(?:KEY|TOKEN|SECRET|PASSWORD|PASSWD|PWD|AUTH)[A-Za-z0-9_]{0,16}\s*[=:]\s*)[^\s"'`;&|]{4,512}/gi,
      "$1[REDACTED]",
    )
    .replace(
      /\b(?:tf_sk_|sk-proj-|sk-ant-|sk-(?:live|test)_|sk-[A-Za-z0-9]|gh[pousr]_|github_pat_|glpat-|npm_[A-Za-z0-9]{8,}|pypi-|hf_[A-Za-z0-9]{8,}|AKIA|ASIA|AIza|xox[baprs]-|fasfas-)[A-Za-z0-9._-]{8,512}/g,
      "[REDACTED_KEY]",
    )
    .replace(/\beyJ[A-Za-z0-9_-]{4,}\.[A-Za-z0-9_-]{4,}\.[A-Za-z0-9_-]{4,}\b/g, "[REDACTED_JWT]")

// Redacts before bounding so a secret cannot straddle a truncation boundary.
// Large inputs are split into bounded head/tail windows that are redacted
// independently; callers only ever display bounded prefixes/suffixes of them.
const redactSecrets = (s) => {
  if (typeof s !== "string" || s.length === 0) return s
  if (s.length <= REDACT_WHOLE_LIMIT) return redactBounded(s)
  const head = redactBounded(s.slice(0, REDACT_EDGE))
  const tail = redactBounded(s.slice(-REDACT_EDGE))
  return head + "\n… (" + (s.length - REDACT_EDGE * 2) + " characters cut) …\n" + tail
}

const redactDeep = (value, depth = 0, seen = new WeakSet()) => {
  if (typeof value === "string") return redactSecrets(value)
  if (value === null || value === undefined) return value
  if (typeof value === "number" || typeof value === "boolean") return value
  if (typeof value === "bigint") return value.toString()
  if (typeof value !== "object") return String(value)
  if (depth > 8) return "[Truncated]"
  if (seen.has(value)) return "[Circular]"
  seen.add(value)
  try {
    if (Array.isArray(value)) {
      return value.slice(0, 256).map((item) => redactDeep(item, depth + 1, seen))
    }
    const out = {}
    for (const key of Object.keys(value).slice(0, 256)) {
      try {
        out[key] = redactDeep(value[key], depth + 1, seen)
      } catch {
        out[key] = "[Unserializable]"
      }
    }
    return out
  } finally {
    seen.delete(value)
  }
}

const locStr = (v) => {
  if (typeof v === "string") return v
  if (v && typeof v === "object") return v.directory || v.path || v.root || ""
  return ""
}

const normalizeTool = (name) => {
  const k = String(name || "").toLowerCase()
  if (k === "shell") return "bash"
  if (k === "web_fetch") return "webfetch"
  if (k === "web_search") return "websearch"
  if (k === "agent" || k === "subagent") return "task"
  return k || "tool"
}

const normalizeArgs = (args) => {
  if (!args || typeof args !== "object") return {}
  const out = { ...args }
  if (out.filePath == null) out.filePath = args.file_path ?? args.path ?? args.file
  if (out.command == null) out.command = args.cmd
  return out
}

const extractOutputTail = (raw) => {
  if (!raw || typeof raw !== "string") return null
  const lines = redactSecrets(raw)
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter(Boolean)
  if (lines.length === 0) return null
  return lines.slice(-3).map((l) => cut(l, 180))
}

const sanitizeTodos = (raw) => {
  if (!Array.isArray(raw)) return null
  const out = []
  for (const item of raw.slice(0, 16)) {
    const content =
      typeof item?.content === "string" ? cut(redactSecrets(item.content.trim()), 120) : ""
    if (!content) continue
    out.push({
      content,
      status: typeof item?.status === "string" ? item.status.trim() : "pending",
      priority: typeof item?.priority === "string" ? item.priority.trim() : null,
    })
  }
  return out.length > 0 ? out : null
}

const extractText = (res) => {
  if (!res) return ""
  if (typeof res === "string") return res
  if (typeof res.output === "string") return res.output
  if (typeof res.content === "string") return res.content
  if (typeof res.result?.output === "string") return res.result.output
  if (Array.isArray(res.content)) {
    return res.content
      .map((c) => (typeof c === "string" ? c : c?.text ?? ""))
      .filter(Boolean)
      .join("\n")
  }
  return ""
}

const modelLabel = (m) => {
  if (!m) return null
  if (typeof m === "string") return m || null
  if (typeof m === "object") {
    const id = typeof m.id === "string" ? m.id : ""
    const prov = typeof m.providerID === "string" ? m.providerID : ""
    if (prov && id) return `${prov}/${id}`
    return id || null
  }
  return null
}

const renewalSeed = (p) => ({
  parentID: p.parentID ?? null,
  title: p.title || null,
  location: p.location || null,
  cwd: typeof p.cwd === "string" ? p.cwd : undefined,
  agent: p.agent || null,
  model: modelLabel(p.model),
})

const spoolPath = () => {
  const env = globalThis.process?.env || {}
  if (env.AWR_OPENCODE_SPOOL) return env.AWR_OPENCODE_SPOOL
  const platform = globalThis.process?.platform || "win32"
  const home = homedir()
  if (platform === "win32") {
    const base = env.LOCALAPPDATA || join(home, "AppData", "Local")
    return join(base, "AgentWorkReceipt", "opencode-spool.jsonl")
  }
  const base = env.XDG_DATA_HOME || join(home, ".local", "share")
  return join(base, "AgentWorkReceipt", "opencode-spool.jsonl")
}

const safeJson = (obj) => {
  try {
    return JSON.stringify(obj)
  } catch {
    return JSON.stringify({
      v: 1,
      boot,
      seq,
      at: Date.now(),
      type: typeof obj?.type === "string" ? obj.type : "error",
      sessionID: typeof obj?.sessionID === "string" ? obj.sessionID : null,
      serializationError: true,
    })
  }
}

const writeLine = (obj) => {
  try {
    const path = spoolPath()
    const directory = dirname(path)
    if (dirReadyFor !== directory) {
      mkdirSync(directory, { recursive: true, mode: 0o700 })
      dirReadyFor = directory
      spoolBytes = -1
    }
    seq += 1
    const payload = redactDeep({ v: 1, boot, seq, at: Date.now(), ...obj })
    const line = safeJson(payload) + "\n"
    const bytes = Buffer.byteLength(line, "utf8")
    if (spoolBytes < 0) {
      try {
        spoolBytes = statSync(path).size
      } catch {
        spoolBytes = 0
      }
    }
    if (spoolBytes > 0 && spoolBytes + bytes > MAX_SPOOL_BYTES) {
      const rotated = path + ".1"
      rmSync(rotated, { force: true })
      try {
        renameSync(path, rotated)
      } catch {
        // If another process rotated concurrently, append to the fresh file.
      }
      spoolBytes = 0
    }
    appendFileSync(path, line, { encoding: "utf8", mode: 0o600 })
    spoolBytes += bytes
  } catch (err) {
    spoolBytes = -1
    writeFailures += 1
    if (writeFailures <= 3 || writeFailures % 1000 === 0) {
      logError("spool write failed", err)
    }
  }
}

const createBridge = (ctx = {}) => {
  const meta = new Map()
  const callNames = new Map()
  const defaultCwd = locStr(ctx.location) || (typeof ctx.directory === "string" ? ctx.directory : "")
  let sessionLookupFailures = 0

  const ensure = async (sid, seed) => {
    let m = meta.get(sid)
    if (!m) {
      m = { parentID: null, title: null, cwd: defaultCwd, agent: null, model: null }
      setBounded(meta, sid, m, MAX_META_ENTRIES)
      try {
        const info = await ctx.session?.get?.({ sessionID: sid })
        if (info) {
          m.parentID = info.parentID || null
          m.title = info.title || null
          const c = locStr(info.location)
          if (c) m.cwd = c
          m.agent = info.agent || null
          m.model = modelLabel(info.model) || m.model
        }
      } catch (err) {
        sessionLookupFailures += 1
        if (sessionLookupFailures === 1) logError("session lookup failed", err)
      }
    }
    if (seed) {
      if (seed.parentID !== undefined) m.parentID = seed.parentID
      if (seed.title) m.title = seed.title
      const c = locStr(seed.location) || seed.cwd
      if (c) m.cwd = c
      if (seed.agent) m.agent = seed.agent
      if (seed.model) m.model = seed.model
    }
    return m
  }

  const emit = async (type, sid, extra) => {
    if (typeof sid !== "string" || sid.length === 0 || sid.length > 200) return
    const m = await ensure(sid)
    writeLine({
      type,
      sessionID: sid,
      parentID: m.parentID || null,
      title: m.title || null,
      cwd: m.cwd || "",
      agent: m.agent || null,
      model: m.model || null,
      ...(extra || {}),
    })
  }

  const toolBefore = async (t) => {
    const sid = t?.sessionID
    if (!sid) return
    const tool = normalizeTool(t.tool)
    const args = normalizeArgs(t.input || t.args || {})
    await emit("activity", sid, {
      via: "tool.before",
      tool,
      callID: t.id || t.callID || null,
      filePath: args.filePath || null,
      command: redactSecrets(args.command || null),
      toolTitle: cut(redactSecrets(args.description || args.filePath || tool), 160),
    })
  }

  const toolAfter = async (t) => {
    const sid = t?.sessionID
    if (!sid) return
    const tool = normalizeTool(t.tool)
    const args = normalizeArgs(t.input || t.args || {})
    const isError = t.status === "error" || Boolean(t.error)
    const rawError = t.error ? String(t.error?.message || t.error) : ""
    const metadata = t.result?.metadata || t.metadata || {}
    const rawExit = metadata.exit ?? metadata.exitCode
    const exit = tool === "bash" ? (rawExit ?? (isError ? 1 : 0)) : (rawExit ?? null)
    const outText = extractText(t.result) || rawError
    const safeOut = redactSecrets(outText)
    const todos = tool === "todowrite" ? sanitizeTodos(args.todos || metadata.todos) : null
    await emit("tool_after", sid, {
      tool,
      callID: t.id || t.callID || null,
      status: isError ? "error" : "completed",
      exit,
      filePath: args.filePath || null,
      command: redactSecrets(args.command || null),
      toolTitle: cut(redactSecrets(args.description || args.filePath || tool), 160),
      output: ends(safeOut, 2000),
      outputTail: extractOutputTail(outText),
      ...(todos ? { todos } : {}),
    })
  }

  const handleEvent = async (ev) => {
    const type = ev?.type
    const d = ev?.data || ev?.properties || {}
    const sid = d.sessionID || d.info?.id || d.form?.sessionID
    if (!type || typeof sid !== "string" || !sid) return
    if (type === "session.created" || type === "session.forked") {
      await ensure(sid, renewalSeed(d.info || d))
      await emit("created", sid, {})
    } else if (type === "session.updated") {
      const info = d.info || d
      const m = await ensure(sid, renewalSeed(info))
      if (info.title) {
        m.title = info.title
        await emit("renamed", sid, { title: info.title })
      }
    } else if (type === "session.renamed") {
      const m = await ensure(sid)
      if (d.title) m.title = d.title
      await emit("renamed", sid, { title: d.title || null })
    } else if (type === "session.status") {
      const st = d.status?.type || d.status || ""
      if (st === "busy" || st === "retry") await emit("activity", sid, { via: "session.status" })
      else if (st === "idle") await emit("idle", sid, { outcome: "succeeded" })
    } else if (type === "session.idle") {
      await emit("idle", sid, { outcome: d.outcome || "succeeded" })
    } else if (type === "session.inbox.enqueued") {
      if (d.item?.type === "user") {
        await emit("prompt", sid, {
          text: cut(redactSecrets(String(d.item?.payload?.text || "")), 2000),
        })
      }
    } else if (type === "session.execution.started") {
      await emit("activity", sid, { via: type })
    } else if (type === "session.step.started") {
      const ml = modelLabel(d.model)
      if (ml) await ensure(sid, { model: ml })
      await emit("activity", sid, { via: type })
    } else if (type === "session.retry.scheduled") {
      await emit("retrying", sid, { via: type, attempt: d.attempt || 1 })
    } else if (type === "session.compaction.started") {
      await emit("compacting", sid, { via: type })
    } else if (type === "session.tool.input.started") {
      if (d.id && d.name) setBounded(callNames, d.id, normalizeTool(d.name), MAX_CALL_NAMES)
    } else if (type === "session.tool.called") {
      const tool = callNames.get(d.id) || "tool"
      const inp = d.input && typeof d.input === "object" ? d.input : {}
      const rawDetail = inp.command || inp.cmd || inp.path || inp.filePath || inp.description || ""
      const todos = tool === "todowrite" ? sanitizeTodos(inp.todos) : null
      await emit("activity", sid, {
        via: "tool.called",
        tool,
        callID: d.id || null,
        filePath: inp.filePath || inp.file_path || inp.path || null,
        command: tool === "bash" ? cut(redactSecrets(String(inp.command || inp.cmd || "")), 200) : null,
        detail: cut(redactSecrets(String(rawDetail || "")), 200),
        ...(todos ? { todos } : {}),
      })
    } else if (type === "session.tool.success" || type === "session.tool.failed") {
      if (d.id) callNames.delete(d.id)
    } else if (type === "session.execution.succeeded") {
      await emit("idle", sid, { outcome: "succeeded" })
    } else if (type === "session.execution.interrupted") {
      await emit("idle", sid, { outcome: "interrupted" })
    } else if (type === "session.execution.failed") {
      const errText = d.error?.data?.message || d.error?.message || d.error?.name || ""
      await emit("failed", sid, { error: cut(redactSecrets(String(errText)), 500) })
    } else if (type === "permission.asked" || type === "permission.updated") {
      await emit("waiting", sid, {
        waitingKind: "permission",
        action: cut(redactSecrets(String(d.action || d.message || d.title || "permission")), 200),
      })
    } else if (type === "permission.replied") {
      await emit("activity", sid, { via: "permission.replied" })
    } else if (type === "question.asked") {
      await emit("waiting", sid, {
        waitingKind: "form",
        action: cut(redactSecrets(String(d.question || d.title || "question")), 200),
      })
    } else if (type === "form.created") {
      const f0 = Array.isArray(d.form?.fields) ? d.form.fields[0] : null
      const desc = f0?.description || f0?.title || d.form?.title || "Input required"
      await emit("waiting", sid, {
        waitingKind: "form",
        action: cut(redactSecrets(String(desc)), 200),
      })
    } else if (type === "question.replied" || type === "form.replied" || type === "form.cancelled") {
      await emit("activity", sid, { via: type })
    } else if (type === "session.text.ended") {
      const txt = cut(redactSecrets(String(d.text || d.content || "").trim()), 280)
      if (txt) await emit("text_end", sid, { agentSays: txt })
    } else if (type === "session.usage.updated") {
      const inp = Number(d.tokens?.input || d.inputTokens || 0)
      const out = Number(d.tokens?.output || d.outputTokens || 0)
      if (inp + out > 0) await emit("usage", sid, { contextTokens: inp + out })
    }
  }

  return { emit, toolBefore, toolAfter, handleEvent }
}

export default {
  id: "awr-bridge",
  async setup(ctx) {
    try {
      const bridge = createBridge(ctx || {})
      const controller = new AbortController()
      const cleanup = () => {
        try {
          controller.abort()
        } catch {
          // Abort must never break host cleanup.
        }
      }
      writeLine({ type: "boot" })
      let registered = 0
      try {
        await ctx?.tool?.hook?.("execute.before", bridge.toolBefore)
        registered += 1
      } catch (err) {
        logError("execute.before hook registration failed", err)
      }
      try {
        await ctx?.tool?.hook?.("execute.after", bridge.toolAfter)
        registered += 1
      } catch (err) {
        logError("execute.after hook registration failed", err)
      }
      try {
        const sub = await Promise.resolve(
          ctx?.event?.subscribe?.({ types: EVENTS_V2, signal: controller.signal }),
        )
        if (sub) {
          registered += 1
          void (async () => {
            try {
              for await (const ev of sub) {
                if (controller.signal.aborted) break
                try {
                  await bridge.handleEvent(ev)
                } catch (err) {
                  logError("event handling failed", err)
                }
              }
            } catch (err) {
              if (!controller.signal.aborted) logError("event subscription failed", err)
            }
          })()
        }
      } catch (err) {
        logError("event subscription registration failed", err)
      }
      if (registered > 0) globalThis.__awrBridgeBooted = true
      return cleanup
    } catch (err) {
      logError("bridge setup failed", err)
      return undefined
    }
  },
}

// Compatibility export for older OpenCode plugin loaders that invoke a named
// plugin function returning hook handlers instead of calling setup().
export const AwrBridgePlugin = async (ctx = {}) => {
  const bridge = createBridge({
    location: ctx.location || ctx.directory || ctx.worktree,
    session: ctx.session,
  })
  return {
    "chat.message": async (input) => {
      const sid = input?.sessionID
      if (sid) await bridge.emit("prompt", sid, {})
    },
    "tool.execute.before": async (input) => {
      await bridge.toolBefore({
        sessionID: input?.sessionID,
        tool: input?.tool,
        id: input?.callID,
        input: input?.args || {},
      })
    },
    "tool.execute.after": async (input, output) => {
      await bridge.toolAfter({
        sessionID: input?.sessionID,
        tool: input?.tool,
        id: input?.callID,
        input: output?.args || input?.args || {},
        status: output?.error ? "error" : "completed",
        error: output?.error,
        result: output,
      })
    },
    event: async ({ event }) => {
      await bridge.handleEvent(event)
    },
  }
}
