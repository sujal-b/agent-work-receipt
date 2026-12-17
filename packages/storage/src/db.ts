import { mkdirSync } from "node:fs";
import { dirname } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { StorageError } from "./errors.ts";

export const CURRENT_SCHEMA_VERSION = 1;
export const BUSY_TIMEOUT_MS = 5000;
export const MEMORY_PATH = ":memory:";

const MIGRATION_V1_SQL = `
CREATE TABLE IF NOT EXISTS sources (
  source_id TEXT PRIMARY KEY,
  adapter_id TEXT NOT NULL,
  adapter_version TEXT NOT NULL DEFAULT '',
  agent_version TEXT,
  source_kind TEXT NOT NULL DEFAULT '',
  source_path_hash TEXT NOT NULL,
  health_state TEXT NOT NULL DEFAULT 'unknown',
  last_observed_at TEXT,
  capabilities_json TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS workspaces (
  workspace_id TEXT PRIMARY KEY,
  display_name TEXT,
  canonical_path_hash TEXT,
  association_source TEXT,
  confidence TEXT,
  excluded INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS sessions (
  session_id TEXT PRIMARY KEY,
  source_id TEXT REFERENCES sources(source_id) ON DELETE SET NULL,
  workspace_id TEXT REFERENCES workspaces(workspace_id) ON DELETE SET NULL,
  workspace_label_hash TEXT,
  source_session_hash TEXT,
  title TEXT,
  lifecycle_state TEXT NOT NULL DEFAULT 'unknown',
  lifecycle_certainty TEXT NOT NULL DEFAULT 'unknown',
  started_at TEXT,
  last_activity_at TEXT,
  finished_at TEXT,
  projection_revision INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS events (
  event_id TEXT PRIMARY KEY,
  session_id TEXT NOT NULL REFERENCES sessions(session_id) ON DELETE CASCADE,
  source_id TEXT REFERENCES sources(source_id) ON DELETE SET NULL,
  schema_version INTEGER NOT NULL,
  event_type TEXT NOT NULL,
  provenance TEXT NOT NULL,
  observed_at TEXT NOT NULL,
  source_at TEXT,
  payload_json TEXT NOT NULL,
  payload_hash TEXT NOT NULL,
  redaction_state TEXT NOT NULL,
  source_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_events_session_observed
  ON events(session_id, observed_at);
CREATE INDEX IF NOT EXISTS idx_events_session_type_observed
  ON events(session_id, event_type, observed_at);
CREATE TABLE IF NOT EXISTS receipts (
  receipt_id TEXT PRIMARY KEY,
  session_id TEXT NOT NULL REFERENCES sessions(session_id) ON DELETE CASCADE,
  revision INTEGER NOT NULL,
  projection_json TEXT NOT NULL,
  created_at TEXT NOT NULL,
  evidence_projection_version TEXT NOT NULL,
  UNIQUE(session_id, revision)
);
CREATE INDEX IF NOT EXISTS idx_receipts_session_revision
  ON receipts(session_id, revision);
`;

interface Migration {
  readonly version: number;
  readonly sql: string;
}

const MIGRATIONS: readonly Migration[] = [{ version: 1, sql: MIGRATION_V1_SQL }];

function wrap(code: string, message: string, cause: unknown): StorageError {
  if (cause instanceof StorageError) {
    return cause;
  }
  return new StorageError(code, message, cause);
}

export function runMigrations(db: DatabaseSync): number {
  try {
    db.exec(
      "CREATE TABLE IF NOT EXISTS schema_version (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
    );
    const row = db
      .prepare("SELECT COALESCE(MAX(version), 0) AS version FROM schema_version")
      .get() as unknown as Record<string, unknown> | undefined;
    const rawVersion = row?.["version"];
    let current = typeof rawVersion === "number" ? rawVersion : 0;
    const insertVersion = db.prepare(
      "INSERT INTO schema_version(version, applied_at) VALUES (?, ?)",
    );
    for (const migration of MIGRATIONS) {
      if (migration.version <= current) {
        continue;
      }
      db.exec("BEGIN IMMEDIATE");
      try {
        db.exec(migration.sql);
        insertVersion.run(migration.version, new Date().toISOString());
        db.exec("COMMIT");
      } catch (err) {
        try {
          db.exec("ROLLBACK");
        } catch (rollbackErr) {
          throw new StorageError(
            "migration_failed",
            `Migration v${migration.version} failed and rollback also failed`,
            rollbackErr,
          );
        }
        throw err;
      }
      current = migration.version;
    }
    return current;
  } catch (err) {
    throw wrap("migration_failed", "Database migration failed", err);
  }
}

export function openDatabase(path: string): DatabaseSync {
  if (typeof path !== "string" || path.length === 0) {
    throw new StorageError("invalid_path", "Storage path must be a non-empty string or ':memory:'");
  }
  let db: DatabaseSync | undefined;
  try {
    if (path !== MEMORY_PATH) {
      const dir = dirname(path);
      if (dir !== "." && dir.length > 0) {
        mkdirSync(dir, { recursive: true });
      }
    }
    db = new DatabaseSync(path);
    db.exec("PRAGMA journal_mode=WAL");
    db.exec("PRAGMA foreign_keys=ON");
    db.exec(`PRAGMA busy_timeout=${BUSY_TIMEOUT_MS}`);
    db.exec("PRAGMA synchronous=NORMAL");
    runMigrations(db);
    return db;
  } catch (err) {
    if (db !== undefined) {
      try {
        db.close();
      } catch (closeErr) {
        throw new StorageError(
          "open_failed",
          "Failed to open storage and cleanup of the partial handle also failed",
          closeErr,
        );
      }
    }
    throw wrap("open_failed", `Failed to open storage at '${path}'`, err);
  }
}
