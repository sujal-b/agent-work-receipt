import type { EventEnvelope, EvidenceStatusCode, Freshness } from "@awr/contracts";

export type EvidenceStatus = EvidenceStatusCode;

export const RULE_CHECK_1 = "RULE-CHECK-1";
export const RULE_FRESH_1 = "RULE-FRESH-1";

export interface ProjectedCheck {
  check_id: string;
  runner: string | null;
  status: EvidenceStatus;
  freshness: Freshness;
  source_at: string | null;
  passed: number | null;
  failed: number | null;
  skipped: number | null;
  asserted: boolean;
  rule_ids: string[];
}

export interface ChangeStamp {
  session_id: string;
  observed_at_ms: number | null;
}

export function parseTimeMs(value: unknown): number | null {
  if (typeof value !== "string" || value.trim() === "") return null;
  const ms = Date.parse(value);
  return Number.isFinite(ms) ? ms : null;
}

export function nonEmptyString(value: unknown): string | null {
  return typeof value === "string" && value.length > 0 ? value : null;
}

function validCount(value: unknown): { count: number | null; malformed: boolean } {
  if (value === undefined) return { count: null, malformed: false };
  if (
    typeof value === "number" &&
    Number.isFinite(value) &&
    Number.isInteger(value) &&
    value >= 0
  ) {
    return { count: value, malformed: false };
  }
  return { count: null, malformed: true };
}

export function buildProjectedChecks(
  checkEvents: readonly EventEnvelope[],
  changeStamps: readonly ChangeStamp[],
): { checks: ProjectedCheck[]; malformedSeen: boolean } {
  const checks: ProjectedCheck[] = [];
  let malformedSeen = false;

  for (const event of checkEvents) {
    const payload: Record<string, unknown> =
      event.payload !== null && typeof event.payload === "object" ? event.payload : {};

    let malformed = false;

    let runner: string | null = null;
    const runnerRaw = payload["runner"];
    if (runnerRaw !== undefined) {
      const value = nonEmptyString(runnerRaw);
      if (value !== null) {
        runner = value;
      } else {
        malformed = true;
      }
    }

    const passed = validCount(payload["passed"]);
    const failed = validCount(payload["failed"]);
    const skipped = validCount(payload["skipped"]);
    if (passed.malformed || failed.malformed || skipped.malformed) {
      malformed = true;
    }

    const exitCodeRaw = payload["exit_code"];
    if (
      exitCodeRaw !== undefined &&
      exitCodeRaw !== null &&
      !(
        typeof exitCodeRaw === "number" &&
        Number.isFinite(exitCodeRaw) &&
        Number.isInteger(exitCodeRaw)
      )
    ) {
      malformed = true;
    }

    const truncatedRaw = payload["truncated"];
    if (truncatedRaw !== undefined && typeof truncatedRaw !== "boolean") {
      malformed = true;
    }
    if (truncatedRaw === true) {
      malformed = true;
    }

    const resultRaw = payload["result"];
    let baseStatus: EvidenceStatus;
    if (!malformed && resultRaw === "passed") {
      baseStatus = "observed_pass";
    } else if (!malformed && resultRaw === "failed") {
      baseStatus = "observed_failure";
    } else {
      baseStatus = "unclear";
      malformed = true;
    }
    if (malformed) malformedSeen = true;

    const sourceAtMs = parseTimeMs(event.source_at);
    let freshness: Freshness;
    if (sourceAtMs === null) {
      freshness = "unknown";
    } else {
      const stale = changeStamps.some(
        (stamp) =>
          stamp.session_id === event.session_id &&
          stamp.observed_at_ms !== null &&
          stamp.observed_at_ms > sourceAtMs,
      );
      freshness = stale ? "stale" : "current";
    }

    const status: EvidenceStatus =
      baseStatus === "unclear" ? "unclear" : freshness === "stale" ? "stale" : baseStatus;

    checks.push({
      check_id: event.event_id,
      runner,
      status,
      freshness,
      source_at: nonEmptyString(event.source_at),
      passed: passed.count,
      failed: failed.count,
      skipped: skipped.count,
      asserted: event.provenance === "A",
      rule_ids: [RULE_CHECK_1, RULE_FRESH_1],
    });
  }

  return { checks, malformedSeen };
}
