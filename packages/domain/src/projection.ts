import { AdapterHealthSchema } from "@awr/contracts";
import type {
  AdapterHealth,
  EventEnvelope,
  EvidenceStatusCode,
  Freshness,
  LifecycleCertainty,
  SessionLifecycle,
} from "@awr/contracts";

import {
  RULE_CHECK_1,
  RULE_FRESH_1,
  buildProjectedChecks,
  nonEmptyString,
  parseTimeMs,
} from "./projection-checks.ts";
import type { ChangeStamp, ProjectedCheck } from "./projection-checks.ts";

export type { AdapterHealth, Freshness, LifecycleCertainty, ProjectedCheck, SessionLifecycle };
export type EvidenceStatus = EvidenceStatusCode;
export { RULE_CHECK_1, RULE_FRESH_1 };

export const RULE_TRUNC_1 = "RULE-TRUNC-1";

export interface ProjectReceiptOptions {
  revision: number;
  truncated?: { total_events: number; evaluated_events: number };
}

export const MAX_CHANGED_PATHS = 200;

export interface ReceiptProjection {
  session_id: string;
  revision: number;
  lifecycle: SessionLifecycle;
  lifecycle_certainty: LifecycleCertainty;
  workspace_label_hash: string | null;
  changed_paths: string[];
  checks: ProjectedCheck[];
  unknowns: string[];
  last_observed_at: string | null;
  health: AdapterHealth;
  rules_applied: string[];
}

interface UnsupportedGroup {
  count: number;
  reason: string | null;
}

export function projectReceipt(
  events: readonly EventEnvelope[],
  opts: ProjectReceiptOptions,
): ReceiptProjection {
  const first = events[0];
  const sessionId =
    first !== undefined && typeof first.session_id === "string" ? first.session_id : "";

  let lifecycle: SessionLifecycle = "unknown";
  let lifecycleCertainty: LifecycleCertainty = "unknown";
  let workspaceLabelHash: string | null = null;
  let lastObservedAt: string | null = null;

  const changedPaths: string[] = [];
  const changedPathSet = new Set<string>();
  let changedPathsTruncated = false;
  let malformedChangePaths = false;
  const changeStamps: ChangeStamp[] = [];

  const checkEvents: EventEnvelope[] = [];

  let healthSeen = false;
  let latestHealth: AdapterHealth | null = null;
  let latestHealthMalformed = false;

  const unsupported = new Map<string, UnsupportedGroup>();
  const noteUnsupported = (sourceType: string, reason: string | null): void => {
    const existing = unsupported.get(sourceType);
    if (existing !== undefined) {
      existing.count += 1;
      if (existing.reason === null && reason !== null) existing.reason = reason;
    } else {
      unsupported.set(sourceType, { count: 1, reason });
    }
  };

  for (const event of events) {
    const payload: Record<string, unknown> =
      event.payload !== null && typeof event.payload === "object" ? event.payload : {};

    const observedAt = nonEmptyString(event.observed_at);
    if (observedAt !== null) lastObservedAt = observedAt;

    switch (event.event_type) {
      case "session.started": {
        lifecycle = "active";
        lifecycleCertainty = "explicit";
        const hash = nonEmptyString(payload["workspace_label_hash"]);
        if (hash !== null) workspaceLabelHash = hash;
        break;
      }
      case "session.activity_observed": {
        lifecycle = "active";
        lifecycleCertainty = "inferred";
        break;
      }
      case "session.waiting_reported": {
        lifecycle = "waiting_reported";
        lifecycleCertainty = event.provenance === "I" ? "inferred" : "explicit";
        break;
      }
      case "session.finished_reported": {
        lifecycle = "finished_reported";
        lifecycleCertainty = "explicit";
        break;
      }
      case "workspace.association_observed": {
        const hash = nonEmptyString(payload["workspace_label_hash"]);
        if (hash !== null) workspaceLabelHash = hash;
        break;
      }
      case "workspace.change_observed": {
        changeStamps.push({
          session_id: event.session_id,
          observed_at_ms: parseTimeMs(event.observed_at),
        });
        const paths = payload["paths"];
        if (Array.isArray(paths)) {
          for (const entry of paths) {
            if (typeof entry !== "string" || entry.length === 0) continue;
            if (changedPathSet.has(entry)) continue;
            if (changedPaths.length >= MAX_CHANGED_PATHS) {
              changedPathsTruncated = true;
              continue;
            }
            changedPathSet.add(entry);
            changedPaths.push(entry);
          }
        } else if (paths !== undefined) {
          malformedChangePaths = true;
        }
        break;
      }
      case "source.health_changed": {
        healthSeen = true;
        const parsed = AdapterHealthSchema.safeParse(payload["health"]);
        if (parsed.success) {
          latestHealth = parsed.data;
          latestHealthMalformed = false;
        } else {
          latestHealth = null;
          latestHealthMalformed = true;
        }
        break;
      }
      case "check.result_reported": {
        checkEvents.push(event);
        break;
      }
      case "observation.unsupported_event": {
        const sourceType = nonEmptyString(payload["source_type"]) ?? "unknown";
        noteUnsupported(sourceType, nonEmptyString(payload["reason"]));
        break;
      }
      case "source.discovered":
      case "git.commit_observed":
      case "observation.gap_detected":
      case "receipt.revision_created":
      case "user.handoff_edited":
      case "user.receipt_exported": {
        break;
      }
      default: {
        const rawType: unknown = event.event_type;
        const sourceType = typeof rawType === "string" && rawType.length > 0 ? rawType : "unknown";
        noteUnsupported(sourceType, null);
        break;
      }
    }
  }

  const { checks, malformedSeen: malformedCheckSeen } = buildProjectedChecks(
    checkEvents,
    changeStamps,
  );

  const health: AdapterHealth =
    healthSeen && !latestHealthMalformed && latestHealth !== null ? latestHealth : "unavailable";

  const unknowns: string[] = [];
  for (const [sourceType, group] of unsupported) {
    const suffix = group.reason !== null ? ` - ${group.reason}` : "";
    unknowns.push(`Unsupported event (${sourceType}): observed ${group.count} time(s)${suffix}`);
  }
  if (workspaceLabelHash === null) {
    unknowns.push("Workspace association not observed.");
  }
  if (!healthSeen) {
    unknowns.push("Adapter health not observed; reported as unavailable.");
  } else if (latestHealthMalformed) {
    unknowns.push("Latest adapter health event was malformed; reported as unavailable.");
  } else if (health !== "healthy") {
    unknowns.push(`Adapter health is ${health}.`);
  }
  if (checkEvents.length === 0) {
    unknowns.push("No check observed in the observed events.");
  }
  if (malformedCheckSeen) {
    unknowns.push("One or more check results were malformed or truncated and marked unclear.");
  }
  if (malformedChangePaths) {
    unknowns.push("One or more workspace change events had malformed paths and were ignored.");
  }
  if (changedPathsTruncated) {
    unknowns.push(`Changed paths truncated at ${MAX_CHANGED_PATHS} entries.`);
  }

  const truncatedOpt = opts.truncated;
  const truncationSurfaced =
    truncatedOpt !== undefined && truncatedOpt.total_events > truncatedOpt.evaluated_events;
  if (truncationSurfaced) {
    const message = `Evidence truncated: this receipt covers the first ${truncatedOpt.evaluated_events} of ${truncatedOpt.total_events} events; later events were not evaluated.`;
    if (!unknowns.includes(message)) {
      unknowns.push(message);
    }
  }

  const rulesApplied: string[] = checkEvents.length > 0 ? [RULE_CHECK_1, RULE_FRESH_1] : [];
  if (truncationSurfaced) {
    rulesApplied.push(RULE_TRUNC_1);
  }

  return {
    session_id: sessionId,
    revision: opts.revision,
    lifecycle,
    lifecycle_certainty: lifecycleCertainty,
    workspace_label_hash: workspaceLabelHash,
    changed_paths: changedPaths,
    checks,
    unknowns,
    last_observed_at: lastObservedAt,
    health,
    rules_applied: rulesApplied,
  };
}
