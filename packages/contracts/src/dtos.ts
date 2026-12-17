import { z } from "zod";

import {
  AdapterHealthSchema,
  AssociationConfidenceSchema,
  EvidenceStatusCodeSchema,
  FreshnessSchema,
  LifecycleCertaintySchema,
  SessionLifecycleSchema,
} from "./enums.ts";

const NullableTimestamp = z.string().min(1).nullable();
const NullableCount = z.number().int().nonnegative().nullable();

export const SessionSummaryDtoSchema = z.object({
  session_id: z.string().min(1),
  lifecycle: SessionLifecycleSchema,
  lifecycle_certainty: LifecycleCertaintySchema,
  title: z.string().nullable(),
  workspace_label_hash: z.string().nullable(),
  started_at: NullableTimestamp,
  last_observed_at: NullableTimestamp,
  finished_at: NullableTimestamp,
  health: AdapterHealthSchema,
  association_confidence: AssociationConfidenceSchema,
  source_adapter_id: z.string().nullable(),
});
export type SessionSummaryDto = z.infer<typeof SessionSummaryDtoSchema>;

export const ReceiptCheckDtoSchema = z.object({
  check_id: z.string().min(1),
  runner: z.string().nullable(),
  status: EvidenceStatusCodeSchema,
  status_label: z.string().min(1),
  freshness: FreshnessSchema,
  freshness_label: z.string().min(1),
  source_at: z.string().nullable(),
  passed: NullableCount,
  failed: NullableCount,
  skipped: NullableCount,
  asserted: z.boolean(),
  rule_ids: z.array(z.string()),
});
export type ReceiptCheckDto = z.infer<typeof ReceiptCheckDtoSchema>;

export const ReceiptDtoSchema = z.object({
  session_id: z.string().min(1),
  revision: z.number().int().nonnegative(),
  lifecycle: SessionLifecycleSchema,
  lifecycle_certainty: LifecycleCertaintySchema,
  workspace_label_hash: z.string().nullable(),
  changed_paths: z.array(z.string()),
  checks: z.array(ReceiptCheckDtoSchema),
  unknowns: z.array(z.string()),
  last_observed_at: NullableTimestamp,
  health: AdapterHealthSchema,
  rules_applied: z.array(z.string()),
});
export type ReceiptDto = z.infer<typeof ReceiptDtoSchema>;

export const SourceDtoSchema = z.object({
  source_id: z.string().min(1),
  adapter_id: z.string().min(1),
  adapter_version: z.string(),
  agent_version: z.string().nullable(),
  source_kind: z.string(),
  source_ref_hash: z.string(),
  health: AdapterHealthSchema,
  last_observed_at: NullableTimestamp,
  capabilities: z.record(z.string(), z.unknown()).nullable(),
});
export type SourceDto = z.infer<typeof SourceDtoSchema>;

export const AdapterHealthCapabilitiesSchema = z.object({
  discovery: z.boolean().nullable(),
  session_identity: z.boolean().nullable(),
  workspace_association: z.boolean().nullable(),
  lifecycle: z.boolean().nullable(),
  file_changes: z.boolean().nullable(),
  check_evidence: z.boolean().nullable(),
  permission_wait: z.boolean().nullable(),
});
export type AdapterHealthCapabilities = z.infer<typeof AdapterHealthCapabilitiesSchema>;
export type AdapterCapabilitiesMap = AdapterHealthCapabilities;

const NonNegativeInt = z.number().int().nonnegative();

export const AdapterLastIngestSchema = z.object({
  files_discovered: NonNegativeInt,
  files_processed: NonNegativeInt,
  files_capped: NonNegativeInt,
  events_parsed: NonNegativeInt,
  events_inserted: NonNegativeInt,
  events_duplicates: NonNegativeInt,
  sessions_seen: NonNegativeInt,
  errors: NonNegativeInt,
  error_messages: z.array(z.string()),
  truncated: z.boolean(),
  started_at: z.string().min(1),
  finished_at: z.string().min(1),
  duration_ms: NonNegativeInt,
});
export type AdapterLastIngest = z.infer<typeof AdapterLastIngestSchema>;
export const LastIngestSchema = AdapterLastIngestSchema;
export type LastIngest = AdapterLastIngest;

export const AdapterHealthDtoSchema = z.object({
  adapter_id: z.string().min(1),
  adapter_version: z.string().nullable(),
  health: AdapterHealthSchema,
  last_observed_at: NullableTimestamp,
  source_ref_hash: z.string().nullable(),
  capabilities: AdapterHealthCapabilitiesSchema.nullable().optional(),
  last_ingest: AdapterLastIngestSchema.nullable().optional(),
});
export type AdapterHealthDto = z.infer<typeof AdapterHealthDtoSchema>;

export const AppStatusDtoSchema = z.object({
  version: z.literal(1),
  ready: z.boolean(),
  source_count: z.number().int().nonnegative(),
  session_count: z.number().int().nonnegative(),
  last_observed_at: NullableTimestamp,
});
export type AppStatusDto = z.infer<typeof AppStatusDtoSchema>;
