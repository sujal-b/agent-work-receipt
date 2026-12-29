import { redactSensitiveText } from "./redact.ts";

export type OpenCodeLifecycle =
  | "idle"
  | "thinking"
  | "working"
  | "waiting"
  | "retrying"
  | "compacting"
  | "finished"
  | "interrupted"
  | "failed";

export type OpenCodeConnectionState = "connected" | "reconnecting" | "disconnected";

export type OpenCodeCheckState = "not_run" | "running" | "passed" | "failed" | "stale";

export type OpenCodeActivityKind =
  "read" | "edit" | "search" | "command" | "web" | "delegate" | "plan" | "form" | "other";

export interface OpenCodeModelIdentity {
  id: string;
  providerID: string;
  variant?: string;
}

export interface OpenCodeActivity {
  id: string;
  sessionID: string;
  messageID: string;
  partID: string;
  kind: OpenCodeActivityKind;
  label: string;
  detail?: string;
  status: "streaming" | "running" | "ok" | "failed";
  startedAt: number;
  endedAt?: number;
  lastAppliedSeq: number;
  check?: "test" | "lint" | "typecheck" | "build";
  exitCode?: number;
}

export interface OpenCodeWaitingRequest {
  kind: "permission" | "form";
  id: string;
  title: string;
  summary: string;
  createdAt: number;
  options?: string[];
}

export interface OpenCodeCheckExecution {
  id: string;
  runner: string;
  checkType: "test" | "lint" | "typecheck" | "build";
  editSeqAtStart: number;
  startedAt: number;
  endedAt?: number;
  exitCode?: number;
  status: "running" | "passed" | "failed" | "stale";
}

export interface OpenCodeSessionState {
  sessionID: string;
  parentID: string | null;
  title: string;
  folderName: string;
  directory: string;
  agent: string | null;
  model: OpenCodeModelIdentity | null;
  lifecycle: OpenCodeLifecycle;
  startedAt: number;
  lastEventAt: number;
  lastActivityAt: number;
  latestUserPrompt: string;
  finalAssistantText: string;
  failureSummary: string | null;
  retryAttempt: number;
  retryNextAt: number | null;
  editSeq: number;
  changedFiles: string[];
  activities: OpenCodeActivity[];
  waitingQueue: OpenCodeWaitingRequest[];
  checks: OpenCodeCheckExecution[];
  lastAppliedDurableSeq: number;
  seenEventIds: string[];
  unknownEventCount: number;
}

export interface OpenCodeStoreState {
  connection: OpenCodeConnectionState;
  serverVersion: string | null;
  pinnedSessionID: string | null;
  sessions: Record<string, OpenCodeSessionState>;
  diagnostics: string[];
}

export type OpenCodeDomainEvent =
  | {
      type: "connection.changed";
      connection: OpenCodeConnectionState;
      at: number;
      reason?: string;
    }
  | {
      type: "server.identified";
      version: string;
      at: number;
    }
  | {
      type: "session.upserted";
      eventId?: string;
      seq?: number;
      at: number;
      sessionID: string;
      parentID?: string | null;
      title?: string;
      directory?: string;
      agent?: string;
      model?: OpenCodeModelIdentity;
      lifecycle?: OpenCodeLifecycle;
    }
  | {
      type: "session.prompted";
      eventId?: string;
      seq?: number;
      at: number;
      sessionID: string;
      text: string;
    }
  | {
      type: "session.lifecycle";
      eventId?: string;
      seq?: number;
      at: number;
      sessionID: string;
      lifecycle: OpenCodeLifecycle;
      finalAssistantText?: string;
      failureSummary?: string;
      retryAttempt?: number;
      retryNextAt?: number | null;
    }
  | {
      type: "session.model_changed";
      eventId?: string;
      seq?: number;
      at: number;
      sessionID: string;
      model: OpenCodeModelIdentity;
    }
  | {
      type: "activity.upserted";
      eventId?: string;
      seq?: number;
      at: number;
      sessionID: string;
      messageID: string;
      partID: string;
      kind: OpenCodeActivityKind;
      label: string;
      detail?: string;
      status: "streaming" | "running" | "ok" | "failed";
      check?: "test" | "lint" | "typecheck" | "build";
      runner?: string;
      exitCode?: number;
      editedPath?: string;
    }
  | {
      type: "diff.reconciled";
      at: number;
      sessionID: string;
      paths: string[];
    }
  | {
      type: "waiting.asked";
      eventId?: string;
      seq?: number;
      at: number;
      sessionID: string;
      request: OpenCodeWaitingRequest;
    }
  | {
      type: "waiting.resolved";
      eventId?: string;
      seq?: number;
      at: number;
      sessionID: string;
      requestId: string;
    }
  | {
      type: "waiting.reconciled";
      at: number;
      sessionID: string;
      requests: OpenCodeWaitingRequest[];
    }
  | {
      type: "unknown.observed";
      eventId?: string;
      at: number;
      sessionID?: string;
      rawType: string;
    };

export interface OpenCodeViewModel {
  connection: OpenCodeConnectionState;
  serverVersion: string | null;
  primary: {
    sessionID: string;
    title: string;
    folderName: string;
    lifecycle: OpenCodeLifecycle;
    statusWord: string;
    stalled: boolean;
    stalledMinutes: number;
    modelLabel: string | null;
    latestPrompt: string;
    currentActivity: OpenCodeActivity | null;
    timeline: OpenCodeActivity[];
    waiting: OpenCodeWaitingRequest | null;
    waitingQueueLength: number;
    changedFiles: string[];
    checkState: OpenCodeCheckState;
    checkChipLabel: string;
    failureSummary: string | null;
    finalAssistantReported: string;
    activeChildCount: number;
  } | null;
  otherLiveCount: number;
  otherWaitingCount: number;
}

const MAX_ACTIVITIES = 200;
const MAX_SEEN_IDS = 2048;
const MAX_DIAGNOSTICS = 64;
const STALLED_THRESHOLD_MS = 60_000;

const LIFECYCLE_PRIORITY: Record<OpenCodeLifecycle, number> = {
  waiting: 9,
  failed: 8,
  retrying: 7,
  working: 6,
  thinking: 5,
  compacting: 4,
  finished: 3,
  interrupted: 2,
  idle: 1,
};

export function createInitialOpenCodeStore(): OpenCodeStoreState {
  return {
    connection: "disconnected",
    serverVersion: null,
    pinnedSessionID: null,
    sessions: {},
    diagnostics: [],
  };
}

export function isMaskedShellCommand(cmd: string): boolean {
  const lower = cmd.toLowerCase();
  return (
    lower.includes("|| true") ||
    lower.includes("||:") ||
    lower.includes("|| :") ||
    lower.includes("; true") ||
    lower.includes("; exit 0") ||
    lower.includes("&& true")
  );
}

export function classifyCheckCommand(
  cmd: string,
): { runner: string; checkType: "test" | "lint" | "typecheck" | "build" } | null {
  if (isMaskedShellCommand(cmd)) return null;
  if (/[\r\n|&;`]/.test(cmd) || cmd.includes("$(")) return null;
  const trimmed = cmd.trim();
  if (!trimmed) return null;
  const tokens = trimmed.split(/[ \t\f]+/).map((tok) => tok.toLowerCase());
  const patterns: Array<[readonly string[], string, "test" | "lint" | "typecheck" | "build"]> = [
    [["cargo", "nextest"], "cargo nextest", "test"],
    [["cargo", "test"], "cargo test", "test"],
    [["vitest"], "vitest", "test"],
    [["playwright"], "playwright", "test"],
    [["pytest"], "pytest", "test"],
    [["jest"], "jest", "test"],
    [["pnpm", "test"], "pnpm test", "test"],
    [["npm", "test"], "npm test", "test"],
    [["npm", "run", "test"], "npm test", "test"],
    [["yarn", "test"], "yarn test", "test"],
    [["go", "test"], "go test", "test"],
    [["bun", "test"], "bun test", "test"],
    [["tsc"], "tsc", "typecheck"],
    [["mypy"], "mypy", "typecheck"],
    [["pyright"], "pyright", "typecheck"],
    [["eslint"], "eslint", "lint"],
    [["ruff"], "ruff", "lint"],
    [["biome"], "biome", "lint"],
    [["npm", "run", "build"], "npm build", "build"],
    [["cargo", "build"], "cargo build", "build"],
  ];
  const startsWithTokens = (slice: readonly string[], prefix: readonly string[]): boolean =>
    slice.length >= prefix.length && prefix.every((tok, idx) => slice[idx] === tok);
  for (const [prefix, runner, checkType] of patterns) {
    if (startsWithTokens(tokens, prefix)) {
      return { runner, checkType };
    }
  }
  if (tokens[0] === "npx" && tokens.length >= 2) {
    const jsTool = tokens[1];
    switch (jsTool) {
      case "vitest":
        return { runner: "vitest", checkType: "test" };
      case "playwright":
        return { runner: "playwright", checkType: "test" };
      case "jest":
        return { runner: "jest", checkType: "test" };
      case "tsc":
        return { runner: "tsc", checkType: "typecheck" };
      case "eslint":
        return { runner: "eslint", checkType: "lint" };
      case "biome":
        return { runner: "biome", checkType: "lint" };
      default:
        return null;
    }
  }
  if ((tokens[0] === "python" || tokens[0] === "python3") && tokens[1] === "-m") {
    if (tokens[2] === "pytest" || tokens[2] === "unittest") {
      return { runner: tokens[2], checkType: "test" };
    }
  }
  return null;
}

function folderFromDirectory(dir: string | undefined): string {
  if (!dir) return "";
  const trimmed = dir.trim().replace(/[\\/]+$/, "");
  if (!trimmed) return "";
  const parts = trimmed.split(/[\\/]/);
  return parts[parts.length - 1] ?? "";
}

function ensureSession(
  sessions: Record<string, OpenCodeSessionState>,
  sessionID: string,
  at: number,
): OpenCodeSessionState {
  const existing = sessions[sessionID];
  if (existing) return existing;
  return {
    sessionID,
    parentID: null,
    title: "",
    folderName: "",
    directory: "",
    agent: null,
    model: null,
    lifecycle: "idle",
    startedAt: at,
    lastEventAt: at,
    lastActivityAt: at,
    latestUserPrompt: "",
    finalAssistantText: "",
    failureSummary: null,
    retryAttempt: 0,
    retryNextAt: null,
    editSeq: 0,
    changedFiles: [],
    activities: [],
    waitingQueue: [],
    checks: [],
    lastAppliedDurableSeq: -1,
    seenEventIds: [],
    unknownEventCount: 0,
  };
}

function recordSeen(
  session: OpenCodeSessionState,
  eventId: string | undefined,
): {
  duplicate: boolean;
  seen: string[];
} {
  if (!eventId) return { duplicate: false, seen: session.seenEventIds };
  if (session.seenEventIds.includes(eventId)) {
    return { duplicate: true, seen: session.seenEventIds };
  }
  const next = [...session.seenEventIds, eventId];
  if (next.length > MAX_SEEN_IDS) next.splice(0, next.length - MAX_SEEN_IDS);
  return { duplicate: false, seen: next };
}

function recomputeChecksFreshness(
  checks: readonly OpenCodeCheckExecution[],
  latestEditSeq: number,
): OpenCodeCheckExecution[] {
  return checks.map((c) => {
    if (c.status === "passed" && latestEditSeq > c.editSeqAtStart) {
      return { ...c, status: "stale" };
    }
    return c;
  });
}

export function reduceOpenCodeEvent(
  state: OpenCodeStoreState,
  event: OpenCodeDomainEvent,
): OpenCodeStoreState {
  switch (event.type) {
    case "connection.changed": {
      const diagnostics =
        event.reason !== undefined
          ? [...state.diagnostics.slice(-(MAX_DIAGNOSTICS - 1)), redactSensitiveText(event.reason)]
          : state.diagnostics;
      return {
        ...state,
        connection: event.connection,
        diagnostics,
      };
    }

    case "server.identified": {
      return {
        ...state,
        serverVersion: event.version,
      };
    }

    case "unknown.observed": {
      const msg = `unknown:${event.rawType}`;
      const diagnostics = [...state.diagnostics.slice(-(MAX_DIAGNOSTICS - 1)), msg];
      if (!event.sessionID) {
        return { ...state, diagnostics };
      }
      const prev = ensureSession(state.sessions, event.sessionID, event.at);
      const { duplicate, seen } = recordSeen(prev, event.eventId);
      if (duplicate) return state;
      const nextSession: OpenCodeSessionState = {
        ...prev,
        seenEventIds: seen,
        unknownEventCount: prev.unknownEventCount + 1,
      };
      return {
        ...state,
        diagnostics,
        sessions: { ...state.sessions, [event.sessionID]: nextSession },
      };
    }

    case "session.upserted": {
      const prev = ensureSession(state.sessions, event.sessionID, event.at);
      const { duplicate, seen } = recordSeen(prev, event.eventId);
      if (duplicate) return state;
      if (event.seq !== undefined && event.seq <= prev.lastAppliedDurableSeq) {
        return state;
      }
      const nextDir = event.directory !== undefined ? event.directory : prev.directory;
      const nextSession: OpenCodeSessionState = {
        ...prev,
        parentID: event.parentID !== undefined ? event.parentID : prev.parentID,
        title: event.title !== undefined ? redactSensitiveText(event.title) : prev.title,
        directory: nextDir,
        folderName: folderFromDirectory(nextDir) || prev.folderName,
        agent: event.agent !== undefined ? event.agent : prev.agent,
        model: event.model !== undefined ? event.model : prev.model,
        lifecycle: event.lifecycle !== undefined ? event.lifecycle : prev.lifecycle,
        lastEventAt: Math.max(prev.lastEventAt, event.at),
        lastAppliedDurableSeq:
          event.seq !== undefined
            ? Math.max(prev.lastAppliedDurableSeq, event.seq)
            : prev.lastAppliedDurableSeq,
        seenEventIds: seen,
      };
      return {
        ...state,
        sessions: { ...state.sessions, [event.sessionID]: nextSession },
      };
    }

    case "session.prompted": {
      const prev = ensureSession(state.sessions, event.sessionID, event.at);
      const { duplicate, seen } = recordSeen(prev, event.eventId);
      if (duplicate) return state;
      if (event.seq !== undefined && event.seq <= prev.lastAppliedDurableSeq) return state;
      const nextSession: OpenCodeSessionState = {
        ...prev,
        latestUserPrompt: redactSensitiveText(event.text),
        lastEventAt: Math.max(prev.lastEventAt, event.at),
        lastActivityAt: Math.max(prev.lastActivityAt, event.at),
        lastAppliedDurableSeq:
          event.seq !== undefined
            ? Math.max(prev.lastAppliedDurableSeq, event.seq)
            : prev.lastAppliedDurableSeq,
        seenEventIds: seen,
      };
      return {
        ...state,
        sessions: { ...state.sessions, [event.sessionID]: nextSession },
      };
    }

    case "session.model_changed": {
      const prev = ensureSession(state.sessions, event.sessionID, event.at);
      const { duplicate, seen } = recordSeen(prev, event.eventId);
      if (duplicate) return state;
      const nextSession: OpenCodeSessionState = {
        ...prev,
        model: event.model,
        lastEventAt: Math.max(prev.lastEventAt, event.at),
        seenEventIds: seen,
      };
      return {
        ...state,
        sessions: { ...state.sessions, [event.sessionID]: nextSession },
      };
    }

    case "session.lifecycle": {
      const prev = ensureSession(state.sessions, event.sessionID, event.at);
      const { duplicate, seen } = recordSeen(prev, event.eventId);
      if (duplicate) return state;
      if (event.seq !== undefined && event.seq <= prev.lastAppliedDurableSeq) {
        return state;
      }
      // Preserve waiting if a waiting request is still queued and target is not terminal/idle reconcile
      const effectiveLifecycle: OpenCodeLifecycle =
        prev.waitingQueue.length > 0 &&
        event.lifecycle !== "finished" &&
        event.lifecycle !== "interrupted" &&
        event.lifecycle !== "failed"
          ? "waiting"
          : event.lifecycle;

      const nextSession: OpenCodeSessionState = {
        ...prev,
        lifecycle: effectiveLifecycle,
        startedAt:
          event.lifecycle === "thinking" && prev.lifecycle === "idle" ? event.at : prev.startedAt,
        finalAssistantText:
          event.finalAssistantText !== undefined
            ? redactSensitiveText(event.finalAssistantText)
            : prev.finalAssistantText,
        failureSummary:
          event.failureSummary !== undefined
            ? redactSensitiveText(event.failureSummary)
            : event.lifecycle === "finished" || event.lifecycle === "thinking"
              ? null
              : prev.failureSummary,
        retryAttempt:
          event.retryAttempt ?? (event.lifecycle === "retrying" ? prev.retryAttempt + 1 : 0),
        retryNextAt: event.retryNextAt !== undefined ? event.retryNextAt : null,
        lastEventAt: Math.max(prev.lastEventAt, event.at),
        lastActivityAt: Math.max(prev.lastActivityAt, event.at),
        lastAppliedDurableSeq:
          event.seq !== undefined
            ? Math.max(prev.lastAppliedDurableSeq, event.seq)
            : prev.lastAppliedDurableSeq,
        seenEventIds: seen,
      };
      return {
        ...state,
        sessions: { ...state.sessions, [event.sessionID]: nextSession },
      };
    }

    case "activity.upserted": {
      const prev = ensureSession(state.sessions, event.sessionID, event.at);
      const { duplicate, seen } = recordSeen(prev, event.eventId);
      if (duplicate) return state;

      const seq = event.seq ?? 0;
      const compositeId = `${event.sessionID}:${event.messageID}:${event.partID}`;
      const existingIdx = prev.activities.findIndex((a) => a.id === compositeId);
      const existing = existingIdx >= 0 ? prev.activities[existingIdx] : undefined;

      // Per-part monotonic ordering: ignore stale out-of-order updates for the same activity
      if (existing && seq > 0 && seq < existing.lastAppliedSeq) {
        return state;
      }

      const safeLabel = redactSensitiveText(event.label);
      const safeDetail =
        event.detail !== undefined ? redactSensitiveText(event.detail) : existing?.detail;

      const updated: OpenCodeActivity = {
        id: compositeId,
        sessionID: event.sessionID,
        messageID: event.messageID,
        partID: event.partID,
        kind: event.kind !== "other" || !existing ? event.kind : existing.kind,
        label: safeLabel || existing?.label || "Working",
        ...(safeDetail !== undefined ? { detail: safeDetail } : {}),
        status: event.status,
        startedAt: existing ? Math.min(existing.startedAt, event.at) : event.at,
        ...(event.status === "ok" || event.status === "failed"
          ? { endedAt: Math.max(existing?.endedAt ?? 0, event.at) }
          : existing?.endedAt !== undefined
            ? { endedAt: existing.endedAt }
            : {}),
        lastAppliedSeq: Math.max(existing?.lastAppliedSeq ?? 0, seq),
        ...(event.check !== undefined
          ? { check: event.check }
          : existing?.check !== undefined
            ? { check: existing.check }
            : {}),
        ...(event.exitCode !== undefined
          ? { exitCode: event.exitCode }
          : existing?.exitCode !== undefined
            ? { exitCode: existing.exitCode }
            : {}),
      };

      const nextActivities =
        existingIdx >= 0
          ? prev.activities.map((item, idx) => (idx === existingIdx ? updated : item))
          : [...prev.activities, updated].slice(-MAX_ACTIVITIES);

      let nextEditSeq = prev.editSeq;
      let nextChangedFiles = prev.changedFiles;
      if (event.editedPath && event.status === "ok") {
        nextEditSeq += 1;
        if (!nextChangedFiles.includes(event.editedPath)) {
          nextChangedFiles = [...nextChangedFiles, event.editedPath];
        }
      }

      let nextChecks = prev.checks;
      if (event.check !== undefined) {
        const checkIdx = nextChecks.findIndex((c) => c.id === compositeId);
        if (event.status === "running" || event.status === "streaming") {
          if (checkIdx < 0) {
            nextChecks = [
              ...nextChecks,
              {
                id: compositeId,
                runner: event.runner ?? event.check,
                checkType: event.check,
                editSeqAtStart: nextEditSeq,
                startedAt: event.at,
                status: "running",
              },
            ];
          }
        } else {
          const prior = checkIdx >= 0 ? nextChecks[checkIdx] : undefined;
          const editSeqAtStart = prior?.editSeqAtStart ?? nextEditSeq;
          const exitCode = event.exitCode;
          if (typeof exitCode !== "number" || !Number.isInteger(exitCode)) {
            if (prior?.status === "running") {
              nextChecks = nextChecks.filter((_, idx) => idx !== checkIdx);
            }
          } else {
            const passed = event.status === "ok" && exitCode === 0;
            const status: OpenCodeCheckExecution["status"] = passed
              ? nextEditSeq > editSeqAtStart
                ? "stale"
                : "passed"
              : "failed";
            const finishedCheck: OpenCodeCheckExecution = {
              id: compositeId,
              runner: prior?.runner ?? event.runner ?? event.check,
              checkType: event.check,
              editSeqAtStart,
              startedAt: prior?.startedAt ?? event.at,
              endedAt: event.at,
              exitCode,
              status,
            };
            nextChecks =
              checkIdx >= 0
                ? nextChecks.map((c, idx) => (idx === checkIdx ? finishedCheck : c))
                : [...nextChecks, finishedCheck];
          }
        }
      }

      nextChecks = recomputeChecksFreshness(nextChecks, nextEditSeq);

      const anyRunning = nextActivities.some(
        (a) => a.status === "running" || a.status === "streaming",
      );
      const nextLifecycle: OpenCodeLifecycle =
        prev.waitingQueue.length > 0
          ? "waiting"
          : anyRunning
            ? "working"
            : prev.lifecycle === "working"
              ? "thinking"
              : prev.lifecycle;

      const nextSession: OpenCodeSessionState = {
        ...prev,
        activities: nextActivities,
        editSeq: nextEditSeq,
        changedFiles: nextChangedFiles,
        checks: nextChecks,
        lifecycle: nextLifecycle,
        lastEventAt: Math.max(prev.lastEventAt, event.at),
        lastActivityAt: Math.max(prev.lastActivityAt, event.at),
        seenEventIds: seen,
      };
      return {
        ...state,
        sessions: { ...state.sessions, [event.sessionID]: nextSession },
      };
    }

    case "diff.reconciled": {
      const prev = ensureSession(state.sessions, event.sessionID, event.at);
      const uniquePaths = [...new Set(event.paths.filter((p) => p.length > 0))];
      const bumpedEditSeq =
        uniquePaths.length > prev.changedFiles.length ? prev.editSeq + 1 : prev.editSeq;
      const nextChecks = recomputeChecksFreshness(prev.checks, bumpedEditSeq);
      const nextSession: OpenCodeSessionState = {
        ...prev,
        changedFiles: uniquePaths,
        editSeq: bumpedEditSeq,
        checks: nextChecks,
      };
      return {
        ...state,
        sessions: { ...state.sessions, [event.sessionID]: nextSession },
      };
    }

    case "waiting.asked": {
      const prev = ensureSession(state.sessions, event.sessionID, event.at);
      const { duplicate, seen } = recordSeen(prev, event.eventId);
      if (duplicate) return state;
      const sanitizedReq: OpenCodeWaitingRequest = {
        ...event.request,
        title: redactSensitiveText(event.request.title),
        summary: redactSensitiveText(event.request.summary),
      };
      const exists = prev.waitingQueue.some((w) => w.id === sanitizedReq.id);
      const queue = exists
        ? prev.waitingQueue.map((w) => (w.id === sanitizedReq.id ? sanitizedReq : w))
        : [...prev.waitingQueue, sanitizedReq];
      const nextSession: OpenCodeSessionState = {
        ...prev,
        waitingQueue: queue,
        lifecycle: "waiting",
        lastEventAt: Math.max(prev.lastEventAt, event.at),
        lastActivityAt: Math.max(prev.lastActivityAt, event.at),
        seenEventIds: seen,
      };
      return {
        ...state,
        sessions: { ...state.sessions, [event.sessionID]: nextSession },
      };
    }

    case "waiting.resolved": {
      const prev = ensureSession(state.sessions, event.sessionID, event.at);
      const { duplicate, seen } = recordSeen(prev, event.eventId);
      if (duplicate) return state;
      const queue = prev.waitingQueue.filter((w) => w.id !== event.requestId);
      const anyRunning = prev.activities.some(
        (a) => a.status === "running" || a.status === "streaming",
      );
      const nextLifecycle: OpenCodeLifecycle =
        queue.length > 0
          ? "waiting"
          : prev.lifecycle === "waiting"
            ? anyRunning
              ? "working"
              : "thinking"
            : prev.lifecycle;
      const nextSession: OpenCodeSessionState = {
        ...prev,
        waitingQueue: queue,
        lifecycle: nextLifecycle,
        lastEventAt: Math.max(prev.lastEventAt, event.at),
        seenEventIds: seen,
      };
      return {
        ...state,
        sessions: { ...state.sessions, [event.sessionID]: nextSession },
      };
    }

    case "waiting.reconciled": {
      const prev = ensureSession(state.sessions, event.sessionID, event.at);
      const sanitized = event.requests.map((r) => ({
        ...r,
        title: redactSensitiveText(r.title),
        summary: redactSensitiveText(r.summary),
      }));
      const nextLifecycle: OpenCodeLifecycle =
        sanitized.length > 0
          ? "waiting"
          : prev.lifecycle === "waiting"
            ? "thinking"
            : prev.lifecycle;
      const nextSession: OpenCodeSessionState = {
        ...prev,
        waitingQueue: sanitized,
        lifecycle: nextLifecycle,
      };
      return {
        ...state,
        sessions: { ...state.sessions, [event.sessionID]: nextSession },
      };
    }
  }
}

function effectiveLifecycleForSession(
  session: OpenCodeSessionState,
  allSessions: Record<string, OpenCodeSessionState>,
): {
  lifecycle: OpenCodeLifecycle;
  activeChildCount: number;
  childWaiting: OpenCodeWaitingRequest | null;
} {
  const children = Object.values(allSessions).filter((s) => s.parentID === session.sessionID);
  let activeChildCount = 0;
  let childWaiting: OpenCodeWaitingRequest | null = null;
  for (const child of children) {
    if (child.lifecycle === "waiting" && child.waitingQueue[0] && !childWaiting) {
      childWaiting = child.waitingQueue[0];
    }
    if (
      child.lifecycle === "working" ||
      child.lifecycle === "thinking" ||
      child.lifecycle === "waiting" ||
      child.lifecycle === "retrying" ||
      child.lifecycle === "compacting"
    ) {
      activeChildCount += 1;
    }
  }

  if (childWaiting && session.lifecycle !== "waiting") {
    return { lifecycle: "waiting", activeChildCount, childWaiting };
  }
  if (activeChildCount > 0 && (session.lifecycle === "finished" || session.lifecycle === "idle")) {
    return { lifecycle: "working", activeChildCount, childWaiting };
  }
  return { lifecycle: session.lifecycle, activeChildCount, childWaiting };
}

export function selectChecksState(checks: readonly OpenCodeCheckExecution[]): {
  state: OpenCodeCheckState;
  chipLabel: string;
} {
  if (checks.length === 0) {
    return { state: "not_run", chipLabel: "No check observed" };
  }
  if (checks.some((c) => c.status === "running")) {
    return { state: "running", chipLabel: "Checks running" };
  }
  if (checks.some((c) => c.status === "failed")) {
    return { state: "failed", chipLabel: "Observed failure" };
  }
  if (checks.some((c) => c.status === "stale")) {
    return { state: "stale", chipLabel: "Stale" };
  }
  return { state: "passed", chipLabel: "Observed pass" };
}

function statusWordForLifecycle(
  lc: OpenCodeLifecycle,
  waiting: OpenCodeWaitingRequest | null,
): string {
  switch (lc) {
    case "waiting":
      return waiting?.kind === "form" ? "Input required" : "Needs approval";
    case "working":
    case "thinking":
      return "Working";
    case "retrying":
      return "Retrying";
    case "compacting":
      return "Compacting";
    case "finished":
      return "Finished";
    case "interrupted":
      return "Stopped";
    case "failed":
      return "Failed";
    case "idle":
      return "Ready";
  }
}

export function selectViewModel(state: OpenCodeStoreState, nowMs: number): OpenCodeViewModel {
  const topLevel = Object.values(state.sessions).filter((s) => s.parentID === null);
  if (topLevel.length === 0) {
    return {
      connection: state.connection,
      serverVersion: state.serverVersion,
      primary: null,
      otherLiveCount: 0,
      otherWaitingCount: 0,
    };
  }

  const ranked = topLevel
    .map((s) => {
      const eff = effectiveLifecycleForSession(s, state.sessions);
      return { session: s, ...eff };
    })
    .sort((a, b) => {
      // Waiting always beats pinned session; otherwise pinned wins among live sessions
      const aw = a.lifecycle === "waiting" ? 1 : 0;
      const bw = b.lifecycle === "waiting" ? 1 : 0;
      if (aw !== bw) return bw - aw;
      if (
        state.pinnedSessionID === a.session.sessionID &&
        state.pinnedSessionID !== b.session.sessionID
      ) {
        return -1;
      }
      if (
        state.pinnedSessionID === b.session.sessionID &&
        state.pinnedSessionID !== a.session.sessionID
      ) {
        return 1;
      }
      const pDiff = LIFECYCLE_PRIORITY[b.lifecycle] - LIFECYCLE_PRIORITY[a.lifecycle];
      if (pDiff !== 0) return pDiff;
      return b.session.lastActivityAt - a.session.lastActivityAt;
    });

  const primaryEntry = ranked[0]!;
  const s = primaryEntry.session;
  const waiting = s.waitingQueue[0] ?? primaryEntry.childWaiting;
  const { state: checkState, chipLabel: checkChipLabel } = selectChecksState(s.checks);
  const currentActivity =
    [...s.activities].reverse().find((a) => a.status === "running" || a.status === "streaming") ??
    null;
  const stalledMs = primaryEntry.lifecycle === "working" ? Math.max(0, nowMs - s.lastEventAt) : 0;
  const stalled = stalledMs >= STALLED_THRESHOLD_MS;

  const others = ranked.slice(1);
  const otherWaitingCount = others.filter((o) => o.lifecycle === "waiting").length;
  const otherLiveCount = others.filter(
    (o) =>
      o.lifecycle === "waiting" ||
      o.lifecycle === "working" ||
      o.lifecycle === "thinking" ||
      o.lifecycle === "retrying",
  ).length;

  return {
    connection: state.connection,
    serverVersion: state.serverVersion,
    primary: {
      sessionID: s.sessionID,
      title: s.title || s.folderName || "OpenCode session",
      folderName: s.folderName,
      lifecycle: primaryEntry.lifecycle,
      statusWord: statusWordForLifecycle(primaryEntry.lifecycle, waiting),
      stalled,
      stalledMinutes: Math.floor(stalledMs / 60_000),
      modelLabel: s.model ? `${s.model.providerID}/${s.model.id}` : null,
      latestPrompt: s.latestUserPrompt,
      currentActivity,
      timeline: [...s.activities].reverse().slice(0, 8),
      waiting,
      waitingQueueLength: s.waitingQueue.length,
      changedFiles: s.changedFiles,
      checkState,
      checkChipLabel,
      failureSummary: s.failureSummary,
      finalAssistantReported: s.finalAssistantText,
      activeChildCount: primaryEntry.activeChildCount,
    },
    otherLiveCount,
    otherWaitingCount,
  };
}
