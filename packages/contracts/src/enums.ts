import { z } from "zod";

export const PROVENANCE_VALUES = ["P", "A", "I"] as const;
export const ProvenanceSchema = z.enum(PROVENANCE_VALUES);
export type Provenance = z.infer<typeof ProvenanceSchema>;

export const REDACTION_STATE_VALUES = [
  "redacted",
  "no-sensitive-fields",
  "partial",
  "unknown",
] as const;
export const RedactionStateSchema = z.enum(REDACTION_STATE_VALUES);
export type RedactionState = z.infer<typeof RedactionStateSchema>;

export const SESSION_LIFECYCLE_VALUES = [
  "active",
  "waiting_reported",
  "quiet",
  "finished_reported",
  "unknown",
] as const;
export const SessionLifecycleSchema = z.enum(SESSION_LIFECYCLE_VALUES);
export type SessionLifecycle = z.infer<typeof SessionLifecycleSchema>;

export const ADAPTER_HEALTH_VALUES = [
  "healthy",
  "partial",
  "degraded",
  "unsupported_version",
  "permission_denied",
  "unavailable",
  "disabled",
] as const;
export const AdapterHealthSchema = z.enum(ADAPTER_HEALTH_VALUES);
export type AdapterHealth = z.infer<typeof AdapterHealthSchema>;

export const ASSOCIATION_CONFIDENCE_VALUES = [
  "explicit",
  "strong_inference",
  "user_assigned",
  "unknown",
] as const;
export const AssociationConfidenceSchema = z.enum(ASSOCIATION_CONFIDENCE_VALUES);
export type AssociationConfidence = z.infer<typeof AssociationConfidenceSchema>;

export const LIFECYCLE_CERTAINTY_VALUES = ["explicit", "inferred", "unknown"] as const;
export const LifecycleCertaintySchema = z.enum(LIFECYCLE_CERTAINTY_VALUES);
export type LifecycleCertainty = z.infer<typeof LifecycleCertaintySchema>;

export const EVIDENCE_STATUS_CODE_VALUES = [
  "observed_pass",
  "observed_failure",
  "stale",
  "no_check_observed",
  "unclear",
  "not_evaluated",
] as const;
export const EvidenceStatusCodeSchema = z.enum(EVIDENCE_STATUS_CODE_VALUES);
export type EvidenceStatusCode = z.infer<typeof EvidenceStatusCodeSchema>;
export type EvidenceStatus = EvidenceStatusCode;
export const EvidenceStatusSchema = EvidenceStatusCodeSchema;

export const FRESHNESS_VALUES = ["current", "stale", "unknown"] as const;
export const FreshnessSchema = z.enum(FRESHNESS_VALUES);
export type Freshness = z.infer<typeof FreshnessSchema>;

export const EVIDENCE_STATUS_LABELS: Record<EvidenceStatusCode, string> = {
  observed_pass: "Observed pass",
  observed_failure: "Observed failure",
  stale: "Stale",
  no_check_observed: "No check observed",
  unclear: "Unclear",
  not_evaluated: "Not evaluated",
};
export const EVIDENCE_LABELS = EVIDENCE_STATUS_LABELS;

export const FRESHNESS_LABELS: Record<Freshness, string> = {
  current: "Current relative to observed changes",
  stale: "Stale",
  unknown: "Unknown",
};

export const UNKNOWN_EVIDENCE_LABEL = "Unclear";
export const UNKNOWN_FRESHNESS_LABEL = "Unknown";

function lookupLabel(labels: Record<string, string>, code: unknown, fallback: string): string {
  if (typeof code !== "string") return fallback;
  if (!Object.prototype.hasOwnProperty.call(labels, code)) return fallback;
  return labels[code] ?? fallback;
}

export function evidenceStatusLabel(code: unknown): string {
  return lookupLabel(EVIDENCE_STATUS_LABELS, code, UNKNOWN_EVIDENCE_LABEL);
}

export function freshnessLabel(code: unknown): string {
  return lookupLabel(FRESHNESS_LABELS, code, UNKNOWN_FRESHNESS_LABEL);
}

export const getEvidenceStatusLabel = evidenceStatusLabel;
export const getFreshnessLabel = freshnessLabel;

export interface ParseIssue {
  path: string;
  message: string;
  code: string;
}

export interface ParseError {
  code: string;
  message: string;
  issues: ParseIssue[];
}

export type AdapterHealthToken = "healthy" | "degraded" | "unavailable" | "unsupported";

export interface AdapterHealthDisplay {
  token: AdapterHealthToken;
  label: string;
}

export const ADAPTER_HEALTH_DISPLAY: Record<AdapterHealth, AdapterHealthDisplay> = {
  healthy: { token: "healthy", label: "healthy" },
  degraded: { token: "degraded", label: "degraded" },
  partial: { token: "degraded", label: "degraded" },
  unsupported_version: { token: "unsupported", label: "unsupported" },
  permission_denied: { token: "degraded", label: "degraded" },
  unavailable: { token: "unavailable", label: "unavailable" },
  disabled: { token: "unavailable", label: "unavailable" },
};

export function adapterHealthDisplay(code: unknown): AdapterHealthDisplay {
  if (
    typeof code === "string" &&
    Object.prototype.hasOwnProperty.call(ADAPTER_HEALTH_DISPLAY, code)
  ) {
    const mapped = ADAPTER_HEALTH_DISPLAY[code as AdapterHealth];
    return { token: mapped.token, label: mapped.label };
  }
  return { token: "unavailable", label: "unavailable" };
}

export const getAdapterHealthDisplay = adapterHealthDisplay;
