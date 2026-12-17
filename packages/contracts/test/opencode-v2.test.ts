import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import {
  OPENCODE_PINNED_VERSION,
  OpenCodeDataArrayResponseSchema,
  OpenCodeErrorSchema,
  OpenCodeInfoSchema,
  OpenCodeObservedSseEventSchema,
  OpenCodeSessionActiveResponseSchema,
  OpenCodeSessionDetailResponseSchema,
  OpenCodeSessionDiffResponseSchema,
  OpenCodeSessionListResponseSchema,
  OpenCodeSessionMessagesResponseSchema,
  parseOpenCodeSseEvent,
} from "../src/opencode-v2.ts";

const here = path.dirname(fileURLToPath(import.meta.url));
const fixtureRoot = path.resolve(here, "../../../fixtures/opencode/v2.5.1");

function readJson(relPath: string): Record<string, unknown> {
  return JSON.parse(readFileSync(path.join(fixtureRoot, relPath), "utf8")) as Record<
    string,
    unknown
  >;
}

function readJsonl(relPath: string): unknown[] {
  return readFileSync(path.join(fixtureRoot, relPath), "utf8")
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0)
    .map((line) => JSON.parse(line) as unknown);
}

function percentile(values: readonly number[], p: number): number {
  if (values.length === 0) return 0;
  const sorted = [...values].sort((a, b) => a - b);
  const idx = Math.min(sorted.length - 1, Math.floor(sorted.length * p));
  return sorted[idx] ?? 0;
}

void test("validates captured OpenCode v2.5.1 /api/info and error responses", () => {
  const f = readJson("rest/info-and-errors.json");
  const info = OpenCodeInfoSchema.parse(f["info_200"]);
  assert.equal(info.version, OPENCODE_PINNED_VERSION);
  assert.equal(info.capabilities["persistentPty"], true);

  for (const key of ["unauthorized_401", "invalid_session_id_400", "session_not_found_404"]) {
    const err = OpenCodeErrorSchema.parse(f[key]);
    assert.ok(err._tag.length > 0);
  }
});

void test("validates /api/session/active idle {}, multi-session map, list, detail, diff, messages", () => {
  const f = readJson("rest/sessions-and-active.json");

  const idle = OpenCodeSessionActiveResponseSchema.parse(f["active_idle"]);
  assert.deepEqual(idle.data, {});

  const single = OpenCodeSessionActiveResponseSchema.parse(f["active_single"]);
  assert.equal(Object.keys(single.data).length, 1);

  const multi = OpenCodeSessionActiveResponseSchema.parse(f["active_concurrent_multi"]);
  assert.equal(Object.keys(multi.data).length, 2);

  const list = OpenCodeSessionListResponseSchema.parse(f["session_list_page"]);
  assert.equal(list.data.length, 3);
  assert.ok(list.data.some((s) => typeof s.parentID === "string"));
  assert.ok(list.data.some((s) => s.outcome === "failed"));

  const detail = OpenCodeSessionDetailResponseSchema.parse(f["session_detail_200"]);
  assert.equal(detail.data.model?.providerID, "opencode");

  assert.equal(OpenCodeDataArrayResponseSchema.parse(f["permission_empty_200"]).data.length, 0);
  assert.equal(OpenCodeDataArrayResponseSchema.parse(f["form_empty_200"]).data.length, 0);

  const gitDiff = OpenCodeSessionDiffResponseSchema.parse(f["diff_git_modified_200"]);
  assert.equal(gitDiff.data.length, 1);
  assert.equal(gitDiff.data[0]?.status, "modified");

  const nonGitDiff = OpenCodeSessionDiffResponseSchema.parse(f["diff_non_git_empty_200"]);
  assert.equal(nonGitDiff.data.length, 0);

  const msgs = OpenCodeSessionMessagesResponseSchema.parse(f["messages_sample_200"]);
  assert.equal(msgs.data.length, 3);
  assert.equal(msgs.data[2]?.type, "idle");
});

void test("validates all captured SSE fixtures and tolerates unknown future events", () => {
  const files = [
    "sse/lifecycle-and-tools.jsonl",
    "sse/tool-error-and-execution-failed.jsonl",
    "sse/subagent-and-form.jsonl",
  ];

  const observedTypes = new Set<string>();
  for (const rel of files) {
    const rows = readJsonl(rel);
    assert.ok(rows.length > 0, `${rel} must contain events`);
    for (const row of rows) {
      const parsed = parseOpenCodeSseEvent(row);
      assert.equal(parsed.ok, true, `${rel}: ${JSON.stringify(row).slice(0, 120)}`);
      if (parsed.ok) {
        observedTypes.add(parsed.value.type);
        if (
          OpenCodeObservedSseEventSchema.options.some(
            (opt) => opt.shape.type.value === parsed.value.type,
          )
        ) {
          OpenCodeObservedSseEventSchema.parse(row);
        }
      }
    }
  }

  assert.ok(observedTypes.has("session.execution.succeeded"));
  assert.ok(observedTypes.has("session.execution.failed"));
  assert.ok(observedTypes.has("session.tool.failed"));
  assert.ok(observedTypes.has("form.created"));
  assert.ok(observedTypes.has("form.cancelled"));

  const unknownFuture = parseOpenCodeSseEvent({
    id: "evt_future_1",
    created: 1797361999000,
    type: "session.compaction.started",
    data: { sessionID: "ses_abc" },
  });
  assert.equal(unknownFuture.ok, true);
});

void test("negative & adversarial: rejects corrupted REST/SSE shapes and resists hostile getters & prototype pollution", () => {
  // /api/session/active must reject arrays and malformed entries
  assert.equal(OpenCodeSessionActiveResponseSchema.safeParse({ data: [] }).success, false);
  assert.equal(OpenCodeSessionActiveResponseSchema.safeParse({ data: null }).success, false);
  assert.equal(
    OpenCodeSessionActiveResponseSchema.safeParse({ data: { ses_1: {} } }).success,
    false,
  );
  assert.equal(
    OpenCodeSessionActiveResponseSchema.safeParse({ data: { ses_1: { type: 42 } } }).success,
    false,
  );

  // /api/info must reject invalid version, non-positive pid, or non-boolean capabilities
  assert.equal(
    OpenCodeInfoSchema.safeParse({
      version: "",
      pid: 100,
      hostname: "h",
      urls: [],
      paths: {},
      capabilities: {},
    }).success,
    false,
  );
  assert.equal(
    OpenCodeInfoSchema.safeParse({
      version: "2.5.1",
      pid: -1,
      hostname: "h",
      urls: [],
      paths: {},
      capabilities: {},
    }).success,
    false,
  );
  assert.equal(
    OpenCodeInfoSchema.safeParse({
      version: "2.5.1",
      pid: 100,
      hostname: "h",
      urls: [],
      paths: {},
      capabilities: { pty: "yes" },
    }).success,
    false,
  );

  // SSE base & observed discriminated invariants must reject corrupted frames
  const badSseCases: unknown[] = [
    null,
    "not-an-object",
    123,
    {},
    { id: "", type: "session.created", data: {} },
    { id: "evt_1", type: "", data: {} },
    { id: "evt_1", type: "session.created", created: -5, data: { sessionID: "s", projectID: "p" } },
    {
      id: "evt_1",
      type: "session.created",
      created: 1.5,
      data: { sessionID: "s", projectID: "p" },
    },
    {
      id: "evt_1",
      type: "session.created",
      durable: { aggregateID: "s", seq: -1, version: 1 },
      data: { sessionID: "s", projectID: "p" },
    },
    // Observed variants must NOT pass base-only silently if they claim a known observed type with missing payload fields
    { id: "evt_1", type: "session.tool.input.started", data: { sessionID: "s", id: "c1" } },
    { id: "evt_1", type: "session.execution.failed", data: { sessionID: "s" } },
    { id: "evt_1", type: "form.created", data: {} },
  ];
  for (const bad of badSseCases) {
    assert.equal(
      OpenCodeObservedSseEventSchema.safeParse(bad).success,
      false,
      `observed schema must reject ${JSON.stringify(bad)}`,
    );
  }
  // Base envelope invalid cases must also fail parseOpenCodeSseEvent
  for (const badBase of badSseCases.slice(0, 9)) {
    assert.equal(
      parseOpenCodeSseEvent(badBase).ok,
      false,
      `parseOpenCodeSseEvent must reject ${JSON.stringify(badBase)}`,
    );
  }

  // Hostile getter must not throw
  const hostileGetter = {
    get id(): never {
      throw new Error("boom");
    },
  };
  assert.equal(parseOpenCodeSseEvent(hostileGetter).ok, false);

  // Prototype pollution JSON payload must not pollute Object.prototype
  const polluted = JSON.parse(
    '{"id":"evt_p","type":"unknown.future","data":{"__proto__":{"polluted":true},"constructor":{"x":1}}}',
  ) as unknown;
  assert.equal(parseOpenCodeSseEvent(polluted).ok, true);
  assert.equal(({} as Record<string, unknown>)["polluted"], undefined);
});

void test("100x burst threshold: 50,000 mixed SSE events parse within strict latency, throughput, and heap budgets", () => {
  const validBatch = [
    ...readJsonl("sse/lifecycle-and-tools.jsonl"),
    ...readJsonl("sse/tool-error-and-execution-failed.jsonl"),
    ...readJsonl("sse/subagent-and-form.jsonl"),
  ];
  const malformedSample = { id: "", type: "session.created", data: {} };
  const unknownSample = {
    id: "evt_unk_1",
    created: 1797362000000,
    type: "session.compaction.started",
    data: { sessionID: "ses_stress", reason: "auto" },
  };

  const totalEvents = 50_000;
  const inputs: unknown[] = new Array<unknown>(totalEvents);
  let expectedBad = 0;
  for (let i = 0; i < totalEvents; i++) {
    if (i % 20 === 19) {
      inputs[i] = malformedSample;
      expectedBad += 1;
    } else if (i % 10 === 8) {
      inputs[i] = unknownSample;
    } else {
      inputs[i] = validBatch[i % validBatch.length];
    }
  }

  const heapBefore = process.memoryUsage().heapUsed;
  const batchLatenciesMs: number[] = [];
  let okCount = 0;
  let badCount = 0;

  const tStart = performance.now();
  const batchSize = 100;
  for (let offset = 0; offset < totalEvents; offset += batchSize) {
    const b0 = performance.now();
    const end = Math.min(totalEvents, offset + batchSize);
    for (let j = offset; j < end; j++) {
      const res = parseOpenCodeSseEvent(inputs[j]);
      if (res.ok) okCount += 1;
      else badCount += 1;
    }
    batchLatenciesMs.push(performance.now() - b0);
  }
  const totalMs = performance.now() - tStart;
  const heapAfter = process.memoryUsage().heapUsed;

  const throughput = (totalEvents / totalMs) * 1000;
  const p95BatchMs = percentile(batchLatenciesMs, 0.95);
  const heapDeltaMiB = (heapAfter - heapBefore) / (1024 * 1024);

  assert.equal(badCount, expectedBad, "every malformed envelope must be rejected");
  assert.equal(okCount, totalEvents - expectedBad, "all valid/unknown envelopes must parse");
  assert.ok(
    totalMs <= 3000,
    `50k SSE parse took ${totalMs.toFixed(1)}ms (exceeded 3000ms threshold)`,
  );
  assert.ok(
    throughput >= 16_000,
    `throughput ${throughput.toFixed(0)} ev/s below 16,000 ev/s threshold`,
  );
  assert.ok(
    p95BatchMs <= 8.0,
    `p95 100-event batch latency ${p95BatchMs.toFixed(2)}ms exceeded 8.0ms threshold`,
  );
  assert.ok(
    heapDeltaMiB <= 64,
    `heap delta ${heapDeltaMiB.toFixed(2)} MiB exceeded 64 MiB threshold`,
  );
});
