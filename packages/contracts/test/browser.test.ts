import assert from "node:assert/strict";
import { test } from "node:test";

import * as browser from "../src/browser.ts";

void test("browser entrypoint exposes enums, DTOs, IPC and F0 display helpers", () => {
  assert.equal(browser.evidenceStatusLabel("observed_pass"), "Observed pass");
  assert.equal(browser.freshnessLabel("current"), "Current relative to observed changes");
  assert.deepEqual(browser.adapterHealthDisplay("partial"), {
    token: "degraded",
    label: "degraded",
  });
  assert.equal(browser.AdapterHealthSchema.safeParse("healthy").success, true);
  assert.equal(browser.IpcMethodSchema.safeParse("ping").success, true);
  assert.equal(browser.IpcMethodSchema.safeParse("execute").success, false);
  assert.equal(
    browser.SessionSummaryDtoSchema.safeParse({
      session_id: "s1",
      lifecycle: "active",
      lifecycle_certainty: "explicit",
      title: null,
      workspace_label_hash: null,
      started_at: null,
      last_observed_at: null,
      finished_at: null,
      health: "healthy",
      association_confidence: "unknown",
      source_adapter_id: "opencode",
    }).success,
    true,
  );
  assert.equal(browser.parseIpcRequest({ id: "1", method: "ping" }).ok, true);
  assert.equal(browser.parseIpcRequest({ id: "1", method: "get_receipt", params: {} }).ok, false);
});

void test("browser entrypoint excludes node-bound hashing and event parser APIs", () => {
  const surface = browser as unknown as Record<string, unknown>;
  assert.equal("payloadHash" in surface, false);
  assert.equal("deterministicEventId" in surface, false);
  assert.equal("parseEventEnvelope" in surface, false);
  assert.equal("verifyPayloadHash" in surface, false);
  assert.equal("canonicalJson" in surface, false);
});

void test("browser entrypoint includes the node-free envelope and F4 adapter shapes", () => {
  assert.equal(typeof browser.EventEnvelopeSchema.safeParse, "function");
  assert.equal(
    browser.DiscoveredSourceFileSchema.safeParse({
      path: "sessions/a.jsonl",
      kind: "plain",
      size_bytes: 10,
      mtime_iso: "2026-01-01T10:00:00.000Z",
    }).success,
    true,
  );
  assert.equal(
    browser.AdapterCapabilitiesSchema.safeParse({
      discovery: true,
      session_identity: true,
      workspace_association: false,
      lifecycle: true,
      file_changes: false,
      check_evidence: false,
      permission_wait: false,
    }).success,
    true,
  );
});
