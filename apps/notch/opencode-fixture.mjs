import { createHash } from "node:crypto";
import { writeFileSync } from "node:fs";

function canonical(v) {
  if (Array.isArray(v)) return "[" + v.map(canonical).join(",") + "]";
  if (v && typeof v === "object") {
    const keys = Object.keys(v)
      .filter((k) => v[k] !== undefined)
      .sort();
    return "{" + keys.map((k) => JSON.stringify(k) + ":" + canonical(v[k])).join(",") + "}";
  }
  return JSON.stringify(v);
}

function sha256(s) {
  return createHash("sha256").update(s, "utf8").digest("hex");
}

export function makeOpenCodeSeedEnvelopes() {
  const now = Date.now();
  const iso = (msAgo) => new Date(now - msAgo).toISOString();
  const srcRef = sha256("opencode:seed");
  const wsHash = sha256("repo/opencode-notch").slice(0, 32);
  let seq = 0;
  const ev = (sid, type, payload, at, prov = "P") => {
    seq += 1;
    return {
      event_id: sha256(`opencode${srcRef}${seq}${sid}:${type}:${seq}`),
      schema_version: 1,
      source: {
        adapter_id: "opencode",
        adapter_version: "0.1.0",
        agent_version: null,
        source_kind: "plugin_spool",
        source_ref_hash: srcRef,
      },
      session_id: sid,
      observed_at: at,
      source_at: at,
      provenance: prov,
      event_type: type,
      payload,
      payload_hash: sha256(canonical(payload)),
      redaction_state: "no-sensitive-fields",
    };
  };
  const s1 = "ses_opencode_seed_1";
  const s2 = "ses_opencode_seed_2";
  return [
    ev(
      s1,
      "session.started",
      { workspace_label_hash: wsHash, title: "auth-refresh" },
      iso(120_000),
    ),
    ev(
      s1,
      "workspace.change_observed",
      { paths: ["src/session.ts"], change_kind: "modified" },
      iso(90_000),
    ),
    ev(
      s1,
      "check.result_reported",
      {
        runner: "vitest",
        result: "passed",
        passed: 4,
        failed: 0,
        skipped: 0,
        exit_code: 0,
        truncated: false,
      },
      iso(60_000),
      "A",
    ),
    ev(s1, "session.finished_reported", { outcome: "succeeded" }, iso(30_000)),
    ev(s2, "session.started", { workspace_label_hash: wsHash, title: "notch-polish" }, iso(45_000)),
    ev(
      s2,
      "session.waiting_reported",
      { reason: "opencode_permission_asked", action: "edit src/notch.ts" },
      iso(5_000),
      "I",
    ),
  ];
}

export function writeOpenCodeSeedFile(outPath) {
  writeFileSync(outPath, JSON.stringify(makeOpenCodeSeedEnvelopes(), null, 2));
  return outPath;
}

export function makeSpoolEntry(seq, type, sessionID, title, cwd, atMs, extra = {}) {
  return JSON.stringify({
    v: 1,
    boot: 111,
    seq,
    at: atMs,
    type,
    sessionID,
    parentID: null,
    title,
    cwd,
    agent: "build",
    ...extra,
  });
}
