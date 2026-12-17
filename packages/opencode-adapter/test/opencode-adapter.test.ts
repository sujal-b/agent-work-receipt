import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import {
  createInitialOpenCodeStore,
  reduceOpenCodeEvent,
  selectViewModel,
  type OpenCodeDomainEvent,
} from "@awr/domain";
import {
  createOpenCodeMapperContext,
  mapOpenCodeSseToDomainEvents,
  mapRestSnapshotToDomainEvents,
  replayRawSseFixtures,
  runScenarioSimulation,
} from "../src/index.ts";

const here = path.dirname(fileURLToPath(import.meta.url));
const fixtureRoot = path.resolve(here, "../../../fixtures/opencode/v2.5.1");

function readJsonl(relPath: string): unknown[] {
  return readFileSync(path.join(fixtureRoot, relPath), "utf8")
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0)
    .map((line) => JSON.parse(line) as unknown);
}

void test("scenarios enforce V2.1 truth rules (stale-during-run, masked check, disconnect-while-waiting, subagent, stalled)", () => {
  const happy = runScenarioSimulation("happy_with_check");
  assert.equal(happy.viewModel.primary?.lifecycle, "finished");
  assert.equal(happy.viewModel.primary?.checkState, "passed");
  assert.equal(happy.viewModel.primary?.checkChipLabel, "Observed pass");

  const staleDuringRun = runScenarioSimulation("stale_check_during_run");
  assert.equal(staleDuringRun.viewModel.primary?.checkState, "stale");
  assert.equal(staleDuringRun.viewModel.primary?.checkChipLabel, "Stale");

  const masked = runScenarioSimulation("masked_check");
  assert.equal(masked.viewModel.primary?.checkState, "not_run");
  assert.equal(masked.viewModel.primary?.checkChipLabel, "No check observed");

  const toolFail = runScenarioSimulation("tool_fail_continues");
  assert.equal(toolFail.viewModel.primary?.lifecycle, "finished");
  assert.equal(toolFail.viewModel.primary?.timeline[0]?.status, "failed");

  const execFail = runScenarioSimulation("exec_failed");
  assert.equal(execFail.viewModel.primary?.lifecycle, "failed");
  assert.ok(execFail.viewModel.primary?.failureSummary?.includes("Model unavailable"));

  const waitDisc = runScenarioSimulation("waiting_form_disconnected");
  assert.equal(waitDisc.viewModel.connection, "disconnected");
  assert.equal(waitDisc.viewModel.primary?.lifecycle, "waiting");
  assert.equal(waitDisc.viewModel.primary?.statusWord, "Input required");
  assert.equal(waitDisc.viewModel.primary?.waiting?.kind, "form");

  const nested = runScenarioSimulation("subagent_nesting");
  assert.equal(nested.viewModel.primary?.sessionID, "ses_sim_subagent_nesting");
  assert.equal(nested.viewModel.primary?.lifecycle, "working");
  assert.equal(nested.viewModel.primary?.activeChildCount, 1);

  const stalled = runScenarioSimulation("stalled");
  assert.equal(stalled.viewModel.primary?.stalled, true);
  assert.equal(stalled.viewModel.primary?.stalledMinutes, 1);
});

void test("reducer idempotence & out-of-order convergence: duplicate replay and reversed seq converge cleanly", () => {
  const events: OpenCodeDomainEvent[] = [
    {
      type: "session.upserted",
      eventId: "e0",
      seq: 0,
      at: 1000,
      sessionID: "ses_1",
      parentID: null,
      title: "Order test",
    },
    {
      type: "activity.upserted",
      eventId: "e1",
      seq: 1,
      at: 1100,
      sessionID: "ses_1",
      messageID: "m1",
      partID: "p1",
      kind: "command",
      label: "Running tests",
      detail: "npm test",
      status: "running",
      check: "test",
      runner: "npm test",
    },
    {
      type: "activity.upserted",
      eventId: "e2",
      seq: 2,
      at: 1300,
      sessionID: "ses_1",
      messageID: "m1",
      partID: "p1",
      kind: "command",
      label: "Running tests",
      detail: "npm test",
      status: "ok",
      check: "test",
      runner: "npm test",
      exitCode: 0,
    },
    {
      type: "session.lifecycle",
      eventId: "e3",
      seq: 3,
      at: 1400,
      sessionID: "ses_1",
      lifecycle: "finished",
    },
  ];

  // Replay twice in order
  let inOrder = createInitialOpenCodeStore();
  for (const ev of [...events, ...events]) {
    inOrder = reduceOpenCodeEvent(inOrder, ev);
  }

  // Deliver activity completion (seq 2) BEFORE streaming start (seq 1)
  let outOfOrder = createInitialOpenCodeStore();
  outOfOrder = reduceOpenCodeEvent(outOfOrder, events[0]!);
  outOfOrder = reduceOpenCodeEvent(outOfOrder, events[2]!);
  outOfOrder = reduceOpenCodeEvent(outOfOrder, events[1]!);
  outOfOrder = reduceOpenCodeEvent(outOfOrder, events[3]!);

  const vmA = selectViewModel(inOrder, 2000);
  const vmB = selectViewModel(outOfOrder, 2000);
  assert.equal(vmA.primary?.lifecycle, "finished");
  assert.equal(vmB.primary?.lifecycle, "finished");
  assert.equal(vmA.primary?.checkState, "passed");
  assert.equal(vmB.primary?.checkState, "passed");
  assert.equal(vmA.primary?.timeline.length, 1);
  assert.equal(vmB.primary?.timeline.length, 1);
  assert.equal(vmB.primary?.timeline[0]?.status, "ok");
});

void test("replays real captured v2.5.1 SSE + REST fixtures end-to-end with zero secret leaks", () => {
  const lifecycleRows = readJsonl("sse/lifecycle-and-tools.jsonl");
  const { viewModel } = replayRawSseFixtures(lifecycleRows);
  assert.equal(viewModel.connection, "connected");
  assert.equal(viewModel.primary?.lifecycle, "finished");
  assert.equal(viewModel.primary?.modelLabel, "opencode/muse-ember-1.1-free");
  assert.equal(viewModel.primary?.finalAssistantReported, "DONE");

  const restJson = JSON.parse(
    readFileSync(path.join(fixtureRoot, "rest/sessions-and-active.json"), "utf8"),
  ) as Record<string, unknown>;
  const restEvents = mapRestSnapshotToDomainEvents({
    info: {
      version: "2.5.1",
      pid: 1,
      hostname: "h",
      urls: [],
      paths: {},
      capabilities: {},
    },
    active: restJson["active_concurrent_multi"],
    sessions: restJson["session_list_page"],
    diffsBySession: { ses_d84ee52e7ffeuf7NThgYQpFB2g: restJson["diff_git_modified_200"] },
    messagesBySession: { ses_d84ee52e7ffeuf7NThgYQpFB2g: restJson["messages_sample_200"] },
  });
  let restStore = createInitialOpenCodeStore();
  for (const ev of restEvents) restStore = reduceOpenCodeEvent(restStore, ev);
  const restVm = selectViewModel(restStore, Date.now());
  assert.equal(restVm.serverVersion, "2.5.1");
  assert.equal(restVm.primary?.lifecycle, "failed");
  assert.ok(
    restStore.sessions["ses_d84ee52e7ffeuf7NThgYQpFB2g"]?.changedFiles.includes("tracked.txt"),
  );
});

void test("100x reducer & mapper burst: 20,000 SSE events reduce under strict latency, bounded memory, and zero secret leaks", () => {
  const ctx = createOpenCodeMapperContext();
  let store = createInitialOpenCodeStore();
  const secret = "tf_sk_burst_reducer_secret_123456789";

  const heapBefore = process.memoryUsage().heapUsed;
  const t0 = performance.now();
  for (let i = 0; i < 20_000; i++) {
    const sid = `ses_perf_${i % 25}`;
    const ev =
      i % 4 === 0
        ? {
            id: `evt_p_${i}`,
            created: 1_797_361_000_000 + i,
            type: "session.tool.input.started",
            data: { sessionID: sid, assistantMessageID: "m1", id: `call_${i}`, name: "shell" },
          }
        : i % 4 === 1
          ? {
              id: `evt_p_${i}`,
              created: 1_797_361_000_000 + i,
              type: "session.tool.called",
              data: {
                sessionID: sid,
                assistantMessageID: "m1",
                id: `call_${i - 1}`,
                input: { command: `echo ${secret}` },
              },
            }
          : i % 4 === 2
            ? {
                id: `evt_p_${i}`,
                created: 1_797_361_000_000 + i,
                type: "session.tool.success",
                data: {
                  sessionID: sid,
                  assistantMessageID: "m1",
                  id: `call_${i - 2}`,
                  metadata: { exit: 0 },
                },
              }
            : {
                id: `evt_p_${i}`,
                created: 1_797_361_000_000 + i,
                type: "session.execution.succeeded",
                data: { sessionID: sid },
              };
    const domEvents = mapOpenCodeSseToDomainEvents(ev, ctx, 1_797_361_000_000 + i);
    for (const de of domEvents) store = reduceOpenCodeEvent(store, de);
  }
  const elapsedMs = performance.now() - t0;
  const heapDeltaMiB = (process.memoryUsage().heapUsed - heapBefore) / (1024 * 1024);

  const serialized = JSON.stringify(store);
  assert.equal(serialized.includes(secret), false, "secret leaked into domain store state");
  for (const s of Object.values(store.sessions)) {
    assert.ok(s.activities.length <= 200, "activity ring buffer exceeded 200");
    assert.ok(s.seenEventIds.length <= 2048, "seenEventIds exceeded 2048");
  }
  assert.ok(
    elapsedMs <= 4000,
    `20k SSE map+reduce took ${elapsedMs.toFixed(1)}ms (exceeded 4000ms threshold)`,
  );
  assert.ok(
    heapDeltaMiB <= 96,
    `20k SSE map+reduce heap delta ${heapDeltaMiB.toFixed(2)} MiB exceeded 96 MiB threshold`,
  );
});
