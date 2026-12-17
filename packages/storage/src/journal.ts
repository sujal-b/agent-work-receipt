import { createHash } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import { payloadHash } from "@awr/contracts";
import type { EventEnvelope } from "@awr/contracts";
import type { ReceiptProjection } from "@awr/domain";
import { CURRENT_SCHEMA_VERSION, openDatabase } from "./db.ts";
import { StorageError } from "./errors.ts";

export const SENSITIVE_PAYLOAD_KEYS: readonly string[] = [
  "prompt",
  "response",
  "content",
  "command",
  "output",
];

export const MAX_EVENTS_PER_APPEND = 10000;
export const DEFAULT_LIST_SESSIONS_LIMIT = 50;
export const MAX_LIST_SESSIONS_LIMIT = 200;
export const MIN_LIST_SESSIONS_LIMIT = 1;
export const DEFAULT_GET_EVENTS_LIMIT = 1000;
export const MAX_GET_EVENTS_LIMIT = 10000;
export const EVIDENCE_PROJECTION_VERSION = "1";

const PROVENANCE_VALUES: ReadonlySet<string> = new Set(["P", "A", "I"]);
const REDACTION_VALUES: ReadonlySet<string> = new Set([
  "redacted",
  "no-sensitive-fields",
  "partial",
  "unknown",
]);
const ADAPTER_HEALTH_VALUES: ReadonlySet<string> = new Set([
  "healthy",
  "partial",
  "degraded",
  "unsupported_version",
  "permission_denied",
  "unavailable",
  "disabled",
]);

export type SessionLifecycleState =
  "active" | "waiting_reported" | "quiet" | "finished_reported" | "unknown";

export interface StoredSource {
  source_id: string;
  adapter_id: string;
  adapter_version: string;
  agent_version: string | null;
  source_kind: string;
  source_path_hash: string;
  health_state: string;
  last_observed_at: string | null;
  capabilities: unknown;
  created_at: string;
  updated_at: string;
}

export interface SessionSummary {
  session_id: string;
  source_id: string | null;
  workspace_id: string | null;
  workspace_label_hash: string | null;
  title: string | null;
  lifecycle_state: string;
  lifecycle_certainty: string;
  started_at: string | null;
  last_activity_at: string | null;
  finished_at: string | null;
  projection_revision: number;
  event_count: number;
  health_state: string;
  association_confidence: string;
  source_adapter_id: string | null;
}

export interface StoredReceipt {
  receipt_id: string;
  session_id: string;
  revision: number;
  projection: ReceiptProjection;
  created_at: string;
  evidence_projection_version: string;
}

export interface AppendResult {
  inserted: number;
  duplicates: number;
}

export interface PutReceiptResult {
  receipt_id: string;
  revision: number;
  created_at: string;
}

export interface DeleteAllResult {
  deleted_events: number;
  deleted_receipts: number;
  deleted_sessions: number;
  deleted_sources: number;
  deleted_workspaces: number;
}

export interface JournalStats {
  sessions: number;
  events: number;
  sources: number;
  receipts: number;
  workspaces: number;
}

interface ValidatedEnvelope {
  envelope: EventEnvelope;
  sanitizedPayload: Record<string, unknown>;
  stripped: boolean;
  redactionState: string;
  storedPayloadHash: string;
  sourceId: string;
}

type Row = Record<string, unknown>;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function sha256Hex(text: string): string {
  return createHash("sha256").update(text, "utf8").digest("hex");
}

function canonicalJson(value: unknown, seen: Set<object>): string {
  if (value === null || typeof value === "string" || typeof value === "boolean") {
    return JSON.stringify(value);
  }
  if (typeof value === "number") {
    if (!Number.isFinite(value)) {
      throw new StorageError(
        "invalid_envelope",
        "Payload contains a non-finite number and cannot be canonicalised",
      );
    }
    return JSON.stringify(value);
  }
  if (Array.isArray(value)) {
    if (seen.has(value)) {
      throw new StorageError("invalid_envelope", "Payload contains a cycle");
    }
    seen.add(value);
    const parts = value.map((item) => canonicalJson(item, seen));
    seen.delete(value);
    return `[${parts.join(",")}]`;
  }
  if (isRecord(value)) {
    if (seen.has(value)) {
      throw new StorageError("invalid_envelope", "Payload contains a cycle");
    }
    seen.add(value);
    const keys = Object.keys(value).sort();
    const parts: string[] = [];
    for (const key of keys) {
      const item = value[key];
      if (item === undefined) {
        continue;
      }
      parts.push(`${JSON.stringify(key)}:${canonicalJson(item, seen)}`);
    }
    seen.delete(value);
    return `{${parts.join(",")}}`;
  }
  throw new StorageError(
    "invalid_envelope",
    `Payload contains a non-JSON value of type ${typeof value}`,
  );
}

export function sanitizePayload(payload: Record<string, unknown>): {
  payload: Record<string, unknown>;
  stripped: boolean;
  strippedKeys: string[];
} {
  const strippedKeys: string[] = [];
  const walk = (value: unknown): unknown => {
    if (Array.isArray(value)) {
      return value.map((item) => walk(item));
    }
    if (isRecord(value)) {
      const out: Record<string, unknown> = {};
      for (const [key, item] of Object.entries(value)) {
        if (SENSITIVE_PAYLOAD_KEYS.includes(key.toLowerCase())) {
          strippedKeys.push(key);
          continue;
        }
        out[key] = walk(item);
      }
      return out;
    }
    return value;
  };
  const cleaned = walk(payload);
  return {
    payload: cleaned as Record<string, unknown>,
    stripped: strippedKeys.length > 0,
    strippedKeys: [...new Set(strippedKeys)].sort(),
  };
}

function requireNonEmptyString(value: unknown, field: string, index: number): string {
  if (typeof value !== "string" || value.length === 0) {
    throw new StorageError(
      "invalid_envelope",
      `Envelope[${index}].${field} must be a non-empty string`,
    );
  }
  return value;
}

function requireTimestamp(value: unknown, field: string, index: number): string {
  const text = requireNonEmptyString(value, field, index);
  if (Number.isNaN(Date.parse(text))) {
    throw new StorageError(
      "invalid_envelope",
      `Envelope[${index}].${field} must be an RFC3339 timestamp`,
    );
  }
  return text;
}

function sourceIdFor(source: EventEnvelope["source"]): string {
  return `src_${sha256Hex(
    `${source.adapter_id}\\u001f${source.source_kind}\\u001f${source.source_ref_hash}`,
  )}`;
}

function workspaceIdFor(labelHash: string): string {
  return `ws_${sha256Hex(labelHash)}`;
}

function validateEnvelope(raw: unknown, index: number): ValidatedEnvelope {
  if (!isRecord(raw)) {
    throw new StorageError("invalid_envelope", `Envelope[${index}] must be an object`);
  }
  const eventId = requireNonEmptyString(raw["event_id"], "event_id", index);
  const sessionId = requireNonEmptyString(raw["session_id"], "session_id", index);
  const eventType = requireNonEmptyString(raw["event_type"], "event_type", index);
  const observedAt = requireTimestamp(raw["observed_at"], "observed_at", index);
  if (raw["schema_version"] !== 1) {
    throw new StorageError("invalid_envelope", `Envelope[${index}].schema_version must be 1`);
  }
  const provenanceRaw = raw["provenance"];
  if (typeof provenanceRaw !== "string" || !PROVENANCE_VALUES.has(provenanceRaw)) {
    throw new StorageError(
      "invalid_envelope",
      `Envelope[${index}].provenance must be one of P|A|I`,
    );
  }
  const sourceRaw = raw["source"];
  if (!isRecord(sourceRaw)) {
    throw new StorageError("invalid_envelope", `Envelope[${index}].source must be an object`);
  }
  const adapterId = requireNonEmptyString(sourceRaw["adapter_id"], "source.adapter_id", index);
  const sourceKind = requireNonEmptyString(sourceRaw["source_kind"], "source.source_kind", index);
  const sourceRefHash = requireNonEmptyString(
    sourceRaw["source_ref_hash"],
    "source.source_ref_hash",
    index,
  );
  if (typeof sourceRaw["adapter_version"] !== "string") {
    throw new StorageError(
      "invalid_envelope",
      `Envelope[${index}].source.adapter_version must be a string`,
    );
  }
  const agentVersionRaw = sourceRaw["agent_version"];
  if (agentVersionRaw !== null && typeof agentVersionRaw !== "string") {
    throw new StorageError(
      "invalid_envelope",
      `Envelope[${index}].source.agent_version must be a string or null`,
    );
  }
  const sourceAtRaw = raw["source_at"];
  let sourceAt: string | null = null;
  if (sourceAtRaw !== null && sourceAtRaw !== undefined) {
    sourceAt = requireTimestamp(sourceAtRaw, "source_at", index);
  }
  const payloadRaw = raw["payload"];
  if (!isRecord(payloadRaw)) {
    throw new StorageError("invalid_envelope", `Envelope[${index}].payload must be an object`);
  }
  if (typeof raw["payload_hash"] !== "string") {
    throw new StorageError("invalid_envelope", `Envelope[${index}].payload_hash must be a string`);
  }
  canonicalJson(payloadRaw, new Set());
  if (payloadHash(payloadRaw) !== raw["payload_hash"]) {
    throw new StorageError(
      "payload_hash_mismatch",
      `Envelope[${index}].payload_hash does not match payloadHash(payload)`,
    );
  }
  const redactionRaw = raw["redaction_state"];
  const redactionState =
    typeof redactionRaw === "string" && REDACTION_VALUES.has(redactionRaw)
      ? redactionRaw
      : "unknown";

  const sanitized = sanitizePayload(payloadRaw);
  const envelope: EventEnvelope = {
    event_id: eventId,
    schema_version: 1,
    source: {
      adapter_id: adapterId,
      adapter_version: sourceRaw["adapter_version"],
      agent_version: agentVersionRaw,
      source_kind: sourceKind,
      source_ref_hash: sourceRefHash,
    },
    session_id: sessionId,
    observed_at: observedAt,
    source_at: sourceAt,
    provenance: provenanceRaw as EventEnvelope["provenance"],
    event_type: eventType as EventEnvelope["event_type"],
    payload: payloadRaw,
    payload_hash: raw["payload_hash"],
    redaction_state: redactionState as EventEnvelope["redaction_state"],
  };
  return {
    envelope,
    sanitizedPayload: sanitized.payload,
    stripped: sanitized.stripped,
    redactionState: sanitized.stripped ? "redacted" : redactionState,
    storedPayloadHash: sanitized.stripped
      ? (canonicalJson(sanitized.payload, new Set()), payloadHash(sanitized.payload))
      : raw["payload_hash"],
    sourceId: sourceIdFor(envelope.source),
  };
}

function str(row: Row, key: string): string {
  const value = row[key];
  if (typeof value !== "string") {
    throw new StorageError("corrupt_row", `Row column '${key}' is not a string`);
  }
  return value;
}

function nullableStr(row: Row, key: string): string | null {
  const value = row[key];
  if (value === null || value === undefined) {
    return null;
  }
  if (typeof value !== "string") {
    throw new StorageError("corrupt_row", `Row column '${key}' is not a string or null`);
  }
  return value;
}

function num(row: Row, key: string): number {
  const value = row[key];
  if (typeof value !== "number") {
    throw new StorageError("corrupt_row", `Row column '${key}' is not a number`);
  }
  return value;
}

function parseJsonColumn(text: string, column: string): unknown {
  try {
    return JSON.parse(text) as unknown;
  } catch (err) {
    throw new StorageError("corrupt_row", `Stored JSON column '${column}' does not parse`, err);
  }
}

function clampLimit(limit: number | undefined, fallback: number, max: number, min: number): number {
  if (limit === undefined) {
    return fallback;
  }
  if (typeof limit !== "number" || !Number.isFinite(limit)) {
    throw new StorageError("invalid_limit", "limit must be a finite number");
  }
  return Math.min(max, Math.max(min, Math.floor(limit)));
}

function lifecycleFor(eventType: string): {
  state: string;
  certainty: string;
} {
  switch (eventType) {
    case "session.started":
      return { state: "active", certainty: "explicit" };
    case "session.activity_observed":
      return { state: "active", certainty: "inferred" };
    case "session.waiting_reported":
      return { state: "waiting_reported", certainty: "explicit" };
    case "session.finished_reported":
      return { state: "finished_reported", certainty: "explicit" };
    default:
      return { state: "unknown", certainty: "unknown" };
  }
}

export class JournalStore {
  readonly dbPath: string;
  private readonly db: DatabaseSync;
  private closedFlag = false;

  constructor(dbPath: string = ":memory:") {
    this.dbPath = dbPath;
    this.db = openDatabase(dbPath);
  }

  static open(dbPath: string = ":memory:"): JournalStore {
    return new JournalStore(dbPath);
  }

  get schemaVersion(): number {
    return CURRENT_SCHEMA_VERSION;
  }

  private assertOpen(): void {
    if (this.closedFlag) {
      throw new StorageError("closed", "JournalStore is closed");
    }
  }

  private withTransaction<T>(fn: () => T): T {
    this.assertOpen();
    try {
      this.db.exec("BEGIN IMMEDIATE");
    } catch (err) {
      throw new StorageError("query_failed", "Failed to begin transaction", err);
    }
    try {
      const result = fn();
      this.db.exec("COMMIT");
      return result;
    } catch (err) {
      try {
        this.db.exec("ROLLBACK");
      } catch (rollbackErr) {
        throw new StorageError(
          "query_failed",
          "Operation failed and rollback also failed",
          rollbackErr,
        );
      }
      if (err instanceof StorageError) {
        throw err;
      }
      throw new StorageError("query_failed", "Storage operation failed", err);
    }
  }

  private read<T>(fn: () => T): T {
    this.assertOpen();
    try {
      return fn();
    } catch (err) {
      if (err instanceof StorageError) {
        throw err;
      }
      throw new StorageError("query_failed", "Storage query failed", err);
    }
  }

  private upsertSourceTx(validated: ValidatedEnvelope): void {
    const { envelope, sourceId } = validated;
    const now = new Date().toISOString();
    this.db
      .prepare(
        `INSERT INTO sources
           (source_id, adapter_id, adapter_version, agent_version, source_kind,
            source_path_hash, health_state, last_observed_at, capabilities_json,
            created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, 'unknown', ?, NULL, ?, ?)
         ON CONFLICT(source_id) DO UPDATE SET
           adapter_id = excluded.adapter_id,
           adapter_version = excluded.adapter_version,
           agent_version = excluded.agent_version,
           source_kind = excluded.source_kind,
           source_path_hash = excluded.source_path_hash,
           last_observed_at = CASE
             WHEN excluded.last_observed_at > COALESCE(sources.last_observed_at, '')
             THEN excluded.last_observed_at ELSE sources.last_observed_at END,
           updated_at = excluded.updated_at`,
      )
      .run(
        sourceId,
        envelope.source.adapter_id,
        envelope.source.adapter_version,
        envelope.source.agent_version,
        envelope.source.source_kind,
        envelope.source.source_ref_hash,
        envelope.observed_at,
        now,
        now,
      );
    if (envelope.event_type === "source.health_changed") {
      const healthRaw = validated.sanitizedPayload["health"];
      if (typeof healthRaw === "string" && ADAPTER_HEALTH_VALUES.has(healthRaw)) {
        this.db
          .prepare("UPDATE sources SET health_state = ? WHERE source_id = ?")
          .run(healthRaw, sourceId);
      }
    }
  }

  private upsertSessionTx(validated: ValidatedEnvelope): void {
    const { envelope, sourceId, sanitizedPayload } = validated;
    const now = new Date().toISOString();
    const labelHashRaw = sanitizedPayload["workspace_label_hash"];
    const labelHash =
      typeof labelHashRaw === "string" && labelHashRaw.length > 0 ? labelHashRaw : null;
    const existingEarly = this.db
      .prepare("SELECT last_activity_at FROM sessions WHERE session_id = ?")
      .get(envelope.session_id) as unknown as Row | undefined;
    if (existingEarly !== undefined) {
      const existingLastEarly = nullableStr(existingEarly, "last_activity_at") ?? "";
      if (envelope.observed_at < existingLastEarly) {
        return;
      }
    }
    let workspaceId: string | null = null;
    if (labelHash !== null) {
      workspaceId = workspaceIdFor(labelHash);
      this.db
        .prepare(
          `INSERT INTO workspaces
             (workspace_id, display_name, canonical_path_hash, association_source,
              confidence, excluded, created_at, updated_at)
           VALUES (?, NULL, ?, 'adapter', 'unknown', 0, ?, ?)
           ON CONFLICT(workspace_id) DO NOTHING`,
        )
        .run(workspaceId, labelHash, now, now);
    }

    const lifecycle = lifecycleFor(envelope.event_type);
    const candidateStarted = envelope.source_at ?? envelope.observed_at;
    const existing = this.db
      .prepare("SELECT * FROM sessions WHERE session_id = ?")
      .get(envelope.session_id) as unknown as Row | undefined;
    if (existing !== undefined) {
      const existingLast = nullableStr(existing, "last_activity_at") ?? "";
      if (envelope.observed_at < existingLast) {
        return;
      }
    }

    if (existing === undefined) {
      this.db
        .prepare(
          `INSERT INTO sessions
             (session_id, source_id, workspace_id, workspace_label_hash,
              source_session_hash, title, lifecycle_state, lifecycle_certainty,
              started_at, last_activity_at, finished_at, projection_revision,
              created_at, updated_at)
           VALUES (?, ?, ?, ?, NULL, NULL, ?, ?, ?, ?, ?, 0, ?, ?)`,
        )
        .run(
          envelope.session_id,
          sourceId,
          workspaceId,
          labelHash,
          lifecycle.state,
          lifecycle.certainty,
          candidateStarted,
          envelope.observed_at,
          envelope.event_type === "session.finished_reported" ? envelope.observed_at : null,
          now,
          now,
        );
      return;
    }

    const existingStarted = nullableStr(existing, "started_at");
    const existingState = str(existing, "lifecycle_state");
    const existingCertainty = str(existing, "lifecycle_certainty");
    const keepLifecycle = lifecycle.state === "unknown";
    const existingFinished = nullableStr(existing, "finished_at");
    this.db
      .prepare(
        `UPDATE sessions SET
           source_id = ?,
           workspace_id = COALESCE(?, workspace_id),
           workspace_label_hash = COALESCE(?, workspace_label_hash),
           lifecycle_state = ?,
           lifecycle_certainty = ?,
           started_at = ?,
           last_activity_at = ?,
           finished_at = ?,
           updated_at = ?
         WHERE session_id = ?`,
      )
      .run(
        sourceId,
        workspaceId,
        labelHash,
        keepLifecycle ? existingState : lifecycle.state,
        keepLifecycle ? existingCertainty : lifecycle.certainty,
        existingStarted ?? candidateStarted,
        envelope.observed_at,
        envelope.event_type === "session.finished_reported"
          ? envelope.observed_at
          : existingFinished,
        now,
        envelope.session_id,
      );
  }

  appendEvents(envelopes: readonly EventEnvelope[]): AppendResult {
    this.assertOpen();
    if (!Array.isArray(envelopes)) {
      throw new StorageError("invalid_envelope", "appendEvents expects an array of envelopes");
    }
    if (envelopes.length > MAX_EVENTS_PER_APPEND) {
      throw new StorageError(
        "batch_too_large",
        `appendEvents batch of ${envelopes.length} exceeds cap ${MAX_EVENTS_PER_APPEND}`,
      );
    }
    const validated = envelopes.map((env, index) => validateEnvelope(env as unknown, index));
    return this.withTransaction(() => {
      const insert = this.db.prepare(
        `INSERT OR IGNORE INTO events
           (event_id, session_id, source_id, schema_version, event_type,
            provenance, observed_at, source_at, payload_json, payload_hash,
            redaction_state, source_json)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
      );
      let inserted = 0;
      let duplicates = 0;
      for (const item of validated) {
        this.upsertSourceTx(item);
        this.upsertSessionTx(item);
        const { envelope } = item;
        const result = insert.run(
          envelope.event_id,
          envelope.session_id,
          item.sourceId,
          envelope.schema_version,
          envelope.event_type,
          envelope.provenance,
          envelope.observed_at,
          envelope.source_at,
          JSON.stringify(item.sanitizedPayload),
          item.storedPayloadHash,
          item.redactionState,
          JSON.stringify(envelope.source),
        );
        if (result.changes === 1) {
          inserted += 1;
        } else {
          duplicates += 1;
        }
      }
      return { inserted, duplicates };
    });
  }

  upsertSessionFromEvents(envelopes: readonly EventEnvelope[]): number {
    this.assertOpen();
    if (!Array.isArray(envelopes)) {
      throw new StorageError(
        "invalid_envelope",
        "upsertSessionFromEvents expects an array of envelopes",
      );
    }
    const validated = envelopes.map((env, index) => validateEnvelope(env as unknown, index));
    return this.withTransaction(() => {
      for (const item of validated) {
        this.upsertSourceTx(item);
        this.upsertSessionTx(item);
      }
      return validated.length;
    });
  }

  private mapSession(row: Row): SessionSummary {
    return {
      session_id: str(row, "session_id"),
      source_id: nullableStr(row, "source_id"),
      workspace_id: nullableStr(row, "workspace_id"),
      workspace_label_hash: nullableStr(row, "workspace_label_hash"),
      title: nullableStr(row, "title"),
      lifecycle_state: str(row, "lifecycle_state"),
      lifecycle_certainty: str(row, "lifecycle_certainty"),
      started_at: nullableStr(row, "started_at"),
      last_activity_at: nullableStr(row, "last_activity_at"),
      finished_at: nullableStr(row, "finished_at"),
      projection_revision: num(row, "projection_revision"),
      event_count: num(row, "event_count"),
      health_state: str(row, "health_state"),
      association_confidence: str(row, "association_confidence"),
      source_adapter_id: nullableStr(row, "source_adapter_id"),
    };
  }

  private sessionSelect(): string {
    return `SELECT s.session_id, s.source_id, s.workspace_id,
        s.workspace_label_hash, s.title, s.lifecycle_state, s.lifecycle_certainty,
        s.started_at, s.last_activity_at, s.finished_at, s.projection_revision,
        (SELECT COUNT(*) FROM events e WHERE e.session_id = s.session_id) AS event_count,
        COALESCE(src.health_state, 'unavailable') AS health_state,
        COALESCE(w.confidence, 'unknown') AS association_confidence,
        src.adapter_id AS source_adapter_id
      FROM sessions s
      LEFT JOIN sources src ON src.source_id = s.source_id
      LEFT JOIN workspaces w ON w.workspace_id = s.workspace_id`;
  }

  listSessionSummaries(
    limit: number = DEFAULT_LIST_SESSIONS_LIMIT,
    cursor?: string,
  ): SessionSummary[] {
    const effectiveLimit = clampLimit(
      limit,
      DEFAULT_LIST_SESSIONS_LIMIT,
      MAX_LIST_SESSIONS_LIMIT,
      MIN_LIST_SESSIONS_LIMIT,
    );
    return this.read(() => {
      if (cursor !== undefined) {
        if (typeof cursor !== "string" || cursor.length === 0) {
          throw new StorageError("invalid_cursor", "cursor must be a session_id");
        }
        const cursorRow = this.db
          .prepare("SELECT last_activity_at FROM sessions WHERE session_id = ?")
          .get(cursor) as unknown as Row | undefined;
        if (cursorRow === undefined) {
          throw new StorageError("invalid_cursor", `Unknown cursor session_id '${cursor}'`);
        }
        const cursorTime = nullableStr(cursorRow, "last_activity_at") ?? "";
        const rows = this.db
          .prepare(
            `${this.sessionSelect()}
             WHERE COALESCE(s.last_activity_at, '') < ?
                OR (COALESCE(s.last_activity_at, '') = ? AND s.session_id > ?)
             ORDER BY COALESCE(s.last_activity_at, '') DESC, s.session_id ASC
             LIMIT ?`,
          )
          .all(cursorTime, cursorTime, cursor, effectiveLimit) as unknown as Row[];
        return rows.map((row) => this.mapSession(row));
      }
      const rows = this.db
        .prepare(
          `${this.sessionSelect()}
           ORDER BY COALESCE(s.last_activity_at, '') DESC, s.session_id ASC
           LIMIT ?`,
        )
        .all(effectiveLimit) as unknown as Row[];
      return rows.map((row) => this.mapSession(row));
    });
  }

  getSessionSummary(sessionId: string): SessionSummary | null {
    if (typeof sessionId !== "string" || sessionId.length === 0) {
      throw new StorageError("invalid_argument", "sessionId must be a non-empty string");
    }
    return this.read(() => {
      const row = this.db
        .prepare(`${this.sessionSelect()} WHERE s.session_id = ?`)
        .get(sessionId) as unknown as Row | undefined;
      return row === undefined ? null : this.mapSession(row);
    });
  }

  getEvents(sessionId: string, opts?: { limit?: number }): EventEnvelope[] {
    if (typeof sessionId !== "string" || sessionId.length === 0) {
      throw new StorageError("invalid_argument", "sessionId must be a non-empty string");
    }
    const effectiveLimit = clampLimit(
      opts?.limit,
      DEFAULT_GET_EVENTS_LIMIT,
      MAX_GET_EVENTS_LIMIT,
      1,
    );
    return this.read(() => {
      const rows = this.db
        .prepare(
          `SELECT event_id, schema_version, event_type, provenance, observed_at,
              source_at, payload_json, payload_hash, redaction_state, source_json
           FROM events
           WHERE session_id = ?
           ORDER BY observed_at ASC, event_id ASC
           LIMIT ?`,
        )
        .all(sessionId, effectiveLimit) as unknown as Row[];
      return rows.map((row) => {
        const payload = parseJsonColumn(str(row, "payload_json"), "payload_json");
        if (!isRecord(payload)) {
          throw new StorageError("corrupt_row", "Stored payload_json is not an object");
        }
        const source = parseJsonColumn(str(row, "source_json"), "source_json");
        if (!isRecord(source)) {
          throw new StorageError("corrupt_row", "Stored source_json is not an object");
        }
        const adapterId = source["adapter_id"];
        const adapterVersion = source["adapter_version"];
        const agentVersion = source["agent_version"];
        const sourceKind = source["source_kind"];
        const sourceRefHash = source["source_ref_hash"];
        if (
          typeof adapterId !== "string" ||
          typeof adapterVersion !== "string" ||
          (agentVersion !== null && typeof agentVersion !== "string") ||
          typeof sourceKind !== "string" ||
          typeof sourceRefHash !== "string"
        ) {
          throw new StorageError("corrupt_row", "Stored source_json is malformed");
        }
        const provenance = str(row, "provenance");
        if (!PROVENANCE_VALUES.has(provenance)) {
          throw new StorageError(
            "corrupt_row",
            `Stored provenance '${provenance}' is not recognized`,
          );
        }
        const redaction = str(row, "redaction_state");
        return {
          event_id: str(row, "event_id"),
          schema_version: 1,
          source: {
            adapter_id: adapterId,
            adapter_version: adapterVersion,
            agent_version: agentVersion,
            source_kind: sourceKind,
            source_ref_hash: sourceRefHash,
          },
          session_id: sessionId,
          observed_at: str(row, "observed_at"),
          source_at: nullableStr(row, "source_at"),
          provenance: provenance as EventEnvelope["provenance"],
          event_type: str(row, "event_type") as EventEnvelope["event_type"],
          payload,
          payload_hash: str(row, "payload_hash"),
          redaction_state: (REDACTION_VALUES.has(redaction)
            ? redaction
            : "unknown") as EventEnvelope["redaction_state"],
        } satisfies EventEnvelope;
      });
    });
  }

  countEvents(sessionId?: string): number {
    if (sessionId !== undefined && (typeof sessionId !== "string" || sessionId.length === 0)) {
      throw new StorageError("invalid_argument", "sessionId must be a non-empty string");
    }
    return this.read(() => {
      const row =
        sessionId === undefined
          ? (this.db.prepare("SELECT COUNT(*) AS event_count FROM events").get() as unknown as
              Row | undefined)
          : (this.db
              .prepare("SELECT COUNT(*) AS event_count FROM events WHERE session_id = ?")
              .get(sessionId) as unknown as Row | undefined);
      if (row === undefined) {
        throw new StorageError("corrupt_row", "countEvents query returned no row");
      }
      return num(row, "event_count");
    });
  }

  listSources(): StoredSource[] {
    return this.read(() => {
      const rows = this.db
        .prepare(
          `SELECT source_id, adapter_id, adapter_version, agent_version,
              source_kind, source_path_hash, health_state, last_observed_at,
              capabilities_json, created_at, updated_at
           FROM sources
           ORDER BY adapter_id ASC, source_id ASC`,
        )
        .all() as unknown as Row[];
      return rows.map((row) => {
        const capsText = nullableStr(row, "capabilities_json");
        return {
          source_id: str(row, "source_id"),
          adapter_id: str(row, "adapter_id"),
          adapter_version: str(row, "adapter_version"),
          agent_version: nullableStr(row, "agent_version"),
          source_kind: str(row, "source_kind"),
          source_path_hash: str(row, "source_path_hash"),
          health_state: str(row, "health_state"),
          last_observed_at: nullableStr(row, "last_observed_at"),
          capabilities: capsText === null ? null : parseJsonColumn(capsText, "capabilities_json"),
          created_at: str(row, "created_at"),
          updated_at: str(row, "updated_at"),
        };
      });
    });
  }

  putReceiptProjection(projection: ReceiptProjection): PutReceiptResult {
    if (!isRecord(projection)) {
      throw new StorageError("invalid_receipt", "projection must be an object");
    }
    const sessionIdRaw = projection["session_id"];
    const revisionRaw = projection["revision"];
    if (typeof sessionIdRaw !== "string" || sessionIdRaw.length === 0) {
      throw new StorageError("invalid_receipt", "projection.session_id must be a non-empty string");
    }
    if (typeof revisionRaw !== "number" || !Number.isInteger(revisionRaw) || revisionRaw < 1) {
      throw new StorageError("invalid_receipt", "projection.revision must be an integer >= 1");
    }
    for (const field of ["checks", "changed_paths", "unknowns", "rules_applied"]) {
      if (!Array.isArray(projection[field])) {
        throw new StorageError("invalid_receipt", `projection.${field} must be an array`);
      }
    }
    const sessionId = sessionIdRaw;
    const revision = revisionRaw;
    return this.withTransaction(() => {
      const session = this.db
        .prepare("SELECT session_id FROM sessions WHERE session_id = ?")
        .get(sessionId) as unknown as Row | undefined;
      if (session === undefined) {
        throw new StorageError(
          "session_not_found",
          `Cannot store receipt for unknown session '${sessionId}'`,
        );
      }
      const maxRow = this.db
        .prepare(
          "SELECT COALESCE(MAX(revision), 0) AS max_revision FROM receipts WHERE session_id = ?",
        )
        .get(sessionId) as unknown as Row | undefined;
      const maxRevision =
        maxRow !== undefined && typeof maxRow["max_revision"] === "number"
          ? maxRow["max_revision"]
          : 0;
      if (revision <= maxRevision) {
        throw new StorageError(
          "revision_not_monotonic",
          `Revision ${revision} is not greater than existing max revision ${maxRevision} for session '${sessionId}'`,
        );
      }
      const receiptId = `receipt-${sessionId}-r${revision}`;
      const createdAt = new Date().toISOString();
      this.db
        .prepare(
          `INSERT INTO receipts
             (receipt_id, session_id, revision, projection_json, created_at,
              evidence_projection_version)
           VALUES (?, ?, ?, ?, ?, ?)`,
        )
        .run(
          receiptId,
          sessionId,
          revision,
          JSON.stringify(projection),
          createdAt,
          EVIDENCE_PROJECTION_VERSION,
        );
      this.db
        .prepare("UPDATE sessions SET projection_revision = ?, updated_at = ? WHERE session_id = ?")
        .run(revision, createdAt, sessionId);
      return { receipt_id: receiptId, revision, created_at: createdAt };
    });
  }

  getReceipt(sessionId: string, revision?: number): StoredReceipt | null {
    if (typeof sessionId !== "string" || sessionId.length === 0) {
      throw new StorageError("invalid_argument", "sessionId must be a non-empty string");
    }
    if (
      revision !== undefined &&
      (typeof revision !== "number" || !Number.isInteger(revision) || revision < 1)
    ) {
      throw new StorageError("invalid_receipt", "revision must be an integer >= 1 when provided");
    }
    return this.read(() => {
      const row =
        revision === undefined
          ? (this.db
              .prepare(
                `SELECT receipt_id, session_id, revision, projection_json,
                    created_at, evidence_projection_version
                 FROM receipts WHERE session_id = ?
                 ORDER BY revision DESC LIMIT 1`,
              )
              .get(sessionId) as unknown as Row | undefined)
          : (this.db
              .prepare(
                `SELECT receipt_id, session_id, revision, projection_json,
                    created_at, evidence_projection_version
                 FROM receipts WHERE session_id = ? AND revision = ?`,
              )
              .get(sessionId, revision) as unknown as Row | undefined);
      if (row === undefined) {
        return null;
      }
      const projection = parseJsonColumn(str(row, "projection_json"), "projection_json");
      if (!isRecord(projection)) {
        throw new StorageError("corrupt_row", "Stored projection_json is not an object");
      }
      return {
        receipt_id: str(row, "receipt_id"),
        session_id: str(row, "session_id"),
        revision: num(row, "revision"),
        projection: projection as unknown as ReceiptProjection,
        created_at: str(row, "created_at"),
        evidence_projection_version: str(row, "evidence_projection_version"),
      };
    });
  }

  deleteSession(sessionId: string): boolean {
    if (typeof sessionId !== "string" || sessionId.length === 0) {
      throw new StorageError("invalid_argument", "sessionId must be a non-empty string");
    }
    return this.withTransaction(() => {
      const result = this.db.prepare("DELETE FROM sessions WHERE session_id = ?").run(sessionId);
      return result.changes === 1;
    });
  }

  deleteAll(): DeleteAllResult {
    return this.withTransaction(() => {
      const delReceipts = this.db.prepare("DELETE FROM receipts").run();
      const delEvents = this.db.prepare("DELETE FROM events").run();
      const delSessions = this.db.prepare("DELETE FROM sessions").run();
      const delSources = this.db.prepare("DELETE FROM sources").run();
      const delWorkspaces = this.db.prepare("DELETE FROM workspaces").run();
      return {
        deleted_events: Number(delEvents.changes),
        deleted_receipts: Number(delReceipts.changes),
        deleted_sessions: Number(delSessions.changes),
        deleted_sources: Number(delSources.changes),
        deleted_workspaces: Number(delWorkspaces.changes),
      };
    });
  }

  stats(): JournalStats {
    return this.read(() => {
      const row = this.db
        .prepare(
          `SELECT
             (SELECT COUNT(*) FROM sessions) AS sessions,
             (SELECT COUNT(*) FROM events) AS events,
             (SELECT COUNT(*) FROM sources) AS sources,
             (SELECT COUNT(*) FROM receipts) AS receipts,
             (SELECT COUNT(*) FROM workspaces) AS workspaces`,
        )
        .get() as unknown as Row | undefined;
      if (row === undefined) {
        throw new StorageError("corrupt_row", "stats query returned no row");
      }
      return {
        sessions: num(row, "sessions"),
        events: num(row, "events"),
        sources: num(row, "sources"),
        receipts: num(row, "receipts"),
        workspaces: num(row, "workspaces"),
      };
    });
  }

  close(): void {
    if (this.closedFlag) {
      return;
    }
    this.closedFlag = true;
    let failure: unknown;
    try {
      this.db.exec("PRAGMA wal_checkpoint(TRUNCATE)");
    } catch (err) {
      failure = err;
    }
    try {
      this.db.close();
    } catch (err) {
      failure = err;
    }
    if (failure !== undefined) {
      throw new StorageError("close_failed", "Failed to close storage", failure);
    }
  }
}
