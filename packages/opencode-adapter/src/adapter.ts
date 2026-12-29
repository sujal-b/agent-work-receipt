import {
  OpenCodeInfoSchema,
  OpenCodeSessionActiveResponseSchema,
  OpenCodeSessionDetailResponseSchema,
  OpenCodeSessionDiffResponseSchema,
  OpenCodeSessionListResponseSchema,
  OpenCodeSessionMessagesResponseSchema,
  parseOpenCodeSseEvent,
  type OpenCodeAnySseEvent,
  type OpenCodeSessionInfo,
} from "@awr/contracts/opencode";
import {
  classifyCheckCommand,
  type OpenCodeActivityKind,
  type OpenCodeDomainEvent,
  type OpenCodeLifecycle,
  type OpenCodeWaitingRequest,
} from "@awr/domain";

export interface OpenCodeMapperContext {
  callNames: Map<string, string>;
  callInputs: Map<string, Record<string, unknown>>;
  shellLinks: Map<
    string,
    { sessionID: string; messageID: string; callID: string; command: string }
  >;
  lastAssistantTextBySession: Map<string, string>;
}

export function createOpenCodeMapperContext(): OpenCodeMapperContext {
  return {
    callNames: new Map(),
    callInputs: new Map(),
    shellLinks: new Map(),
    lastAssistantTextBySession: new Map(),
  };
}

function setBounded<K, V>(map: Map<K, V>, key: K, val: V, max = 1024): void {
  if (map.has(key)) map.delete(key);
  map.set(key, val);
  while (map.size > max) {
    const oldest = map.keys().next().value;
    if (oldest === undefined) break;
    map.delete(oldest);
  }
}

export function normalizeToolKind(rawName: string): OpenCodeActivityKind {
  const k = rawName.trim().toLowerCase();
  if (k === "read") return "read";
  if (k === "edit" || k === "write" || k === "patch" || k === "multiedit") return "edit";
  if (k === "grep" || k === "glob" || k === "list") return "search";
  if (k === "shell" || k === "bash" || k === "execute") return "command";
  if (k === "webfetch" || k === "web_fetch" || k === "websearch" || k === "web_search") {
    return "web";
  }
  if (k === "subagent" || k === "agent" || k === "task") return "delegate";
  if (k === "todowrite" || k === "todo_write") return "plan";
  if (k === "question" || k === "form") return "form";
  return "other";
}

function baseName(rawPath: string): string {
  const parts = rawPath.split(/[\\/]/);
  return parts[parts.length - 1] ?? rawPath;
}

function buildToolLabelAndDetail(
  rawName: string,
  input: Record<string, unknown> | undefined,
): {
  kind: OpenCodeActivityKind;
  label: string;
  detail?: string;
  check?: "test" | "lint" | "typecheck" | "build";
  runner?: string;
  editedPath?: string;
} {
  const kind = normalizeToolKind(rawName);
  const pathArg =
    typeof input?.["path"] === "string"
      ? input["path"]
      : typeof input?.["filePath"] === "string"
        ? input["filePath"]
        : typeof input?.["file_path"] === "string"
          ? input["file_path"]
          : undefined;

  if (kind === "read") {
    return {
      kind,
      label: pathArg ? `Reading ${baseName(pathArg)}` : "Reading file",
      ...(pathArg !== undefined ? { detail: pathArg } : {}),
    };
  }
  if (kind === "edit") {
    return {
      kind,
      label: pathArg ? `Editing ${baseName(pathArg)}` : "Editing file",
      ...(pathArg !== undefined ? { detail: pathArg, editedPath: pathArg } : {}),
    };
  }
  if (kind === "search") {
    const pattern = typeof input?.["pattern"] === "string" ? input["pattern"] : undefined;
    return {
      kind,
      label: "Searching",
      ...(pattern !== undefined ? { detail: pattern } : {}),
    };
  }
  if (kind === "web") {
    return {
      kind,
      label: rawName.toLowerCase().includes("search") ? "Searching the web" : "Fetching page",
    };
  }
  if (kind === "delegate") {
    const desc = typeof input?.["description"] === "string" ? input["description"] : "sub-agent";
    return {
      kind,
      label: `Delegating: ${desc}`,
      ...(desc !== undefined ? { detail: desc } : {}),
    };
  }
  if (kind === "command") {
    const cmd =
      typeof input?.["command"] === "string"
        ? input["command"]
        : typeof input?.["cmd"] === "string"
          ? input["cmd"]
          : undefined;
    if (cmd) {
      const classified = classifyCheckCommand(cmd);
      if (classified) {
        const label =
          classified.checkType === "test"
            ? "Running tests"
            : classified.checkType === "lint"
              ? "Linting"
              : classified.checkType === "typecheck"
                ? "Typechecking"
                : "Building";
        return {
          kind,
          label,
          detail: cmd,
          check: classified.checkType,
          runner: classified.runner,
        };
      }
      const firstToken = cmd.trim().split(/\s+/).slice(0, 2).join(" ");
      return {
        kind,
        label: `Running ${firstToken}`.slice(0, 28),
        detail: cmd,
      };
    }
    return { kind, label: rawName === "execute" ? "Running script" : "Running command" };
  }
  if (kind === "form") {
    return { kind, label: "Waiting on form" };
  }
  return { kind, label: rawName || "Working" };
}

function asStr(val: unknown): string | undefined {
  return typeof val === "string" && val.length > 0 ? val : undefined;
}

function asNum(val: unknown): number | undefined {
  return typeof val === "number" && Number.isFinite(val) ? val : undefined;
}

function asExitCode(meta: Record<string, unknown> | undefined): number | undefined {
  const exit = meta?.["exit"];
  if (typeof exit === "number" && Number.isInteger(exit)) return exit;
  const exitCode = meta?.["exitCode"];
  if (typeof exitCode === "number" && Number.isInteger(exitCode)) return exitCode;
  return undefined;
}

function asRecord(val: unknown): Record<string, unknown> | undefined {
  return val !== null && typeof val === "object" && !Array.isArray(val)
    ? (val as Record<string, unknown>)
    : undefined;
}

export function mapOpenCodeSseToDomainEvents(
  rawEvent: unknown,
  ctx: OpenCodeMapperContext,
  nowMs: number = Date.now(),
): OpenCodeDomainEvent[] {
  const parsed = parseOpenCodeSseEvent(rawEvent);
  if (!parsed.ok) return [];
  const ev: OpenCodeAnySseEvent = parsed.value;
  const at = ev.created ?? nowMs;
  const seq = ev.durable?.seq;
  const d = ev.data;
  const sessionID =
    asStr(d["sessionID"]) ??
    asStr(asRecord(d["info"])?.["id"]) ??
    asStr(asRecord(d["form"])?.["sessionID"]);

  switch (ev.type) {
    case "server.connected":
      return [{ type: "connection.changed", connection: "connected", at }];

    case "session.created": {
      if (!sessionID) return [];
      const loc = asRecord(d["location"]) ?? ev.location;
      const model = asRecord(d["model"]);
      return [
        {
          type: "session.upserted",
          eventId: ev.id,
          ...(seq !== undefined ? { seq } : {}),
          at,
          sessionID,
          parentID: asStr(d["parentID"]) ?? null,
          ...(asStr(d["title"]) !== undefined ? { title: asStr(d["title"])! } : {}),
          ...(asStr(loc?.["directory"]) !== undefined
            ? { directory: asStr(loc?.["directory"])! }
            : {}),
          ...(asStr(d["agent"]) !== undefined ? { agent: asStr(d["agent"])! } : {}),
          ...(model && asStr(model["id"]) && asStr(model["providerID"])
            ? {
                model: {
                  id: asStr(model["id"])!,
                  providerID: asStr(model["providerID"])!,
                  ...(asStr(model["variant"]) !== undefined
                    ? { variant: asStr(model["variant"])! }
                    : {}),
                },
              }
            : {}),
        },
      ];
    }

    case "session.renamed": {
      if (!sessionID) return [];
      const title = asStr(d["title"]);
      if (!title) return [];
      return [
        {
          type: "session.upserted",
          eventId: ev.id,
          ...(seq !== undefined ? { seq } : {}),
          at,
          sessionID,
          title,
        },
      ];
    }

    case "session.inbox.enqueued": {
      if (!sessionID) return [];
      const item = asRecord(d["item"]);
      if (item?.["type"] === "user") {
        const text = asStr(asRecord(item["payload"])?.["text"]);
        if (text) {
          return [
            {
              type: "session.prompted",
              eventId: ev.id,
              ...(seq !== undefined ? { seq } : {}),
              at,
              sessionID,
              text,
            },
          ];
        }
      }
      return [];
    }

    case "session.execution.started":
      return sessionID
        ? [
            {
              type: "session.lifecycle",
              eventId: ev.id,
              ...(seq !== undefined ? { seq } : {}),
              at,
              sessionID,
              lifecycle: "thinking",
            },
          ]
        : [];

    case "session.execution.succeeded": {
      if (!sessionID) return [];
      const finalAssistantText = ctx.lastAssistantTextBySession.get(sessionID);
      return [
        {
          type: "session.lifecycle",
          eventId: ev.id,
          ...(seq !== undefined ? { seq } : {}),
          at,
          sessionID,
          lifecycle: "finished",
          ...(finalAssistantText !== undefined ? { finalAssistantText } : {}),
        },
      ];
    }

    case "session.execution.interrupted":
      return sessionID
        ? [
            {
              type: "session.lifecycle",
              eventId: ev.id,
              ...(seq !== undefined ? { seq } : {}),
              at,
              sessionID,
              lifecycle: "interrupted",
            },
          ]
        : [];

    case "session.execution.failed": {
      if (!sessionID) return [];
      const errObj = asRecord(d["error"]);
      const msg = asStr(errObj?.["message"]) ?? asStr(errObj?.["type"]) ?? "Execution failed";
      return [
        {
          type: "session.lifecycle",
          eventId: ev.id,
          ...(seq !== undefined ? { seq } : {}),
          at,
          sessionID,
          lifecycle: "failed",
          failureSummary: msg,
        },
      ];
    }

    case "session.retry.scheduled":
      return sessionID
        ? [
            {
              type: "session.lifecycle",
              eventId: ev.id,
              ...(seq !== undefined ? { seq } : {}),
              at,
              sessionID,
              lifecycle: "retrying",
              ...(asNum(d["attempt"]) !== undefined ? { retryAttempt: asNum(d["attempt"])! } : {}),
              retryNextAt: asNum(d["nextAt"]) ?? null,
            },
          ]
        : [];

    case "session.compaction.started":
      return sessionID
        ? [
            {
              type: "session.lifecycle",
              eventId: ev.id,
              ...(seq !== undefined ? { seq } : {}),
              at,
              sessionID,
              lifecycle: "compacting",
            },
          ]
        : [];

    case "session.step.started": {
      if (!sessionID) return [];
      const model = asRecord(d["model"]);
      if (model && asStr(model["id"]) && asStr(model["providerID"])) {
        return [
          {
            type: "session.model_changed",
            eventId: ev.id,
            ...(seq !== undefined ? { seq } : {}),
            at,
            sessionID,
            model: {
              id: asStr(model["id"])!,
              providerID: asStr(model["providerID"])!,
              ...(asStr(model["variant"]) !== undefined
                ? { variant: asStr(model["variant"])! }
                : {}),
            },
          },
        ];
      }
      return [];
    }

    case "session.text.ended": {
      if (!sessionID) return [];
      const text = asStr(d["text"]);
      if (text) setBounded(ctx.lastAssistantTextBySession, sessionID, text, 256);
      return [];
    }

    case "session.tool.input.started": {
      if (!sessionID) return [];
      const callID = asStr(d["id"]);
      const msgID = asStr(d["assistantMessageID"]) ?? "msg_unknown";
      const name = asStr(d["name"]) ?? "tool";
      if (!callID) return [];
      setBounded(ctx.callNames, callID, name);
      const info = buildToolLabelAndDetail(name, undefined);
      return [
        {
          type: "activity.upserted",
          eventId: ev.id,
          ...(seq !== undefined ? { seq } : {}),
          at,
          sessionID,
          messageID: msgID,
          partID: callID,
          kind: info.kind,
          label: info.label,
          status: "streaming",
          ...(info.check !== undefined ? { check: info.check } : {}),
          ...(info.runner !== undefined ? { runner: info.runner } : {}),
        },
      ];
    }

    case "session.tool.called": {
      if (!sessionID) return [];
      const callID = asStr(d["id"]);
      const msgID = asStr(d["assistantMessageID"]) ?? "msg_unknown";
      if (!callID) return [];
      const input = asRecord(d["input"]);
      if (input) setBounded(ctx.callInputs, callID, input);
      const name = ctx.callNames.get(callID) ?? "tool";
      const info = buildToolLabelAndDetail(name, input);
      return [
        {
          type: "activity.upserted",
          eventId: ev.id,
          ...(seq !== undefined ? { seq } : {}),
          at,
          sessionID,
          messageID: msgID,
          partID: callID,
          kind: info.kind,
          label: info.label,
          ...(info.detail !== undefined ? { detail: info.detail } : {}),
          status: "running",
          ...(info.check !== undefined ? { check: info.check } : {}),
          ...(info.runner !== undefined ? { runner: info.runner } : {}),
        },
      ];
    }

    case "session.tool.success": {
      if (!sessionID) return [];
      const callID = asStr(d["id"]);
      const msgID = asStr(d["assistantMessageID"]) ?? "msg_unknown";
      if (!callID) return [];
      const name = ctx.callNames.get(callID) ?? "tool";
      const input = ctx.callInputs.get(callID);
      const info = buildToolLabelAndDetail(name, input);
      const meta = asRecord(d["metadata"]);
      const exitCode = asExitCode(meta);
      const status =
        exitCode !== undefined && exitCode !== 0 && info.kind === "command" ? "failed" : "ok";
      return [
        {
          type: "activity.upserted",
          eventId: ev.id,
          ...(seq !== undefined ? { seq } : {}),
          at,
          sessionID,
          messageID: msgID,
          partID: callID,
          kind: info.kind,
          label: info.label,
          ...(info.detail !== undefined ? { detail: info.detail } : {}),
          status,
          ...(info.check !== undefined ? { check: info.check } : {}),
          ...(info.runner !== undefined ? { runner: info.runner } : {}),
          ...(exitCode !== undefined ? { exitCode } : {}),
          ...(info.editedPath !== undefined && status === "ok"
            ? { editedPath: info.editedPath }
            : {}),
        },
      ];
    }

    case "session.tool.failed": {
      if (!sessionID) return [];
      const callID = asStr(d["id"]);
      const msgID = asStr(d["assistantMessageID"]) ?? "msg_unknown";
      if (!callID) return [];
      const name = ctx.callNames.get(callID) ?? "tool";
      const input = ctx.callInputs.get(callID);
      const info = buildToolLabelAndDetail(name, input);
      const meta = asRecord(d["metadata"]);
      const exitCode = asExitCode(meta);
      const errMsg = asStr(asRecord(d["error"])?.["message"]);
      return [
        {
          type: "activity.upserted",
          eventId: ev.id,
          ...(seq !== undefined ? { seq } : {}),
          at,
          sessionID,
          messageID: msgID,
          partID: callID,
          kind: info.kind,
          label: info.label,
          ...(errMsg !== undefined
            ? { detail: errMsg }
            : info.detail !== undefined
              ? { detail: info.detail }
              : {}),
          status: "failed",
          ...(info.check !== undefined ? { check: info.check } : {}),
          ...(info.runner !== undefined ? { runner: info.runner } : {}),
          ...(exitCode !== undefined ? { exitCode } : {}),
        },
      ];
    }

    case "shell.created": {
      const infoObj = asRecord(d["info"]);
      const shellID = asStr(infoObj?.["id"]);
      const meta = asRecord(infoObj?.["metadata"]);
      const sid = asStr(meta?.["sessionID"]);
      const callID = asStr(meta?.["callID"]);
      const cmd = asStr(infoObj?.["command"]) ?? "";
      if (shellID && sid && callID) {
        setBounded(ctx.shellLinks, shellID, {
          sessionID: sid,
          messageID: "msg_shell",
          callID,
          command: cmd,
        });
      }
      return [];
    }

    case "shell.exited": {
      const shellID = asStr(d["id"]);
      const exitCode = asNum(d["exit"]);
      if (!shellID || exitCode === undefined) return [];
      const link = ctx.shellLinks.get(shellID);
      if (!link) return [];
      const info = buildToolLabelAndDetail("shell", { command: link.command });
      return [
        {
          type: "activity.upserted",
          eventId: ev.id,
          at,
          sessionID: link.sessionID,
          messageID: link.messageID,
          partID: link.callID,
          kind: "command",
          label: info.label,
          detail: link.command,
          status: exitCode === 0 ? "ok" : "failed",
          ...(info.check !== undefined ? { check: info.check } : {}),
          ...(info.runner !== undefined ? { runner: info.runner } : {}),
          exitCode,
        },
      ];
    }

    case "form.created": {
      const form = asRecord(d["form"]);
      const fid = asStr(form?.["id"]);
      const sid = asStr(form?.["sessionID"]);
      if (!fid || !sid) return [];
      const fields = Array.isArray(form?.["fields"]) ? form["fields"] : [];
      const firstField = asRecord(fields[0]);
      const summary =
        asStr(firstField?.["description"]) ??
        asStr(firstField?.["title"]) ??
        asStr(form?.["title"]) ??
        "Input required";
      const optionsRaw = Array.isArray(firstField?.["options"]) ? firstField["options"] : [];
      const options = optionsRaw
        .map((o) => asStr(asRecord(o)?.["label"]) ?? asStr(asRecord(o)?.["value"]))
        .filter((x): x is string => x !== undefined);
      const req: OpenCodeWaitingRequest = {
        kind: "form",
        id: fid,
        title: asStr(form?.["title"]) ?? "Input required",
        summary,
        createdAt: at,
        ...(options.length > 0 ? { options } : {}),
      };
      return [{ type: "waiting.asked", eventId: ev.id, at, sessionID: sid, request: req }];
    }

    case "form.cancelled":
    case "form.replied": {
      const fid = asStr(d["id"]) ?? asStr(asRecord(d["form"])?.["id"]);
      if (!sessionID || !fid) return [];
      return [{ type: "waiting.resolved", eventId: ev.id, at, sessionID, requestId: fid }];
    }

    case "permission.asked":
    case "permission.updated": {
      const pid = asStr(d["id"]) ?? asStr(d["requestID"]);
      if (!sessionID || !pid) return [];
      const req: OpenCodeWaitingRequest = {
        kind: "permission",
        id: pid,
        title: asStr(d["title"]) ?? "Permission required",
        summary: asStr(d["action"]) ?? asStr(d["message"]) ?? "Open OpenCode to respond",
        createdAt: at,
      };
      return [{ type: "waiting.asked", eventId: ev.id, at, sessionID, request: req }];
    }

    case "permission.replied": {
      const pid = asStr(d["id"]) ?? asStr(d["requestID"]);
      if (!sessionID || !pid) return [];
      return [{ type: "waiting.resolved", eventId: ev.id, at, sessionID, requestId: pid }];
    }

    case "session.tool.input.ended":
    case "session.tool.progress":
    case "session.step.first-token":
    case "session.step.streamed":
    case "session.step.ended":
    case "session.reasoning.started":
    case "session.reasoning.ended":
    case "session.text.started":
    case "session.text.delta":
    case "session.inbox.delivered":
    case "session.instructions.updated":
    case "session.usage.updated":
    case "session.archived":
    case "project.updated":
    case "worktree.resolved":
    case "vcs.branch.updated":
    case "experimental.job.updated":
      return [];

    default:
      return [
        {
          type: "unknown.observed",
          eventId: ev.id,
          at,
          ...(sessionID !== undefined ? { sessionID } : {}),
          rawType: ev.type,
        },
      ];
  }
}

export function mapRestSnapshotToDomainEvents(params: {
  info?: unknown;
  sessions?: unknown;
  active?: unknown;
  diffsBySession?: Record<string, unknown>;
  messagesBySession?: Record<string, unknown>;
  nowMs?: number;
}): OpenCodeDomainEvent[] {
  const at = params.nowMs ?? Date.now();
  const events: OpenCodeDomainEvent[] = [];

  if (params.info !== undefined) {
    const infoParsed = OpenCodeInfoSchema.safeParse(params.info);
    if (infoParsed.success) {
      events.push({ type: "server.identified", version: infoParsed.data.version, at });
    }
  }

  const activeMap: Record<string, { type: string }> = {};
  if (params.active !== undefined) {
    const activeParsed = OpenCodeSessionActiveResponseSchema.safeParse(params.active);
    if (activeParsed.success) {
      for (const [sid, entry] of Object.entries(activeParsed.data.data)) {
        activeMap[sid] = entry;
      }
    }
  }

  const sessionInfos: OpenCodeSessionInfo[] = [];
  if (params.sessions !== undefined) {
    const listParsed = OpenCodeSessionListResponseSchema.safeParse(params.sessions);
    if (listParsed.success) {
      sessionInfos.push(...listParsed.data.data);
    } else {
      const detailParsed = OpenCodeSessionDetailResponseSchema.safeParse(params.sessions);
      if (detailParsed.success) sessionInfos.push(detailParsed.data.data);
    }
  }

  for (const s of sessionInfos) {
    const activeEntry = activeMap[s.id];
    const lifecycle: OpenCodeLifecycle = activeEntry
      ? "working"
      : s.outcome === "failed"
        ? "failed"
        : s.outcome === "interrupted"
          ? "interrupted"
          : s.outcome === "succeeded"
            ? "finished"
            : "idle";

    events.push({
      type: "session.upserted",
      at: s.time.updated,
      sessionID: s.id,
      parentID: s.parentID ?? null,
      title: s.title,
      ...(s.location?.directory !== undefined ? { directory: s.location.directory } : {}),
      ...(s.agent !== undefined ? { agent: s.agent } : {}),
      ...(s.model !== undefined
        ? {
            model: {
              id: s.model.id,
              providerID: s.model.providerID,
              ...(s.model.variant !== undefined ? { variant: s.model.variant } : {}),
            },
          }
        : {}),
      lifecycle,
    });
  }

  if (params.diffsBySession) {
    for (const [sid, rawDiff] of Object.entries(params.diffsBySession)) {
      const diffParsed = OpenCodeSessionDiffResponseSchema.safeParse(rawDiff);
      if (diffParsed.success) {
        events.push({
          type: "diff.reconciled",
          at,
          sessionID: sid,
          paths: diffParsed.data.data.map((d) => d.file),
        });
      }
    }
  }

  if (params.messagesBySession) {
    for (const [sid, rawMsgs] of Object.entries(params.messagesBySession)) {
      const msgsParsed = OpenCodeSessionMessagesResponseSchema.safeParse(rawMsgs);
      if (!msgsParsed.success) continue;
      for (const msg of msgsParsed.data.data) {
        if (msg.type === "user" && "text" in msg && typeof msg.text === "string") {
          events.push({
            type: "session.prompted",
            at: msg.time?.created ?? at,
            sessionID: sid,
            text: msg.text,
          });
        } else if (msg.type === "assistant" && "content" in msg && Array.isArray(msg.content)) {
          const msgObj = asRecord(msg);
          const msgId = asStr(msgObj?.["id"]) ?? "msg_unknown";
          const createdAt = asNum(asRecord(msgObj?.["time"])?.["created"]) ?? at;
          for (const rawBlock of msg.content) {
            const block = asRecord(rawBlock);
            if (!block || block["type"] !== "tool") continue;
            const partID = asStr(block["id"]);
            const name = asStr(block["name"]);
            const state = asRecord(block["state"]);
            if (!partID || !name || !state) continue;
            const info = buildToolLabelAndDetail(name, asRecord(state["input"]));
            const meta = asRecord(state["metadata"]);
            const exitCode = asExitCode(meta);
            const rawStatus = asStr(state["status"]) ?? "running";
            const status: "running" | "ok" | "failed" =
              rawStatus === "error" ||
              (exitCode !== undefined && exitCode !== 0 && info.kind === "command")
                ? "failed"
                : rawStatus === "completed"
                  ? "ok"
                  : "running";
            events.push({
              type: "activity.upserted",
              at: createdAt,
              sessionID: sid,
              messageID: msgId,
              partID,
              kind: info.kind,
              label: info.label,
              ...(info.detail !== undefined ? { detail: info.detail } : {}),
              status,
              ...(info.check !== undefined ? { check: info.check } : {}),
              ...(info.runner !== undefined ? { runner: info.runner } : {}),
              ...(exitCode !== undefined ? { exitCode } : {}),
              ...(info.editedPath !== undefined && status === "ok"
                ? { editedPath: info.editedPath }
                : {}),
            });
          }
        }
      }
    }
  }

  return events;
}
