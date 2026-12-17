import { createHash } from "node:crypto";

function canonicalize(value: unknown): unknown {
  if (Array.isArray(value)) {
    return value.map((item) => canonicalize(item));
  }
  if (value !== null && typeof value === "object") {
    const out: Record<string, unknown> = {};
    const record = value as Record<string, unknown>;
    for (const key of Object.keys(record).sort()) {
      const item = record[key];
      if (item !== undefined) {
        out[key] = canonicalize(item);
      }
    }
    return out;
  }
  if (value === undefined || typeof value === "function" || typeof value === "symbol") {
    return null;
  }
  if (typeof value === "bigint") {
    return value.toString();
  }
  return value;
}

export function canonicalJson(value: unknown): string {
  return JSON.stringify(canonicalize(value)) ?? "null";
}

export function sha256Hex(text: string): string {
  return createHash("sha256").update(text, "utf8").digest("hex");
}

export function payloadHash(payload: unknown): string {
  return sha256Hex(canonicalJson(payload));
}

export interface DeterministicEventIdInput {
  adapter_id: string;
  source_ref_hash: string;
  cursor: string;
  record_identity: string;
  record_id?: string;
}

export function deterministicEventId(
  input: DeterministicEventIdInput | string,
  sourceRefHashArg?: string,
  cursorArg?: string,
  recordIdentityArg?: string,
): string {
  let adapterId: string;
  let sourceRefHash: string;
  let cursor: string;
  let recordIdentity: string;
  if (typeof input === "string") {
    adapterId = input;
    sourceRefHash = sourceRefHashArg ?? "";
    cursor = cursorArg ?? "";
    recordIdentity = recordIdentityArg ?? "";
  } else {
    adapterId = input.adapter_id;
    sourceRefHash = input.source_ref_hash;
    cursor = input.cursor;
    recordIdentity = input.record_identity ?? input.record_id ?? "";
  }
  return sha256Hex(adapterId + sourceRefHash + cursor + recordIdentity);
}
