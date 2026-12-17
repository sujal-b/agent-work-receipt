import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { payloadHash } from "@awr/contracts";
import type { EventEnvelope } from "@awr/contracts";
import type { ReceiptProjection } from "@awr/domain";
import { JournalStore, StorageError } from "../src/index.ts";

const CANARY = "CANARY-SECRET-XYZ-12345";

function envelope(
  overrides: {
    event_id?: string;
    session_id?: string;
    event_type?: string;
    observed_at?: string;
    payload?: Record<string, unknown>;
  } = {},
): EventEnvelope {
  return {
    event_id: overrides.event_id ?? "evt-1",
    schema_version: 1,
    source: {
      adapter_id: "opencode",
      adapter_version: "0.0.0-test",
      agent_version: null,
      source_kind: "session-log",
      source_ref_hash: "a".repeat(64),
    },
    session_id: overrides.session_id ?? "sess-1",
    observed_at: overrides.observed_at ?? "2026-01-01T10:00:00.000Z",
    source_at: null,
    provenance: "P",
    event_type: overrides.event_type ?? "session.started",
    payload: overrides.payload ?? {},
    payload_hash: payloadHash(overrides.payload ?? {}),
    redaction_state: "no-sensitive-fields",
  } as unknown as EventEnvelope;
}

function projection(sessionId: string, revision: number): ReceiptProjection {
  return {
    session_id: sessionId,
    revision,
    lifecycle: "active",
    lifecycle_certainty: "explicit",
    workspace_label_hash: null,
    changed_paths: [],
    checks: [],
    unknowns: [],
    last_observed_at: "2026-01-01T10:00:00.000Z",
    health: "healthy",
    rules_applied: [],
  } as unknown as ReceiptProjection;
}

function tempDbPath(t: { after(fn: () => void): void }): string {
  const dir = mkdtempSync(join(tmpdir(), "awr-storage-test-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return join(dir, "journal.sqlite");
}

void test("appendEvents inserts, dedupes idempotently and upserts session lifecycle", () => {
  const store = JournalStore.open(":memory:");
  try {
    const started = envelope({ event_id: "e1", event_type: "session.started" });
    const waiting = envelope({
      event_id: "e2",
      event_type: "session.waiting_reported",
      observed_at: "2026-01-01T10:05:00.000Z",
    });
    const finished = envelope({
      event_id: "e3",
      event_type: "session.finished_reported",
      observed_at: "2026-01-01T10:10:00.000Z",
    });
    assert.deepEqual(store.appendEvents([started, waiting]), {
      inserted: 2,
      duplicates: 0,
    });
    assert.deepEqual(store.appendEvents([started, waiting, finished]), {
      inserted: 1,
      duplicates: 2,
    });
    assert.deepEqual(store.appendEvents([started]), {
      inserted: 0,
      duplicates: 1,
    });

    const summaries = store.listSessionSummaries(10);
    assert.equal(summaries.length, 1);
    assert.equal(summaries[0]?.lifecycle_state, "finished_reported");
    assert.equal(summaries[0]?.event_count, 3);
    assert.equal(summaries[0]?.last_activity_at, "2026-01-01T10:10:00.000Z");

    const events = store.getEvents("sess-1", { limit: 10 });
    assert.deepEqual(
      events.map((e) => e.event_id),
      ["e1", "e2", "e3"],
    );
    assert.equal(events[0]?.source.adapter_id, "opencode");

    const sources = store.listSources();
    assert.equal(sources.length, 1);
    assert.equal(sources[0]?.adapter_id, "opencode");
    assert.equal(store.schemaVersion, 1);
  } finally {
    store.close();
  }
});

void test("source.health_changed updates stored source health_state for DTO derivation", () => {
  const store = JournalStore.open(":memory:");
  try {
    store.appendEvents([
      envelope({
        event_id: "h1",
        event_type: "source.health_changed",
        payload: { health: "degraded" },
      }),
    ]);
    assert.equal(store.listSources()[0]?.health_state, "degraded");
    assert.equal(store.listSessionSummaries(10)[0]?.health_state, "degraded");
  } finally {
    store.close();
  }
});

void test("sensitive payload keys are stripped recursively and canary never reaches the DB file", (t) => {
  const path = tempDbPath(t);
  const store = JournalStore.open(path);
  const dirty = envelope({
    event_id: "dirty-1",
    event_type: "check.result_reported",
    payload: {
      prompt: CANARY,
      result: "passed",
      nested: { output: CANARY, keep: 7 },
      list: [{ response: CANARY, ok: true }],
    },
  });
  store.appendEvents([dirty]);
  const events = store.getEvents("sess-1", { limit: 10 });
  const storedJson = JSON.stringify(events[0]?.payload ?? {});
  assert.equal(storedJson.includes(CANARY), false);
  assert.equal(events[0]?.redaction_state, "redacted");
  assert.deepEqual(events[0]?.payload["result"], "passed");
  assert.equal(
    events[0]?.payload_hash,
    payloadHash({ result: "passed", nested: { keep: 7 }, list: [{ ok: true }] }),
  );
  assert.notEqual(events[0]?.payload_hash, dirty.payload_hash);
  store.close();

  const dbBytes = readFileSync(path);
  assert.equal(dbBytes.includes(Buffer.from(CANARY, "utf8")), false);
  const walPath = `${path}-wal`;
  if (existsSync(walPath)) {
    assert.equal(readFileSync(walPath).includes(Buffer.from(CANARY, "utf8")), false);
  }
});

void test("countEvents counts parameterized per-session rows (0 for unknown)", () => {
  const store = JournalStore.open(":memory:");
  try {
    assert.equal(store.countEvents("sess-1"), 0);
    store.appendEvents([
      envelope({ event_id: "c1", session_id: "sess-1" }),
      envelope({ event_id: "c2", session_id: "sess-1" }),
      envelope({ event_id: "c3", session_id: "sess-2" }),
    ]);
    assert.equal(store.countEvents("sess-1"), 2);
    assert.equal(store.countEvents("sess-2"), 1);
    assert.equal(store.countEvents("missing"), 0);
    assert.equal(store.countEvents(), 3);
  } finally {
    store.close();
  }
});

void test("tampered payload (hash of a different payload) rejected, zero rows inserted", () => {
  const store = JournalStore.open(":memory:");
  try {
    const good = envelope({ event_id: "hash-good", payload: { result: "passed" } });
    const tampered = {
      ...envelope({ event_id: "hash-bad", payload: { result: "passed" } }),
      payload: { result: "failed" },
    } as unknown as EventEnvelope;
    assert.throws(
      () => store.appendEvents([good, tampered]),
      (err: unknown) => err instanceof StorageError && err.code === "payload_hash_mismatch",
    );
    assert.equal(store.stats().events, 0);
    assert.deepEqual(store.getEvents("sess-1"), []);
    assert.deepEqual(store.appendEvents([good]), { inserted: 1, duplicates: 0 });
  } finally {
    store.close();
  }
});

void test("migration is idempotent across reopen on a temp file", (t) => {
  const path = tempDbPath(t);
  const first = JournalStore.open(path);
  first.appendEvents([envelope({ event_id: "keep-1" })]);
  first.close();
  first.close();

  const second = JournalStore.open(path);
  try {
    assert.equal(second.getEvents("sess-1").length, 1);
    assert.deepEqual(second.appendEvents([envelope({ event_id: "keep-1" })]), {
      inserted: 0,
      duplicates: 1,
    });
    assert.equal(second.stats().events, 1);
  } finally {
    second.close();
  }

  const third = JournalStore.open(path);
  try {
    assert.equal(third.stats().events, 1);
  } finally {
    third.close();
  }
});

void test("putReceiptProjection enforces monotonic immutable revisions", () => {
  const store = JournalStore.open(":memory:");
  try {
    store.appendEvents([envelope({ event_id: "r-e1" })]);
    const put1 = store.putReceiptProjection(projection("sess-1", 1));
    assert.equal(put1.revision, 1);
    assert.throws(
      () => store.putReceiptProjection(projection("sess-1", 1)),
      (err: unknown) => err instanceof StorageError && err.code === "revision_not_monotonic",
    );
    store.putReceiptProjection(projection("sess-1", 2));
    assert.equal(store.getReceipt("sess-1")?.revision, 2);
    assert.equal(store.getReceipt("sess-1", 1)?.revision, 1);
    assert.equal(store.getReceipt("missing"), null);
    assert.equal(store.getSessionSummary("sess-1")?.projection_revision, 2);
  } finally {
    store.close();
  }
});

void test("deleteSession removes only that session's events/receipts; deleteAll clears product rows", () => {
  const store = JournalStore.open(":memory:");
  try {
    store.appendEvents([
      envelope({ event_id: "a1", session_id: "sess-a" }),
      envelope({ event_id: "b1", session_id: "sess-b" }),
    ]);
    store.putReceiptProjection(projection("sess-a", 1));
    store.putReceiptProjection(projection("sess-b", 1));

    assert.equal(store.deleteSession("sess-a"), true);
    assert.equal(store.deleteSession("sess-a"), false);
    assert.deepEqual(store.getEvents("sess-a"), []);
    assert.equal(store.getReceipt("sess-a"), null);
    assert.equal(store.listSessionSummaries(10).length, 1);
    assert.equal(store.listSources().length, 1);

    const cleared = store.deleteAll();
    assert.equal(cleared.deleted_events, 1);
    assert.equal(cleared.deleted_sessions, 1);
    assert.deepEqual(store.stats(), {
      sessions: 0,
      events: 0,
      sources: 0,
      receipts: 0,
      workspaces: 0,
    });
  } finally {
    store.close();
  }
});

void test("invalid envelope rejects the whole batch transactionally; closed store rejects ops", () => {
  const store = JournalStore.open(":memory:");
  const bad = envelope({ event_id: "" });
  assert.throws(
    () => store.appendEvents([envelope({ event_id: "good-1" }), bad]),
    (err: unknown) => err instanceof StorageError && err.code === "invalid_envelope",
  );
  assert.equal(store.stats().events, 0);
  store.close();
  store.close();
  assert.throws(
    () => store.listSessionSummaries(10),
    (err: unknown) => err instanceof StorageError && err.code === "closed",
  );
});

void test("listSessionSummaries cursor paginates by last_activity then session_id", () => {
  const store = JournalStore.open(":memory:");
  try {
    store.appendEvents([
      envelope({
        event_id: "p1",
        session_id: "s-old",
        observed_at: "2026-01-01T09:00:00.000Z",
      }),
      envelope({
        event_id: "p2",
        session_id: "s-new",
        observed_at: "2026-01-01T11:00:00.000Z",
      }),
      envelope({
        event_id: "p3",
        session_id: "s-mid",
        observed_at: "2026-01-01T10:00:00.000Z",
      }),
    ]);
    const page1 = store.listSessionSummaries(2);
    assert.deepEqual(
      page1.map((s) => s.session_id),
      ["s-new", "s-mid"],
    );
    const page2 = store.listSessionSummaries(2, page1[1]?.session_id);
    assert.deepEqual(
      page2.map((s) => s.session_id),
      ["s-old"],
    );
    assert.throws(
      () => store.listSessionSummaries(2, "no-such-session"),
      (err: unknown) => err instanceof StorageError && err.code === "invalid_cursor",
    );
  } finally {
    store.close();
  }
});
