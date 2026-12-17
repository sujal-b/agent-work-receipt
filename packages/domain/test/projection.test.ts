import assert from "node:assert/strict";
import { test } from "node:test";

import { deterministicEventId, payloadHash } from "@awr/contracts";
import type { EventEnvelope, EventType, Provenance } from "@awr/contracts";

import { projectReceipt } from "../src/index.ts";

const T0 = "2026-01-01T10:00:00.000Z";
const T1 = "2026-01-01T11:00:00.000Z";
const T2 = "2026-01-01T12:00:00.000Z";

let counter = 0;

interface EventOpts {
  event_type: EventType;
  payload?: Record<string, unknown>;
  observed_at?: string;
  source_at?: string | null;
  provenance?: Provenance;
  session_id?: string;
}

function evt(opts: EventOpts): EventEnvelope {
  counter += 1;
  const payload = opts.payload ?? {};
  return {
    event_id: deterministicEventId(
      "opencode",
      "source-hash",
      `cursor-${String(counter)}`,
      `rec-${String(counter)}`,
    ),
    schema_version: 1,
    source: {
      adapter_id: "opencode",
      adapter_version: "0.1.0",
      agent_version: null,
      source_kind: "session-log",
      source_ref_hash: "source-hash",
    },
    session_id: opts.session_id ?? "session-1",
    observed_at: opts.observed_at ?? T0,
    source_at: opts.source_at ?? null,
    provenance: opts.provenance ?? "P",
    event_type: opts.event_type,
    payload,
    payload_hash: payloadHash(payload),
    redaction_state: "no-sensitive-fields",
  };
}

function started(observedAt: string = T0): EventEnvelope {
  return evt({
    event_type: "session.started",
    payload: { workspace_label_hash: "ws-hash-1" },
    observed_at: observedAt,
  });
}

function passedCheck(sourceAt: string | null): EventEnvelope {
  return evt({
    event_type: "check.result_reported",
    payload: { runner: "vitest", result: "passed", passed: 3, failed: 0 },
    observed_at: T1,
    source_at: sourceAt,
  });
}

function changeObserved(paths: string[], observedAt: string): EventEnvelope {
  return evt({
    event_type: "workspace.change_observed",
    payload: { paths, change_kind: "modified" },
    observed_at: observedAt,
  });
}

test("started maps to active with explicit certainty", () => {
  const p = projectReceipt([started()], { revision: 1 });
  assert.equal(p.lifecycle, "active");
  assert.equal(p.lifecycle_certainty, "explicit");
  assert.equal(p.session_id, "session-1");
  assert.equal(p.revision, 1);
  assert.equal(p.workspace_label_hash, "ws-hash-1");
});

test("waiting_reported is the latest lifecycle when last", () => {
  const p = projectReceipt(
    [started(), evt({ event_type: "session.waiting_reported", observed_at: T1 })],
    { revision: 2 },
  );
  assert.equal(p.lifecycle, "waiting_reported");
  assert.equal(p.lifecycle_certainty, "explicit");
});

test("waiting_reported with provenance I yields inferred certainty (A0 ruling)", () => {
  const p = projectReceipt(
    [
      started(),
      evt({
        event_type: "session.waiting_reported",
        observed_at: T1,
        provenance: "I",
      }),
    ],
    { revision: 2 },
  );
  assert.equal(p.lifecycle, "waiting_reported");
  assert.equal(p.lifecycle_certainty, "inferred");
});

test("waiting_reported with provenance P yields explicit certainty (regression)", () => {
  const p = projectReceipt(
    [
      started(),
      evt({
        event_type: "session.waiting_reported",
        observed_at: T1,
        provenance: "P",
      }),
    ],
    { revision: 2 },
  );
  assert.equal(p.lifecycle, "waiting_reported");
  assert.equal(p.lifecycle_certainty, "explicit");

  const asserted = projectReceipt(
    [
      started(),
      evt({
        event_type: "session.waiting_reported",
        observed_at: T1,
        provenance: "A",
      }),
    ],
    { revision: 2 },
  );
  assert.equal(asserted.lifecycle_certainty, "explicit");
});

test("finished_reported wins when last", () => {
  const p = projectReceipt(
    [
      started(),
      evt({ event_type: "session.activity_observed", observed_at: T1 }),
      evt({ event_type: "session.finished_reported", observed_at: T2 }),
    ],
    { revision: 3 },
  );
  assert.equal(p.lifecycle, "finished_reported");
  assert.equal(p.lifecycle_certainty, "explicit");
});

test("no lifecycle events means unknown lifecycle", () => {
  const p = projectReceipt([], { revision: 1 });
  assert.equal(p.lifecycle, "unknown");
  assert.equal(p.lifecycle_certainty, "unknown");
  assert.equal(p.session_id, "");
  assert.equal(p.last_observed_at, null);
  assert.equal(p.health, "unavailable");
});

test("unions paths deduped in first-seen order", () => {
  const p = projectReceipt(
    [started(), changeObserved(["a.ts", "b.ts"], T1), changeObserved(["b.ts", "c.ts", "a.ts"], T2)],
    { revision: 1 },
  );
  assert.deepEqual(p.changed_paths, ["a.ts", "b.ts", "c.ts"]);
});

test("bounds changed paths at 200 entries", () => {
  const many = Array.from({ length: 150 }, (_v, i) => `f${String(i)}.ts`);
  const more = Array.from({ length: 150 }, (_v, i) => `g${String(i)}.ts`);
  const p = projectReceipt([started(), changeObserved(many, T1), changeObserved(more, T2)], {
    revision: 1,
  });
  assert.equal(p.changed_paths.length, 200);
  assert.ok(p.unknowns.some((u) => u.includes("truncated")));
});

test("pass then later same-session change is stale", () => {
  const p = projectReceipt([started(), passedCheck(T1), changeObserved(["x.ts"], T2)], {
    revision: 1,
  });
  assert.equal(p.checks.length, 1);
  assert.equal(p.checks[0]?.freshness, "stale");
  assert.equal(p.checks[0]?.status, "stale");
});

test("pass with no later change is current observed_pass", () => {
  const p = projectReceipt([started(), changeObserved(["x.ts"], T0), passedCheck(T1)], {
    revision: 1,
  });
  assert.equal(p.checks[0]?.status, "observed_pass");
  assert.equal(p.checks[0]?.freshness, "current");
  assert.equal(p.checks[0]?.passed, 3);
  assert.equal(p.checks[0]?.runner, "vitest");
});

test("later change in another session does not stale the check", () => {
  const other = evt({
    event_type: "workspace.change_observed",
    payload: { paths: ["y.ts"], change_kind: "modified" },
    observed_at: T2,
    session_id: "session-2",
  });
  const p = projectReceipt([started(), passedCheck(T1), other], {
    revision: 1,
  });
  assert.equal(p.checks[0]?.freshness, "current");
  assert.equal(p.checks[0]?.status, "observed_pass");
});

test("check without source_at has unknown freshness", () => {
  const p = projectReceipt([started(), passedCheck(null), changeObserved(["x.ts"], T2)], {
    revision: 1,
  });
  assert.equal(p.checks[0]?.freshness, "unknown");
  assert.equal(p.checks[0]?.status, "observed_pass");
  assert.equal(p.checks[0]?.source_at, null);
});

test("check with unparseable source_at has unknown freshness", () => {
  const p = projectReceipt([started(), passedCheck("not-a-date")], {
    revision: 1,
  });
  assert.equal(p.checks[0]?.freshness, "unknown");
});

test("failed check maps to observed_failure", () => {
  const failed = evt({
    event_type: "check.result_reported",
    payload: { runner: "vitest", result: "failed", passed: 1, failed: 2 },
    observed_at: T1,
    source_at: T1,
  });
  const p = projectReceipt([started(), failed], { revision: 1 });
  assert.equal(p.checks[0]?.status, "observed_failure");
  assert.equal(p.checks[0]?.failed, 2);
});

test("malformed check payload maps to unclear", () => {
  const malformed = evt({
    event_type: "check.result_reported",
    payload: { runner: "vitest", result: "passed", passed: "three" },
    observed_at: T1,
    source_at: T1,
  });
  const p = projectReceipt([started(), malformed], { revision: 1 });
  assert.equal(p.checks[0]?.status, "unclear");
  assert.equal(p.checks[0]?.passed, null);

  const missingResult = evt({
    event_type: "check.result_reported",
    payload: { runner: "vitest" },
    observed_at: T1,
    source_at: T1,
  });
  const p2 = projectReceipt([started(), missingResult], { revision: 1 });
  assert.equal(p2.checks[0]?.status, "unclear");
});

test("agent-asserted checks keep the asserted marker", () => {
  const asserted = evt({
    event_type: "check.result_reported",
    payload: { runner: "agent", result: "passed", passed: 9 },
    observed_at: T1,
    source_at: T1,
    provenance: "A",
  });
  const p = projectReceipt([started(), asserted], { revision: 1 });
  assert.equal(p.checks[0]?.asserted, true);
  assert.equal(p.checks[0]?.status, "observed_pass");

  const p2 = projectReceipt([started(), passedCheck(T1)], { revision: 1 });
  assert.equal(p2.checks[0]?.asserted, false);
});

test("rules_applied lists RULE-CHECK-1 and RULE-FRESH-1 when checks exist", () => {
  const p = projectReceipt([started(), passedCheck(T1)], { revision: 1 });
  assert.deepEqual(p.rules_applied, ["RULE-CHECK-1", "RULE-FRESH-1"]);
  assert.deepEqual(p.checks[0]?.rule_ids, ["RULE-CHECK-1", "RULE-FRESH-1"]);
});

test("no checks means empty checks plus an unknown note", () => {
  const p = projectReceipt([started()], { revision: 1 });
  assert.deepEqual(p.checks, []);
  assert.ok(p.unknowns.some((u) => u.includes("No check observed")));
  assert.deepEqual(p.rules_applied, []);
});

test("missing workspace is noted in unknowns", () => {
  const p = projectReceipt([evt({ event_type: "session.activity_observed", observed_at: T0 })], {
    revision: 1,
  });
  assert.equal(p.workspace_label_hash, null);
  assert.equal(p.lifecycle, "active");
  assert.equal(p.lifecycle_certainty, "inferred");
  assert.ok(p.unknowns.some((u) => u.includes("Workspace")));
});

test("unsupported events are counted and described by source_type", () => {
  const first = evt({
    event_type: "observation.unsupported_event",
    payload: { source_type: "mystery.type", reason: "no parser" },
    observed_at: T1,
  });
  const second = evt({
    event_type: "observation.unsupported_event",
    payload: { source_type: "mystery.type", reason: "no parser" },
    observed_at: T2,
  });
  const p = projectReceipt([started(), first, second], { revision: 1 });
  const note = p.unknowns.find((u) => u.includes("mystery.type"));
  if (note === undefined) {
    assert.fail("unsupported event note missing from unknowns");
  } else {
    assert.ok(note.includes("2"));
  }
});

test("runtime-unknown event types are surfaced, never dropped", () => {
  const alien = {
    ...started(),
    event_type: "alien.event",
  } as unknown as EventEnvelope;
  const p = projectReceipt([started(), alien], { revision: 1 });
  assert.ok(p.unknowns.some((u) => u.includes("alien.event")));
});

test("health comes from the latest health_changed event", () => {
  const healthy = evt({
    event_type: "source.health_changed",
    payload: { health: "healthy" },
    observed_at: T1,
  });
  const degraded = evt({
    event_type: "source.health_changed",
    payload: { health: "degraded" },
    observed_at: T2,
  });
  const p = projectReceipt([started(), healthy, degraded], { revision: 1 });
  assert.equal(p.health, "degraded");
  assert.ok(p.unknowns.some((u) => u.includes("degraded") && u.includes("health")));
});

test("truncated opt surfaces exact unknown and RULE-TRUNC-1, other fields intact", () => {
  const p = projectReceipt([started(), passedCheck(T1)], {
    revision: 5,
    truncated: { total_events: 5, evaluated_events: 2 },
  });
  const expected =
    "Evidence truncated: this receipt covers the first 2 of 5 events; later events were not evaluated.";
  assert.deepEqual(
    p.unknowns.filter((u) => u === expected),
    [expected],
  );
  assert.equal(p.lifecycle, "active");
  assert.equal(p.checks[0]?.status, "observed_pass");
  assert.equal(p.workspace_label_hash, "ws-hash-1");
  assert.deepEqual(p.rules_applied, ["RULE-CHECK-1", "RULE-FRESH-1", "RULE-TRUNC-1"]);
});

test("equal total/evaluated counts surface no truncation unknown or rule", () => {
  const p = projectReceipt([started(), passedCheck(T1)], {
    revision: 5,
    truncated: { total_events: 2, evaluated_events: 2 },
  });
  assert.equal(
    p.unknowns.some((u) => u.includes("Evidence truncated")),
    false,
  );
  assert.deepEqual(p.rules_applied, ["RULE-CHECK-1", "RULE-FRESH-1"]);
});

test("absent truncated opt leaves rules_applied unchanged", () => {
  const p = projectReceipt([started(), passedCheck(T1)], { revision: 5 });
  assert.equal(
    p.unknowns.some((u) => u.includes("Evidence truncated")),
    false,
  );
  assert.deepEqual(p.rules_applied, ["RULE-CHECK-1", "RULE-FRESH-1"]);

  const noChecks = projectReceipt([started()], {
    revision: 6,
    truncated: { total_events: 9, evaluated_events: 1 },
  });
  assert.deepEqual(noChecks.rules_applied, ["RULE-TRUNC-1"]);
  assert.ok(
    noChecks.unknowns.includes(
      "Evidence truncated: this receipt covers the first 1 of 9 events; later events were not evaluated.",
    ),
  );
});

test("projection is deterministic", () => {
  const events = [started(), passedCheck(T1), changeObserved(["x.ts"], T2)];
  const a = projectReceipt(events, { revision: 4 });
  const b = projectReceipt(events, { revision: 4 });
  assert.deepEqual(a, b);
  assert.equal(a.last_observed_at, T2);
});
