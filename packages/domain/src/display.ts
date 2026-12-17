import { evidenceStatusLabel, freshnessLabel } from "@awr/contracts";

export { evidenceStatusLabel, freshnessLabel };
export { EVIDENCE_STATUS_LABELS, FRESHNESS_LABELS } from "@awr/contracts";

export function evidenceLabel(code: unknown): string {
  return evidenceStatusLabel(code);
}

export function getEvidenceStatusLabel(code: unknown): string {
  return evidenceStatusLabel(code);
}

export function getEvidenceLabel(code: unknown): string {
  return evidenceStatusLabel(code);
}

export function getFreshnessLabel(code: unknown): string {
  return freshnessLabel(code);
}
