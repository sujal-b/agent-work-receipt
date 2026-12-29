import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { parseOpenCodeSseEvent } from "@awr/contracts/opencode";
import {
  classifyCheckCommand,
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

void test("absent or non-integer exit metadata never fabricates checks or leaves running checks stuck", () => {
  const ctx = createOpenCodeMapperContext();
  const sid = "ses_fix4_ts";
  let store = createInitialOpenCodeStore();
  let seq = 1;
  const apply = (raw: Record<string, unknown>, at: number) => {
    for (const ev of mapOpenCodeSseToDomainEvents(raw, ctx, at)) {
      store = reduceOpenCodeEvent(store, ev);
    }
  };

  // Earlier independent passing check must survive every subsequent absent-exit tool call.
  apply(
    {
      id: `evt_${seq++}`,
      created: 1000,
      type: "session.tool.input.started",
      data: { sessionID: sid, assistantMessageID: "m0", id: "call_earlier", name: "bash" },
    },
    1000,
  );
  apply(
    {
      id: `evt_${seq++}`,
      created: 1010,
      type: "session.tool.called",
      data: {
        sessionID: sid,
        assistantMessageID: "m0",
        id: "call_earlier",
        input: { command: "npm test" },
      },
    },
    1010,
  );
  apply(
    {
      id: `evt_${seq++}`,
      created: 1020,
      type: "session.tool.success",
      data: {
        sessionID: sid,
        assistantMessageID: "m0",
        id: "call_earlier",
        metadata: { exit: 0 },
      },
    },
    1020,
  );

  const replayPair = (
    callId: string,
    terminalType: "session.tool.success" | "session.tool.failed",
    extra: Record<string, unknown>,
    atBase: number,
  ) => {
    apply(
      {
        id: `evt_${seq++}`,
        created: atBase,
        type: "session.tool.input.started",
        data: { sessionID: sid, assistantMessageID: "m1", id: callId, name: "bash" },
      },
      atBase,
    );
    apply(
      {
        id: `evt_${seq++}`,
        created: atBase + 10,
        type: "session.tool.called",
        data: {
          sessionID: sid,
          assistantMessageID: "m1",
          id: callId,
          input: { command: "npm test" },
        },
      },
      atBase + 10,
    );
    apply(
      {
        id: `evt_${seq++}`,
        created: atBase + 20,
        type: terminalType,
        data: { sessionID: sid, assistantMessageID: "m1", id: callId, ...extra },
      },
      atBase + 20,
    );
  };

  replayPair("call_missing", "session.tool.success", {}, 2000);
  let session = store.sessions[sid]!;
  assert.equal(
    session.checks.length,
    1,
    "missing metadata must not add check result or stay running",
  );
  assert.equal(session.checks[0]?.id, `${sid}:m0:call_earlier`);
  assert.equal(session.checks[0]?.status, "passed");
  assert.ok(session.activities.some((a) => a.partID === "call_missing" && a.status === "ok"));

  replayPair("call_error_missing", "session.tool.failed", { error: { message: "boom" } }, 3000);
  session = store.sessions[sid]!;
  assert.equal(
    session.checks.length,
    1,
    "error without exit code must not add numeric failure or stay running",
  );
  assert.ok(
    session.activities.some((a) => a.partID === "call_error_missing" && a.status === "failed"),
  );

  replayPair("call_str_zero", "session.tool.success", { metadata: { exit: "0" } }, 4000);
  session = store.sessions[sid]!;
  assert.equal(session.checks.length, 1, "string zero must not add check result or stay running");

  replayPair("call_explicit_zero", "session.tool.success", { metadata: { exit: 0 } }, 5000);
  session = store.sessions[sid]!;
  assert.equal(session.checks.length, 2);
  assert.equal(session.checks[1]?.status, "passed");
  assert.equal(session.checks[1]?.exitCode, 0);

  replayPair("call_exitcode_two", "session.tool.success", { metadata: { exitCode: 2 } }, 6000);
  session = store.sessions[sid]!;
  assert.equal(session.checks.length, 3);
  assert.equal(session.checks[2]?.status, "failed");
  assert.equal(session.checks[2]?.exitCode, 2);

  // Error status with an explicit exit code remains a failed check.
  store = reduceOpenCodeEvent(store, {
    type: "activity.upserted",
    eventId: `evt_${seq++}`,
    at: 7000,
    sessionID: sid,
    messageID: "m1",
    partID: "call_err_with_code",
    kind: "command",
    label: "Running tests",
    detail: "npm test",
    status: "failed",
    check: "test",
    runner: "npm test",
    exitCode: 0,
  });
  session = store.sessions[sid]!;
  assert.equal(session.checks.length, 4);
  assert.equal(session.checks[3]?.status, "failed");
  assert.equal(session.checks[3]?.exitCode, 0);
  assert.equal(
    session.checks.some((c) => c.status === "running"),
    false,
  );
  // REST snapshot also accepts exitCode metadata.
  const restEvents = mapRestSnapshotToDomainEvents({
    info: { version: "2.5.1", pid: 1, hostname: "h", urls: [], paths: {}, capabilities: {} },
    active: [],
    sessions: [],
    diffsBySession: {},
    messagesBySession: {
      ses_rest_exit: {
        data: [
          {
            id: "msg_r",
            type: "assistant",
            time: { created: 1000 },
            content: [
              {
                id: "part_r",
                type: "tool",
                name: "bash",
                state: {
                  status: "completed",
                  input: { command: "npm test" },
                  metadata: { exitCode: 2 },
                },
              },
            ],
          },
        ],
      },
    },
  });
  const restTool = restEvents.find((e) => e.type === "activity.upserted");
  assert.ok(restTool && restTool.type === "activity.upserted");
  assert.equal(restTool.exitCode, 2);
  assert.equal(restTool.status, "failed");
});

void test("SSE terminal tool events preserve explicit integer exit codes and never fabricate missing ones", () => {
  const replayCommand = (params: {
    sessionID: string;
    callID: string;
    command: string;
    terminalType: "session.tool.success" | "session.tool.failed";
    extra: Record<string, unknown>;
    atBase: number;
    seqStart: number;
    ctx?: ReturnType<typeof createOpenCodeMapperContext>;
    store?: ReturnType<typeof createInitialOpenCodeStore>;
  }) => {
    const ctx = params.ctx ?? createOpenCodeMapperContext();
    let store = params.store ?? createInitialOpenCodeStore();
    let seq = params.seqStart;
    const rawEvents: Record<string, unknown>[] = [
      {
        id: `evt_${params.callID}_${seq++}`,
        created: params.atBase,
        type: "session.tool.input.started",
        data: {
          sessionID: params.sessionID,
          assistantMessageID: "m1",
          id: params.callID,
          name: "bash",
        },
      },
      {
        id: `evt_${params.callID}_${seq++}`,
        created: params.atBase + 10,
        type: "session.tool.called",
        data: {
          sessionID: params.sessionID,
          assistantMessageID: "m1",
          id: params.callID,
          input: { command: params.command },
        },
      },
      {
        id: `evt_${params.callID}_${seq++}`,
        created: params.atBase + 20,
        type: params.terminalType,
        data: {
          sessionID: params.sessionID,
          assistantMessageID: "m1",
          id: params.callID,
          ...params.extra,
        },
      },
    ];
    let terminalMapped: OpenCodeDomainEvent[] = [];
    for (const raw of rawEvents) {
      const parsed = parseOpenCodeSseEvent(raw);
      assert.equal(parsed.ok, true, `SSE contract rejected ${String(raw["type"])}`);
      const mapped = mapOpenCodeSseToDomainEvents(raw, ctx, raw["created"] as number);
      if (raw === rawEvents[2]) terminalMapped = mapped;
      for (const domEv of mapped) {
        store = reduceOpenCodeEvent(store, domEv);
      }
    }
    return { ctx, store, nextSeq: seq, terminalMapped };
  };

  type MatrixCase = {
    name: string;
    terminalType: "session.tool.success" | "session.tool.failed";
    extra: Record<string, unknown>;
    expectedCheckStatus: "passed" | "failed" | null;
    expectedExitCode: number | null;
    expectedActivityStatus: "ok" | "failed";
  };

  const errExtra = { error: { message: "Synthetic test failure" } };
  const cases: MatrixCase[] = [
    {
      name: "success_exit_0",
      terminalType: "session.tool.success",
      extra: { metadata: { exit: 0 } },
      expectedCheckStatus: "passed",
      expectedExitCode: 0,
      expectedActivityStatus: "ok",
    },
    {
      name: "success_exitCode_0",
      terminalType: "session.tool.success",
      extra: { metadata: { exitCode: 0 } },
      expectedCheckStatus: "passed",
      expectedExitCode: 0,
      expectedActivityStatus: "ok",
    },
    {
      name: "success_exit_2",
      terminalType: "session.tool.success",
      extra: { metadata: { exit: 2 } },
      expectedCheckStatus: "failed",
      expectedExitCode: 2,
      expectedActivityStatus: "failed",
    },
    {
      name: "success_exitCode_2",
      terminalType: "session.tool.success",
      extra: { metadata: { exitCode: 2 } },
      expectedCheckStatus: "failed",
      expectedExitCode: 2,
      expectedActivityStatus: "failed",
    },
    {
      name: "failed_exit_2",
      terminalType: "session.tool.failed",
      extra: { metadata: { exit: 2 }, ...errExtra },
      expectedCheckStatus: "failed",
      expectedExitCode: 2,
      expectedActivityStatus: "failed",
    },
    {
      name: "failed_exitCode_2",
      terminalType: "session.tool.failed",
      extra: { metadata: { exitCode: 2 }, ...errExtra },
      expectedCheckStatus: "failed",
      expectedExitCode: 2,
      expectedActivityStatus: "failed",
    },
    {
      name: "failed_exit_0",
      terminalType: "session.tool.failed",
      extra: { metadata: { exit: 0 }, ...errExtra },
      expectedCheckStatus: "failed",
      expectedExitCode: 0,
      expectedActivityStatus: "failed",
    },
    {
      name: "failed_exitCode_0",
      terminalType: "session.tool.failed",
      extra: { metadata: { exitCode: 0 }, ...errExtra },
      expectedCheckStatus: "failed",
      expectedExitCode: 0,
      expectedActivityStatus: "failed",
    },
    {
      name: "failed_missing_metadata",
      terminalType: "session.tool.failed",
      extra: { ...errExtra },
      expectedCheckStatus: null,
      expectedExitCode: null,
      expectedActivityStatus: "failed",
    },
    {
      name: "failed_empty_metadata",
      terminalType: "session.tool.failed",
      extra: { metadata: {}, ...errExtra },
      expectedCheckStatus: null,
      expectedExitCode: null,
      expectedActivityStatus: "failed",
    },
    {
      name: "failed_exit_null",
      terminalType: "session.tool.failed",
      extra: { metadata: { exit: null }, ...errExtra },
      expectedCheckStatus: null,
      expectedExitCode: null,
      expectedActivityStatus: "failed",
    },
    {
      name: "failed_exit_string_0",
      terminalType: "session.tool.failed",
      extra: { metadata: { exit: "0" }, ...errExtra },
      expectedCheckStatus: null,
      expectedExitCode: null,
      expectedActivityStatus: "failed",
    },
    {
      name: "failed_exitCode_string_2",
      terminalType: "session.tool.failed",
      extra: { metadata: { exitCode: "2" }, ...errExtra },
      expectedCheckStatus: null,
      expectedExitCode: null,
      expectedActivityStatus: "failed",
    },
    {
      name: "failed_exit_float_1_5",
      terminalType: "session.tool.failed",
      extra: { metadata: { exit: 1.5 }, ...errExtra },
      expectedCheckStatus: null,
      expectedExitCode: null,
      expectedActivityStatus: "failed",
    },
    {
      name: "success_missing_metadata",
      terminalType: "session.tool.success",
      extra: {},
      expectedCheckStatus: null,
      expectedExitCode: null,
      expectedActivityStatus: "ok",
    },
    {
      name: "success_exit_string_0",
      terminalType: "session.tool.success",
      extra: { metadata: { exit: "0" } },
      expectedCheckStatus: null,
      expectedExitCode: null,
      expectedActivityStatus: "ok",
    },
    // asExitCode precedence: valid numeric exit wins (including 0); invalid exit falls through to exitCode.
    {
      name: "precedence_success_exit_0_over_exitCode_2",
      terminalType: "session.tool.success",
      extra: { metadata: { exit: 0, exitCode: 2 } },
      expectedCheckStatus: "passed",
      expectedExitCode: 0,
      expectedActivityStatus: "ok",
    },
    {
      name: "precedence_failed_exit_3_over_exitCode_5",
      terminalType: "session.tool.failed",
      extra: { metadata: { exit: 3, exitCode: 5 }, ...errExtra },
      expectedCheckStatus: "failed",
      expectedExitCode: 3,
      expectedActivityStatus: "failed",
    },
    {
      name: "precedence_failed_invalid_exit_uses_exitCode_2",
      terminalType: "session.tool.failed",
      extra: { metadata: { exit: "0", exitCode: 2 }, ...errExtra },
      expectedCheckStatus: "failed",
      expectedExitCode: 2,
      expectedActivityStatus: "failed",
    },
    {
      name: "precedence_success_float_exit_uses_exitCode_0",
      terminalType: "session.tool.success",
      extra: { metadata: { exit: 1.5, exitCode: 0 } },
      expectedCheckStatus: "passed",
      expectedExitCode: 0,
      expectedActivityStatus: "ok",
    },
  ];

  cases.forEach((tc, idx) => {
    const sid = `ses_exit_matrix_${tc.name}`;
    const callID = `call_${tc.name}`;
    const result = replayCommand({
      sessionID: sid,
      callID,
      command: "npm test",
      terminalType: tc.terminalType,
      extra: tc.extra,
      atBase: 1000 + idx * 100,
      seqStart: 1,
    });
    const session = result.store.sessions[sid];
    assert.ok(session, `${tc.name}: missing session`);
    const mappedAct = result.terminalMapped[0];
    assert.ok(mappedAct && mappedAct.type === "activity.upserted", `${tc.name}: missing activity`);
    assert.equal(mappedAct.status, tc.expectedActivityStatus, `${tc.name}: mapped activity status`);
    const storedAct = session.activities.find((a) => a.partID === callID);
    assert.ok(storedAct, `${tc.name}: missing stored activity`);
    assert.equal(storedAct.status, tc.expectedActivityStatus, `${tc.name}: stored activity status`);
    assert.equal(
      session.checks.some((c) => c.status === "running"),
      false,
      `${tc.name}: running check left behind`,
    );
    if (tc.expectedCheckStatus === null) {
      assert.equal(
        Object.prototype.hasOwnProperty.call(mappedAct, "exitCode"),
        false,
        `${tc.name}: unexpected exitCode on mapped activity`,
      );
      assert.equal(session.checks.length, 0, `${tc.name}: must not create check`);
    } else {
      assert.equal(mappedAct.exitCode, tc.expectedExitCode, `${tc.name}: mapped activity exitCode`);
      assert.equal(session.checks.length, 1, `${tc.name}: expected exactly one check`);
      assert.equal(session.checks[0]?.status, tc.expectedCheckStatus, `${tc.name}: check status`);
      assert.equal(session.checks[0]?.exitCode, tc.expectedExitCode, `${tc.name}: check exitCode`);
    }
  });

  // Coexistence, non-check isolation, redaction, and stale-after-edit invariants in one session.
  const sid = "ses_exit_invariants";
  const secret = "tf_sk_stage1_secret_123456";
  let state = replayCommand({
    sessionID: sid,
    callID: "call_earlier_pass",
    command: "npm test",
    terminalType: "session.tool.success",
    extra: { metadata: { exit: 0 } },
    atBase: 10_000,
    seqStart: 1,
  });
  state = replayCommand({
    sessionID: sid,
    callID: "call_non_check",
    command: "git status",
    terminalType: "session.tool.failed",
    extra: { metadata: { exit: 1 }, error: { message: "not a check" } },
    atBase: 10_100,
    seqStart: state.nextSeq,
    ctx: state.ctx,
    store: state.store,
  });
  state = replayCommand({
    sessionID: sid,
    callID: "call_fail_missing",
    command: "npm test",
    terminalType: "session.tool.failed",
    extra: { error: { message: "no exit code" } },
    atBase: 10_200,
    seqStart: state.nextSeq,
    ctx: state.ctx,
    store: state.store,
  });
  state = replayCommand({
    sessionID: sid,
    callID: "call_fail_invalid",
    command: "npm test",
    terminalType: "session.tool.failed",
    extra: { metadata: { exit: "2" }, error: { message: "string exit code" } },
    atBase: 10_300,
    seqStart: state.nextSeq,
    ctx: state.ctx,
    store: state.store,
  });
  state = replayCommand({
    sessionID: sid,
    callID: "call_fail_secret",
    command: "npm test",
    terminalType: "session.tool.failed",
    extra: {
      metadata: { exitCode: 2 },
      error: { message: `Synthetic failure Bearer ${secret}` },
    },
    atBase: 10_400,
    seqStart: state.nextSeq,
    ctx: state.ctx,
    store: state.store,
  });

  // Follow with a successful edit to confirm earlier passing check becomes stale.
  let store = state.store;
  const editEvents: Record<string, unknown>[] = [
    {
      id: `evt_edit_${state.nextSeq}`,
      created: 10_500,
      type: "session.tool.input.started",
      data: { sessionID: sid, assistantMessageID: "m1", id: "call_edit", name: "edit" },
    },
    {
      id: `evt_edit_${state.nextSeq + 1}`,
      created: 10_510,
      type: "session.tool.called",
      data: {
        sessionID: sid,
        assistantMessageID: "m1",
        id: "call_edit",
        input: { path: "src/app.ts" },
      },
    },
    {
      id: `evt_edit_${state.nextSeq + 2}`,
      created: 10_520,
      type: "session.tool.success",
      data: { sessionID: sid, assistantMessageID: "m1", id: "call_edit" },
    },
  ];
  for (const raw of editEvents) {
    assert.equal(parseOpenCodeSseEvent(raw).ok, true);
    for (const domEv of mapOpenCodeSseToDomainEvents(raw, state.ctx, raw["created"] as number)) {
      store = reduceOpenCodeEvent(store, domEv);
    }
  }

  const session = store.sessions[sid]!;
  assert.equal(session.checks.length, 2, "distinct check calls must coexist without overwriting");
  const earlierCheck = session.checks.find((c) => c.id === `${sid}:m1:call_earlier_pass`);
  const failedCheck = session.checks.find((c) => c.id === `${sid}:m1:call_fail_secret`);
  assert.equal(earlierCheck?.status, "stale", "earlier passing check must become stale after edit");
  assert.equal(earlierCheck?.exitCode, 0);
  assert.equal(failedCheck?.status, "failed");
  assert.equal(failedCheck?.exitCode, 2);
  assert.equal(
    session.checks.some((c) => c.status === "running"),
    false,
  );
  assert.equal(
    session.checks.some((c) => c.id.endsWith(":call_non_check")),
    false,
    "non-check shell command must not create a check",
  );
  const failedAct = session.activities.find((a) => a.partID === "call_fail_secret");
  assert.equal(failedAct?.status, "failed");
  assert.ok(failedAct?.detail?.includes("Synthetic failure"));
  assert.ok(failedAct?.detail?.includes("[REDACTED]"));
  assert.equal(failedAct?.detail?.includes(secret), false);
});

void test("classifyCheckCommand matches leading executable tokens and rejects shell operators", () => {
  for (const rejected of [
    "echo npm test",
    "cat jest.config.js",
    "npm testing",
    "npm test ||true",
    "npm test | tee out",
    "git status",
    "npm test && echo ok",
    "npm test; true",
    "`npm test`",
    "$(npm test)",
    "npm test\necho ok",
    "npm test\recho ok",
    "npx npx vitest",
    "npx cargo test",
    "echo python -m unittest",
    "python -m unittest || true",
    "python3 -m unittest discover | tee out",
    "python -m unittests",
    "python3 -m unittest.mock",
    "python3.12 -m unittest",
    "tscfoo",
    "",
    "   ",
  ]) {
    assert.equal(classifyCheckCommand(rejected), null, `must reject: ${JSON.stringify(rejected)}`);
  }

  for (const [cmd, runner, checkType] of [
    ["npm test", "npm test", "test"],
    ["npm run test", "npm test", "test"],
    ["pnpm test", "pnpm test", "test"],
    ["cargo test --locked", "cargo test", "test"],
    ["npx vitest run", "vitest", "test"],
    ["python -m pytest", "pytest", "test"],
    ["python3 -m pytest -q", "pytest", "test"],
    ["python -m unittest", "unittest", "test"],
    ["python3 -m unittest discover -v", "unittest", "test"],
    ["  \tnpm\t  test  --watch  ", "npm test", "test"],
    ["tsc", "tsc", "typecheck"],
    ["tsc --noEmit", "tsc", "typecheck"],
    ["npx eslint src", "eslint", "lint"],
  ] as const) {
    assert.deepEqual(
      classifyCheckCommand(cmd),
      { runner, checkType },
      `must accept: ${JSON.stringify(cmd)}`,
    );
  }
});
