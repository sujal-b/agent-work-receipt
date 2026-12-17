import assert from "node:assert/strict";
import { test } from "node:test";

import type {
  AdapterCapabilities,
  DiscoveredSourceFile,
  EventEnvelope,
  WorkAdapter,
} from "../src/index.ts";
import { AdapterCapabilitiesSchema, DiscoveredSourceFileSchema } from "../src/index.ts";

const fakeAdapter: WorkAdapter = {
  adapter_id: "opencode",
  adapter_version: "0.1.0-test",
  discover(sourceHome: string): Promise<DiscoveredSourceFile[]> {
    return Promise.resolve(
      sourceHome.length > 0
        ? [
            {
              path: "sessions/a.jsonl",
              kind: "plain",
              size_bytes: 128,
              mtime_iso: "2026-01-01T10:00:00.000Z",
            },
          ]
        : [],
    );
  },
  parseFile(
    file: DiscoveredSourceFile,
    opts: { max_bytes_decompressed: number },
  ): Promise<EventEnvelope[]> {
    void file;
    void opts;
    return Promise.resolve([]);
  },
  capabilities(): AdapterCapabilities {
    return {
      discovery: true,
      session_identity: true,
      workspace_association: false,
      lifecycle: true,
      file_changes: false,
      check_evidence: false,
      permission_wait: false,
    };
  },
};

void test("fake adapter satisfies the WorkAdapter shape at runtime", async () => {
  assert.equal(fakeAdapter.adapter_id, "opencode");
  const files = await fakeAdapter.discover("/some/opencode-home");
  assert.equal(files.length, 1);
  assert.equal(files[0]?.kind, "plain");
  const first = files[0];
  if (first !== undefined) {
    const events = await fakeAdapter.parseFile(first, {
      max_bytes_decompressed: 1024,
    });
    assert.deepEqual(events, []);
  }
  assert.deepEqual(fakeAdapter.capabilities(), {
    discovery: true,
    session_identity: true,
    workspace_association: false,
    lifecycle: true,
    file_changes: false,
    check_evidence: false,
    permission_wait: false,
  });
});

void test("AdapterCapabilitiesSchema accepts a full capabilities object", () => {
  const result = AdapterCapabilitiesSchema.safeParse({
    discovery: true,
    session_identity: false,
    workspace_association: false,
    lifecycle: false,
    file_changes: false,
    check_evidence: false,
    permission_wait: false,
  });
  assert.equal(result.success, true);
});

void test("AdapterCapabilitiesSchema rejects missing or non-boolean fields", () => {
  assert.equal(
    AdapterCapabilitiesSchema.safeParse({
      discovery: true,
      session_identity: true,
      workspace_association: true,
      lifecycle: true,
      file_changes: true,
      check_evidence: true,
    }).success,
    false,
  );
  assert.equal(
    AdapterCapabilitiesSchema.safeParse({
      discovery: "yes",
      session_identity: true,
      workspace_association: true,
      lifecycle: true,
      file_changes: true,
      check_evidence: true,
      permission_wait: true,
    }).success,
    false,
  );
});

void test("DiscoveredSourceFileSchema accepts plain/zstd and rejects bad shapes", () => {
  assert.equal(
    DiscoveredSourceFileSchema.safeParse({
      path: "a.jsonl.zst",
      kind: "zstd",
      size_bytes: 0,
      mtime_iso: "2026-01-01T10:00:00.000Z",
    }).success,
    true,
  );
  assert.equal(
    DiscoveredSourceFileSchema.safeParse({
      path: "a.jsonl",
      kind: "zip",
      size_bytes: 1,
      mtime_iso: "2026-01-01T10:00:00.000Z",
    }).success,
    false,
  );
  assert.equal(
    DiscoveredSourceFileSchema.safeParse({
      path: "a.jsonl",
      kind: "plain",
      size_bytes: -1,
      mtime_iso: "2026-01-01T10:00:00.000Z",
    }).success,
    false,
  );
});
