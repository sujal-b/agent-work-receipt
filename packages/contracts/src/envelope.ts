import { z } from "zod";

import { ProvenanceSchema, RedactionStateSchema } from "./enums.ts";

export const EVENT_TYPE_VALUES = [
  "source.discovered",
  "source.health_changed",
  "session.started",
  "session.activity_observed",
  "session.waiting_reported",
  "session.finished_reported",
  "workspace.association_observed",
  "workspace.change_observed",
  "git.commit_observed",
  "check.result_reported",
  "observation.gap_detected",
  "observation.unsupported_event",
  "receipt.revision_created",
  "user.handoff_edited",
  "user.receipt_exported",
] as const;
export const EventTypeSchema = z.enum(EVENT_TYPE_VALUES);
export type EventType = z.infer<typeof EventTypeSchema>;

export const EventSourceSchema = z.object({
  adapter_id: z.string().min(1),
  adapter_version: z.string().min(1),
  agent_version: z.string().nullable(),
  source_kind: z.string().min(1),
  source_ref_hash: z.string().min(1),
});
export type EventSource = z.infer<typeof EventSourceSchema>;

export const EventPayloadSchema = z.record(z.string(), z.unknown());
export type EventPayload = z.infer<typeof EventPayloadSchema>;

export const EventEnvelopeSchema = z.object({
  event_id: z.string().min(1),
  schema_version: z.literal(1),
  source: EventSourceSchema,
  session_id: z.string().min(1),
  observed_at: z.string().min(1),
  source_at: z.string().nullable(),
  provenance: ProvenanceSchema,
  event_type: EventTypeSchema,
  payload: EventPayloadSchema,
  payload_hash: z.string().min(1),
  redaction_state: RedactionStateSchema,
});
export type EventEnvelope = z.infer<typeof EventEnvelopeSchema>;
