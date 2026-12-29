import { appendFile, mkdir, open, rename, stat, unlink } from "node:fs/promises"
import { homedir } from "node:os"
import { dirname, join } from "node:path"

const boot = Date.now()
let seq = 0
let dirReadyFor = ""
let lastSpoolPath = ""
let spoolBytes = -1
let lastStatAt = 0
let writesSinceStat = 0
let rotateBackoffUntil = 0
let writeFailures = 0
let flushChain = Promise.resolve()
const pendingWrites = []
let pendingBytes = 0
let flushScheduled = false
let capacityBarrier = null
let waitingHooks = 0
let waitingHookBytes = 0

const MAX_META_ENTRIES = 512
const MAX_CALL_NAMES = 1024
const MAX_SPOOL_BYTES = 16 * 1024 * 1024
const MAX_PENDING_LINES = 2048
const MAX_PENDING_BYTES = 4 * 1024 * 1024
const STAT_CHECK_WRITES = 64
const STAT_CHECK_INTERVAL_MS = 5000
const ROTATE_LOCK_STALE_MS = 30_000
const ROTATE_BACKOFF_MS = 5000
const REDACT_WHOLE_LIMIT = 64 * 1024
const REDACT_EDGE = 8192

const SAFE_TOKEN_COUNTER_KEYS = new Set([
  "tokencount",
  "tokenlimit",
  "tokenbudget",
  "inputtoken",
  "inputtokens",
  "outputtoken",
  "outputtokens",
  "totaltoken",
  "totaltokens",
  "prompttoken",
  "prompttokens",
  "completiontoken",
  "completiontokens",
  "contexttoken",
  "contexttokens",
  "maxtoken",
  "maxtokens",
  "cachedtoken",
  "cachedtokens",
  "reasoningtoken",
  "reasoningtokens",
])

const SENSITIVE_KEY_WORDS = new Set([
  "token",
  "tokens",
  "secret",
  "secrets",
  "password",
  "passwords",
  "passwd",
  "pwd",
  "passphrase",
  "passphrases",
  "credential",
  "credentials",
  "cookie",
  "cookies",
  "authorization",
  "auth",
])

const SENSITIVE_KEY_PREFIXES = new Set([
  "api",
  "access",
  "private",
  "secret",
  "signing",
  "client",
])

const CONCAT_SENSITIVE_KEY_RE =
  /^(?:[a-z0-9]{0,24})?(?:api|access|private|secret|signing|client|auth|refresh|session|bearer|id)(?:key|secret|token|header|cookie)$/

const TOKEN_SUFFIX_KEY_RE = /^(?:[a-z0-9]{0,24})?tokens?$/

const splitKeyWords = (key) => {
  const raw = String(key)
  const words = []
  let cur = ""
  let prevWasLower = false
  for (let i = 0; i < raw.length; i++) {
    const c = raw.charCodeAt(i)
    if ((c >= 48 && c <= 57) || (c >= 65 && c <= 90) || (c >= 97 && c <= 122)) {
      const isUpper = c >= 65 && c <= 90
      const isLower = c >= 97 && c <= 122
      if (isUpper && prevWasLower && cur.length > 0) {
        words.push(cur.toLowerCase())
        cur = ""
      }
      cur += raw[i]
      prevWasLower = isLower
    } else {
      if (cur.length > 0) {
        words.push(cur.toLowerCase())
        cur = ""
      }
      prevWasLower = false
    }
  }
  if (cur.length > 0) words.push(cur.toLowerCase())
  return words
}

// Classifies a key as "counter" (numeric token telemetry), "token" (ambiguous
// bare token/tokens), "sensitive", or "safe" without substring matches.
const classifyKey = (key) => {
  const words = splitKeyWords(key)
  if (words.length === 0) return "safe"
  const norm = words.join("")
  if (SAFE_TOKEN_COUNTER_KEYS.has(norm)) return "counter"
  if (norm === "token" || norm === "tokens") return "token"
  if (CONCAT_SENSITIVE_KEY_RE.test(norm)) return "sensitive"
  if (TOKEN_SUFFIX_KEY_RE.test(norm)) return "token"
  for (let i = 0; i < words.length; i++) {
    const w = words[i]
    if (SENSITIVE_KEY_WORDS.has(w)) return "sensitive"
    if (
      SENSITIVE_KEY_PREFIXES.has(w) &&
      i + 1 < words.length &&
      (words[i + 1] === "key" || words[i + 1] === "secret" || words[i + 1] === "token")
    ) {
      return "sensitive"
    }
  }
  return "safe"
}

const isFiniteNumber = (v) => typeof v === "number" && Number.isFinite(v)

const isNumericString = (v) => typeof v === "string" && /^\d{1,32}(?:\.\d+)?$/.test(v)

const isNumericUsage = (v, depth = 0, allowNumericString = false) => {
  if (isFiniteNumber(v)) return true
  if (allowNumericString && isNumericString(v)) return true
  if (depth > 2 || v === null || typeof v !== "object" || Array.isArray(v)) return false
  if (Object.prototype.toString.call(v) !== "[object Object]") return false
  let keys
  try {
    keys = Object.keys(v)
  } catch {
    return false
  }
  if (keys.length > 64) return false
  for (const k of keys) {
    try {
      const desc = Object.getOwnPropertyDescriptor(v, k)
      if (!desc || !("value" in desc)) return false
      if (!isNumericUsage(desc.value, depth + 1, allowNumericString)) return false
    } catch {
      return false
    }
  }
  return true
}

const isKeyCharCode = (c) =>
  (c >= 48 && c <= 57) ||
  (c >= 65 && c <= 90) ||
  (c >= 97 && c <= 122) ||
  c === 95 ||
  c === 45 ||
  c === 46

const isWhitespaceCode = (c) => c === 32 || c === 9 || c === 10 || c === 13 || c === 12

const isValueTerminatorCode = (c) =>
  c <= 32 || c === 44 || c === 125 || c === 93 || c === 59 || c === 38 || c === 124

const quoteEscapeConfig = (backslashesBeforeOpen) => {
  if (backslashesBeforeOpen <= 0) return { unit: 2, need: 0 }
  if (backslashesBeforeOpen === 1) return { unit: 4, need: 1 }
  if (backslashesBeforeOpen === 2) return { unit: 4, need: 2 }
  if (backslashesBeforeOpen === 3) return { unit: 8, need: 3 }
  return { unit: 2, need: backslashesBeforeOpen % 2 }
}

// Finds the closing quote for 0/1/2 levels of JSON quote escaping by counting
// the backslash run before each candidate quote. Content may be any length or
// unterminated (returns len).
const findQuotedClose = (s, contentStart, quoteCode, backslashesBeforeOpen, len, budget) => {
  const cfg = quoteEscapeConfig(backslashesBeforeOpen)
  let k = contentStart
  while (k < len) {
    if (budget) {
      budget.left -= 1
      if (budget.left < 0) return -1
    }
    if (s.charCodeAt(k) === quoteCode) {
      let run = 0
      let p = k - 1
      while (p >= contentStart && s.charCodeAt(p) === 92) {
        run += 1
        p -= 1
      }
      if (run % cfg.unit === cfg.need) return k
    }
    k += 1
  }
  return len
}

// Returns the index after a balanced {...}/[...] container, or -1 when it is
// unterminated or the shared step budget is exhausted so callers can fall back
// to bounded unquoted scanning. The budget guarantees O(n) worst-case work.
const findContainerEnd = (s, start, len, budget) => {
  const stack = []
  let k = start
  while (k < len) {
    if (budget) {
      budget.left -= 1
      if (budget.left < 0) return -1
    }
    const c = s.charCodeAt(k)
    if (c === 34 || c === 39) {
      let b = 0
      let p = k - 1
      while (p >= start && s.charCodeAt(p) === 92) {
        b += 1
        p -= 1
      }
      const close = findQuotedClose(s, k + 1, c, b, len, budget)
      if (close < 0 || close >= len) return -1
      k = close + 1
      continue
    }
    if (c === 123) stack.push(125)
    else if (c === 91) stack.push(93)
    else if (c === 125 || c === 93) {
      if (stack.length > 0 && stack[stack.length - 1] === c) {
        stack.pop()
        if (stack.length === 0) return k + 1
      }
    }
    k += 1
  }
  return -1
}

const redactStructuredText = (s) => {
  const len = s.length
  if (len < 4) return s
  if (s.indexOf(":") < 0 && s.indexOf("=") < 0) return s
  const edits = []
  const budget = { left: len * 2 }
  let i = 0
  while (i < len) {
    const c = s.charCodeAt(i)
    if (c !== 58 && c !== 61) {
      i += 1
      continue
    }
    let j = i - 1
    while (j >= 0 && isWhitespaceCode(s.charCodeAt(j))) j -= 1
    if (j < 0) {
      i += 1
      continue
    }
    let keyStart = -1
    let keyEnd = -1
    const endCh = s.charCodeAt(j)
    if (endCh === 34 || endCh === 39) {
      const min = Math.max(0, j - 256)
      let k = j - 1
      let found = -1
      while (k >= min) {
        const ck = s.charCodeAt(k)
        if (ck === endCh) {
          found = k
          break
        }
        if (ck === 10 || ck === 13) break
        k -= 1
      }
      if (found < 0) {
        i += 1
        continue
      }
      keyStart = found + 1
      keyEnd = j
    } else if (isKeyCharCode(endCh)) {
      const min = Math.max(0, j - 256)
      let k = j
      while (k >= min && isKeyCharCode(s.charCodeAt(k))) k -= 1
      keyStart = k + 1
      keyEnd = j + 1
    } else {
      i += 1
      continue
    }
    if (keyEnd - keyStart <= 0 || keyEnd - keyStart > 256) {
      i += 1
      continue
    }
    const keyText = s.slice(keyStart, keyEnd)
    const cls = classifyKey(keyText)
    if (cls === "safe" || cls === "counter") {
      i += 1
      continue
    }
    let vStart = i + 1
    while (vStart < len && isWhitespaceCode(s.charCodeAt(vStart))) vStart += 1
    if (vStart >= len) {
      i += 1
      continue
    }
    let b = 0
    while (vStart + b < len && s.charCodeAt(vStart + b) === 92) b += 1
    const afterB = vStart + b
    const qCode = afterB < len ? s.charCodeAt(afterB) : 0
    if (qCode === 34 || qCode === 39) {
      const contentStart = afterB + 1
      const close = findQuotedClose(s, contentStart, qCode, b, len)
      const contentEnd = close >= len ? len : Math.max(contentStart, close - b)
      if (contentEnd > contentStart) {
        edits.push({ start: contentStart, end: contentEnd, text: "[REDACTED]" })
      }
      i = close >= len ? len : close + 1
      continue
    }
    const vFirst = s.charCodeAt(vStart)
    if (vFirst === 91 && s.startsWith("[REDACTED]", vStart)) {
      const markerEnd = vStart + 10
      if (markerEnd >= len || isValueTerminatorCode(s.charCodeAt(markerEnd))) {
        i = markerEnd
        continue
      }
    }
    if (vFirst === 123 || vFirst === 91) {
      const containerEnd = findContainerEnd(s, vStart, len, budget)
      if (containerEnd > vStart) {
        if (cls === "token") {
          try {
            const parsed = JSON.parse(s.slice(vStart, containerEnd))
            if (isNumericUsage(parsed, 0, false)) {
              i = containerEnd
              continue
            }
          } catch {
            // Fall through to redaction for non-JSON containers.
          }
        }
        edits.push({ start: vStart, end: containerEnd, text: "[REDACTED]" })
        i = containerEnd
        continue
      }
      // Unterminated container or exhausted scan budget: redact the remainder
      // so nested content under a sensitive key cannot leak.
      edits.push({ start: vStart, end: len, text: "[REDACTED]" })
      i = len
      continue
    }
    const isCookieHeader = cls === "sensitive" && splitKeyWords(keyText).join("") === "cookie"
    let vEnd = vStart
    if (isCookieHeader) {
      while (vEnd < len) {
        const vc = s.charCodeAt(vEnd)
        if (vc === 10 || vc === 13) break
        vEnd += 1
      }
      while (vEnd > vStart && isWhitespaceCode(s.charCodeAt(vEnd - 1))) vEnd -= 1
    } else {
      while (vEnd < len && !isValueTerminatorCode(s.charCodeAt(vEnd))) vEnd += 1
    }
    if (vEnd > vStart) {
      const rawValue = s.slice(vStart, vEnd)
      if (!isCookieHeader) {
        if (rawValue === "null" || rawValue === "true" || rawValue === "false") {
          i = vEnd
          continue
        }
        if (cls === "token" && isNumericString(rawValue)) {
          i = vEnd
          continue
        }
      }
      const lowerValue = rawValue.toLowerCase()
      const isAuthScheme = lowerValue === "bearer" || lowerValue === "basic" || lowerValue === "token"
      if (isAuthScheme && cls !== "counter" && !isCookieHeader) {
        let next = vEnd
        while (next < len && (s.charCodeAt(next) === 32 || s.charCodeAt(next) === 9)) next += 1
        let credEnd = next
        while (credEnd < len && !isValueTerminatorCode(s.charCodeAt(credEnd))) credEnd += 1
        if (credEnd > next) vEnd = credEnd
      }
      edits.push({ start: vStart, end: vEnd, text: "[REDACTED]" })
      i = vEnd
      continue
    }
    i += 1
  }
  if (edits.length === 0) return s
  let out = ""
  let last = 0
  for (const edit of edits) {
    if (edit.start < last) continue
    out += s.slice(last, edit.start) + edit.text
    last = edit.end
  }
  out += s.slice(last)
  return out
}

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

const redactKeyValueFallback = (match, key, sep, value) => {
  const cls = classifyKey(key)
  if (cls === "safe" || cls === "counter") return match
  const quoted = value.charCodeAt(0) === 34 || value.charCodeAt(0) === 39
  if (!quoted) {
    if (value === "null" || value === "true" || value === "false") return match
    if (cls === "token" && isNumericString(value)) return match
  }
  return key + sep + (quoted ? '"[REDACTED]"' : "[REDACTED]")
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
      /\b([A-Za-z0-9_][A-Za-z0-9_.-]{0,63})(\s*[=:]\s*)("[^"\r\n]{1,512}"|'[^'\r\n]{1,512}')/g,
      redactKeyValueFallback,
    )
    .replace(
      /\b([A-Za-z0-9_][A-Za-z0-9_.-]{0,63})(\s*[=:]\s*)([^\s"'`;&|]{4,512})/g,
      redactKeyValueFallback,
    )
    .replace(
      /\b(?:tf_sk_|sk-proj-|sk-ant-|sk-(?:live|test)_|sk-[A-Za-z0-9]|gh[pousr]_|github_pat_|glpat-|npm_[A-Za-z0-9]{8,}|pypi-|hf_[A-Za-z0-9]{8,}|AKIA|ASIA|AIza|xox[baprs]-|fasfas-)[A-Za-z0-9._-]{8,512}/g,
      "[REDACTED_KEY]",
    )
    .replace(/\beyJ[A-Za-z0-9_-]{4,}\.[A-Za-z0-9_-]{4,}\.[A-Za-z0-9_-]{4,}\b/g, "[REDACTED_JWT]")

// Redacts before bounding so a secret cannot straddle a truncation boundary.
// The linear structured scanner runs over the whole string first; large inputs
// are then split into bounded head/tail windows that are regex-redacted
// independently. Callers only ever display bounded prefixes/suffixes.
const redactSecrets = (s) => {
  if (typeof s !== "string" || s.length === 0) return s
  const scanned = redactStructuredText(s)
  if (scanned.length <= REDACT_WHOLE_LIMIT) return redactBounded(scanned)
  const head = redactBounded(scanned.slice(0, REDACT_EDGE))
  const tail = redactBounded(scanned.slice(-REDACT_EDGE))
  return head + "\n… (" + (scanned.length - REDACT_EDGE * 2) + " characters cut) …\n" + tail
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
    const out = Object.create(null)
    for (const key of Object.keys(value).slice(0, 256)) {
      try {
        const cls = classifyKey(key)
        const desc = Object.getOwnPropertyDescriptor(value, key)
        if (!desc) continue
        if (!("value" in desc)) {
          out[key] = cls === "sensitive" || cls === "token" ? "[REDACTED]" : "[Accessor]"
          continue
        }
        const child = desc.value
        if (child === null || child === undefined) {
          out[key] = child
          continue
        }
        if (cls === "sensitive") {
          out[key] = "[REDACTED]"
          continue
        }
        if (cls === "counter") {
          out[key] = isNumericUsage(child, 0, true)
            ? redactDeep(child, depth + 1, seen)
            : "[REDACTED]"
          continue
        }
        if (cls === "token") {
          out[key] = isNumericUsage(child, 0, false)
            ? redactDeep(child, depth + 1, seen)
            : "[REDACTED]"
          continue
        }
        out[key] = redactDeep(child, depth + 1, seen)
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

const extractOutputTail = (redacted) => {
  if (!redacted || typeof redacted !== "string") return null
  const lines = redacted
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

const modelLabel = (m, depth = 0) => {
  if (!m || depth > 2) return null
  if (typeof m === "string") {
    const trimmed = m.trim()
    if (!trimmed) return null
    if (trimmed.startsWith("{")) {
      try {
        return modelLabel(JSON.parse(trimmed), depth + 1)
      } catch {
        return null
      }
    }
    return trimmed
  }
  if (typeof m === "object") {
    const idRaw = [m.id, m.modelID, m.model, m.name].find(
      (x) => typeof x === "string" && x.trim().length > 0,
    )
    if (!idRaw) return null
    const id = idRaw.trim()
    const provRaw = [m.providerID, m.provider].find(
      (x) => typeof x === "string" && x.trim().length > 0,
    )
    const prov = provRaw ? provRaw.trim() : ""
    if (prov && !id.toLowerCase().startsWith(prov.toLowerCase() + "/")) {
      return `${prov}/${id}`
    }
    return id
  }
  return null
}

// A clipped prefix can hide a trailing failure mask. Keep display text in
// detail and supply only complete command strings to the daemon classifier.
const completeCommand = (raw, limit) => {
  if (typeof raw !== "string" || !raw || raw.length > limit) return null
  const command = redactSecrets(raw)
  if (command !== raw && /[\r\n|&;`]|\$\(/.test(raw)) return null
  return command.length <= limit ? command : null
}

const extractToolDetail = (tool, args) => {
  if (!args || typeof args !== "object") return null
  const primary =
    tool === "bash"
      ? args.command || args.filePath || args.description
      : args.filePath ||
        args.command ||
        args.query ||
        args.url ||
        args.pattern ||
        args.description
  if (primary == null) return null
  const raw = safeText(primary).trim()
  if (!raw || raw.toLowerCase() === String(tool || "").toLowerCase()) return null
  return cut(redactSecrets(raw), 200)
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

const safeJson = (obj, sequence = seq) => {
  try {
    return JSON.stringify(obj)
  } catch {
    return JSON.stringify({
      v: 1,
      boot,
      seq: sequence,
      at: Date.now(),
      type: typeof obj?.type === "string" ? obj.type : "error",
      sessionID: typeof obj?.sessionID === "string" ? obj.sessionID : null,
      serializationError: true,
    })
  }
}

const safeText = (value) => {
  if (value == null) return ""
  if (typeof value === "string") return value
  if (typeof value === "object") return safeJson(redactDeep(value))
  return String(value)
}

const sleepMs = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

const isBusyRenameErr = (err) => {
  const code = err && typeof err === "object" ? err.code : ""
  return code === "EBUSY" || code === "EPERM" || code === "EACCES"
}

const readSpoolSize = async (path) => {
  try {
    const info = await stat(path)
    return info.size
  } catch {
    return 0
  }
}

const tryRotateSpool = async (path, incomingBytes) => {
  const now = Date.now()
  if (now < rotateBackoffUntil) return false
  const rotated = path + ".1"
  const lockPath = path + ".rotlock"
  let lockHandle = null
  try {
    lockHandle = await open(lockPath, "wx", 0o600)
  } catch (err) {
    if (err && typeof err === "object" && err.code === "EEXIST") {
      try {
        const info = await stat(lockPath)
        if (Date.now() - info.mtimeMs > ROTATE_LOCK_STALE_MS) {
          await unlink(lockPath).catch(() => {})
        }
      } catch {
        // Lock disappeared concurrently.
      }
      spoolBytes = await readSpoolSize(path)
      lastStatAt = Date.now()
      writesSinceStat = 0
      return false
    }
    return false
  }
  try {
    // Re-stat under lock so we never rotate a freshly created file rotated by another process.
    const currentSize = await readSpoolSize(path)
    spoolBytes = currentSize
    lastStatAt = Date.now()
    writesSinceStat = 0
    if (currentSize <= 0 || currentSize + incomingBytes <= MAX_SPOOL_BYTES) {
      return false
    }
    // Never unlink `rotated` unconditionally while another process may be reading it.
    const delays = [0, 15, 30]
    for (let attempt = 0; attempt < delays.length; attempt++) {
      if (delays[attempt] > 0) await sleepMs(delays[attempt])
      try {
        await rename(path, rotated)
        spoolBytes = 0
        lastStatAt = Date.now()
        writesSinceStat = 0
        return true
      } catch (err) {
        if (err && typeof err === "object" && err.code === "ENOENT") {
          spoolBytes = 0
          lastStatAt = Date.now()
          writesSinceStat = 0
          return false
        }
        if (!isBusyRenameErr(err) || attempt === delays.length - 1) {
          if (isBusyRenameErr(err)) rotateBackoffUntil = Date.now() + ROTATE_BACKOFF_MS
          spoolBytes = await readSpoolSize(path)
          lastStatAt = Date.now()
          writesSinceStat = 0
          return false
        }
      }
    }
    return false
  } finally {
    await lockHandle.close().catch(() => {})
    await unlink(lockPath).catch(() => {})
  }
}

const flushPendingWrites = async () => {
  flushScheduled = false
  while (pendingWrites.length > 0) {
    const first = pendingWrites[0]
    const batchPath = first.path
    const batchDir = first.directory
    let batchCount = 1
    let batchBytes = first.bytes
    let chunk = first.line
    while (batchCount < pendingWrites.length && pendingWrites[batchCount].path === batchPath) {
      const next = pendingWrites[batchCount]
      chunk += next.line
      batchBytes += next.bytes
      batchCount += 1
    }
    pendingWrites.splice(0, batchCount)
    pendingBytes = Math.max(0, pendingBytes - batchBytes)
    try {
      if (dirReadyFor !== batchDir) {
        await mkdir(batchDir, { recursive: true, mode: 0o700 })
        dirReadyFor = batchDir
        spoolBytes = -1
        lastStatAt = 0
        writesSinceStat = 0
      }
      if (lastSpoolPath !== batchPath) {
        lastSpoolPath = batchPath
        spoolBytes = -1
        lastStatAt = 0
        writesSinceStat = 0
        rotateBackoffUntil = 0
      }
      const now = Date.now()
      if (
        spoolBytes < 0 ||
        writesSinceStat >= STAT_CHECK_WRITES ||
        now - lastStatAt >= STAT_CHECK_INTERVAL_MS
      ) {
        spoolBytes = await readSpoolSize(batchPath)
        lastStatAt = now
        writesSinceStat = 0
      }
      if (spoolBytes > 0 && spoolBytes + batchBytes > MAX_SPOOL_BYTES) {
        await tryRotateSpool(batchPath, batchBytes)
      }
      await appendFile(batchPath, chunk, { encoding: "utf8", mode: 0o600 })
      spoolBytes += batchBytes
      writesSinceStat += batchCount
    } catch (err) {
      spoolBytes = -1
      lastStatAt = 0
      writesSinceStat = 0
      writeFailures += 1
      if (writeFailures <= 3 || writeFailures % 1000 === 0) {
        logError("spool write failed", err)
      }
    }
  }
}

const writeLine = async (obj, targetPathOverride, subscription = false) => {
  try {
    const path = targetPathOverride || spoolPath()
    const directory = dirname(path)
    const payload = redactDeep({ v: 1, boot, seq: seq + 1, at: Date.now(), ...obj })
    const line = safeJson(payload, seq + 1) + "\n"
    const bytes = Buffer.byteLength(line, "utf8")
    if (bytes > MAX_PENDING_BYTES) throw new Error("spool line exceeds byte limit")
    // The iterator waits on at most one line. Hooks can arrive concurrently,
    // so bound their waiting records too, without evicting accepted lines.
    const full = () =>
      pendingWrites.length >= MAX_PENDING_LINES || pendingBytes + bytes > MAX_PENDING_BYTES
    const waitingHook = !subscription && (capacityBarrier || full())
    if (waitingHook) {
      if (waitingHooks >= MAX_PENDING_LINES || waitingHookBytes + bytes > MAX_PENDING_BYTES) {
        throw new Error("spool hook backlog full")
      }
      waitingHooks++
      waitingHookBytes += bytes
    }
    seq++
    // Join the same drain in arrival order, even for smaller lines that
    // could otherwise pass a waiting record. Recheck after each drain.
    try {
      while (capacityBarrier || full()) {
        const barrier = (capacityBarrier ||= flushChain)
        try {
          await barrier
        } finally {
          if (capacityBarrier === barrier) capacityBarrier = null
        }
      }
    } finally {
      if (waitingHook) {
        waitingHooks--
        waitingHookBytes -= bytes
      }
    }
    pendingWrites.push({ path, directory, line, bytes })
    pendingBytes += bytes
    if (!flushScheduled) {
      flushScheduled = true
      flushChain = flushChain.then(flushPendingWrites, flushPendingWrites)
    }
    if (!subscription) await flushChain
  } catch (err) {
    spoolBytes = -1
    writeFailures += 1
    if (writeFailures <= 3 || writeFailures % 1000 === 0) {
      logError("spool write failed", err)
    }
    return Promise.resolve()
  }
}

const createBridge = (ctx = {}, fixedSpoolPath = spoolPath()) => {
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

  const writeEvent = async (type, sid, extra, subscription = false) => {
    if (typeof sid !== "string" || sid.length === 0 || sid.length > 200) return
    const m = await ensure(sid)
    await writeLine(
      {
        type,
        sessionID: sid,
        parentID: m.parentID || null,
        title: m.title || null,
        cwd: m.cwd || "",
        agent: m.agent || null,
        model: m.model || null,
        ...(extra || {}),
      },
      fixedSpoolPath,
      subscription,
    )
  }

  const toolBefore = async (t) => {
    const sid = t?.sessionID
    if (!sid) return
    const tool = normalizeTool(t.tool)
    const args = normalizeArgs(t.input || t.args || {})
    await writeEvent("activity", sid, {
      via: "tool.before",
      tool,
      callID: t.id || t.callID || null,
      filePath: args.filePath || null,
      command: completeCommand(args.command, 2000),
      detail: extractToolDetail(tool, args),
      toolTitle: cut(redactSecrets(safeText(args.description || args.filePath || tool)), 160),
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
    const exit = Number.isInteger(metadata.exit)
      ? metadata.exit
      : Number.isInteger(metadata.exitCode)
        ? metadata.exitCode
        : null
    const outText = extractText(t.result) || rawError
    const safeOut = redactSecrets(outText)
    const todos = tool === "todowrite" ? sanitizeTodos(args.todos || metadata.todos) : null
    await writeEvent("tool_after", sid, {
      tool,
      callID: t.id || t.callID || null,
      status: isError ? "error" : "completed",
      exit,
      filePath: args.filePath || null,
      command: completeCommand(args.command, 2000),
      detail: extractToolDetail(tool, args),
      toolTitle: cut(redactSecrets(safeText(args.description || args.filePath || tool)), 160),
      output: ends(safeOut, 2000),
      outputTail: extractOutputTail(safeOut),
      ...(todos ? { todos } : {}),
    })
  }

  const handleEvent = async (ev, emit = writeEvent) => {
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
      const inp = normalizeArgs(d.input && typeof d.input === "object" ? d.input : {})
      const todos = tool === "todowrite" ? sanitizeTodos(inp.todos) : null
      await emit("activity", sid, {
        via: "tool.called",
        tool,
        callID: d.id || null,
        filePath: inp.filePath || null,
        command: tool === "bash" ? completeCommand(inp.command, 200) : null,
        detail: extractToolDetail(tool, inp),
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

  return { emit: writeEvent, toolBefore, toolAfter, handleEvent }
}

export default {
  id: "awr-bridge",
  async setup(ctx) {
    try {
      const fixedSpoolPath = spoolPath()
      const bridge = createBridge(ctx || {}, fixedSpoolPath)
      const controller = new AbortController()
      const cleanup = () => {
        try {
          controller.abort()
        } catch {
          // Abort must never break host cleanup.
        }
      }
      void writeLine({ type: "boot" }, fixedSpoolPath)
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
          const enqueue = (type, sid, extra) => bridge.emit(type, sid, extra, true)
          void (async () => {
            try {
              for await (const ev of sub) {
                if (controller.signal.aborted) break
                try {
                  await bridge.handleEvent(ev, enqueue)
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
  const fixedSpoolPath = spoolPath()
  const bridge = createBridge(
    {
      location: ctx.location || ctx.directory || ctx.worktree,
      session: ctx.session,
    },
    fixedSpoolPath,
  )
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
