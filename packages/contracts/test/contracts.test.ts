import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { test } from "node:test";

import {
  AdapterHealthDtoSchema,
  AppStatusDtoSchema,
  EVIDENCE_STATUS_LABELS,
  FRESHNESS_LABELS,
  IpcRequestByMethodSchema,
  IpcResponseSchema,
  ReceiptDtoSchema,
  SessionSummaryDtoSchema,
  adapterHealthDisplay,
  canonicalJson,
  deterministicEventId,
  evidenceStatusLabel,
  freshnessLabel,
  parseCheckResultReportedPayload,
  parseEventEnvelope,
  parseIpcRequest,
  parsePayloadForEventType,
  parseWorkspaceChangeObservedPayload,
  payloadHash,
  verifyPayloadHash,
} from "../src/index.ts";

const VALID_PAYLOAD: Record<string, unknown> = {
  workspace_label_hash: "ws-hash-1",
};

function validEnvelope(overrides: Record<string, unknown> = {}): Record<string, unknown> {
  const payload = VALID_PAYLOAD;
  return {
    event_id: "evt-1",
    schema_version: 1,
    source: {
      adapter_id: "opencode",
      adapter_version: "0.1.0",
      agent_version: null,
      source_kind: "session-log",
      source_ref_hash: "source-hash-1",
    },
    session_id: "session-1",
    observed_at: "2026-01-01T10:00:00.000Z",
    source_at: null,
    provenance: "P",
    event_type: "session.started",
    payload,
    payload_hash: payloadHash(payload),
    redaction_state: "no-sensitive-fields",
    ...overrides,
  };
}

void test("accepts a valid envelope", () => {
  const result = parseEventEnvelope(validEnvelope());
  assert.equal(result.ok, true);
  if (result.ok) {
    assert.equal(result.value.schema_version, 1);
    assert.equal(result.value.event_type, "session.started");
    assert.equal(result.value.session_id, "session-1");
    assert.equal(verifyPayloadHash(result.value), true);
  }
});

void test("rejects a missing required field", () => {
  const envelope = validEnvelope();
  delete envelope["session_id"];
  const result = parseEventEnvelope(envelope);
  assert.equal(result.ok, false);
  if (!result.ok) {
    assert.ok(result.error.issues.length > 0);
    assert.ok(result.error.issues.some((issue) => issue.path.includes("session_id")));
  }
});

void test("rejects a wrong schema_version", () => {
  const result = parseEventEnvelope(validEnvelope({ schema_version: 2 }));
  assert.equal(result.ok, false);
});

void test("rejects unknown provenance and event_type values", () => {
  assert.equal(parseEventEnvelope(validEnvelope({ provenance: "X" })).ok, false);
  assert.equal(parseEventEnvelope(validEnvelope({ event_type: "session.exploded" })).ok, false);
  assert.equal(parseEventEnvelope(null).ok, false);
  assert.equal(parseEventEnvelope("nope").ok, false);
});

void test("never throws on hostile input", () => {
  const hostile = {
    get session_id(): never {
      throw new Error("boom");
    },
  };
  const result = parseEventEnvelope(hostile);
  assert.equal(result.ok, false);
});

void test("accepts a valid check result payload", () => {
  const result = parseCheckResultReportedPayload({
    runner: "vitest",
    result: "passed",
    passed: 3,
    failed: 0,
    skipped: 1,
    exit_code: 0,
    truncated: false,
  });
  assert.equal(result.ok, true);
  if (result.ok) assert.equal(result.value.result, "passed");
});

void test("rejects malformed check payloads", () => {
  assert.equal(parseCheckResultReportedPayload({ result: "ok" }).ok, false);
  assert.equal(parseCheckResultReportedPayload({ passed: 1 }).ok, false);
  assert.equal(parseCheckResultReportedPayload({ result: "passed", passed: -1 }).ok, false);
  assert.equal(parseCheckResultReportedPayload({ result: "passed", passed: 1.5 }).ok, false);
});

void test("bounds workspace change paths at 200", () => {
  const ok = parseWorkspaceChangeObservedPayload({
    paths: Array.from({ length: 200 }, (_v, i) => `f${String(i)}`),
    change_kind: "modified",
  });
  assert.equal(ok.ok, true);
  const tooMany = parseWorkspaceChangeObservedPayload({
    paths: Array.from({ length: 201 }, (_v, i) => `f${String(i)}`),
    change_kind: "modified",
  });
  assert.equal(tooMany.ok, false);
});

void test("dispatches payload parsers by event type", () => {
  assert.equal(parsePayloadForEventType("source.health_changed", { health: "degraded" }).ok, true);
  assert.equal(parsePayloadForEventType("source.health_changed", { health: "fine" }).ok, false);
  assert.equal(parsePayloadForEventType("git.commit_observed", { anything: 1 }).ok, true);
});

void test("payloadHash is canonical-JSON sha256 (key order independent)", () => {
  const expected = createHash("sha256").update('{"a":2,"b":1}', "utf8").digest("hex");
  assert.equal(payloadHash({ b: 1, a: 2 }), expected);
  assert.equal(payloadHash({ a: 2, b: 1 }), expected);
  assert.equal(canonicalJson({ b: { d: 4, c: 3 }, a: [1, 2] }), '{"a":[1,2],"b":{"c":3,"d":4}}');
});

void test("payloadHash changes with payload content and is deterministic", () => {
  assert.notEqual(payloadHash({ a: 1 }), payloadHash({ a: 2 }));
  assert.equal(payloadHash({ a: 1 }), payloadHash({ a: 1 }));
  assert.match(payloadHash({}), /^[0-9a-f]{64}$/);
});

void test("deterministicEventId follows the CONTRACTS formula", () => {
  const expected = createHash("sha256")
    .update("opencode" + "srchash" + "cursor-7" + "rec-42", "utf8")
    .digest("hex");
  const fromObject = deterministicEventId({
    adapter_id: "opencode",
    source_ref_hash: "srchash",
    cursor: "cursor-7",
    record_identity: "rec-42",
  });
  const fromPositional = deterministicEventId("opencode", "srchash", "cursor-7", "rec-42");
  assert.equal(fromObject, expected);
  assert.equal(fromPositional, expected);
  assert.notEqual(deterministicEventId("opencode", "srchash", "cursor-8", "rec-42"), expected);
});

void test("evidence labels are the exact F0 strings", () => {
  assert.deepEqual(EVIDENCE_STATUS_LABELS, {
    observed_pass: "Observed pass",
    observed_failure: "Observed failure",
    stale: "Stale",
    no_check_observed: "No check observed",
    unclear: "Unclear",
    not_evaluated: "Not evaluated",
  });
  assert.equal(evidenceStatusLabel("observed_pass"), "Observed pass");
  assert.equal(evidenceStatusLabel("not_evaluated"), "Not evaluated");
});

void test("freshness labels are the exact F0 strings", () => {
  assert.deepEqual(FRESHNESS_LABELS, {
    current: "Current relative to observed changes",
    stale: "Stale",
    unknown: "Unknown",
  });
  assert.equal(freshnessLabel("current"), "Current relative to observed changes");
});

void test("unknown enum values fall back safely", () => {
  assert.equal(evidenceStatusLabel("bogus_code"), "Unclear");
  assert.equal(evidenceStatusLabel(undefined), "Unclear");
  assert.equal(evidenceStatusLabel("toString"), "Unclear");
  assert.equal(freshnessLabel("bogus_code"), "Unknown");
  assert.equal(freshnessLabel(null), "Unknown");
});

void test("adapterHealthDisplay maps every DTO code to its F0 token (A0 mapping)", () => {
  const expected: Record<string, string> = {
    healthy: "healthy",
    degraded: "degraded",
    partial: "degraded",
    unsupported_version: "unsupported",
    permission_denied: "degraded",
    unavailable: "unavailable",
    disabled: "unavailable",
  };
  for (const [code, token] of Object.entries(expected)) {
    assert.deepEqual(adapterHealthDisplay(code), { token, label: token });
  }
  assert.deepEqual(adapterHealthDisplay("bogus_code"), {
    token: "unavailable",
    label: "unavailable",
  });
  assert.deepEqual(adapterHealthDisplay(undefined), {
    token: "unavailable",
    label: "unavailable",
  });
});

void test("accepts valid DTOs", () => {
  assert.equal(
    SessionSummaryDtoSchema.safeParse({
      session_id: "s1",
      lifecycle: "active",
      lifecycle_certainty: "explicit",
      title: null,
      workspace_label_hash: "ws",
      started_at: null,
      last_observed_at: "2026-01-01T10:00:00.000Z",
      finished_at: null,
      health: "healthy",
      association_confidence: "unknown",
      source_adapter_id: "opencode",
    }).success,
    true,
  );
  assert.equal(
    ReceiptDtoSchema.safeParse({
      session_id: "s1",
      revision: 1,
      lifecycle: "unknown",
      lifecycle_certainty: "unknown",
      workspace_label_hash: null,
      changed_paths: [],
      checks: [
        {
          check_id: "c1",
          runner: "vitest",
          status: "observed_pass",
          status_label: "Observed pass",
          freshness: "current",
          freshness_label: "Current relative to observed changes",
          source_at: null,
          passed: 1,
          failed: 0,
          skipped: 0,
          asserted: true,
          rule_ids: ["RULE-CHECK-1"],
        },
      ],
      unknowns: [],
      last_observed_at: null,
      health: "unavailable",
      rules_applied: ["RULE-CHECK-1"],
    }).success,
    true,
  );
  assert.equal(
    AppStatusDtoSchema.safeParse({
      version: 1,
      ready: true,
      source_count: 1,
      session_count: 2,
      last_observed_at: null,
    }).success,
    true,
  );
  assert.equal(
    AdapterHealthDtoSchema.safeParse({
      adapter_id: "opencode",
      adapter_version: null,
      health: "degraded",
      last_observed_at: null,
      source_ref_hash: null,
    }).success,
    true,
  );
});

void test("rejects DTOs with unknown enum codes", () => {
  assert.equal(
    SessionSummaryDtoSchema.safeParse({
      session_id: "s1",
      lifecycle: "sleeping",
      lifecycle_certainty: "explicit",
      title: null,
      workspace_label_hash: null,
      started_at: null,
      last_observed_at: null,
      finished_at: null,
      health: "healthy",
      association_confidence: "unknown",
      source_adapter_id: null,
    }).success,
    false,
  );
});

void test("AdapterHealthDto parses daemon-shaped additive capabilities and last_ingest", () => {
  const daemonSample = {
    adapter_id: "opencode",
    adapter_version: "0.1.0",
    health: "healthy",
    last_observed_at: "2026-01-01T12:00:00.000Z",
    source_ref_hash: "source-hash-1",
    capabilities: {
      discovery: true,
      session_identity: true,
      workspace_association: null,
      lifecycle: true,
      file_changes: false,
      check_evidence: false,
      permission_wait: null,
    },
    last_ingest: {
      files_discovered: 3,
      files_processed: 2,
      files_capped: 1,
      events_parsed: 10,
      events_inserted: 9,
      events_duplicates: 1,
      sessions_seen: 2,
      errors: 1,
      error_messages: ["boom"],
      truncated: false,
      started_at: "2026-01-01T11:59:59.000Z",
      finished_at: "2026-01-01T12:00:00.000Z",
      duration_ms: 42,
    },
  };
  const parsed = AdapterHealthDtoSchema.safeParse(daemonSample);
  assert.equal(parsed.success, true);
  if (parsed.success) {
    assert.equal(parsed.data.health, "healthy");
    assert.equal(parsed.data.capabilities?.workspace_association, null);
    assert.equal(parsed.data.capabilities?.permission_wait, null);
    assert.equal(parsed.data.last_ingest?.events_inserted, 9);
    assert.equal(parsed.data.last_ingest?.errors, 1);
  }

  assert.equal(
    AdapterHealthDtoSchema.safeParse({
      adapter_id: "opencode",
      adapter_version: null,
      health: "unavailable",
      last_observed_at: null,
      source_ref_hash: null,
    }).success,
    true,
  );
  assert.equal(
    AdapterHealthDtoSchema.safeParse({
      ...daemonSample,
      capabilities: null,
      last_ingest: null,
    }).success,
    true,
  );

  assert.equal(
    AdapterHealthDtoSchema.safeParse({
      ...daemonSample,
      capabilities: { discovery: true },
    }).success,
    false,
  );
  assert.equal(
    AdapterHealthDtoSchema.safeParse({
      ...daemonSample,
      last_ingest: { files_discovered: 1 },
    }).success,
    false,
  );
});

void test("accepts requests for every CONTRACTS method", () => {
  const cases: unknown[] = [
    { id: "1", method: "ping" },
    { id: "2", method: "get_app_status" },
    { id: "3", method: "list_sessions", params: { limit: 50 } },
    { id: "4", method: "get_receipt", params: { session_id: "s1" } },
    { id: "5", method: "list_sources", params: {} },
    { id: "6", method: "get_adapter_health", params: { adapter_id: "opencode" } },
    {
      id: "7",
      method: "export_receipt_markdown",
      params: { session_id: "s1" },
    },
    { id: "8", method: "delete_session", params: { session_id: "s1" } },
    { id: "9", method: "delete_all_local_history" },
  ];
  for (const input of cases) {
    assert.equal(parseIpcRequest(input).ok, true, JSON.stringify(input));
    assert.equal(IpcRequestByMethodSchema.safeParse(input).success, true);
  }
});

void test("rejects unknown methods and bad params", () => {
  assert.equal(parseIpcRequest({ id: "1", method: "execute", params: { cmd: "x" } }).ok, false);
  assert.equal(parseIpcRequest({ id: "1", method: "shell", params: {} }).ok, false);
  assert.equal(
    parseIpcRequest({
      id: "1",
      method: "list_sessions",
      params: { limit: 0 },
    }).ok,
    false,
  );
  assert.equal(
    parseIpcRequest({
      id: "1",
      method: "list_sessions",
      params: { limit: 201 },
    }).ok,
    false,
  );
  assert.equal(parseIpcRequest({ id: "1", method: "get_receipt", params: {} }).ok, false);
  assert.equal(parseIpcRequest({ id: "1", method: "ping", params: { extra: 1 } }).ok, false);
});

void test("accepts success and error responses", () => {
  assert.equal(
    IpcResponseSchema.safeParse({
      id: "1",
      ok: true,
      result: { pong: true, version: 1 },
    }).success,
    true,
  );
  assert.equal(
    IpcResponseSchema.safeParse({
      id: "1",
      ok: false,
      error: { code: "not_found", message: "missing" },
    }).success,
    true,
  );
  assert.equal(IpcResponseSchema.safeParse({ id: "1", ok: false }).success, false);
});
