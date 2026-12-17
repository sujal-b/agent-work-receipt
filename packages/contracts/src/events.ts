import { z } from "zod";

import { AdapterHealthSchema, type ParseError } from "./enums.ts";
import { EventEnvelopeSchema, EventPayloadSchema } from "./envelope.ts";
import type { EventEnvelope, EventType } from "./envelope.ts";
import { payloadHash } from "./hashing.ts";

export { EventEnvelopeSchema, EventPayloadSchema, EventSourceSchema } from "./envelope.ts";
export { EventTypeSchema } from "./envelope.ts";
export type { EventEnvelope, EventPayload, EventSource, EventType } from "./envelope.ts";

export type ParseEventEnvelopeResult =
  | {
      ok: true;
      success: true;
      value: EventEnvelope;
      data: EventEnvelope;
      event: EventEnvelope;
    }
  | { ok: false; success: false; error: ParseError };

function toParseError(code: string, message: string, error: z.ZodError): ParseError {
  return {
    code,
    message,
    issues: error.issues.map((issue) => ({
      path: issue.path.join("."),
      message: issue.message,
      code: issue.code,
    })),
  };
}

export function parseEventEnvelope(input: unknown): ParseEventEnvelopeResult {
  try {
    const result = EventEnvelopeSchema.safeParse(input);
    if (result.success) {
      return {
        ok: true,
        success: true,
        value: result.data,
        data: result.data,
        event: result.data,
      };
    }
    return {
      ok: false,
      success: false,
      error: toParseError(
        "invalid_event_envelope",
        "Event envelope failed validation.",
        result.error,
      ),
    };
  } catch (err) {
    return {
      ok: false,
      success: false,
      error: {
        code: "invalid_event_envelope",
        message: "Event envelope failed validation.",
        issues: [
          {
            path: "",
            message: err instanceof Error ? err.message : String(err),
            code: "parse_error",
          },
        ],
      },
    };
  }
}

export function verifyPayloadHash(envelope: EventEnvelope): boolean {
  try {
    return payloadHash(envelope.payload) === envelope.payload_hash;
  } catch {
    return false;
  }
}

export const SessionStartedPayloadSchema = z.object({
  workspace_label_hash: z.string().min(1).optional(),
});
export type SessionStartedPayload = z.infer<typeof SessionStartedPayloadSchema>;

export const WorkspaceChangeKindSchema = z.enum(["modified", "created", "deleted", "unknown"]);
export type WorkspaceChangeKind = z.infer<typeof WorkspaceChangeKindSchema>;

export const WorkspaceChangeObservedPayloadSchema = z.object({
  paths: z.array(z.string().min(1)).max(200),
  change_kind: WorkspaceChangeKindSchema,
});
export type WorkspaceChangeObservedPayload = z.infer<typeof WorkspaceChangeObservedPayloadSchema>;

const NonNegativeInt = z.number().int().nonnegative();

export const CheckResultReportedPayloadSchema = z.object({
  runner: z.string().min(1).optional(),
  result: z.enum(["passed", "failed"]),
  passed: NonNegativeInt.optional(),
  failed: NonNegativeInt.optional(),
  skipped: NonNegativeInt.optional(),
  exit_code: z.number().int().nullable().optional(),
  truncated: z.boolean().optional(),
});
export type CheckResultReportedPayload = z.infer<typeof CheckResultReportedPayloadSchema>;
export const CheckResultPayloadSchema = CheckResultReportedPayloadSchema;

export const ObservationUnsupportedEventPayloadSchema = z.object({
  source_type: z.string().min(1),
  reason: z.string(),
});
export type ObservationUnsupportedEventPayload = z.infer<
  typeof ObservationUnsupportedEventPayloadSchema
>;
export const UnsupportedEventPayloadSchema = ObservationUnsupportedEventPayloadSchema;

export const SourceHealthChangedPayloadSchema = z.object({
  health: AdapterHealthSchema,
});
export type SourceHealthChangedPayload = z.infer<typeof SourceHealthChangedPayloadSchema>;
export const HealthChangedPayloadSchema = SourceHealthChangedPayloadSchema;

export type PayloadParseResult<T> =
  { ok: true; success: true; value: T; data: T } | { ok: false; success: false; error: ParseError };

function parsePayloadWith<T>(
  schema: z.ZodType<T>,
  input: unknown,
  code: string,
): PayloadParseResult<T> {
  try {
    const result = schema.safeParse(input);
    if (result.success) {
      return { ok: true, success: true, value: result.data, data: result.data };
    }
    return {
      ok: false,
      success: false,
      error: toParseError(code, "Payload failed validation.", result.error),
    };
  } catch (err) {
    return {
      ok: false,
      success: false,
      error: {
        code,
        message: "Payload failed validation.",
        issues: [
          {
            path: "",
            message: err instanceof Error ? err.message : String(err),
            code: "parse_error",
          },
        ],
      },
    };
  }
}

export function parseSessionStartedPayload(
  input: unknown,
): PayloadParseResult<SessionStartedPayload> {
  return parsePayloadWith(SessionStartedPayloadSchema, input, "invalid_session_started_payload");
}

export function parseWorkspaceChangeObservedPayload(
  input: unknown,
): PayloadParseResult<WorkspaceChangeObservedPayload> {
  return parsePayloadWith(
    WorkspaceChangeObservedPayloadSchema,
    input,
    "invalid_workspace_change_payload",
  );
}

export function parseCheckResultReportedPayload(
  input: unknown,
): PayloadParseResult<CheckResultReportedPayload> {
  return parsePayloadWith(CheckResultReportedPayloadSchema, input, "invalid_check_result_payload");
}

export function parseObservationUnsupportedEventPayload(
  input: unknown,
): PayloadParseResult<ObservationUnsupportedEventPayload> {
  return parsePayloadWith(
    ObservationUnsupportedEventPayloadSchema,
    input,
    "invalid_unsupported_event_payload",
  );
}

export function parseSourceHealthChangedPayload(
  input: unknown,
): PayloadParseResult<SourceHealthChangedPayload> {
  return parsePayloadWith(
    SourceHealthChangedPayloadSchema,
    input,
    "invalid_health_changed_payload",
  );
}

export function parsePayloadForEventType(
  eventType: EventType,
  payload: unknown,
): PayloadParseResult<unknown> {
  switch (eventType) {
    case "session.started":
      return parseSessionStartedPayload(payload);
    case "workspace.change_observed":
      return parseWorkspaceChangeObservedPayload(payload);
    case "check.result_reported":
      return parseCheckResultReportedPayload(payload);
    case "observation.unsupported_event":
      return parseObservationUnsupportedEventPayload(payload);
    case "source.health_changed":
      return parseSourceHealthChangedPayload(payload);
    default:
      return parsePayloadWith(EventPayloadSchema, payload, "invalid_payload");
  }
}
