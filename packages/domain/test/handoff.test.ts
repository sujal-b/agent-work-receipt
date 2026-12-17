import assert from "node:assert/strict";
import { test } from "node:test";

import { deterministicEventId, payloadHash } from "@awr/contracts";
import type { EventEnvelope, EventType, Provenance } from "@awr/contracts";

import { evidenceLabel, freshnessLabel, generateHandoff, projectReceipt } from "../src/index.ts";
import type { ReceiptProjection } from "../src/index.ts";

const T0 = "2026-01-01T10:00:00.000Z";
const T1 = "2026-01-01T11:00:00.000Z";

let counter = 100;

function evt(opts: {
  event_type: EventType;
  payload?: Record<string, unknown>;
  observed_at?: string;
  source_at?: string | null;
  provenance?: Provenance;
}): EventEnvelope {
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
    session_id: "session-9",
    observed_at: opts.observed_at ?? T0,
    source_at: opts.source_at ?? null,
    provenance: opts.provenance ?? "P",
    event_type: opts.event_type,
    payload,
    payload_hash: payloadHash(payload),
    redaction_state: "no-sensitive-fields",
  };
}

function sampleProjection(): ReceiptProjection {
  return projectReceipt(
    [
      evt({
        event_type: "session.started",
        payload: { workspace_label_hash: "ws-hash-9" },
      }),
      evt({
        event_type: "workspace.change_observed",
        payload: { paths: ["src/a.ts"], change_kind: "modified" },
        observed_at: T1,
      }),
      evt({
        event_type: "check.result_reported",
        payload: { runner: "vitest", result: "failed", passed: 1, failed: 2 },
        observed_at: T1,
        source_at: T1,
      }),
      evt({
        event_type: "observation.unsupported_event",
        payload: { source_type: "mystery.type", reason: "no parser" },
        observed_at: T1,
      }),
    ],
    { revision: 7 },
  );
}

test("render exact F0 strings with safe fallbacks", () => {
  assert.equal(evidenceLabel("observed_pass"), "Observed pass");
  assert.equal(evidenceLabel("observed_failure"), "Observed failure");
  assert.equal(evidenceLabel("nope"), "Unclear");
  assert.equal(freshnessLabel("current"), "Current relative to observed changes");
  assert.equal(freshnessLabel("stale"), "Stale");
  assert.equal(freshnessLabel("nope"), "Unknown");
});

test("contains title, workspace, changes, checks, unknowns, Not evaluated, next step", () => {
  const handoff = generateHandoff(sampleProjection(), "Fix parser");
  assert.ok(handoff.includes("# Fix parser"));
  assert.ok(handoff.includes("ws-hash-9"));
  assert.ok(handoff.includes("src/a.ts"));
  assert.ok(handoff.includes("vitest"));
  assert.ok(handoff.includes("Observed failure"));
  assert.ok(handoff.includes("Current relative to observed changes"));
  assert.ok(handoff.includes("mystery.type"));
  assert.ok(handoff.includes("Not evaluated"));
  assert.ok(handoff.includes("Next:"));
});

test("lists known failures separately", () => {
  const handoff = generateHandoff(sampleProjection(), "Fix parser");
  const failuresSection = handoff.split("## Known failures")[1] ?? "";
  assert.ok(failuresSection.includes("vitest"));
  assert.ok(failuresSection.includes("failed: 2"));
});

test("failed check gone stale still appears in Known failures (A0 ruling)", () => {
  const projection = projectReceipt(
    [
      evt({
        event_type: "session.started",
        payload: { workspace_label_hash: "ws-hash-9" },
      }),
      evt({
        event_type: "check.result_reported",
        payload: { runner: "vitest", result: "failed", passed: 1, failed: 2 },
        observed_at: T1,
        source_at: T1,
      }),
      evt({
        event_type: "workspace.change_observed",
        payload: { paths: ["src/b.ts"], change_kind: "modified" },
        observed_at: "2026-01-01T12:00:00.000Z",
      }),
    ],
    { revision: 3 },
  );
  assert.equal(projection.checks[0]?.status, "stale");
  assert.equal(projection.checks[0]?.freshness, "stale");
  assert.equal(projection.checks[0]?.failed, 2);

  const handoff = generateHandoff(projection, "Stale failure");
  const checksSection = handoff.split("## Checks")[1]?.split("## Known failures")[0] ?? "";
  assert.ok(checksSection.includes("vitest"));
  assert.ok(checksSection.includes("Stale"));
  const failuresSection = handoff.split("## Known failures")[1]?.split("## Unknowns")[0] ?? "";
  assert.ok(failuresSection.includes("vitest"));
  assert.ok(failuresSection.includes("failed: 2"));
});

test("never emits the reserved gate-pass wording", () => {
  const banned = ["Veri", "fied"].join("");
  const handoff = generateHandoff(sampleProjection(), "Fix parser");
  assert.equal(handoff.includes(banned), false);
  const empty = generateHandoff(projectReceipt([], { revision: 1 }), "Empty");
  assert.equal(empty.includes(banned), false);
});

test("no-check handoff states No check observed", () => {
  const projection = projectReceipt(
    [
      evt({
        event_type: "session.started",
        payload: { workspace_label_hash: "ws-hash-9" },
      }),
    ],
    { revision: 1 },
  );
  const handoff = generateHandoff(projection, "Quiet task");
  assert.ok(handoff.includes("No check observed"));
  assert.ok(handoff.includes("Not evaluated"));
});

test("marks agent-asserted checks and is deterministic", () => {
  const projection = projectReceipt(
    [
      evt({
        event_type: "session.started",
        payload: { workspace_label_hash: "ws-hash-9" },
      }),
      evt({
        event_type: "check.result_reported",
        payload: { runner: "agent-runner", result: "passed", passed: 5 },
        observed_at: T1,
        source_at: T1,
        provenance: "A",
      }),
    ],
    { revision: 2 },
  );
  const a = generateHandoff(projection, "Asserted");
  const b = generateHandoff(projection, "Asserted");
  assert.equal(a, b);
  assert.ok(a.includes("agent-asserted"));
  assert.ok(a.includes("Observed pass"));
});
