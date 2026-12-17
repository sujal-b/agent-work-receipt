import {
  createInitialOpenCodeStore,
  reduceOpenCodeEvent,
  selectViewModel,
  type OpenCodeDomainEvent,
  type OpenCodeStoreState,
  type OpenCodeViewModel,
} from "@awr/domain";
import { createOpenCodeMapperContext, mapOpenCodeSseToDomainEvents } from "./adapter.ts";

export type ScenarioName =
  | "happy_with_check"
  | "stale_check_during_run"
  | "masked_check"
  | "tool_fail_continues"
  | "exec_failed"
  | "waiting_form_disconnected"
  | "subagent_nesting"
  | "stalled";

export function buildScenarioEvents(
  scenario: ScenarioName,
  baseMs = 1_797_361_000_000,
): OpenCodeDomainEvent[] {
  const sid = `ses_sim_${scenario}`;
  const model = { id: "muse-ember-1.1-free", providerID: "opencode" };
  const base: OpenCodeDomainEvent[] = [
    { type: "connection.changed", connection: "connected", at: baseMs },
    { type: "server.identified", version: "2.5.1", at: baseMs + 1 },
    {
      type: "session.upserted",
      eventId: `${sid}:created`,
      seq: 0,
      at: baseMs + 10,
      sessionID: sid,
      parentID: null,
      title: `Scenario ${scenario}`,
      directory: "C:\\workspace\\demo",
      model,
      lifecycle: "thinking",
    },
  ];

  switch (scenario) {
    case "happy_with_check":
      return [
        ...base,
        {
          type: "activity.upserted",
          eventId: `${sid}:edit1`,
          seq: 1,
          at: baseMs + 100,
          sessionID: sid,
          messageID: "m1",
          partID: "p_edit",
          kind: "edit",
          label: "Editing app.ts",
          status: "ok",
          editedPath: "src/app.ts",
        },
        {
          type: "activity.upserted",
          eventId: `${sid}:test_start`,
          seq: 2,
          at: baseMs + 200,
          sessionID: sid,
          messageID: "m1",
          partID: "p_test",
          kind: "command",
          label: "Running tests",
          detail: "npm test",
          status: "running",
          check: "test",
          runner: "npm test",
        },
        {
          type: "activity.upserted",
          eventId: `${sid}:test_ok`,
          seq: 3,
          at: baseMs + 400,
          sessionID: sid,
          messageID: "m1",
          partID: "p_test",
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
          eventId: `${sid}:done`,
          seq: 4,
          at: baseMs + 500,
          sessionID: sid,
          lifecycle: "finished",
          finalAssistantText: "All done.",
        },
      ];

    case "stale_check_during_run":
      return [
        ...base,
        {
          type: "activity.upserted",
          eventId: `${sid}:test_start`,
          seq: 1,
          at: baseMs + 100,
          sessionID: sid,
          messageID: "m1",
          partID: "p_test",
          kind: "command",
          label: "Running tests",
          detail: "npm test",
          status: "running",
          check: "test",
          runner: "npm test",
        },
        {
          type: "activity.upserted",
          eventId: `${sid}:mid_edit`,
          seq: 2,
          at: baseMs + 200,
          sessionID: sid,
          messageID: "m1",
          partID: "p_edit",
          kind: "edit",
          label: "Editing app.ts",
          status: "ok",
          editedPath: "src/app.ts",
        },
        {
          type: "activity.upserted",
          eventId: `${sid}:test_ok`,
          seq: 3,
          at: baseMs + 300,
          sessionID: sid,
          messageID: "m1",
          partID: "p_test",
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
          eventId: `${sid}:done`,
          seq: 4,
          at: baseMs + 400,
          sessionID: sid,
          lifecycle: "finished",
        },
      ];

    case "masked_check":
      return [
        ...base,
        {
          type: "activity.upserted",
          eventId: `${sid}:masked`,
          seq: 1,
          at: baseMs + 100,
          sessionID: sid,
          messageID: "m1",
          partID: "p_cmd",
          kind: "command",
          label: "Running npm test",
          detail: "npm test || true",
          status: "ok",
          exitCode: 0,
        },
        {
          type: "session.lifecycle",
          eventId: `${sid}:done`,
          seq: 2,
          at: baseMs + 200,
          sessionID: sid,
          lifecycle: "finished",
        },
      ];

    case "tool_fail_continues":
      return [
        ...base,
        {
          type: "activity.upserted",
          eventId: `${sid}:read_fail`,
          seq: 1,
          at: baseMs + 100,
          sessionID: sid,
          messageID: "m1",
          partID: "p_read",
          kind: "read",
          label: "Reading missing.txt",
          detail: "File not found: missing.txt",
          status: "failed",
        },
        {
          type: "session.lifecycle",
          eventId: `${sid}:done`,
          seq: 2,
          at: baseMs + 200,
          sessionID: sid,
          lifecycle: "finished",
        },
      ];

    case "exec_failed":
      return [
        ...base,
        {
          type: "session.lifecycle",
          eventId: `${sid}:fail`,
          seq: 1,
          at: baseMs + 100,
          sessionID: sid,
          lifecycle: "failed",
          failureSummary: "Model unavailable: opencode/nonexistent-model-xyz",
        },
      ];

    case "waiting_form_disconnected":
      return [
        ...base,
        {
          type: "waiting.asked",
          eventId: `${sid}:form`,
          seq: 1,
          at: baseMs + 100,
          sessionID: sid,
          request: {
            kind: "form",
            id: "frm_sim_1",
            title: "Questions",
            summary: "Proceed?",
            createdAt: baseMs + 100,
            options: ["Yes", "No"],
          },
        },
        {
          type: "connection.changed",
          connection: "disconnected",
          at: baseMs + 200,
          reason: "Heartbeat timeout",
        },
      ];

    case "subagent_nesting": {
      const childSid = `${sid}_child`;
      return [
        ...base,
        {
          type: "session.upserted",
          eventId: `${childSid}:created`,
          seq: 0,
          at: baseMs + 50,
          sessionID: childSid,
          parentID: sid,
          title: "Read tracked.txt",
          directory: "C:\\workspace\\demo",
          model,
          lifecycle: "working",
        },
        {
          type: "session.lifecycle",
          eventId: `${sid}:turn1_end`,
          seq: 1,
          at: baseMs + 100,
          sessionID: sid,
          lifecycle: "finished",
        },
      ];
    }

    case "stalled":
      return [
        ...base,
        {
          type: "activity.upserted",
          eventId: `${sid}:long_cmd`,
          seq: 1,
          at: baseMs + 50,
          sessionID: sid,
          messageID: "m1",
          partID: "p_long",
          kind: "command",
          label: "Running build",
          status: "running",
        },
      ];
  }
}

export function runScenarioSimulation(
  scenario: ScenarioName,
  nowMs?: number,
): { store: OpenCodeStoreState; viewModel: OpenCodeViewModel } {
  const baseMs = 1_797_361_000_000;
  let store = createInitialOpenCodeStore();
  for (const ev of buildScenarioEvents(scenario, baseMs)) {
    store = reduceOpenCodeEvent(store, ev);
  }
  const viewTime = nowMs ?? (scenario === "stalled" ? baseMs + 90_000 : baseMs + 1000);
  return { store, viewModel: selectViewModel(store, viewTime) };
}

export function replayRawSseFixtures(rawEvents: readonly unknown[]): {
  store: OpenCodeStoreState;
  viewModel: OpenCodeViewModel;
} {
  const ctx = createOpenCodeMapperContext();
  let store = createInitialOpenCodeStore();
  for (const raw of rawEvents) {
    for (const domEv of mapOpenCodeSseToDomainEvents(raw, ctx)) {
      store = reduceOpenCodeEvent(store, domEv);
    }
  }
  return { store, viewModel: selectViewModel(store, Date.now()) };
}
