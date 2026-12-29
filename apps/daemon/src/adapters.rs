use crate::*;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const OPENCODE_SESSION_LIMIT: usize = 32;
const OPENCODE_PART_LIMIT_PER_SESSION: usize = 200;
// Day-0 backfill is deliberately tiny: only the most recent handful of
// historical sessions, at most once per daemon lifetime, and only when the
// journal is genuinely cold (never after clear/delete).
#[cfg(feature = "sqlite")]
const COLD_BACKFILL_MAX_SESSIONS: usize = 3;

#[derive(Debug, Clone, Default)]
pub(crate) struct DiscoveredHomes {
    pub opencode_dbs: Vec<String>,
    pub watch_targets: Vec<crate::watcher::WatchSpec>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct EnabledAdapters {
    pub opencode: bool,
}

pub(crate) fn enabled_adapters() -> EnabledAdapters {
    if let Ok(raw) = std::env::var("AWR_RUST_ADAPTERS") {
        let t = raw.trim().to_ascii_lowercase();
        if !t.is_empty() {
            if t == "all" || t == "*" {
                return EnabledAdapters { opencode: true };
            }
            let opencode = t.split(',').any(|p| p.trim() == "opencode");
            return EnabledAdapters { opencode };
        }
    }
    EnabledAdapters { opencode: true }
}

fn push_unique_file(out: &mut Vec<String>, p: &Path) {
    if let Ok(meta) = std::fs::metadata(p) {
        if meta.is_file() {
            let s = p.to_string_lossy().into_owned();
            if !out.iter().any(|x| x.eq_ignore_ascii_case(&s)) {
                out.push(s);
            }
        }
    }
}

fn user_home_dirs() -> Vec<PathBuf> {
    let mut homes: Vec<PathBuf> = Vec::new();
    for key in ["USERPROFILE", "HOME"] {
        if let Ok(v) = std::env::var(key) {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                let pb = PathBuf::from(trimmed);
                if !homes.iter().any(|x| x == &pb) {
                    homes.push(pb);
                }
            }
        }
    }
    homes
}

pub(crate) fn discover_local_homes() -> DiscoveredHomes {
    let mut out = DiscoveredHomes::default();
    let homes = user_home_dirs();
    let enabled = enabled_adapters();

    if enabled.opencode {
        if let Ok(v) = std::env::var("OPENCODE_DATA_DIR") {
            if !v.trim().is_empty() {
                push_unique_file(
                    &mut out.opencode_dbs,
                    &Path::new(v.trim()).join("opencode.db"),
                );
            }
        }
        if let Ok(v) = std::env::var("XDG_DATA_HOME") {
            if !v.trim().is_empty() {
                push_unique_file(
                    &mut out.opencode_dbs,
                    &Path::new(v.trim()).join("opencode").join("opencode.db"),
                );
            }
        }
        for h in &homes {
            push_unique_file(
                &mut out.opencode_dbs,
                &h.join(".local")
                    .join("share")
                    .join("opencode")
                    .join("opencode.db"),
            );
        }
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            if !local_app.trim().is_empty() {
                push_unique_file(
                    &mut out.opencode_dbs,
                    &Path::new(local_app.trim())
                        .join("opencode")
                        .join("opencode.db"),
                );
            }
        }
    }

    for db in &out.opencode_dbs {
        if let Some(spec) = crate::watcher::WatchSpec::for_opencode_db(Path::new(db)) {
            crate::watcher::push_or_merge_watch_spec(&mut out.watch_targets, spec);
        }
    }
    if enabled.opencode {
        if let Some(spool) = opencode_spool_path() {
            if let Some(spec) = crate::watcher::WatchSpec::for_spool(&spool) {
                crate::watcher::push_or_merge_watch_spec(&mut out.watch_targets, spec);
            }
        }
    }

    out
}

pub(crate) fn workspace_basename(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return None;
    }
    let last = trimmed.rsplit(['/', '\\']).next().unwrap_or("");
    sanitize_title_candidate(last)
}

pub(crate) fn sanitize_title_candidate(raw: &str) -> Option<String> {
    let redacted = crate::redact_secrets_str(raw);
    let mut out = String::new();
    let mut prev_space = false;
    for ch in redacted.chars() {
        if ch.is_control() {
            if !prev_space && !out.is_empty() {
                out.push(' ');
                prev_space = true;
            }
            continue;
        }
        if out.chars().count() >= 64 {
            break;
        }
        out.push(ch);
        prev_space = ch == ' ';
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        return None;
    }
    let upper = trimmed.to_ascii_uppercase();
    if upper.contains("CANARY_")
        || upper.contains("SECRET")
        || upper.contains("PASSWORD")
        || upper.contains("TOKEN=")
    {
        return None;
    }
    Some(trimmed.to_string())
}

fn epoch_to_iso_ms(raw: i64) -> String {
    let ms = if raw.abs() < 100_000_000_000 {
        raw.saturating_mul(1000)
    } else {
        raw
    };
    format_iso_ms(ms)
}

type GitRepoFileMap = HashMap<String, (i64, i64, bool, i64)>;
type GitRootSessions = (String, String, Vec<(String, bool)>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SpoolFileStamp {
    file_id: Option<(u32, u32, u32)>,
    prefix_len: u64,
    prefix_hash: [u8; 32],
    observed_len: u64,
    modified: Option<std::time::SystemTime>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GitBackoffState {
    pub consecutive_failures: u32,
    pub next_allowed_at: std::time::Instant,
}

pub(crate) fn git_backoff_duration(consecutive_failures: u32) -> std::time::Duration {
    match consecutive_failures {
        0 => std::time::Duration::from_secs(0),
        1 => std::time::Duration::from_secs(30),
        2 => std::time::Duration::from_secs(120),
        _ => std::time::Duration::from_secs(600),
    }
}

pub(crate) fn should_skip_git_repo(
    backoffs: &HashMap<String, GitBackoffState>,
    root_key: &str,
    now: std::time::Instant,
) -> bool {
    backoffs
        .get(root_key)
        .map(|b| now < b.next_allowed_at)
        .unwrap_or(false)
}

pub(crate) fn record_git_failure(
    backoffs: &mut HashMap<String, GitBackoffState>,
    root_key: &str,
    now: std::time::Instant,
) -> std::time::Duration {
    let count = backoffs
        .get(root_key)
        .map(|b| b.consecutive_failures.saturating_add(1))
        .unwrap_or(1);
    let delay = git_backoff_duration(count);
    prune_hash_map(backoffs, 64);
    backoffs.insert(
        root_key.to_string(),
        GitBackoffState {
            consecutive_failures: count,
            next_allowed_at: now + delay,
        },
    );
    delay
}

pub(crate) fn record_git_success(backoffs: &mut HashMap<String, GitBackoffState>, root_key: &str) {
    backoffs.remove(root_key);
}

#[derive(Default)]
pub(crate) struct MultiTailRegistry {
    pub opencode_cursors: HashMap<String, i64>,
    pub opencode_db_stamps: HashMap<String, (u64, u128, u64, u128)>,
    pub opencode_db_min_ms: i64,
    pub opencode_cold_backfill_done: bool,
    pub opencode_pending_cold_sids: HashMap<String, HashMap<String, i64>>,
    pub opencode_spool_offset: u64,
    pub opencode_spool_stamp: Option<SpoolFileStamp>,
    pub opencode_spool_started: HashSet<String>,
    pub git_snapshots: HashMap<String, (i64, String)>,
    pub git_repo_files: HashMap<String, GitRepoFileMap>,
    pub git_session_sigs: HashMap<String, String>,
    pub git_backoffs: HashMap<String, GitBackoffState>,
    pub git_epoch: u64,
    pub adapter_stats: HashMap<String, IngestStats>,
    pub active_adapters: HashSet<String>,
}

pub(crate) fn is_masked_shell_command(cmd: &str) -> bool {
    let lower = cmd.to_ascii_lowercase();
    lower.contains("|| true")
        || lower.contains("||:")
        || lower.contains("|| :")
        || lower.contains("; true")
        || lower.contains("; exit 0")
        || lower.contains("&& true")
}

pub(crate) fn extract_test_runner(cmd: &str) -> Option<&'static str> {
    if is_masked_shell_command(cmd) {
        return None;
    }
    if cmd.contains(['\n', '\r', '|', '&', ';', '`']) || cmd.contains("$(") {
        return None;
    }
    let tokens: Vec<String> = cmd
        .trim()
        .split_ascii_whitespace()
        .map(str::to_ascii_lowercase)
        .collect();
    if tokens.is_empty() {
        return None;
    }
    let refs: Vec<&str> = tokens.iter().map(String::as_str).collect();
    let pairs: &[(&[&str], &str)] = &[
        (&["cargo", "nextest"], "cargo nextest"),
        (&["cargo", "test"], "cargo test"),
        (&["playwright"], "playwright"),
        (&["vitest"], "vitest"),
        (&["pytest"], "pytest"),
        (&["py.test"], "pytest"),
        (&["jest"], "jest"),
        (&["mocha"], "mocha"),
        (&["pnpm", "test"], "pnpm test"),
        (&["bun", "test"], "bun test"),
        (&["npm", "test"], "npm test"),
        (&["npm", "run", "test"], "npm test"),
        (&["yarn", "test"], "yarn test"),
        (&["go", "test"], "go test"),
        (&["dotnet", "test"], "dotnet test"),
        (&["mvn", "test"], "mvn test"),
        (&["gradle", "test"], "gradle test"),
        (&["rspec"], "rspec"),
        (&["phpunit"], "phpunit"),
        (&["unittest"], "unittest"),
    ];
    for (prefix, label) in pairs {
        if refs.starts_with(prefix) {
            return Some(label);
        }
    }
    if refs[0] == "npx" && refs.len() >= 2 {
        return match refs[1] {
            "playwright" => Some("playwright"),
            "vitest" => Some("vitest"),
            "jest" => Some("jest"),
            "mocha" => Some("mocha"),
            _ => None,
        };
    }
    if matches!(refs[0], "python" | "python3") && refs.get(1) == Some(&"-m") {
        return match refs.get(2).copied() {
            Some("pytest") => Some("pytest"),
            Some("unittest") => Some("unittest"),
            _ => None,
        };
    }
    None
}

fn scan_number_before_word(lower: &str, words: &[&str]) -> Option<i64> {
    // Scan lines from bottom to top so runner summaries at the tail win over earlier log lines.
    for line in lower.lines().rev() {
        let bytes = line.as_bytes();
        for word in words {
            let mut search_from = 0usize;
            while let Some(rel) = line[search_from..].find(word) {
                let idx = search_from + rel;
                let after = idx + word.len();
                let boundary_after = after >= bytes.len() || !bytes[after].is_ascii_alphanumeric();
                if boundary_after && idx > 0 {
                    let mut p = idx;
                    while p > 0 && (bytes[p - 1] == b' ' || bytes[p - 1] == b':') {
                        p -= 1;
                    }
                    let end = p;
                    while p > 0 && bytes[p - 1].is_ascii_digit() {
                        p -= 1;
                    }
                    let boundary_before = p == 0 || !bytes[p - 1].is_ascii_alphanumeric();
                    if p < end && boundary_before {
                        if let Ok(n) = line[p..end].parse::<i64>() {
                            if (0..=1_000_000).contains(&n) {
                                return Some(n);
                            }
                        }
                    }
                }
                search_from = idx + word.len();
            }
        }
    }
    None
}

pub(crate) fn extract_check_counts(text: &str) -> (Option<i64>, Option<i64>, Option<i64>) {
    let end = text.len().min(32768);
    let mut safe_end = end;
    while safe_end > 0 && !text.is_char_boundary(safe_end) {
        safe_end -= 1;
    }
    let lower = text[..safe_end].to_ascii_lowercase();
    let passed = scan_number_before_word(&lower, &["passed", "passing", "pass"]);
    let failed = scan_number_before_word(&lower, &["failed", "failing", "fail"]);
    let skipped = scan_number_before_word(&lower, &["skipped", "ignored", "pending"]);
    (passed, failed, skipped)
}

fn collect_text_segments(v: &Value, out: &mut String, cap: usize) {
    if out.len() >= cap {
        return;
    }
    match v {
        Value::String(s) => {
            let rem = cap.saturating_sub(out.len());
            if s.len() <= rem {
                out.push_str(s);
            } else {
                let mut e = rem;
                while e > 0 && !s.is_char_boundary(e) {
                    e -= 1;
                }
                out.push_str(&s[..e]);
            }
            out.push('\n');
        }
        Value::Array(arr) => {
            for item in arr {
                collect_text_segments(item, out, cap);
                if out.len() >= cap {
                    break;
                }
            }
        }
        Value::Object(map) => {
            if let Some(t) = map.get("text").and_then(Value::as_str) {
                collect_text_segments(&Value::String(t.to_string()), out, cap);
            } else {
                for k in ["stdout", "stderr", "output", "content"] {
                    if let Some(sub) = map.get(k) {
                        collect_text_segments(sub, out, cap);
                    }
                }
            }
        }
        _ => {}
    }
}

fn build_check_payload(
    runner: &str,
    result: &str,
    exit_code: Option<i64>,
    counts: (Option<i64>, Option<i64>, Option<i64>),
) -> Value {
    let mut map = serde_json::Map::new();
    map.insert("runner".to_string(), Value::String(runner.to_string()));
    map.insert("result".to_string(), Value::String(result.to_string()));
    if let Some(ec) = exit_code {
        map.insert("exit_code".to_string(), Value::Number(ec.into()));
    }
    if let Some(p) = counts.0 {
        map.insert("passed".to_string(), Value::Number(p.into()));
    }
    if let Some(f) = counts.1 {
        map.insert("failed".to_string(), Value::Number(f.into()));
    }
    if let Some(sk) = counts.2 {
        map.insert("skipped".to_string(), Value::Number(sk.into()));
    }
    Value::Object(map)
}

fn opencode_caps() -> AdapterCapabilities {
    AdapterCapabilities {
        discovery: true,
        session_identity: true,
        workspace_association: true,
        lifecycle: true,
        file_changes: true,
        check_evidence: true,
        permission_wait: true,
    }
}

pub(crate) fn capabilities_for_adapter(adapter_id: &str) -> AdapterCapabilities {
    match adapter_id {
        "opencode" => opencode_caps(),
        _ => AdapterCapabilities {
            discovery: false,
            session_identity: false,
            workspace_association: false,
            lifecycle: false,
            file_changes: false,
            check_evidence: false,
            permission_wait: false,
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn make_generic_envelope(
    adapter_id: &str,
    source_kind: &str,
    source_ref_hash: &str,
    session_id: &str,
    agent_version: Option<String>,
    cursor: usize,
    record_identity: &str,
    observed_at: &str,
    source_at: Option<String>,
    provenance: &str,
    event_type: &str,
    payload: Value,
) -> EventEnvelope {
    let (clean_payload, redacted) = crate::sanitize_payload(&payload);
    EventEnvelope {
        event_id: sha256_hex(&format!(
            "{adapter_id}{source_ref_hash}{cursor}{record_identity}"
        )),
        schema_version: Some(json!(1)),
        source: EventSource {
            adapter_id: adapter_id.to_string(),
            adapter_version: ADAPTER_VERSION.to_string(),
            agent_version,
            source_kind: source_kind.to_string(),
            source_ref_hash: source_ref_hash.to_string(),
        },
        session_id: session_id.to_string(),
        observed_at: observed_at.to_string(),
        source_at,
        provenance: provenance.to_string(),
        event_type: event_type.to_string(),
        payload_hash: payload_hash(&clean_payload),
        payload: clean_payload,
        redaction_state: if redacted {
            "redacted".to_string()
        } else {
            "no-sensitive-fields".to_string()
        },
    }
}

#[cfg(feature = "sqlite")]
fn sqlite_table_columns(conn: &rusqlite::Connection, table: &str) -> HashSet<String> {
    let mut cols = HashSet::new();
    let sql = format!("PRAGMA table_info({table})");
    if let Ok(mut stmt) = conn.prepare(&sql) {
        if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(1)) {
            for r in rows.flatten() {
                cols.insert(r);
            }
        }
    }
    cols
}

fn file_stamp(p: &Path) -> (u64, u128) {
    match std::fs::metadata(p) {
        Ok(m) => {
            let ns = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            (m.len(), ns)
        }
        Err(_) => (0, 0),
    }
}

/// Pick the globally most-recent cold-backfill sessions across all discovered
/// DBs. This is a bounded pre-pass (each query keeps the existing LIMIT) so the
/// cap of `COLD_BACKFILL_MAX_SESSIONS` applies to the whole ingest pass rather
/// than once per DB. Rows already projected, in the spool, or covered by a
/// clear/dismiss cutoff are excluded before ranking.
#[cfg(feature = "sqlite")]
fn collect_cold_backfill_sids(
    journal: &Journal,
    dbs: &[String],
    reg: &MultiTailRegistry,
) -> HashMap<String, i64> {
    use rusqlite::OpenFlags;
    let mut candidates: HashMap<String, i64> = HashMap::new();
    for db_path in dbs {
        let (dl, dm) = file_stamp(Path::new(db_path));
        let wal_path = format!("{db_path}-wal");
        let (wl, wm) = file_stamp(Path::new(&wal_path));
        if reg.opencode_db_stamps.get(db_path) == Some(&(dl, dm, wl, wm)) {
            continue;
        }
        let conn = match rusqlite::Connection::open_with_flags(
            db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ) {
            Ok(c) => c,
            Err(_) => continue,
        };
        let _ = conn.execute_batch(
            "PRAGMA busy_timeout=1000; PRAGMA query_only=ON; PRAGMA cache_size=-512; PRAGMA mmap_size=0; PRAGMA temp_store=MEMORY;",
        );
        for table in ["session_v2", "session"] {
            let cols = sqlite_table_columns(&conn, table);
            if !cols.contains("id") || !cols.contains("time_updated") {
                continue;
            }
            let sql = format!(
                "SELECT id, time_updated FROM {table} ORDER BY time_updated DESC LIMIT {OPENCODE_SESSION_LIMIT}"
            );
            let mut stmt = match conn.prepare(&sql) {
                Ok(s) => s,
                Err(_) => continue,
            };
            let rows =
                match stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))) {
                    Ok(rows) => rows,
                    Err(_) => continue,
                };
            for (raw_id, updated_ts) in rows.flatten() {
                if raw_id.is_empty() {
                    continue;
                }
                let norm_updated = norm_epoch_ms(updated_ts);
                if norm_updated <= 0 || norm_updated >= reg.opencode_db_min_ms {
                    continue;
                }
                if reg.opencode_spool_started.contains(&raw_id) {
                    continue;
                }
                let cursor_key = if table == "session_v2" {
                    format!("{db_path}::v2::{raw_id}")
                } else {
                    format!("{db_path}::{raw_id}")
                };
                if reg.opencode_cursors.get(&cursor_key).copied().unwrap_or(0) >= norm_updated {
                    continue;
                }
                if journal.cached_projection(&raw_id).ok().flatten().is_some() {
                    continue;
                }
                if norm_updated <= journal.dismissed_cutoff_ms(&raw_id) {
                    continue;
                }
                let entry = candidates.entry(raw_id).or_insert(norm_updated);
                if norm_updated > *entry {
                    *entry = norm_updated;
                }
            }
        }
    }
    let mut ranked: Vec<(i64, String)> = candidates
        .into_iter()
        .map(|(session_id, updated_ms)| (updated_ms, session_id))
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    ranked.truncate(COLD_BACKFILL_MAX_SESSIONS);
    ranked
        .into_iter()
        .map(|(norm, session_id)| (session_id, norm))
        .collect()
}

fn ingest_opencode_dbs(
    journal: &Journal,
    dbs: &[String],
    reg: &mut MultiTailRegistry,
) -> IngestStats {
    let started = std::time::Instant::now();
    let started_at = now_iso();
    let mut stats = IngestStats {
        files_discovered: dbs.len(),
        files_processed: 0,
        files_capped: 0,
        events_parsed: 0,
        events_inserted: 0,
        events_duplicates: 0,
        sessions_seen: 0,
        errors: 0,
        error_messages: Vec::new(),
        truncated: false,
        started_at: started_at.clone(),
        finished_at: started_at,
        duration_ms: 0,
    };

    #[cfg(feature = "sqlite")]
    {
        use rusqlite::OpenFlags;
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        if reg.opencode_db_min_ms == 0 {
            reg.opencode_db_min_ms = now_ms - 120_000;
        }
        // Cold backfill is only possible on a genuinely untouched journal. It
        // runs at most once per daemon lifetime; `opencode_cold_backfill_done`
        // is only set after at least one DB with a recognizable session schema
        // was processed without failed appends. Failed already-selected cold
        // IDs are preserved per DB so retries continue even after sibling rows
        // make `is_cold_empty()` false.
        let active_dbs: HashSet<&str> = dbs.iter().map(String::as_str).collect();
        reg.opencode_pending_cold_sids
            .retain(|path, _| active_dbs.contains(path.as_str()));
        let has_pending_cold = !reg.opencode_pending_cold_sids.is_empty();
        let cold_backfill_allowed = !reg.opencode_cold_backfill_done && journal.is_cold_empty();
        let fresh_cold_backfill_ids = if cold_backfill_allowed && !has_pending_cold {
            collect_cold_backfill_sids(journal, dbs, reg)
        } else {
            HashMap::new()
        };
        let mut cold_backfilled_sids: HashSet<String> = HashSet::new();
        let mut opened_db_any = false;
        let mut schema_processed_any = false;
        let mut any_db_append_failed = false;
        let mut sids: HashSet<String> = HashSet::new();
        for db_path in dbs {
            let (dl, dm) = file_stamp(Path::new(db_path));
            let wal_path = format!("{db_path}-wal");
            let (wl, wm) = file_stamp(Path::new(&wal_path));
            let stamp = (dl, dm, wl, wm);
            let has_db_pending = reg.opencode_pending_cold_sids.contains_key(db_path);
            if !has_db_pending && reg.opencode_db_stamps.get(db_path) == Some(&stamp) {
                stats.files_processed += 1;
                continue;
            }
            let conn = match rusqlite::Connection::open_with_flags(
                db_path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            ) {
                Ok(c) => c,
                Err(e) => {
                    stats.errors += 1;
                    if stats.error_messages.len() < 10 {
                        stats
                            .error_messages
                            .push(format!("opencode db open failed: {e}"));
                    }
                    continue;
                }
            };
            let _ = conn.execute_batch(
                "PRAGMA busy_timeout=1000; PRAGMA query_only=ON; PRAGMA cache_size=-512; PRAGMA mmap_size=0; PRAGMA temp_store=MEMORY;",
            );
            opened_db_any = true;
            let cold_backfill_ids = if has_pending_cold {
                reg.opencode_pending_cold_sids
                    .get(db_path)
                    .cloned()
                    .unwrap_or_default()
            } else {
                fresh_cold_backfill_ids.clone()
            };
            let mut pending_cold_for_db = reg
                .opencode_pending_cold_sids
                .get(db_path)
                .cloned()
                .unwrap_or_default();
            let mut seen_pending_sids: HashSet<String> = HashSet::new();
            let sref = sha256_hex(&format!("opencode:{db_path}"));
            let (v2_processed, v2_append_failed, v2_query_ok) = reconcile_opencode_v2_sessions(
                journal,
                &conn,
                &sref,
                db_path,
                reg,
                &mut stats,
                &mut sids,
                &cold_backfill_ids,
                &mut cold_backfilled_sids,
                &mut pending_cold_for_db,
                &mut seen_pending_sids,
            );
            if v2_processed {
                schema_processed_any = true;
            }
            if v2_append_failed {
                any_db_append_failed = true;
            }

            let sess_cols = sqlite_table_columns(&conn, "session");
            if !sess_cols.contains("id") || !sess_cols.contains("time_updated") {
                if v2_query_ok {
                    pending_cold_for_db.retain(|sid, _| seen_pending_sids.contains(sid));
                }
                if pending_cold_for_db.is_empty() {
                    reg.opencode_pending_cold_sids.remove(db_path);
                } else {
                    reg.opencode_pending_cold_sids
                        .insert(db_path.clone(), pending_cold_for_db);
                }
                if !v2_append_failed {
                    prune_hash_map(&mut reg.opencode_db_stamps, 64);
                    reg.opencode_db_stamps.insert(db_path.clone(), stamp);
                }
                continue;
            }
            stats.files_processed += 1;
            let sel_dir = if sess_cols.contains("directory") {
                "COALESCE(directory, '')"
            } else {
                "''"
            };
            let sel_title = if sess_cols.contains("title") {
                "COALESCE(title, '')"
            } else {
                "''"
            };
            let sel_ver = if sess_cols.contains("version") {
                "COALESCE(version, '')"
            } else {
                "''"
            };
            let sel_created = if sess_cols.contains("time_created") {
                "COALESCE(time_created, time_updated)"
            } else {
                "time_updated"
            };
            let sel_archived = if sess_cols.contains("time_archived") {
                "time_archived"
            } else {
                "NULL"
            };
            let sel_diffs = if sess_cols.contains("summary_diffs") {
                "summary_diffs"
            } else {
                "NULL"
            };

            let sql = format!(
                "SELECT id, {sel_dir}, {sel_title}, {sel_ver}, {sel_created}, time_updated, {sel_archived}, {sel_diffs} FROM session ORDER BY time_updated DESC LIMIT {OPENCODE_SESSION_LIMIT}"
            );
            let mut stmt = match conn.prepare(&sql) {
                Ok(s) => s,
                Err(e) => {
                    stats.errors += 1;
                    if stats.error_messages.len() < 10 {
                        stats
                            .error_messages
                            .push(format!("opencode query failed: {e}"));
                    }
                    continue;
                }
            };
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, Option<i64>>(6)?,
                    r.get::<_, Option<String>>(7)?,
                ))
            });
            let Ok(iter) = rows else { continue };
            schema_processed_any = true;

            let part_cols = sqlite_table_columns(&conn, "part");
            let has_parts = part_cols.contains("session_id")
                && part_cols.contains("data")
                && part_cols.contains("time_created");
            let perm_cols = sqlite_table_columns(&conn, "permission");
            let has_perms = perm_cols.contains("id")
                && perm_cols.contains("time_updated")
                && perm_cols.contains("session_id");
            let mut perm_sql = String::from(
                "SELECT COALESCE(MAX(time_updated), 0) FROM permission WHERE session_id = ?1",
            );
            if perm_cols.contains("resolved_at") {
                perm_sql.push_str(" AND resolved_at IS NULL");
            }
            if perm_cols.contains("status") {
                perm_sql.push_str(" AND LOWER(COALESCE(status, '')) NOT IN ('resolved', 'approved', 'denied', 'replied', 'completed', 'cancelled')");
            }

            let mut legacy_append_failed = false;
            for row in iter.flatten() {
                let (
                    raw_id,
                    dir,
                    raw_title,
                    version,
                    created_ts,
                    updated_ts,
                    archived_ts,
                    diffs_json,
                ) = row;
                let norm_updated = if updated_ts.abs() < 100_000_000_000 {
                    updated_ts.saturating_mul(1000)
                } else {
                    updated_ts
                };
                if pending_cold_for_db.get(&raw_id).copied() == Some(norm_updated) {
                    seen_pending_sids.insert(raw_id.clone());
                }
                let pending_perm = if has_perms {
                    let max_perm_ts: i64 = conn
                        .query_row(&perm_sql, [&raw_id], |r| r.get::<_, i64>(0))
                        .unwrap_or(0);
                    let norm_perm = if max_perm_ts > 0 && max_perm_ts.abs() < 100_000_000_000 {
                        max_perm_ts.saturating_mul(1000)
                    } else {
                        max_perm_ts
                    };
                    norm_perm > 0
                        && norm_perm >= reg.opencode_db_min_ms
                        && norm_perm >= norm_updated
                        && (now_ms - norm_perm).abs() < 300_000
                } else {
                    false
                };
                let cursor_key = format!("{db_path}::{raw_id}");
                let has_existing_proj = journal.cached_projection(&raw_id).ok().flatten().is_some();
                let is_cold_backfill = cold_backfill_ids.get(&raw_id).copied()
                    == Some(norm_updated)
                    && !cold_backfilled_sids.contains(&raw_id)
                    && norm_updated < reg.opencode_db_min_ms
                    && !reg.opencode_spool_started.contains(&raw_id)
                    && !has_existing_proj;
                if norm_updated < reg.opencode_db_min_ms && !is_cold_backfill {
                    if has_existing_proj || reg.opencode_spool_started.contains(&raw_id) {
                        pending_cold_for_db.remove(&raw_id);
                    }
                    insert_cursor(&mut reg.opencode_cursors, cursor_key, norm_updated);
                    continue;
                }
                if reg.opencode_spool_started.contains(&raw_id) {
                    pending_cold_for_db.remove(&raw_id);
                    sync_opencode_db_meta(&conn, &raw_id, &raw_id, false);
                    insert_cursor(&mut reg.opencode_cursors, cursor_key, norm_updated);
                    continue;
                }
                let prev_cursor = reg.opencode_cursors.get(&cursor_key).copied().unwrap_or(0);
                if norm_updated <= prev_cursor {
                    pending_cold_for_db.remove(&raw_id);
                    continue;
                }
                let sid = if raw_id.is_empty() {
                    truncated_sha256_hex(&format!("{sref}{raw_id}"))
                } else {
                    raw_id.clone()
                };
                let cutoff = journal.dismissed_cutoff_ms(&sid);
                if norm_updated <= cutoff {
                    pending_cold_for_db.remove(&raw_id);
                    insert_cursor(&mut reg.opencode_cursors, cursor_key, norm_updated);
                    continue;
                }
                let agent_ver = non_empty_str(&version);
                let created_iso = epoch_to_iso_ms(created_ts);
                let updated_iso = epoch_to_iso_ms(updated_ts);

                let mut events: Vec<EventEnvelope> = Vec::new();
                let mut started_map = serde_json::Map::new();
                if !dir.trim().is_empty() {
                    started_map.insert(
                        "workspace_label_hash".to_string(),
                        Value::String(derive_workspace_label_hash(&dir)),
                    );
                }
                events.push(make_generic_envelope(
                    "opencode",
                    "sqlite",
                    &sref,
                    &sid,
                    agent_ver.clone(),
                    0,
                    &format!("oc_start:{raw_id}"),
                    &created_iso,
                    Some(created_iso.clone()),
                    "P",
                    "session.started",
                    Value::Object(started_map),
                ));
                events.push(make_generic_envelope(
                    "opencode",
                    "sqlite",
                    &sref,
                    &sid,
                    agent_ver.clone(),
                    1,
                    &format!("oc_health:{raw_id}"),
                    &created_iso,
                    Some(created_iso.clone()),
                    "P",
                    "source.health_changed",
                    json!({"health": "healthy"}),
                ));

                let mut changed_paths: Vec<String> = Vec::new();
                let mut latest_change_ts: Option<i64> = None;
                if let Some(dj) = diffs_json {
                    if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&dj) {
                        for entry in arr {
                            if changed_paths.len() >= MAX_PATHS_PER_CHANGE {
                                break;
                            }
                            if let Some(fp) = entry
                                .get("file")
                                .or_else(|| entry.get("path"))
                                .and_then(Value::as_str)
                                .and_then(valid_path_str)
                            {
                                if !changed_paths.contains(&fp) {
                                    changed_paths.push(fp);
                                }
                            }
                        }
                    }
                }

                if has_parts {
                    if let Ok(mut pstmt) = conn.prepare(
                        "SELECT id, time_created, data FROM part WHERE session_id = ?1 ORDER BY time_created ASC LIMIT ?2",
                    ) {
                        if let Ok(prows) = pstmt.query_map(
                            rusqlite::params![raw_id, OPENCODE_PART_LIMIT_PER_SESSION as i64],
                            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)),
                        ) {
                            for (pidx, prow) in prows.flatten().enumerate() {
                                let (pid, pts, pdata) = prow;
                                let Ok(Value::Object(po)) = serde_json::from_str::<Value>(&pdata) else {
                                    continue;
                                };
                                let ptype = po.get("type").and_then(Value::as_str).unwrap_or("");
                                let piso = epoch_to_iso_ms(pts);
                                if ptype == "patch" {
                                    if let Some(Value::Array(files)) = po.get("files") {
                                        for f in files {
                                            if changed_paths.len() >= MAX_PATHS_PER_CHANGE {
                                                break;
                                            }
                                            if let Some(fp) = f.as_str().and_then(valid_path_str) {
                                                if !changed_paths.contains(&fp) {
                                                    changed_paths.push(fp);
                                                }
                                                latest_change_ts = Some(latest_change_ts.map(|m| m.max(pts)).unwrap_or(pts));
                                            }
                                        }
                                    }
                                } else if ptype == "tool" {
                                    let tool_name = po.get("tool").and_then(Value::as_str).unwrap_or("");
                                    if let Some(st) = po.get("state").and_then(Value::as_object) {
                                        let status = st.get("status").and_then(Value::as_str).unwrap_or("");
                                        if matches!(tool_name, "edit" | "write" | "patch" | "multiedit") && status == "completed" {
                                            if let Some(fp) = st
                                                .get("input")
                                                .and_then(|i| i.get("filePath").or_else(|| i.get("file_path")).or_else(|| i.get("path")))
                                                .and_then(Value::as_str)
                                                .and_then(valid_path_str)
                                            {
                                                if !changed_paths.contains(&fp) && changed_paths.len() < MAX_PATHS_PER_CHANGE {
                                                    changed_paths.push(fp);
                                                }
                                                latest_change_ts = Some(latest_change_ts.map(|m| m.max(pts)).unwrap_or(pts));
                                            }
                                        } else if tool_name == "bash" && matches!(status, "completed" | "error") {
                                            let meta_exit = st
                                                .get("metadata")
                                                .and_then(|m| {
                                                    m.get("exit").and_then(Value::as_i64)
                                                        .or_else(|| m.get("exitCode").and_then(Value::as_i64))
                                                });
                                            if let Some(code) = meta_exit {
                                                let cmd = st
                                                    .get("input")
                                                    .and_then(|i| i.get("command").or_else(|| i.get("cmd")))
                                                    .and_then(Value::as_str)
                                                    .unwrap_or("");
                                                if let Some(runner) = extract_test_runner(cmd) {
                                                    let mut out_text = String::new();
                                                    if let Some(ov) = st.get("output") {
                                                        collect_text_segments(ov, &mut out_text, 32768);
                                                    }
                                                    if let Some(mo) = st.get("metadata").and_then(|m| m.get("output")) {
                                                        collect_text_segments(mo, &mut out_text, 32768);
                                                    }
                                                    let counts = extract_check_counts(&out_text);
                                                    let has_summary_fail = counts.1.unwrap_or(0) > 0 && counts.0.is_some();
                                                    let res = if code == 0 && status != "error" && !has_summary_fail { "passed" } else { "failed" };
                                                    let chk_payload = build_check_payload(runner, res, Some(code), counts);
                                                    events.push(make_generic_envelope(
                                                        "opencode",
                                                        "sqlite",
                                                        &sref,
                                                        &sid,
                                                        agent_ver.clone(),
                                                        100 + pidx,
                                                        &format!("oc_chk:{pid}"),
                                                        &piso,
                                                        Some(piso.clone()),
                                                        "A",
                                                        "check.result_reported",
                                                        chk_payload,
                                                    ));
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                if !changed_paths.is_empty() {
                    let chg_iso = epoch_to_iso_ms(latest_change_ts.unwrap_or(created_ts));
                    events.push(make_generic_envelope(
                        "opencode",
                        "sqlite",
                        &sref,
                        &sid,
                        agent_ver.clone(),
                        9000,
                        &format!("oc_chg:{raw_id}:{norm_updated}"),
                        &chg_iso,
                        Some(chg_iso.clone()),
                        "P",
                        "workspace.change_observed",
                        json!({"paths": changed_paths, "change_kind": "modified"}),
                    ));
                }

                if pending_perm && (now_ms - norm_updated).abs() < 300_000 {
                    events.push(make_generic_envelope(
                        "opencode",
                        "sqlite",
                        &sref,
                        &sid,
                        agent_ver.clone(),
                        9500,
                        &format!("oc_wait:{raw_id}:{norm_updated}"),
                        &updated_iso,
                        Some(updated_iso.clone()),
                        "I",
                        "session.waiting_reported",
                        json!({"reason": "opencode_permission_row"}),
                    ));
                } else if archived_ts.is_some() || is_cold_backfill {
                    events.push(make_generic_envelope(
                        "opencode",
                        "sqlite",
                        &sref,
                        &sid,
                        agent_ver.clone(),
                        9500,
                        &format!("oc_done:{raw_id}:{norm_updated}"),
                        &updated_iso,
                        Some(updated_iso.clone()),
                        "P",
                        "session.finished_reported",
                        json!({}),
                    ));
                } else {
                    events.push(make_generic_envelope(
                        "opencode",
                        "sqlite",
                        &sref,
                        &sid,
                        agent_ver.clone(),
                        9500,
                        &format!("oc_act:{raw_id}:{norm_updated}"),
                        &updated_iso,
                        Some(updated_iso.clone()),
                        "P",
                        "session.activity_observed",
                        json!({}),
                    ));
                }

                let outcome = journal.append_envelopes(&events);
                if outcome.storage_failed {
                    stats.errors += 1;
                    legacy_append_failed = true;
                    if is_cold_backfill {
                        pending_cold_for_db.insert(raw_id.clone(), norm_updated);
                        seen_pending_sids.insert(raw_id.clone());
                    }
                    continue;
                }
                stats.events_parsed += events.len();
                stats.events_inserted += outcome.inserted;
                stats.events_duplicates += outcome.duplicates;
                if !outcome.rejected.is_empty() {
                    stats.errors += outcome.rejected.len();
                }
                sids.insert(sid.clone());
                let display_title =
                    sanitize_title_candidate(&raw_title).or_else(|| workspace_basename(&dir));
                if let Some(t) = display_title {
                    journal.set_session_title(&sid, &t);
                }
                if !dir.trim().is_empty() {
                    journal.set_session_workspace(&sid, &dir);
                }
                sync_opencode_db_meta(&conn, &raw_id, &sid, is_cold_backfill);
                insert_cursor(&mut reg.opencode_cursors, cursor_key, norm_updated);
                pending_cold_for_db.remove(&raw_id);
                if is_cold_backfill {
                    cold_backfilled_sids.insert(raw_id.clone());
                }
            }
            if v2_query_ok {
                pending_cold_for_db.retain(|sid, _| seen_pending_sids.contains(sid));
            }
            if pending_cold_for_db.is_empty() {
                reg.opencode_pending_cold_sids.remove(db_path);
            } else {
                reg.opencode_pending_cold_sids
                    .insert(db_path.clone(), pending_cold_for_db);
            }
            if legacy_append_failed {
                any_db_append_failed = true;
            }
            if !v2_append_failed && !legacy_append_failed {
                prune_hash_map(&mut reg.opencode_db_stamps, 64);
                reg.opencode_db_stamps.insert(db_path.clone(), stamp);
            }
        }
        if cold_backfill_allowed && opened_db_any && schema_processed_any && !any_db_append_failed {
            // Mark done only after at least one DB was opened and had a
            // recognizable session schema with no failed appends.
            reg.opencode_cold_backfill_done = true;
        }
        stats.sessions_seen = sids.len();
        if stats.files_processed > 0 || !dbs.is_empty() {
            reg.active_adapters.insert("opencode".to_string());
        }
    }

    stats.finished_at = now_iso();
    stats.duration_ms = started.elapsed().as_millis() as i64;
    stats
}

#[cfg(feature = "sqlite")]
fn norm_epoch_ms(ts: i64) -> i64 {
    if ts > 0 && ts.abs() < 100_000_000_000 {
        ts.saturating_mul(1000)
    } else {
        ts
    }
}

#[cfg(feature = "sqlite")]
#[allow(clippy::too_many_arguments)]
fn reconcile_opencode_v2_sessions(
    journal: &Journal,
    conn: &rusqlite::Connection,
    sref: &str,
    db_path: &str,
    reg: &mut MultiTailRegistry,
    stats: &mut IngestStats,
    sids: &mut HashSet<String>,
    cold_backfill_ids: &HashMap<String, i64>,
    cold_backfilled_sids: &mut HashSet<String>,
    pending_cold_for_db: &mut HashMap<String, i64>,
    seen_pending_sids: &mut HashSet<String>,
) -> (bool, bool, bool) {
    let v2_cols = sqlite_table_columns(conn, "session_v2");
    if !v2_cols.contains("id") || !v2_cols.contains("time_updated") {
        return (false, false, true);
    }
    let sel_dir = if v2_cols.contains("directory") {
        "COALESCE(directory, '')"
    } else {
        "''"
    };
    let sel_title = if v2_cols.contains("title") {
        "COALESCE(title, '')"
    } else {
        "''"
    };
    let sel_ver = if v2_cols.contains("version") {
        "COALESCE(version, '')"
    } else {
        "''"
    };
    let sel_created = if v2_cols.contains("time_created") {
        "COALESCE(time_created, time_updated)"
    } else {
        "time_updated"
    };
    let sel_busy = if v2_cols.contains("time_busy") {
        "time_busy"
    } else {
        "NULL"
    };
    let sel_idle = if v2_cols.contains("time_idle") {
        "time_idle"
    } else {
        "NULL"
    };
    let sel_outcome = if v2_cols.contains("idle_outcome") {
        "idle_outcome"
    } else {
        "NULL"
    };
    let sel_archived = if v2_cols.contains("time_archived") {
        "time_archived"
    } else {
        "NULL"
    };
    let sel_compacting = if v2_cols.contains("time_compacting") {
        "time_compacting"
    } else {
        "NULL"
    };
    let sel_parent = if v2_cols.contains("parent_id") {
        "parent_id"
    } else {
        "NULL"
    };
    let sel_model = if v2_cols.contains("model") {
        "model"
    } else {
        "NULL"
    };
    let sel_tin = if v2_cols.contains("tokens_input") {
        "COALESCE(tokens_input, 0)"
    } else {
        "0"
    };
    let sel_tout = if v2_cols.contains("tokens_output") {
        "COALESCE(tokens_output, 0)"
    } else {
        "0"
    };

    let sql = format!(
        "SELECT id, {sel_dir}, {sel_title}, {sel_ver}, {sel_created}, time_updated, {sel_busy}, {sel_idle}, {sel_outcome}, {sel_archived}, {sel_compacting}, {sel_parent}, {sel_model}, ({sel_tin} + {sel_tout}) FROM session_v2 ORDER BY time_updated DESC LIMIT {OPENCODE_SESSION_LIMIT}"
    );
    let Ok(mut stmt) = conn.prepare(&sql) else {
        return (false, false, false);
    };
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, i64>(5)?,
            r.get::<_, Option<i64>>(6)?,
            r.get::<_, Option<i64>>(7)?,
            r.get::<_, Option<String>>(8)?,
            r.get::<_, Option<i64>>(9)?,
            r.get::<_, Option<i64>>(10)?,
            r.get::<_, Option<String>>(11)?,
            r.get::<_, Option<String>>(12)?,
            r.get::<_, i64>(13)?,
        ))
    });
    let Ok(iter) = rows else {
        return (false, false, false);
    };

    let mut append_failed = false;
    for row in iter.flatten() {
        let (
            raw_id,
            dir,
            raw_title,
            version,
            created_ts,
            updated_ts,
            busy_ts,
            idle_ts,
            idle_outcome,
            archived_ts,
            compacting_ts,
            parent_id,
            model_id,
            total_tokens,
        ) = row;
        let norm_updated = norm_epoch_ms(updated_ts);
        let norm_busy = busy_ts.map(norm_epoch_ms).unwrap_or(0);
        let norm_idle = idle_ts.map(norm_epoch_ms).unwrap_or(0);
        let state_cursor = norm_updated.max(norm_busy).max(norm_idle);
        let cursor_key = format!("{db_path}::v2::{raw_id}");
        let prev_cursor = reg.opencode_cursors.get(&cursor_key).copied().unwrap_or(0);
        if pending_cold_for_db.get(&raw_id).copied() == Some(norm_updated) {
            seen_pending_sids.insert(raw_id.clone());
        }

        let proj_opt = journal.cached_projection(&raw_id).ok().flatten();
        let in_spool = reg.opencode_spool_started.contains(&raw_id);
        let recent = norm_updated >= reg.opencode_db_min_ms;
        let is_cold_backfill = !recent
            && proj_opt.is_none()
            && !in_spool
            && cold_backfill_ids.get(&raw_id).copied() == Some(norm_updated)
            && !cold_backfilled_sids.contains(&raw_id);
        if proj_opt.is_none() && !in_spool && !recent && !is_cold_backfill {
            insert_cursor(&mut reg.opencode_cursors, cursor_key, norm_updated);
            continue;
        }
        if in_spool {
            pending_cold_for_db.remove(&raw_id);
        }
        if norm_updated <= journal.dismissed_cutoff_ms(&raw_id) {
            pending_cold_for_db.remove(&raw_id);
            insert_cursor(&mut reg.opencode_cursors, cursor_key, norm_updated);
            continue;
        }
        sids.insert(raw_id.clone());

        let is_idle_in_db = archived_ts.is_some() || (norm_idle > 0 && norm_idle >= norm_busy);
        // A cold-backfilled row is historical: even if the DB still looks
        // busy, project a terminal state instead of live activity/waiting.
        let treat_as_idle = is_idle_in_db || is_cold_backfill;
        let outcome_str = idle_outcome
            .as_deref()
            .unwrap_or("succeeded")
            .trim()
            .to_ascii_lowercase();
        let is_idle_proj = proj_opt
            .as_ref()
            .map(|p| {
                matches!(
                    p.lifecycle.as_str(),
                    "active" | "waiting_reported" | "unknown"
                )
            })
            .unwrap_or(false);
        let is_finished_proj = proj_opt
            .as_ref()
            .map(|p| p.lifecycle == "finished_reported")
            .unwrap_or(false);
        let is_db_reactivation = !treat_as_idle
            && norm_busy > 0
            && recent
            && is_finished_proj
            && state_cursor > prev_cursor;

        if let Ok(mut mmap) = crate::opencode_meta_map().lock() {
            let meta = mmap.entry(raw_id.clone()).or_default();
            meta.last_touched_ms = meta_now_ms();
            if let Some(pid) = parent_id.as_deref().filter(|s| !s.is_empty()) {
                if meta.parent_session_id.as_deref() != Some(pid) {
                    meta.parent_session_id = Some(pid.to_string());
                }
            }
            if let Some(mid) = model_id.as_deref().and_then(normalize_model_label) {
                if meta.model_label.as_deref() != Some(mid.as_str()) {
                    meta.model_label = Some(mid);
                }
            }
            if total_tokens > 0 {
                meta.context_tokens = Some(total_tokens);
            }
            if compacting_ts.is_some() && !treat_as_idle {
                if is_db_reactivation {
                    meta.waiting_kind = None;
                    meta.waiting_detail = None;
                    meta.current_action_label = None;
                    meta.current_action_detail = None;
                    meta.live_output_tail = None;
                }
                meta.sub_state = Some("compacting".to_string());
                meta.failure_summary = None;
            } else if treat_as_idle {
                meta.waiting_kind = None;
                meta.waiting_detail = None;
                meta.current_action_label = None;
                meta.current_action_detail = None;
                meta.live_output_tail = None;
                let needs_finish = is_idle_proj || proj_opt.is_none();
                if needs_finish
                    || state_cursor > prev_cursor
                    || outcome_str != "failed"
                    || !is_idle_in_db
                {
                    meta.failure_summary = None;
                }
                meta.sub_state = if is_cold_backfill && !is_idle_in_db {
                    None
                } else {
                    match outcome_str.as_str() {
                        "failed" => Some("failed".to_string()),
                        "interrupted" => Some("interrupted".to_string()),
                        _ => None,
                    }
                };
            } else if is_idle_proj {
                // Idle -> active transition observed in the DB.
                meta.waiting_kind = None;
                meta.waiting_detail = None;
                meta.sub_state = None;
                meta.failure_summary = None;
                if state_cursor > prev_cursor {
                    meta.live_output_tail = None;
                }
            } else if is_db_reactivation {
                // Finished -> active transition observed in the DB.
                meta.waiting_kind = None;
                meta.waiting_detail = None;
                meta.current_action_label = None;
                meta.current_action_detail = None;
                meta.sub_state = None;
                meta.failure_summary = None;
                meta.live_output_tail = None;
            }
            prune_opencode_meta(&mut mmap, &raw_id);
        }

        if state_cursor <= prev_cursor && !(treat_as_idle && is_idle_proj) {
            if proj_opt.is_some() {
                pending_cold_for_db.remove(&raw_id);
            }
            continue;
        }

        let mut events: Vec<EventEnvelope> = Vec::new();
        let agent_ver = non_empty_str(&version);
        if proj_opt.is_none() {
            let created_iso = epoch_to_iso_ms(norm_epoch_ms(created_ts));
            let mut started_map = serde_json::Map::new();
            if !dir.trim().is_empty() {
                started_map.insert(
                    "workspace_label_hash".to_string(),
                    Value::String(derive_workspace_label_hash(&dir)),
                );
            }
            events.push(make_generic_envelope(
                "opencode",
                "sqlite_v2",
                sref,
                &raw_id,
                agent_ver.clone(),
                0,
                &format!("oc_v2_start:{raw_id}"),
                &created_iso,
                Some(created_iso.clone()),
                "P",
                "session.started",
                Value::Object(started_map),
            ));
        }

        if treat_as_idle {
            let needs_finish = proj_opt
                .as_ref()
                .map(|p| {
                    matches!(
                        p.lifecycle.as_str(),
                        "active" | "waiting_reported" | "unknown"
                    )
                })
                .unwrap_or(true);
            if needs_finish {
                let fin_ms = if norm_idle > 0 {
                    norm_idle
                } else {
                    norm_updated
                };
                let fin_iso = epoch_to_iso_ms(fin_ms);
                // Only report failure/interruption when the DB recorded it.
                // For historical rows with no idle outcome, finish without
                // inventing a success/failure claim.
                let payload = if is_cold_backfill && !is_idle_in_db {
                    json!({})
                } else {
                    match outcome_str.as_str() {
                        "failed" => json!({"failed": true, "outcome": "failed"}),
                        "interrupted" => json!({"outcome": "interrupted"}),
                        _ => json!({"outcome": "succeeded"}),
                    }
                };
                events.push(make_generic_envelope(
                    "opencode",
                    "sqlite_v2",
                    sref,
                    &raw_id,
                    agent_ver,
                    9500,
                    &format!("oc_v2_idle:{raw_id}:{fin_ms}"),
                    &fin_iso,
                    Some(fin_iso.clone()),
                    "P",
                    "session.finished_reported",
                    payload,
                ));
            }
        } else if norm_busy > 0 && recent {
            // Emit activity whenever a busy session advances (including idle -> active
            // transitions or a re-activated existing projection).
            let busy_iso = epoch_to_iso_ms(norm_busy.max(norm_updated));
            events.push(make_generic_envelope(
                "opencode",
                "sqlite_v2",
                sref,
                &raw_id,
                agent_ver,
                9500,
                &format!("oc_v2_busy:{raw_id}:{}", norm_busy.max(norm_updated)),
                &busy_iso,
                Some(busy_iso.clone()),
                "P",
                "session.activity_observed",
                json!({}),
            ));
        }

        if !events.is_empty() {
            let outcome = journal.append_envelopes(&events);
            if outcome.storage_failed {
                stats.errors += 1;
                append_failed = true;
                if is_cold_backfill {
                    pending_cold_for_db.insert(raw_id.clone(), norm_updated);
                    seen_pending_sids.insert(raw_id.clone());
                }
                continue;
            }
            stats.events_parsed += events.len();
            stats.events_inserted += outcome.inserted;
            stats.events_duplicates += outcome.duplicates;
            if !outcome.rejected.is_empty() {
                stats.errors += outcome.rejected.len();
            }
        }
        if let Some(t) = sanitize_title_candidate(&raw_title).or_else(|| workspace_basename(&dir)) {
            journal.set_session_title(&raw_id, &t);
        }
        if !dir.trim().is_empty() {
            journal.set_session_workspace(&raw_id, &dir);
        }
        insert_cursor(&mut reg.opencode_cursors, cursor_key, state_cursor);
        pending_cold_for_db.remove(&raw_id);
        if is_cold_backfill {
            cold_backfilled_sids.insert(raw_id.clone());
        }
    }
    (true, append_failed, true)
}

fn insert_cursor(map: &mut HashMap<String, i64>, key: String, value: i64) {
    if map.len() >= 2048 && !map.contains_key(&key) {
        prune_i64_map(map, 1024);
    }
    map.insert(key, value);
}

fn prune_i64_map(map: &mut HashMap<String, i64>, keep: usize) {
    if map.len() <= keep {
        return;
    }
    let mut items: Vec<(i64, String)> = map.iter().map(|(k, v)| (*v, k.clone())).collect();
    items.sort_by_key(|a| std::cmp::Reverse(a.0));
    let drop: HashSet<String> = items.into_iter().skip(keep).map(|(_, k)| k).collect();
    map.retain(|k, _| !drop.contains(k));
}

fn prune_hash_map<T>(map: &mut HashMap<String, T>, keep: usize) {
    if map.len() <= keep {
        return;
    }
    // Once over the cap, drop half to keep amortized cost low.
    let target = keep / 2;
    let keys: Vec<String> = map
        .keys()
        .take(map.len().saturating_sub(target))
        .cloned()
        .collect();
    for k in keys {
        map.remove(&k);
    }
}

fn find_git_root(dir: &Path) -> Option<PathBuf> {
    let dir_str = dir.to_string_lossy().into_owned();
    if let Some((0, out)) = run_git_bounded(&dir_str, &["rev-parse", "--show-toplevel"], 1500) {
        let top = out.trim();
        if !top.is_empty() {
            return Some(PathBuf::from(top));
        }
    }
    let mut cur = dir.to_path_buf();
    for _ in 0..4 {
        if cur.join(".git").exists() {
            return Some(cur);
        }
        if !cur.pop() {
            break;
        }
    }
    None
}

fn git_index_stamp_ms(root: &Path) -> i64 {
    let mut best = 0i64;
    for rel in [".git/index", ".git/HEAD"] {
        if let Ok(m) = std::fs::metadata(root.join(rel)) {
            if let Ok(t) = m.modified() {
                if let Ok(d) = t.duration_since(std::time::UNIX_EPOCH) {
                    best = best.max(d.as_millis() as i64);
                }
            }
        }
    }
    best
}

fn parse_git_porcelain(raw: &str) -> (Vec<String>, bool) {
    let mut paths: Vec<String> = Vec::new();
    let mut truncated = false;
    for line in raw.lines() {
        if line.len() < 4 {
            continue;
        }
        let mut p = line[3..].trim();
        if let Some(pos) = p.rfind(" -> ") {
            p = p[pos + 4..].trim();
        }
        p = p.trim_matches('"');
        if let Some(vp) = valid_path_str(p) {
            if !paths.contains(&vp) {
                if paths.len() >= MAX_PATHS_PER_CHANGE {
                    truncated = true;
                    break;
                }
                paths.push(vp);
            }
        }
    }
    paths.sort();
    (paths, truncated)
}

fn max_dirty_mtime_ms(root: &Path, paths: &[String]) -> i64 {
    let mut best = 0i64;
    for p in paths.iter().take(32) {
        if let Ok(m) = std::fs::metadata(root.join(p)) {
            if let Ok(t) = m.modified() {
                if let Ok(d) = t.duration_since(std::time::UNIX_EPOCH) {
                    best = best.max(d.as_millis() as i64);
                }
            }
        }
    }
    best
}

fn trusted_git_exe() -> Option<PathBuf> {
    static GIT: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    GIT.get_or_init(|| {
        let mut candidates: Vec<PathBuf> = Vec::new();
        for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
            if let Ok(base) = std::env::var(var) {
                let b = Path::new(base.trim());
                if b.is_absolute() {
                    candidates.push(b.join("Git").join("cmd").join("git.exe"));
                    candidates.push(b.join("Git").join("bin").join("git.exe"));
                }
            }
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let b = Path::new(local.trim());
            if b.is_absolute() {
                candidates.push(b.join("Programs").join("Git").join("cmd").join("git.exe"));
            }
        }
        candidates
            .into_iter()
            .find(|p| p.is_absolute() && p.is_file())
    })
    .clone()
}

fn run_git_bounded(root: &str, args: &[&str], timeout_ms: u64) -> Option<(i32, String)> {
    use std::os::windows::process::CommandExt;
    let git_exe = trusted_git_exe()?;
    let mut cmd = std::process::Command::new(git_exe);
    // Global hardening flags: ignore repo/user fsmonitor hooks and any configured attributes.
    cmd.arg("-c")
        .arg("core.fsmonitor=false")
        .arg("-c")
        .arg("core.hooksPath=NUL")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(root);
    if args.first() == Some(&"diff") {
        cmd.arg(args[0]).arg("--no-ext-diff").arg("--no-textconv");
        for a in &args[1..] {
            cmd.arg(a);
        }
    } else {
        for a in args {
            cmd.arg(a);
        }
    }
    // Do not inherit attacker-controlled GIT_* variables or PATH from the environment.
    cmd.env_clear();
    for key in ["SystemRoot", "WINDIR", "TEMP", "TMP", "USERPROFILE", "HOME"] {
        if let Ok(v) = std::env::var(key) {
            if !v.is_empty() {
                cmd.env(key, v);
            }
        }
    }
    let sysroot = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
    let sys32 = Path::new(&sysroot).join("System32");
    cmd.env(
        "PATH",
        format!("{};{}", sys32.display(), Path::new(&sysroot).display()),
    );
    cmd.env("LC_ALL", "C");
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x0800_0000);
    let mut child = cmd.spawn().ok()?;
    let stdout_pipe = child.stdout.take();
    let reader_handle = std::thread::spawn(move || {
        let mut buf = String::new();
        if let Some(out) = stdout_pipe {
            let _ = out.take(262_144).read_to_string(&mut buf);
        }
        buf
    });
    let start = std::time::Instant::now();
    let mut exit_code: Option<i32> = None;
    let mut poll_ms = 5u64;
    while start.elapsed() < std::time::Duration::from_millis(timeout_ms) {
        if let Ok(Some(st)) = child.try_wait() {
            exit_code = Some(st.code().unwrap_or(1));
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(poll_ms));
        poll_ms = (poll_ms + 5).min(25);
    }
    if exit_code.is_none() {
        let _ = child.kill();
        let _ = child.wait();
        let _ = reader_handle.join();
        return None;
    }
    let raw = reader_handle.join().unwrap_or_default();
    Some((exit_code.unwrap_or(1), raw))
}

fn parse_git_numstat(raw: &str) -> HashMap<String, (i64, i64, bool)> {
    let mut map: HashMap<String, (i64, i64, bool)> = HashMap::new();
    for line in raw.lines() {
        let mut parts = line.splitn(3, '\t');
        let Some(a_str) = parts.next() else { continue };
        let Some(d_str) = parts.next() else { continue };
        let Some(p_raw) = parts.next() else { continue };
        let cleaned = p_raw.trim().trim_matches('"');
        let Some(vp) = valid_path_str(cleaned) else {
            continue;
        };
        if a_str.trim() == "-" || d_str.trim() == "-" {
            map.insert(vp, (0, 0, true));
            continue;
        }
        let added = a_str.trim().parse::<i64>().unwrap_or(0).max(0);
        let deleted = d_str.trim().parse::<i64>().unwrap_or(0).max(0);
        map.insert(vp, (added, deleted, false));
    }
    map
}

fn count_untracked_lines_bounded(path: &Path) -> (i64, bool) {
    let Ok(f) = std::fs::File::open(path) else {
        return (0, false);
    };
    let mut buf: Vec<u8> = Vec::with_capacity(8192);
    let Ok(n) = f.take(65_536).read_to_end(&mut buf) else {
        return (0, false);
    };
    if n == 0 {
        return (0, false);
    }
    if buf[..n].contains(&0u8) {
        return (0, true);
    }
    let mut lines = buf[..n].iter().filter(|&&b| b == b'\n').count() as i64;
    if buf[n - 1] != b'\n' {
        lines += 1;
    }
    (lines, false)
}

const EMPTY_TREE_HASH: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

fn build_git_diff_snapshot(
    root: &Path,
    root_str: &str,
    paths: &[String],
    paths_truncated: bool,
) -> Option<GitDiffSnapshot> {
    let branch = match run_git_bounded(root_str, &["rev-parse", "--abbrev-ref", "HEAD"], 1500) {
        Some((0, out)) => {
            let b = out.trim().to_string();
            if b.is_empty() || b == "HEAD" {
                run_git_bounded(root_str, &["symbolic-ref", "--short", "HEAD"], 1500)
                    .and_then(|(c, s)| {
                        if c == 0 {
                            Some(s.trim().to_string())
                        } else {
                            None
                        }
                    })
                    .filter(|s| !s.is_empty())
            } else {
                Some(b)
            }
        }
        _ => run_git_bounded(root_str, &["symbolic-ref", "--short", "HEAD"], 1500)
            .and_then(|(c, s)| {
                if c == 0 {
                    Some(s.trim().to_string())
                } else {
                    None
                }
            })
            .filter(|s| !s.is_empty()),
    };

    let head_ok = matches!(
        run_git_bounded(root_str, &["rev-parse", "--verify", "HEAD"], 1500),
        Some((0, _))
    );
    let mut numstat_result = if head_ok {
        run_git_bounded(root_str, &["diff", "--numstat", "HEAD"], 2000)
    } else {
        run_git_bounded(root_str, &["diff", "--numstat", EMPTY_TREE_HASH], 2000)
    };
    if head_ok && !matches!(numstat_result, Some((0, _))) {
        numstat_result = run_git_bounded(root_str, &["diff", "--cached", "--numstat"], 2000);
    }
    let numstat_raw = match numstat_result {
        Some((0, out)) => out,
        _ => return None,
    };
    let stats_map = parse_git_numstat(&numstat_raw);

    let mut total_added: i64 = stats_map.values().map(|(a, _, _)| *a).sum();
    let total_deleted: i64 = stats_map.values().map(|(_, d, _)| *d).sum();
    let mut untracked_counts: Vec<(i64, bool)> = Vec::new();
    for p in paths.iter().take(MAX_PATHS_PER_CHANGE) {
        if stats_map.contains_key(p) {
            untracked_counts.push((0, false));
        } else {
            let (ul, ubin) = count_untracked_lines_bounded(&root.join(p));
            total_added += ul;
            untracked_counts.push((ul, ubin));
        }
    }
    let untracked_observed = paths
        .iter()
        .take(MAX_PATHS_PER_CHANGE)
        .filter(|p| !stats_map.contains_key(*p))
        .count();
    let files_changed = stats_map.len() + untracked_observed;

    let mut files: Vec<GitDiffFileStat> = Vec::new();
    for (idx, p) in paths.iter().take(MAX_PATHS_PER_CHANGE).enumerate() {
        if files.len() >= MAX_PATHS_PER_CHANGE {
            break;
        }
        let (added, deleted, binary) = if let Some(&(a, d, bin)) = stats_map.get(p) {
            (a, d, bin)
        } else {
            let (ul, ubin) = untracked_counts.get(idx).copied().unwrap_or((0, false));
            (ul, 0, ubin)
        };
        files.push(GitDiffFileStat {
            path: p.clone(),
            added,
            deleted,
            binary,
            patch: None,
        });
    }
    for (p, &(a, d, bin)) in &stats_map {
        if files.len() >= MAX_PATHS_PER_CHANGE {
            break;
        }
        if !files.iter().any(|f| &f.path == p) {
            files.push(GitDiffFileStat {
                path: p.clone(),
                added: a,
                deleted: d,
                binary: bin,
                patch: None,
            });
        }
    }
    attach_bounded_git_patches(root_str, head_ok, &mut files);
    let truncated = paths_truncated || files_changed > files.len();
    Some(GitDiffSnapshot {
        branch,
        added: total_added,
        deleted: total_deleted,
        files_changed,
        files,
        truncated,
        computed_at: now_iso(),
    })
}

fn strip_verbatim_prefix(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        if let Some(unc) = rest.strip_prefix("UNC\\") {
            return PathBuf::from(format!(r"\\{unc}"));
        }
        return PathBuf::from(rest);
    }
    p
}

fn canonicalize_best_effort(path: &Path) -> Option<PathBuf> {
    if let Ok(c) = std::fs::canonicalize(path) {
        return Some(strip_verbatim_prefix(c));
    }
    let mut cur = path.to_path_buf();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    while let Some(name) = cur.file_name().map(|n| n.to_os_string()) {
        tail.push(name);
        if !cur.pop() {
            return None;
        }
        if let Ok(mut base) = std::fs::canonicalize(&cur) {
            base = strip_verbatim_prefix(base);
            for seg in tail.into_iter().rev() {
                base.push(seg);
            }
            return Some(base);
        }
    }
    None
}

fn strip_lexical_root(root: &Path, raw_path: &Path, raw_str: &str) -> Option<String> {
    if let Ok(stripped) = raw_path.strip_prefix(root) {
        return Some(stripped.to_string_lossy().into_owned());
    }
    let root_s = root.to_string_lossy().replace('\\', "/");
    let norm_s = raw_str.replace('\\', "/");
    let root_trim = root_s.trim_end_matches('/');
    if cfg!(windows) {
        if norm_s
            .to_ascii_lowercase()
            .starts_with(&format!("{}/", root_trim.to_ascii_lowercase()))
        {
            return Some(norm_s[root_trim.len() + 1..].to_string());
        }
    } else if let Some(rest) = norm_s.strip_prefix(&format!("{root_trim}/")) {
        return Some(rest.to_string());
    }
    None
}

fn strip_git_root_rel(root: &Path, canon_root: Option<&Path>, raw: &str) -> (String, bool) {
    let trimmed = raw.trim();
    let raw_path = Path::new(trimmed);
    let (rel, inside) = if let Some(r) = strip_lexical_root(root, raw_path, trimmed) {
        (r, true)
    } else if raw_path.is_absolute() {
        // Resolve 8.3 short names (e.g. RUNNER~1 vs runneradmin) and junctions against git toplevel.
        let resolved_root = canon_root
            .map(Path::to_path_buf)
            .or_else(|| canonicalize_best_effort(root));
        if let (Some(cr), Some(cp)) = (resolved_root, canonicalize_best_effort(raw_path)) {
            let cp_str = cp.to_string_lossy().into_owned();
            if let Some(r) = strip_lexical_root(&cr, &cp, &cp_str) {
                (r, true)
            } else {
                (trimmed.replace('\\', "/"), false)
            }
        } else {
            (trimmed.replace('\\', "/"), false)
        }
    } else {
        (trimmed.replace('\\', "/"), true)
    };
    let unified = rel.replace('\\', "/");
    let no_dot = unified.strip_prefix("./").unwrap_or(&unified);
    (no_dot.to_string(), inside)
}

fn normalize_path_for_git_match(root: &Path, canon_root: Option<&Path>, raw: &str) -> String {
    let (rel, _) = strip_git_root_rel(root, canon_root, raw);
    if cfg!(windows) {
        rel.to_ascii_lowercase()
    } else {
        rel
    }
}

fn relative_path_in_root(root: &Path, canon_root: Option<&Path>, raw: &str) -> Option<String> {
    if raw.trim().is_empty() {
        return None;
    }
    let (rel, inside) = strip_git_root_rel(root, canon_root, raw);
    if !inside {
        return None;
    }
    valid_path_str(&rel)
}

fn filter_git_diff_for_session(
    repo_snap: &GitDiffSnapshot,
    root: &Path,
    session_paths: &[String],
) -> GitDiffSnapshot {
    if session_paths.is_empty() {
        return GitDiffSnapshot {
            branch: repo_snap.branch.clone(),
            added: 0,
            deleted: 0,
            files_changed: 0,
            files: Vec::new(),
            truncated: false,
            computed_at: repo_snap.computed_at.clone(),
        };
    }
    let canon_root = canonicalize_best_effort(root);
    let canon_ref = canon_root.as_deref();
    let allowed: HashSet<String> = session_paths
        .iter()
        .map(|p| normalize_path_for_git_match(root, canon_ref, p))
        .collect();
    let mut files: Vec<GitDiffFileStat> = repo_snap
        .files
        .iter()
        .filter(|f| allowed.contains(&normalize_path_for_git_match(root, canon_ref, &f.path)))
        .cloned()
        .collect();
    let mut seen: HashSet<String> = files
        .iter()
        .map(|f| normalize_path_for_git_match(root, canon_ref, &f.path))
        .collect();
    let root_str = root.to_string_lossy().into_owned();
    for raw_p in session_paths.iter().take(24) {
        let Some(rel) = relative_path_in_root(root, canon_ref, raw_p) else {
            continue;
        };
        let norm_key = normalize_path_for_git_match(root, canon_ref, &rel);
        if seen.contains(&norm_key) {
            continue;
        }
        if let Some((0, st_out)) =
            run_git_bounded(&root_str, &["status", "--porcelain=v1", "--", &rel], 200)
        {
            let line = st_out.lines().next().unwrap_or("");
            if line.starts_with("??") {
                let (ul, ubin) = count_untracked_lines_bounded(&root.join(&rel));
                seen.insert(norm_key);
                files.push(GitDiffFileStat {
                    path: rel,
                    added: ul,
                    deleted: 0,
                    binary: ubin,
                    patch: None,
                });
            } else if !line.trim().is_empty() {
                if let Some((0, num_out)) =
                    run_git_bounded(&root_str, &["diff", "--numstat", "HEAD", "--", &rel], 200)
                {
                    let parsed = parse_git_numstat(&num_out);
                    if let Some(&(a, d, bin)) = parsed.get(&rel) {
                        seen.insert(norm_key);
                        files.push(GitDiffFileStat {
                            path: rel,
                            added: a,
                            deleted: d,
                            binary: bin,
                            patch: None,
                        });
                    }
                }
            }
        }
    }
    let added: i64 = files.iter().map(|f| f.added).sum();
    let deleted: i64 = files.iter().map(|f| f.deleted).sum();
    let files_changed = files.len();
    let truncated = repo_snap.truncated && allowed.iter().any(|norm_p| !seen.contains(norm_p));
    GitDiffSnapshot {
        branch: repo_snap.branch.clone(),
        added,
        deleted,
        files_changed,
        files,
        truncated,
        computed_at: repo_snap.computed_at.clone(),
    }
}

fn file_mtime_ms(path: &Path) -> i64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

struct GitProbeState {
    epoch: u64,
    repo_files: HashMap<String, GitRepoFileMap>,
    snapshots: HashMap<String, (i64, String)>,
    session_sigs: HashMap<String, String>,
    backoffs: HashMap<String, GitBackoffState>,
}

fn collect_git_root_sessions(journal: &Journal) -> Vec<GitRootSessions> {
    let Ok((summaries, _)) = journal.cached_summaries_and_sources() else {
        return Vec::new();
    };
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let mut pairs: Vec<(String, String, bool)> = Vec::new();
    for s in &summaries {
        let is_active = s.lifecycle == "active";
        let is_live = matches!(s.lifecycle.as_str(), "active" | "waiting_reported");
        let recent = s
            .last_observed_at
            .as_deref()
            .and_then(parse_time_ms)
            .map(|t| (now_ms - t) <= 2 * 3_600_000)
            .unwrap_or(false);
        if !is_live && !recent {
            continue;
        }
        if let Some(cwd) = journal.get_session_workspace(&s.session_id) {
            pairs.push((s.session_id.clone(), cwd, is_active));
        }
    }
    if pairs.is_empty() {
        return Vec::new();
    }
    let mut root_sessions: Vec<GitRootSessions> = Vec::new();
    for (sid, cwd, is_active) in pairs {
        let Some(root) = find_git_root(Path::new(&cwd)) else {
            continue;
        };
        let root_str = root.to_string_lossy().into_owned();
        let key = root_str.to_ascii_lowercase();
        if let Some((_, _, sids)) = root_sessions.iter_mut().find(|(k, _, _)| k == &key) {
            sids.push((sid, is_active));
        } else if root_sessions.len() < 8 {
            root_sessions.push((key, root_str, vec![(sid, is_active)]));
        }
    }
    root_sessions
}

struct GitProbeDelta {
    inserted: usize,
    succeeded_roots: Vec<String>,
    failed_roots: Vec<String>,
    repo_files: HashMap<String, GitRepoFileMap>,
    snapshots: HashMap<String, (i64, String)>,
    session_sigs: HashMap<String, String>,
}

fn probe_git_roots(
    journal: &Journal,
    root_sessions: &[GitRootSessions],
    state: &GitProbeState,
    reg_guard: Option<&Arc<Mutex<MultiTailRegistry>>>,
) -> GitProbeDelta {
    let now = std::time::Instant::now();
    let mut delta = GitProbeDelta {
        inserted: 0,
        succeeded_roots: Vec::new(),
        failed_roots: Vec::new(),
        repo_files: HashMap::new(),
        snapshots: HashMap::new(),
        session_sigs: HashMap::new(),
    };
    for (root_key, root_str, sids) in root_sessions {
        if should_skip_git_repo(&state.backoffs, root_key, now) {
            continue;
        }
        let root = Path::new(root_str);
        let stamp_ms = git_index_stamp_ms(root);
        let snap_key = format!("root::{root_key}");
        let Some((code, raw)) =
            run_git_bounded(root_str, &["status", "--porcelain=v1", "-uall"], 2000)
        else {
            delta.failed_roots.push(root_key.clone());
            continue;
        };
        if code != 0 {
            delta.failed_roots.push(root_key.clone());
            continue;
        }
        let (paths, paths_truncated) = parse_git_porcelain(&raw);
        let file_ms = max_dirty_mtime_ms(root, &paths);
        let effective_ms = file_ms.max(stamp_ms);
        let Some(repo_snap) = build_git_diff_snapshot(root, root_str, &paths, paths_truncated)
        else {
            delta.failed_roots.push(root_key.clone());
            continue;
        };
        delta.succeeded_roots.push(root_key.clone());
        if let Some(reg_arc) = reg_guard {
            if reg_arc.lock().unwrap().git_epoch != state.epoch {
                return delta;
            }
        }
        let mut cur_files: GitRepoFileMap = HashMap::with_capacity(repo_snap.files.len());
        for f in &repo_snap.files {
            let mt = file_mtime_ms(&root.join(&f.path));
            cur_files.insert(f.path.clone(), (f.added, f.deleted, f.binary, mt));
        }

        let delta_paths: Vec<String> = if let Some(prev_files) = state.repo_files.get(root_key) {
            cur_files
                .iter()
                .filter(|(p, sig)| prev_files.get(*p) != Some(*sig))
                .map(|(p, _)| p.clone())
                .collect()
        } else {
            Vec::new()
        };
        delta.repo_files.insert(root_key.clone(), cur_files);

        let sig_parts: Vec<String> = repo_snap
            .files
            .iter()
            .map(|f| format!("{}:{}:{}:{}", f.path, f.added, f.deleted, f.binary))
            .collect();
        let state_sig = sha256_hex(&format!(
            "{}:{}:{}:{}:{}:{}",
            effective_ms,
            repo_snap.branch.as_deref().unwrap_or(""),
            repo_snap.added,
            repo_snap.deleted,
            repo_snap.truncated,
            sig_parts.join("\n")
        ));
        let prev_sig = state.snapshots.get(&snap_key).map(|x| x.1.clone());
        delta
            .snapshots
            .insert(snap_key, (effective_ms, state_sig.clone()));
        let changed = prev_sig.as_deref() != Some(state_sig.as_str()) || !delta_paths.is_empty();

        let (delta_norm, canon_root): (HashSet<String>, Option<PathBuf>) =
            if !delta_paths.is_empty() && !sids.is_empty() {
                let canon = canonicalize_best_effort(root);
                let norm = delta_paths
                    .iter()
                    .map(|p| normalize_path_for_git_match(root, canon.as_deref(), p))
                    .collect();
                (norm, canon)
            } else {
                (HashSet::new(), None)
            };
        let sref = sha256_hex(&format!("workspace_git:{root_str}"));
        let obs = if effective_ms > 0 {
            format_iso_ms(effective_ms)
        } else {
            now_iso()
        };

        for (sid, is_active) in sids {
            let session_paths = journal
                .cached_projection(sid)
                .ok()
                .flatten()
                .map(|p| p.changed_paths)
                .unwrap_or_default();
            if *is_active && !delta_norm.is_empty() && !session_paths.is_empty() {
                let mut matched_paths: Vec<String> = Vec::new();
                let mut matched_seen: HashSet<String> = HashSet::new();
                for sp in &session_paths {
                    let norm = normalize_path_for_git_match(root, canon_root.as_deref(), sp);
                    if delta_norm.contains(&norm) && matched_seen.insert(norm) {
                        matched_paths.push(sp.clone());
                    }
                }
                if !matched_paths.is_empty() {
                    let paths_hash =
                        sha256_hex(&format!("{}:{}", effective_ms, matched_paths.join("\n")));
                    let ev = make_generic_envelope(
                        "workspace_git",
                        "git_delta",
                        &sref,
                        sid,
                        None,
                        0,
                        &format!("git:{sid}:{paths_hash}"),
                        &obs,
                        Some(obs.clone()),
                        "P",
                        "workspace.change_observed",
                        json!({"paths": matched_paths, "change_kind": "modified"}),
                    );
                    delta.inserted += journal.append_envelopes(&[ev]).inserted;
                }
            }
            let sess_sig = sha256_hex(&format!("{}:{}", state_sig, session_paths.join("\n")));
            if changed || state.session_sigs.get(sid).map(String::as_str) != Some(sess_sig.as_str())
            {
                let scoped = filter_git_diff_for_session(&repo_snap, root, &session_paths);
                journal.set_session_git_diff(sid, &scoped);
                delta.session_sigs.insert(sid.clone(), sess_sig);
            }
        }
    }
    delta
}

fn apply_git_probe_delta(reg: &mut MultiTailRegistry, epoch: u64, delta: GitProbeDelta) {
    if reg.git_epoch != epoch {
        return;
    }
    let now = std::time::Instant::now();
    for root_key in delta.failed_roots {
        record_git_failure(&mut reg.git_backoffs, &root_key, now);
    }
    for root_key in delta.succeeded_roots {
        record_git_success(&mut reg.git_backoffs, &root_key);
    }
    for (k, v) in delta.repo_files {
        prune_hash_map(&mut reg.git_repo_files, 64);
        reg.git_repo_files.insert(k, v);
    }
    for (k, v) in delta.snapshots {
        prune_hash_map(&mut reg.git_snapshots, 128);
        reg.git_snapshots.insert(k, v);
    }
    for (k, v) in delta.session_sigs {
        prune_hash_map(&mut reg.git_session_sigs, 2048);
        reg.git_session_sigs.insert(k, v);
    }
}

fn snapshot_git_probe_state(
    reg: &MultiTailRegistry,
    root_sessions: &[GitRootSessions],
) -> GitProbeState {
    let mut repo_files = HashMap::new();
    let mut snapshots = HashMap::new();
    let mut session_sigs = HashMap::new();
    for (root_key, _, sids) in root_sessions {
        if let Some(m) = reg.git_repo_files.get(root_key) {
            repo_files.insert(root_key.clone(), m.clone());
        }
        let snap_key = format!("root::{root_key}");
        if let Some(s) = reg.git_snapshots.get(&snap_key) {
            snapshots.insert(snap_key, s.clone());
        }
        for (sid, _) in sids {
            if let Some(sig) = reg.git_session_sigs.get(sid) {
                session_sigs.insert(sid.clone(), sig.clone());
            }
        }
    }
    GitProbeState {
        epoch: reg.git_epoch,
        repo_files,
        snapshots,
        session_sigs,
        backoffs: reg.git_backoffs.clone(),
    }
}

fn corroborate_git_workspaces(journal: &Journal, reg: &mut MultiTailRegistry) -> usize {
    let root_sessions = collect_git_root_sessions(journal);
    if root_sessions.is_empty() {
        return 0;
    }
    let state = snapshot_git_probe_state(reg, &root_sessions);
    let delta = probe_git_roots(journal, &root_sessions, &state, None);
    let inserted = delta.inserted;
    apply_git_probe_delta(reg, state.epoch, delta);
    inserted
}

/// Probe git workspaces without holding the `MultiTailRegistry` mutex across subprocess calls.
pub(crate) fn corroborate_git_workspaces_detached(
    journal: &Journal,
    registry: &Arc<Mutex<MultiTailRegistry>>,
) -> usize {
    let root_sessions = collect_git_root_sessions(journal);
    if root_sessions.is_empty() {
        return 0;
    }
    let state = {
        let reg = registry.lock().unwrap();
        snapshot_git_probe_state(&reg, &root_sessions)
    };
    let delta = probe_git_roots(journal, &root_sessions, &state, Some(registry));
    let inserted = delta.inserted;
    let mut reg = registry.lock().unwrap();
    apply_git_probe_delta(&mut reg, state.epoch, delta);
    inserted
}

pub(crate) fn opencode_spool_path() -> Option<PathBuf> {
    if let Ok(v) = std::env::var("AWR_OPENCODE_SPOOL") {
        let t = v.trim();
        if t == "off" {
            return None;
        }
        if !t.is_empty() {
            return Some(PathBuf::from(t));
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let t = local.trim();
        if !t.is_empty() {
            return Some(
                Path::new(t)
                    .join("AgentWorkReceipt")
                    .join("opencode-spool.jsonl"),
            );
        }
    }
    Some(std::env::temp_dir().join("agent-work-receipt-opencode-spool.jsonl"))
}

fn sanitize_opencode_meta_text(raw: &str, max_chars: usize) -> Option<String> {
    let redacted = crate::redact_secrets_str(raw);
    let trimmed = redacted.trim();
    if trimmed.is_empty() {
        return None;
    }
    let upper = trimmed.to_ascii_uppercase();
    if upper.contains("CANARY_")
        || upper.contains("SECRET")
        || upper.contains("PASSWORD")
        || upper.contains("TOKEN=")
        || upper.contains("BEARER ")
    {
        return None;
    }
    let clean: String = trimmed
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max_chars)
        .collect();
    let c2 = clean.trim().to_string();
    if c2.is_empty() {
        None
    } else {
        Some(c2)
    }
}

fn sanitize_waiting_kind(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "permission" => "permission",
        "form" => "form",
        "question" => "question",
        "plan" => "plan",
        "confirmation" => "confirmation",
        _ => "permission",
    }
}

fn meta_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

const MAX_OPENCODE_META_SESSIONS: usize = 1024;

fn prune_opencode_meta(mmap: &mut HashMap<String, crate::OpenCodeSessionMeta>, keep_sid: &str) {
    if mmap.len() <= MAX_OPENCODE_META_SESSIONS {
        return;
    }
    let mut keys: Vec<(i64, String)> = mmap
        .iter()
        .map(|(k, v)| (v.last_touched_ms, k.clone()))
        .collect();
    keys.sort_by_key(|a| std::cmp::Reverse(a.0));
    let drop_keys: HashSet<String> = keys
        .into_iter()
        .skip(MAX_OPENCODE_META_SESSIONS / 2)
        .map(|(_, k)| k)
        .filter(|k| k != keep_sid)
        .collect();
    mmap.retain(|k, _| !drop_keys.contains(k));
}

fn format_provider_and_model(provider: Option<&str>, id: &str) -> Option<String> {
    let clean_id = id.trim();
    if clean_id.is_empty() {
        return None;
    }
    let combined = match provider.map(str::trim).filter(|p| !p.is_empty()) {
        Some(p)
            if !clean_id
                .to_ascii_lowercase()
                .starts_with(&format!("{}/", p.to_ascii_lowercase())) =>
        {
            format!("{p}/{clean_id}")
        }
        _ => clean_id.to_string(),
    };
    sanitize_opencode_meta_text(&combined, 64)
}

fn normalize_model_value_inner(v: &Value, depth: u8) -> Option<String> {
    if depth > 2 {
        return None;
    }
    match v {
        Value::String(s) => normalize_model_label_inner(s, depth + 1),
        Value::Object(map) => {
            let id = ["id", "modelID", "model", "name"]
                .iter()
                .find_map(|k| map.get(*k).and_then(Value::as_str))
                .map(str::trim)
                .filter(|s| !s.is_empty())?;
            let provider = ["providerID", "provider"]
                .iter()
                .find_map(|k| map.get(*k).and_then(Value::as_str))
                .map(str::trim)
                .filter(|s| !s.is_empty());
            format_provider_and_model(provider, id)
        }
        _ => None,
    }
}

fn normalize_model_label_inner(raw: &str, depth: u8) -> Option<String> {
    if depth > 2 {
        return None;
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('{') {
        let parsed = serde_json::from_str::<Value>(trimmed).ok()?;
        return normalize_model_value_inner(&parsed, depth + 1);
    }
    sanitize_opencode_meta_text(trimmed, 64)
}

pub(crate) fn normalize_model_value(v: &Value) -> Option<String> {
    normalize_model_value_inner(v, 0)
}

pub(crate) fn normalize_model_label(raw: &str) -> Option<String> {
    normalize_model_label_inner(raw, 0)
}

fn resolve_spool_activity_detail(v: &Value, tool: &str, keys: &[&str]) -> Option<String> {
    let tool_lower = tool.trim().to_ascii_lowercase();
    for key in keys {
        let Some(raw) = v.get(*key).and_then(Value::as_str) else {
            continue;
        };
        let Some(cleaned) = sanitize_opencode_meta_text(raw, 140) else {
            continue;
        };
        if cleaned.to_ascii_lowercase() == tool_lower {
            continue;
        }
        return Some(cleaned);
    }
    None
}

fn push_opencode_activity(
    meta: &mut crate::OpenCodeSessionMeta,
    label: String,
    detail: Option<String>,
    status: &str,
    at: &str,
) {
    if meta.recent_activities.len() >= 8 {
        meta.recent_activities.remove(0);
    }
    meta.recent_activities.push(crate::OpenCodeActivityDto {
        label,
        detail,
        status: status.to_string(),
        at: at.to_string(),
    });
}

const MAX_SPOOL_LINE_BYTES: usize = 1024 * 1024;

enum SpoolLineRead {
    Line(Vec<u8>, u64),
    TooLong(u64),
    Incomplete,
    Eof,
}

fn read_spool_line_bounded<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> std::io::Result<SpoolLineRead> {
    let mut out: Vec<u8> = Vec::new();
    let mut consumed_total: u64 = 0;
    let mut overflow = false;
    loop {
        let available = match reader.fill_buf() {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if available.is_empty() {
            if consumed_total == 0 {
                return Ok(SpoolLineRead::Eof);
            }
            // Partial trailing line (writer mid-append): do not advance the offset.
            return Ok(SpoolLineRead::Incomplete);
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            consumed_total += take as u64;
            if !overflow && out.len() + take > max_bytes {
                overflow = true;
                out.clear();
            }
            if !overflow {
                out.extend_from_slice(&available[..take]);
            }
            reader.consume(take);
            if overflow {
                return Ok(SpoolLineRead::TooLong(consumed_total));
            }
            return Ok(SpoolLineRead::Line(out, consumed_total));
        }
        let len = available.len();
        consumed_total += len as u64;
        if !overflow {
            if out.len() + len > max_bytes {
                overflow = true;
                out.clear();
                out.shrink_to_fit();
            } else {
                out.extend_from_slice(available);
            }
        }
        reader.consume(len);
    }
}

fn prune_hash_set(set: &mut HashSet<String>, keep: usize) {
    if set.len() <= keep {
        return;
    }
    let target = keep / 2;
    let keys: Vec<String> = set
        .iter()
        .take(set.len().saturating_sub(target))
        .cloned()
        .collect();
    for k in keys {
        set.remove(&k);
    }
}

const SPOOL_PREFIX_BYTES: u64 = 4096;

fn rotated_spool_path(base: &Path) -> PathBuf {
    let mut os = base.as_os_str().to_os_string();
    os.push(".1");
    PathBuf::from(os)
}

#[cfg(windows)]
fn spool_file_id(file: &std::fs::File) -> Option<(u32, u32, u32)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
    if ok == 0 {
        None
    } else {
        Some((
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
        ))
    }
}

#[cfg(not(windows))]
fn spool_file_id(_file: &std::fs::File) -> Option<(u32, u32, u32)> {
    None
}

fn file_modified(file: &File) -> Option<std::time::SystemTime> {
    file.metadata().ok().and_then(|m| m.modified().ok())
}

fn stamp_spool_file(file: &mut File, len: u64) -> Option<SpoolFileStamp> {
    if len == 0 {
        return None;
    }
    let file_id = spool_file_id(file);
    let modified = file_modified(file);
    let n = len.min(SPOOL_PREFIX_BYTES) as usize;
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut buf = [0u8; SPOOL_PREFIX_BYTES as usize];
    file.read_exact(&mut buf[..n]).ok()?;
    let mut h = Sha256::new();
    h.update(&buf[..n]);
    let prefix_hash: [u8; 32] = h.finalize().into();
    Some(SpoolFileStamp {
        file_id,
        prefix_len: n as u64,
        prefix_hash,
        observed_len: len,
        modified,
    })
}

fn match_and_refresh_stamp(
    file: &mut File,
    len: u64,
    prev: &SpoolFileStamp,
) -> Option<SpoolFileStamp> {
    if len < prev.prefix_len || len < prev.observed_len {
        return None;
    }
    // Only a same-length modification is treated as an in-place rewrite. A
    // normal append also changes `modified`, so never compare it when len grew.
    let modified = file_modified(file);
    if len == prev.observed_len && modified != prev.modified {
        return None;
    }
    let cur_id = spool_file_id(file);
    if let (Some(a), Some(b)) = (prev.file_id, cur_id) {
        if a != b {
            return None;
        }
    }
    let stored_id = prev.file_id.or(cur_id);
    let new_len = len.min(SPOOL_PREFIX_BYTES);
    let prev_len = prev.prefix_len as usize;
    let new_len_usize = new_len as usize;
    if prev_len == 0 || prev_len > new_len_usize {
        return None;
    }
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut buf = [0u8; SPOOL_PREFIX_BYTES as usize];
    file.read_exact(&mut buf[..prev_len]).ok()?;
    let mut h = Sha256::new();
    h.update(&buf[..prev_len]);
    let digest: [u8; 32] = h.finalize().into();
    if digest != prev.prefix_hash {
        return None;
    }
    if new_len_usize > prev_len {
        file.read_exact(&mut buf[prev_len..new_len_usize]).ok()?;
        let mut h2 = Sha256::new();
        h2.update(&buf[..new_len_usize]);
        let full: [u8; 32] = h2.finalize().into();
        return Some(SpoolFileStamp {
            file_id: stored_id,
            prefix_len: new_len,
            prefix_hash: full,
            observed_len: len,
            modified,
        });
    }
    Some(SpoolFileStamp {
        file_id: stored_id,
        prefix_len: prev.prefix_len,
        prefix_hash: prev.prefix_hash,
        observed_len: len,
        modified,
    })
}

fn empty_spool_stats(started_at: String) -> IngestStats {
    IngestStats {
        files_discovered: 0,
        files_processed: 0,
        files_capped: 0,
        events_parsed: 0,
        events_inserted: 0,
        events_duplicates: 0,
        sessions_seen: 0,
        errors: 0,
        error_messages: Vec::new(),
        truncated: false,
        started_at: started_at.clone(),
        finished_at: started_at,
        duration_ms: 0,
    }
}

fn finalize_spool_stats(
    mut stats: IngestStats,
    reg: &mut MultiTailRegistry,
    started: std::time::Instant,
    sessions_seen: usize,
) -> IngestStats {
    stats.sessions_seen = sessions_seen;
    if stats.files_processed > 0 {
        reg.active_adapters.insert("opencode".to_string());
    }
    stats.finished_at = now_iso();
    stats.duration_ms = started.elapsed().as_millis() as i64;
    stats
}

pub(crate) fn ingest_opencode_spool(journal: &Journal, reg: &mut MultiTailRegistry) -> IngestStats {
    match opencode_spool_path() {
        Some(path) => ingest_opencode_spool_at(&path, journal, reg),
        None => empty_spool_stats(now_iso()),
    }
}

fn ingest_opencode_spool_at(
    path: &Path,
    journal: &Journal,
    reg: &mut MultiTailRegistry,
) -> IngestStats {
    let started = std::time::Instant::now();
    let started_at = now_iso();
    let mut stats = empty_spool_stats(started_at);
    let mut sids: HashSet<String> = HashSet::new();
    stats.files_discovered = 1;
    let sref = sha256_hex(&format!("opencode-spool:{}", path.to_string_lossy()));

    let (mut base_file, base_len) = match std::fs::File::open(path) {
        Ok(file) => match file.metadata() {
            Ok(meta) => (Some(file), Some(meta.len())),
            Err(_) => (Some(file), None),
        },
        Err(_) => (None, None),
    };
    let base_open_ok = base_file.is_some();
    let base_available = base_open_ok && base_len.is_some();
    if base_open_ok {
        stats.files_processed = 1;
    }
    let mut same_file_done = false;

    if base_available {
        let len = base_len.unwrap_or(0);
        if let Some(prev) = reg.opencode_spool_stamp.clone() {
            if let Some(refreshed) =
                match_and_refresh_stamp(base_file.as_mut().expect("base file present"), len, &prev)
            {
                if len >= reg.opencode_spool_offset {
                    reg.opencode_spool_stamp = Some(refreshed);
                    if len > reg.opencode_spool_offset {
                        let _ = drain_spool_file(
                            base_file.take().expect("base file present"),
                            reg.opencode_spool_offset,
                            &sref,
                            journal,
                            reg,
                            &mut stats,
                            &mut sids,
                        );
                    }
                    same_file_done = true;
                }
            }
        }
    }

    if !same_file_done {
        let prev = reg.opencode_spool_stamp.clone();
        if let Some(prev) = prev {
            let rotated = rotated_spool_path(path);
            let mut tail = None;
            if let Ok(mut rfile) = std::fs::File::open(&rotated) {
                if let Ok(meta) = rfile.metadata() {
                    let rlen = meta.len();
                    if rlen > reg.opencode_spool_offset {
                        if let Some(refreshed) = match_and_refresh_stamp(&mut rfile, rlen, &prev) {
                            tail = Some((rfile, refreshed));
                        }
                    }
                }
            }
            if let Some((rfile, refreshed)) = tail {
                if !drain_rotated_tail(rfile, refreshed, &sref, journal, reg, &mut stats, &mut sids)
                {
                    return finalize_spool_stats(stats, reg, started, sids.len());
                }
            }
        }
        if !base_available {
            return finalize_spool_stats(stats, reg, started, sids.len());
        }
        reg.opencode_spool_offset = 0;
        let mut base_file = base_file.take().expect("base file present");
        let len = base_len.unwrap_or(0);
        if len == 0 {
            reg.opencode_spool_stamp = None;
            return finalize_spool_stats(stats, reg, started, sids.len());
        }
        let Some(stamp) = stamp_spool_file(&mut base_file, len) else {
            reg.opencode_spool_stamp = None;
            return finalize_spool_stats(stats, reg, started, sids.len());
        };
        reg.opencode_spool_stamp = Some(stamp);
        let _ = drain_spool_file(base_file, 0, &sref, journal, reg, &mut stats, &mut sids);
    }

    finalize_spool_stats(stats, reg, started, sids.len())
}

#[allow(clippy::too_many_arguments)]
fn drain_rotated_tail<R: Read + Seek>(
    rfile: R,
    refreshed: SpoolFileStamp,
    sref: &str,
    journal: &Journal,
    reg: &mut MultiTailRegistry,
    stats: &mut IngestStats,
    sids: &mut HashSet<String>,
) -> bool {
    stats.files_processed = 1;
    let io_error = drain_spool_file(
        rfile,
        reg.opencode_spool_offset,
        sref,
        journal,
        reg,
        stats,
        sids,
    );
    reg.opencode_spool_stamp = Some(refreshed);
    !io_error
}

fn drain_spool_file<R: Read + Seek>(
    mut file: R,
    start_offset: u64,
    sref: &str,
    journal: &Journal,
    reg: &mut MultiTailRegistry,
    stats: &mut IngestStats,
    sids: &mut HashSet<String>,
) -> bool {
    let sref = sref.to_string();
    if file.seek(SeekFrom::Start(start_offset)).is_err() {
        stats.errors += 1;
        reg.opencode_spool_offset = start_offset;
        return true;
    }
    let mut offset = start_offset;
    let mut reader = std::io::BufReader::new(file);
    let mut cutoff_cache: HashMap<String, i64> = HashMap::new();
    loop {
        let line_start = offset;
        let (bytes, consumed) = match read_spool_line_bounded(&mut reader, MAX_SPOOL_LINE_BYTES) {
            Ok(SpoolLineRead::Line(bytes, n)) => (bytes, n),
            Ok(SpoolLineRead::TooLong(n)) => {
                offset += n;
                stats.errors += 1;
                stats.truncated = true;
                continue;
            }
            Ok(SpoolLineRead::Incomplete) | Ok(SpoolLineRead::Eof) => break,
            Err(_) => {
                stats.errors += 1;
                reg.opencode_spool_offset = offset;
                return true;
            }
        };
        offset += consumed;
        let line = String::from_utf8_lossy(&bytes);
        let text = line.trim();
        if text.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(text) else {
            stats.errors += 1;
            continue;
        };
        if v.get("v").and_then(Value::as_i64) != Some(1) {
            stats.errors += 1;
            continue;
        }
        let kind = v
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if kind == "boot" {
            stats.events_parsed += 1;
            continue;
        }
        let Some(raw_sid) = v
            .get("sessionID")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            stats.errors += 1;
            continue;
        };
        let sid = raw_sid.to_string();
        let at_ms = v
            .get("at")
            .and_then(Value::as_i64)
            .filter(|t| *t > 0)
            .unwrap_or_else(|| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0)
            });
        let cutoff = *cutoff_cache
            .entry(sid.clone())
            .or_insert_with(|| journal.dismissed_cutoff_ms(&sid));
        if at_ms <= cutoff {
            // Deleted/cleared session: never replay spool records at or before the cutoff.
            continue;
        }
        let obs = epoch_to_iso_ms(at_ms);
        let seq_plugin = v.get("seq").and_then(Value::as_u64).unwrap_or(0) as usize;
        let boot = v.get("boot").and_then(Value::as_i64).unwrap_or(0);
        let cwd = v
            .get("cwd")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string());
        let mut events: Vec<EventEnvelope> = Vec::new();
        let mark_started = !reg.opencode_spool_started.contains(&sid);
        if mark_started {
            let mut started_map = serde_json::Map::new();
            if let Some(c) = &cwd {
                started_map.insert(
                    "workspace_label_hash".to_string(),
                    Value::String(derive_workspace_label_hash(c)),
                );
            }
            events.push(make_generic_envelope(
                "opencode",
                "plugin_spool",
                &sref,
                &sid,
                None,
                0,
                &format!("ocp_start:{raw_sid}"),
                &obs,
                Some(obs.clone()),
                "P",
                "session.started",
                Value::Object(started_map),
            ));
            events.push(make_generic_envelope(
                "opencode",
                "plugin_spool",
                &sref,
                &sid,
                None,
                1,
                &format!("ocp_health:{raw_sid}"),
                &obs,
                Some(obs.clone()),
                "P",
                "source.health_changed",
                json!({"health": "healthy"}),
            ));
        }
        let rec = format!("ocp:{boot}:{kind}:{raw_sid}:{seq_plugin}");
        match kind.as_str() {
            "created" | "renamed" => {}
            "prompt" | "activity" | "retrying" | "compacting" => {
                events.push(make_generic_envelope(
                    "opencode",
                    "plugin_spool",
                    &sref,
                    &sid,
                    None,
                    seq_plugin,
                    &rec,
                    &obs,
                    Some(obs.clone()),
                    "P",
                    "session.activity_observed",
                    json!({}),
                ));
            }
            "idle" => {
                let outcome = v
                    .get("outcome")
                    .and_then(Value::as_str)
                    .unwrap_or("succeeded");
                events.push(make_generic_envelope(
                    "opencode",
                    "plugin_spool",
                    &sref,
                    &sid,
                    None,
                    seq_plugin,
                    &rec,
                    &obs,
                    Some(obs.clone()),
                    "P",
                    "session.finished_reported",
                    json!({"outcome": outcome}),
                ));
            }
            "failed" => {
                let err = v.get("error").and_then(Value::as_str).unwrap_or("");
                let bounded_err: String = err.chars().take(240).collect();
                events.push(make_generic_envelope(
                    "opencode",
                    "plugin_spool",
                    &sref,
                    &sid,
                    None,
                    seq_plugin,
                    &rec,
                    &obs,
                    Some(obs.clone()),
                    "P",
                    "session.finished_reported",
                    json!({"failed": true, "error": bounded_err}),
                ));
            }
            "waiting" => {
                let wk = sanitize_waiting_kind(
                    v.get("waitingKind")
                        .and_then(Value::as_str)
                        .unwrap_or("permission"),
                );
                let action = v
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("permission");
                events.push(make_generic_envelope(
                    "opencode",
                    "plugin_spool",
                    &sref,
                    &sid,
                    None,
                    seq_plugin,
                    &rec,
                    &obs,
                    Some(obs.clone()),
                    "I",
                    "session.waiting_reported",
                    json!({"reason": "opencode_permission_asked", "action": action, "kind": wk}),
                ));
            }
            "tool_after" => {
                events.push(make_generic_envelope(
                    "opencode",
                    "plugin_spool",
                    &sref,
                    &sid,
                    None,
                    seq_plugin,
                    &format!("{rec}:act"),
                    &obs,
                    Some(obs.clone()),
                    "P",
                    "session.activity_observed",
                    json!({}),
                ));
                let tool = v.get("tool").and_then(Value::as_str).unwrap_or("");
                let status = v.get("status").and_then(Value::as_str).unwrap_or("");
                if matches!(tool, "edit" | "write" | "multiedit" | "patch") && status != "error" {
                    if let Some(fp) = v
                        .get("filePath")
                        .and_then(Value::as_str)
                        .and_then(valid_path_str)
                    {
                        events.push(make_generic_envelope(
                            "opencode",
                            "plugin_spool",
                            &sref,
                            &sid,
                            None,
                            seq_plugin,
                            &format!("{rec}:chg"),
                            &obs,
                            Some(obs.clone()),
                            "P",
                            "workspace.change_observed",
                            json!({"paths": [fp], "change_kind": "modified"}),
                        ));
                    }
                }
                if tool == "bash" {
                    if let Some(code) = v.get("exit").and_then(Value::as_i64) {
                        let command = v.get("command").and_then(Value::as_str).unwrap_or("");
                        if let Some(runner) = extract_test_runner(command) {
                            let output = v.get("output").and_then(Value::as_str).unwrap_or("");
                            let counts = extract_check_counts(output);
                            let has_summary_fail = counts.1.unwrap_or(0) > 0 && counts.0.is_some();
                            let res = if code == 0 && status != "error" && !has_summary_fail {
                                "passed"
                            } else {
                                "failed"
                            };
                            events.push(make_generic_envelope(
                                "opencode",
                                "plugin_spool",
                                &sref,
                                &sid,
                                None,
                                seq_plugin,
                                &format!("{rec}:chk"),
                                &obs,
                                Some(obs.clone()),
                                "A",
                                "check.result_reported",
                                build_check_payload(runner, res, Some(code), counts),
                            ));
                        }
                    }
                }
            }
            "execution_started" => {
                events.push(make_generic_envelope(
                    "opencode",
                    "plugin_spool",
                    &sref,
                    &sid,
                    None,
                    seq_plugin,
                    &format!("{rec}:start"),
                    &obs,
                    Some(obs.clone()),
                    "P",
                    "session.activity_observed",
                    json!({}),
                ));
            }
            "todo" | "usage" | "text_end" => {}
            _ => {}
        }
        let outcome = if events.is_empty() {
            None
        } else {
            Some(journal.append_envelopes(&events))
        };
        if let Some(outcome) = &outcome {
            if outcome.storage_failed {
                stats.errors += 1;
                reg.opencode_spool_offset = line_start;
                return true;
            }
        }
        // Commit title/workspace, started flag, and metadata only after the
        // journal append succeeds, without holding the metadata lock across journal I/O.
        sids.insert(sid.clone());
        if kind != "tool_after" {
            if let Some(t) = v
                .get("title")
                .and_then(Value::as_str)
                .and_then(sanitize_title_candidate)
            {
                journal.set_session_title(&sid, &t);
            }
        }
        if let Some(c) = &cwd {
            journal.set_session_workspace(&sid, c);
        }
        if mark_started {
            prune_hash_set(&mut reg.opencode_spool_started, 2048);
            reg.opencode_spool_started.insert(sid.clone());
        }
        if let Ok(mut mmap) = crate::opencode_meta_map().lock() {
            let entry = mmap.entry(sid.clone()).or_default();
            entry.last_touched_ms = meta_now_ms();
            if let Some(m) = v.get("model").and_then(normalize_model_value) {
                entry.model_label = Some(m);
            }
            if let Some(p) = v
                .get("parentID")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                entry.parent_session_id = Some(p.to_string());
            }
            match kind.as_str() {
                "prompt" | "activity" => {
                    entry.waiting_kind = None;
                    entry.waiting_detail = None;
                    entry.sub_state = None;
                    entry.failure_summary = None;
                    if let Some(tool) = v
                        .get("tool")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        let detail = resolve_spool_activity_detail(
                            &v,
                            tool,
                            &["filePath", "command", "detail", "target", "toolTitle"],
                        );
                        push_opencode_activity(entry, tool.to_string(), detail, "running", &obs);
                    }
                }
                "retrying" => {
                    entry.sub_state = Some("retrying".to_string());
                    entry.failure_summary = None;
                }
                "compacting" => {
                    entry.sub_state = Some("compacting".to_string());
                    entry.failure_summary = None;
                }
                "waiting" => {
                    let wk = sanitize_waiting_kind(
                        v.get("waitingKind")
                            .and_then(Value::as_str)
                            .unwrap_or("permission"),
                    );
                    entry.waiting_kind = Some(wk.to_string());
                    entry.waiting_detail = v
                        .get("action")
                        .and_then(Value::as_str)
                        .and_then(|s| sanitize_opencode_meta_text(s, 180));
                    entry.sub_state = None;
                    entry.failure_summary = None;
                    entry.live_output_tail = None;
                }
                "idle" => {
                    let outcome = v
                        .get("outcome")
                        .and_then(Value::as_str)
                        .unwrap_or("succeeded");
                    entry.waiting_kind = None;
                    entry.waiting_detail = None;
                    entry.failure_summary = None;
                    entry.current_action_label = None;
                    entry.current_action_detail = None;
                    entry.live_output_tail = None;
                    entry.sub_state = if outcome == "interrupted" {
                        Some("interrupted".to_string())
                    } else {
                        None
                    };
                }
                "failed" => {
                    entry.waiting_kind = None;
                    entry.waiting_detail = None;
                    entry.sub_state = Some("failed".to_string());
                    entry.failure_summary = v
                        .get("error")
                        .and_then(Value::as_str)
                        .and_then(|s| sanitize_opencode_meta_text(s, 220));
                }
                "tool_after" => {
                    entry.sub_state = None;
                    entry.failure_summary = None;
                    let tool = v.get("tool").and_then(Value::as_str).unwrap_or("tool");
                    let tool: String = tool
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
                        .take(32)
                        .collect();
                    let status = v
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("completed");
                    let st = if status == "error" { "failed" } else { "ok" };
                    let detail = resolve_spool_activity_detail(
                        &v,
                        &tool,
                        &["filePath", "command", "detail", "target", "toolTitle"],
                    );
                    push_opencode_activity(entry, tool, detail, st, &obs);
                }
                _ => {}
            }
            prune_opencode_meta(&mut mmap, &sid);
        }
        enrich_opencode_meta_from_spool(&sid, &kind, &v, &obs);
        if let Some(outcome) = outcome {
            stats.events_parsed += events.len();
            stats.events_inserted += outcome.inserted;
            stats.events_duplicates += outcome.duplicates;
            if !outcome.rejected.is_empty() {
                stats.errors += outcome.rejected.len();
            }
        }
    }
    reg.opencode_spool_offset = offset;
    false
}

pub(crate) fn ingest_opencode_spool_fast(
    journal: &Journal,
    registry: &Arc<Mutex<MultiTailRegistry>>,
) -> usize {
    let mut reg = registry.lock().unwrap();
    let spool = ingest_opencode_spool(journal, &mut reg);
    let inserted = spool.events_inserted;
    if inserted > 0 || !reg.adapter_stats.contains_key("opencode") {
        let entry = reg
            .adapter_stats
            .entry("opencode".to_string())
            .or_insert_with(|| IngestStats {
                files_discovered: 0,
                files_processed: 0,
                files_capped: 0,
                events_parsed: 0,
                events_inserted: 0,
                events_duplicates: 0,
                sessions_seen: 0,
                errors: 0,
                error_messages: Vec::new(),
                truncated: false,
                started_at: spool.started_at.clone(),
                finished_at: spool.finished_at.clone(),
                duration_ms: 0,
            });
        entry.events_parsed += spool.events_parsed;
        entry.events_inserted += spool.events_inserted;
        entry.events_duplicates += spool.events_duplicates;
        entry.errors += spool.errors;
        entry.finished_at = spool.finished_at;
    }
    inserted
}

pub(crate) fn ingest_opencode_dbs_with_homes(
    journal: &Journal,
    registry: &Arc<Mutex<MultiTailRegistry>>,
    homes: &DiscoveredHomes,
) -> usize {
    if homes.opencode_dbs.is_empty() {
        return 0;
    }
    let mut reg = registry.lock().unwrap();
    let dbs = ingest_opencode_dbs(journal, &homes.opencode_dbs, &mut reg);
    let inserted = dbs.events_inserted;
    let entry = reg
        .adapter_stats
        .entry("opencode".to_string())
        .or_insert_with(|| dbs.clone());
    entry.files_discovered = dbs.files_discovered;
    entry.files_processed = dbs.files_processed;
    entry.events_parsed += dbs.events_parsed;
    entry.events_inserted += dbs.events_inserted;
    entry.events_duplicates += dbs.events_duplicates;
    entry.errors += dbs.errors;
    entry.sessions_seen = entry.sessions_seen.max(dbs.sessions_seen);
    entry.finished_at = dbs.finished_at;
    inserted
}

pub(crate) fn ingest_all_auto_with_homes(
    journal: &Journal,
    registry: &Arc<Mutex<MultiTailRegistry>>,
    homes: &DiscoveredHomes,
) -> usize {
    let enabled = enabled_adapters();
    let mut reg = registry.lock().unwrap();
    let mut total_inserted = 0usize;

    if enabled.opencode {
        let spool = ingest_opencode_spool(journal, &mut reg);
        let mut ocs = if !homes.opencode_dbs.is_empty() {
            ingest_opencode_dbs(journal, &homes.opencode_dbs, &mut reg)
        } else {
            spool.clone()
        };
        if !homes.opencode_dbs.is_empty() {
            ocs.files_discovered += spool.files_discovered;
            ocs.files_processed += spool.files_processed;
            ocs.events_parsed += spool.events_parsed;
            ocs.events_inserted += spool.events_inserted;
            ocs.events_duplicates += spool.events_duplicates;
            ocs.errors += spool.errors;
            ocs.sessions_seen += spool.sessions_seen;
        }
        total_inserted += ocs.events_inserted;
        reg.adapter_stats.insert("opencode".to_string(), ocs);
    }

    total_inserted += corroborate_git_workspaces(journal, &mut reg);

    total_inserted
}

pub(crate) fn ingest_all_auto(
    journal: &Journal,
    registry: &Arc<Mutex<MultiTailRegistry>>,
) -> (usize, DiscoveredHomes) {
    let homes = discover_local_homes();
    let total_inserted = ingest_all_auto_with_homes(journal, registry, &homes);
    (total_inserted, homes)
}

fn clip_clean_chars(s: &str, max_chars: usize) -> String {
    let trimmed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let count = trimmed.chars().count();
    if count <= max_chars {
        return trimmed;
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = trimmed.chars().take(keep).collect();
    out.push('…');
    out
}

fn basename_or_tail(path_like: &str) -> String {
    let clean = path_like.trim();
    if clean.is_empty() {
        return String::new();
    }
    let name = clean.rsplit(['/', '\\']).next().unwrap_or(clean);
    if name.chars().count() <= 44 {
        return name.to_string();
    }
    if let Some(dot) = name.rfind('.') {
        let ext = &name[dot..];
        let ext_len = ext.chars().count();
        if ext_len <= 10 && 44 > ext_len + 6 {
            let head: String = name.chars().take(44 - ext_len - 1).collect();
            return format!("{head}…{ext}");
        }
    }
    clip_clean_chars(name, 44)
}

fn format_opencode_tool_action(
    tool: &str,
    command: Option<&str>,
    file_path: Option<&str>,
    target: Option<&str>,
    raw_label: Option<&str>,
) -> (String, Option<String>) {
    let tl = tool.trim().to_ascii_lowercase();
    match tl.as_str() {
        "bash" | "shell" => {
            let cmd = command.unwrap_or("");
            if let Some(runner) = extract_test_runner(cmd) {
                let verb = match runner {
                    "eslint" | "ruff" | "biome" => "Linting",
                    "tsc" | "mypy" | "pyright" => "Typechecking",
                    _ if cmd.to_ascii_lowercase().contains("build") => "Building",
                    _ => "Running tests",
                };
                return (verb.to_string(), Some(runner.to_string()));
            }
            let redacted = crate::redact_secrets_str(command.or(target).unwrap_or("").trim());
            let short = if redacted.is_empty() {
                None
            } else {
                Some(clip_clean_chars(&redacted, 52))
            };
            ("Running".to_string(), short)
        }
        "read" => {
            let src = file_path.or(target).or(raw_label).unwrap_or("");
            let base = basename_or_tail(&crate::redact_secrets_str(src));
            (
                "Reading".to_string(),
                if base.is_empty() { None } else { Some(base) },
            )
        }
        "edit" | "write" | "multiedit" | "patch" | "apply_patch" => {
            let src = file_path.or(target).or(raw_label).unwrap_or("");
            let base = basename_or_tail(&crate::redact_secrets_str(src));
            (
                "Editing".to_string(),
                if base.is_empty() { None } else { Some(base) },
            )
        }
        "grep" | "glob" | "list" | "find" | "ripgrep" => {
            let q = target.or(file_path).or(raw_label).unwrap_or("");
            let cleaned = clip_clean_chars(&crate::redact_secrets_str(q), 48);
            (
                "Searching".to_string(),
                if cleaned.is_empty() {
                    None
                } else {
                    Some(cleaned)
                },
            )
        }
        "webfetch" => {
            let u = target.or(raw_label).unwrap_or("");
            let cleaned = clip_clean_chars(&crate::redact_secrets_str(u), 48);
            let show = !cleaned.is_empty() && !cleaned.eq_ignore_ascii_case("webfetch");
            (
                "Fetching page".to_string(),
                if show { Some(cleaned) } else { None },
            )
        }
        "websearch" => {
            let q = target.or(raw_label).unwrap_or("");
            let cleaned = clip_clean_chars(&crate::redact_secrets_str(q), 48);
            let show = !cleaned.is_empty() && !cleaned.eq_ignore_ascii_case("websearch");
            (
                "Searching web".to_string(),
                if show { Some(cleaned) } else { None },
            )
        }
        "task" => {
            let d = target.or(raw_label).unwrap_or("");
            let cleaned = clip_clean_chars(&crate::redact_secrets_str(d), 48);
            (
                "Delegating".to_string(),
                if cleaned.is_empty() {
                    None
                } else {
                    Some(cleaned)
                },
            )
        }
        "todowrite" | "todo_write" => ("Updating plan".to_string(), None),
        "" => {
            let fallback = raw_label.unwrap_or("Working");
            (
                clip_clean_chars(fallback, 24),
                target.map(|t| clip_clean_chars(&crate::redact_secrets_str(t), 48)),
            )
        }
        other => {
            if let Some(rest) = other.strip_prefix("mcp_") {
                (
                    "MCP tool".to_string(),
                    Some(clip_clean_chars(&rest.replace('_', ": "), 44)),
                )
            } else if other.contains(':') || other.contains('/') {
                ("MCP tool".to_string(), Some(clip_clean_chars(other, 44)))
            } else {
                let d = target.or(file_path).or(raw_label).unwrap_or(other);
                (
                    "Working".to_string(),
                    Some(clip_clean_chars(&crate::redact_secrets_str(d), 44)),
                )
            }
        }
    }
}

fn extract_tail_lines_redacted(raw: &str, max_lines: usize, max_line_chars: usize) -> Vec<String> {
    let mut non_empty: Vec<&str> = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if non_empty.len() > max_lines {
        non_empty = non_empty.split_off(non_empty.len() - max_lines);
    }
    non_empty
        .into_iter()
        .map(|l| clip_clean_chars(&crate::redact_secrets_str(l), max_line_chars))
        .filter(|l| !l.is_empty())
        .collect()
}

fn enrich_opencode_meta_from_spool(sid: &str, kind: &str, v: &Value, obs: &str) {
    let Ok(mut mmap) = crate::opencode_meta_map().lock() else {
        return;
    };
    let meta = mmap.entry(sid.to_string()).or_default();
    meta.last_touched_ms = meta_now_ms();

    if let Some(m) = v.get("model").and_then(normalize_model_value) {
        meta.model_label = Some(m);
    }
    if let Some(p) = v
        .get("parentSessionId")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        meta.parent_session_id = Some(p.trim().to_string());
    }
    if let Some(pr) = v
        .get("prompt")
        .or_else(|| v.get("latestPrompt"))
        .or_else(|| {
            if kind == "prompt" {
                v.get("text")
            } else {
                None
            }
        })
        .and_then(Value::as_str)
    {
        let cleaned = clip_clean_chars(&crate::redact_secrets_str(pr), 180);
        if !cleaned.is_empty() {
            meta.latest_prompt = Some(cleaned);
        }
    }
    if let Some(ts) = v
        .get("turnStartedAt")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        meta.turn_started_at = Some(ts.trim().to_string());
    }
    if let Some(toks) = v
        .get("contextTokens")
        .and_then(Value::as_i64)
        .filter(|&n| n > 0)
    {
        meta.context_tokens = Some(toks);
    }
    if let Some(says) = v.get("agentSays").and_then(Value::as_str) {
        let cleaned = clip_clean_chars(&crate::redact_secrets_str(says), 280);
        if !cleaned.is_empty() {
            meta.agent_says = Some(cleaned);
        }
    }
    if let Some(arr) = v.get("todos").and_then(Value::as_array) {
        let mut parsed = Vec::with_capacity(arr.len().min(16));
        for item in arr.iter().take(16) {
            let content = item
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if content.is_empty() {
                continue;
            }
            let status = item
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("pending")
                .trim();
            let priority = item
                .get("priority")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_string());
            parsed.push(crate::OpenCodeTodoDto {
                content: clip_clean_chars(&crate::redact_secrets_str(content), 120),
                status: status.to_string(),
                priority,
            });
        }
        meta.todos = Some(parsed);
    }
    if let Some(arr) = v.get("outputTail").and_then(Value::as_array) {
        let tail: Vec<String> = arr
            .iter()
            .filter_map(Value::as_str)
            .map(|l| clip_clean_chars(&crate::redact_secrets_str(l), 180))
            .filter(|l| !l.is_empty())
            .take(3)
            .collect();
        if !tail.is_empty() {
            meta.live_output_tail = Some(tail);
        }
    }

    match kind {
        "execution_started" | "prompt" => {
            if meta.turn_started_at.is_none() || kind == "execution_started" {
                meta.turn_started_at = Some(obs.to_string());
            }
            meta.waiting_kind = None;
            meta.waiting_detail = None;
            meta.failure_summary = None;
            meta.agent_says = None;
            meta.live_output_tail = None;
            if kind == "prompt" {
                meta.current_action_label = Some("Thinking".to_string());
                meta.current_action_detail = None;
            }
        }
        "activity" | "tool_before" => {
            let via = v.get("via").and_then(Value::as_str).unwrap_or("");
            if via == "session.execution.started" {
                meta.turn_started_at = Some(obs.to_string());
                meta.agent_says = None;
                meta.live_output_tail = None;
            }
            if let Some(tool) = v
                .get("tool")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                let cmd = v.get("command").and_then(Value::as_str);
                let fp = v.get("filePath").and_then(Value::as_str);
                let tgt = v
                    .get("detail")
                    .or_else(|| v.get("target"))
                    .and_then(Value::as_str);
                let lbl = v
                    .get("label")
                    .or_else(|| v.get("toolTitle"))
                    .and_then(Value::as_str);
                let (verb, detail) = format_opencode_tool_action(tool, cmd, fp, tgt, lbl);
                meta.current_action_label = Some(verb);
                meta.current_action_detail = detail;
            } else if via == "permission.replied"
                || via == "question.replied"
                || via == "session.status"
                || via == "session.step.started"
            {
                meta.current_action_label = Some("Thinking".to_string());
                meta.current_action_detail = None;
            }
            meta.waiting_kind = None;
            meta.waiting_detail = None;
            meta.failure_summary = None;
            meta.sub_state = None;
            if meta.turn_started_at.is_none() {
                meta.turn_started_at = Some(obs.to_string());
            }
        }
        "tool_after" => {
            let tool = v.get("tool").and_then(Value::as_str).unwrap_or("");
            let status = v.get("status").and_then(Value::as_str).unwrap_or("");
            let tl = tool.trim().to_ascii_lowercase();
            let allow_tail = matches!(
                tl.as_str(),
                "bash" | "shell" | "task" | "webfetch" | "websearch"
            ) || status == "error";
            if allow_tail {
                if let Some(arr) = v.get("outputTail").and_then(Value::as_array) {
                    let tail: Vec<String> = arr
                        .iter()
                        .filter_map(Value::as_str)
                        .map(|l| clip_clean_chars(&crate::redact_secrets_str(l), 180))
                        .filter(|l| !l.is_empty())
                        .take(3)
                        .collect();
                    if !tail.is_empty() {
                        meta.live_output_tail = Some(tail);
                    }
                } else if let Some(out) = v.get("output").and_then(Value::as_str) {
                    let tail = extract_tail_lines_redacted(out, 3, 180);
                    if !tail.is_empty() {
                        meta.live_output_tail = Some(tail);
                    }
                }
            } else {
                // Never retain file contents from read/edit/write tools in live output tail.
                meta.live_output_tail = None;
            }
            let cmd = v.get("command").and_then(Value::as_str);
            let fp = v.get("filePath").and_then(Value::as_str);
            let tgt = v
                .get("detail")
                .or_else(|| v.get("target"))
                .and_then(Value::as_str);
            let lbl = v
                .get("toolTitle")
                .or_else(|| v.get("label"))
                .and_then(Value::as_str);
            if status == "error" {
                meta.current_action_label = None;
                meta.current_action_detail = None;
            } else if !tool.is_empty() {
                let (verb, detail) = format_opencode_tool_action(tool, cmd, fp, tgt, lbl);
                meta.current_action_label = Some(verb);
                meta.current_action_detail = detail;
            }
            if let Some(last) = meta.recent_activities.last_mut() {
                if let Some(d) = &last.detail {
                    last.detail = Some(clip_clean_chars(&crate::redact_secrets_str(d), 96));
                }
            }
        }
        "waiting" => {
            let wk = sanitize_waiting_kind(
                v.get("waitingKind")
                    .and_then(Value::as_str)
                    .unwrap_or("permission"),
            );
            let wd = v
                .get("detail")
                .or_else(|| v.get("waitingDetail"))
                .or_else(|| v.get("action"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let redacted = clip_clean_chars(&crate::redact_secrets_str(wd), 140);
            meta.waiting_kind = Some(wk.to_string());
            meta.waiting_detail = if redacted.is_empty() {
                None
            } else {
                Some(redacted.clone())
            };
            meta.current_action_label = Some(if wk == "question" || wk == "form" {
                "Input required".to_string()
            } else {
                "Needs approval".to_string()
            });
            meta.current_action_detail = if redacted.is_empty() {
                None
            } else {
                Some(redacted)
            };
            meta.failure_summary = None;
            meta.sub_state = None;
            meta.live_output_tail = None;
        }
        "session_error" | "failed" => {
            if let Some(msg) = v
                .get("message")
                .or_else(|| v.get("error"))
                .and_then(Value::as_str)
            {
                let cleaned = clip_clean_chars(&crate::redact_secrets_str(msg), 240);
                meta.failure_summary = if cleaned.is_empty() {
                    None
                } else {
                    Some(cleaned)
                };
            } else {
                meta.failure_summary = None;
            }
            meta.waiting_kind = None;
            meta.waiting_detail = None;
            meta.sub_state = Some("failed".to_string());
            meta.current_action_label = None;
            meta.current_action_detail = None;
            meta.live_output_tail = None;
        }
        "idle" | "session_idle" | "finished" | "interrupted" => {
            meta.waiting_kind = None;
            meta.waiting_detail = None;
            meta.failure_summary = None;
            meta.live_output_tail = None;
            if kind == "interrupted"
                || v.get("outcome").and_then(Value::as_str) == Some("interrupted")
            {
                meta.sub_state = Some("interrupted".to_string());
            } else {
                meta.sub_state = None;
            }
            meta.current_action_label = None;
            meta.current_action_detail = None;
        }
        _ => {}
    }
    prune_opencode_meta(&mut mmap, sid);
}

#[cfg(feature = "sqlite")]
fn sync_opencode_db_meta(
    conn: &rusqlite::Connection,
    raw_sid: &str,
    awr_sid: &str,
    historical: bool,
) {
    let sess_cols = sqlite_table_columns(conn, "session");
    let mut db_parent: Option<String> = None;
    let mut db_model: Option<String> = None;
    let mut db_tokens: Option<i64> = None;
    let mut db_compacting = false;

    if !sess_cols.is_empty() {
        let sel_parent = if sess_cols.contains("parent_id") {
            "parent_id"
        } else {
            "NULL"
        };
        let sel_model = if sess_cols.contains("model") {
            "model"
        } else {
            "NULL"
        };
        let sel_tin = if sess_cols.contains("tokens_input") {
            "COALESCE(tokens_input, 0)"
        } else {
            "0"
        };
        let sel_tout = if sess_cols.contains("tokens_output") {
            "COALESCE(tokens_output, 0)"
        } else {
            "0"
        };
        let sel_tcomp = if sess_cols.contains("time_compacting") {
            "time_compacting"
        } else {
            "NULL"
        };
        let sql = format!(
            "SELECT {sel_parent}, {sel_model}, ({sel_tin} + {sel_tout}), {sel_tcomp} FROM session WHERE id = ?1 LIMIT 1"
        );
        if let Ok(mut stmt) = conn.prepare(&sql) {
            let _ = stmt.query_row(rusqlite::params![raw_sid], |row| {
                db_parent = row.get::<_, Option<String>>(0).ok().flatten();
                db_model = row
                    .get::<_, Option<String>>(1)
                    .ok()
                    .flatten()
                    .and_then(|s| normalize_model_label(&s));
                let t = row.get::<_, i64>(2).unwrap_or(0);
                if t > 0 {
                    db_tokens = Some(t);
                }
                let tc = row.get::<_, Option<i64>>(3).ok().flatten();
                db_compacting = tc.is_some();
                Ok(())
            });
        }
    }

    let mut db_todos: Option<Vec<crate::OpenCodeTodoDto>> = None;
    if let Ok(mut stmt) = conn.prepare_cached(
        "SELECT content, status, CAST(COALESCE(priority, '') AS TEXT) FROM todo WHERE session_id = ?1 ORDER BY position ASC, time_created ASC LIMIT 16",
    ) {
        if let Ok(rows) = stmt.query_map(rusqlite::params![raw_sid], |row| {
            let content: String = row.get(0)?;
            let status: String = row.get(1)?;
            let prio: String = row.get(2)?;
            Ok(crate::OpenCodeTodoDto {
                content: clip_clean_chars(&crate::redact_secrets_str(&content), 120),
                status,
                priority: if prio.trim().is_empty() { None } else { Some(prio) },
            })
        }) {
            let items: Vec<_> = rows.flatten().filter(|t| !t.content.is_empty()).collect();
            if !items.is_empty() {
                db_todos = Some(items);
            }
        }
    }

    let mut db_prompt: Option<String> = None;
    let mut db_agent_says: Option<String> = None;
    let mut db_turn_started: Option<String> = None;
    let mut db_last_tail: Option<Vec<String>> = None;

    if let Ok(mut stmt) = conn.prepare_cached(
        "SELECT id, data, time_created FROM message WHERE session_id = ?1 ORDER BY time_created DESC LIMIT 12",
    ) {
        let mut user_msg_id: Option<String> = None;
        let mut asst_msg_id: Option<String> = None;
        if let Ok(rows) = stmt.query_map(rusqlite::params![raw_sid], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2).unwrap_or(0),
            ))
        }) {
            for (mid, data_str, tms) in rows.flatten() {
                if let Ok(mval) = serde_json::from_str::<Value>(&data_str) {
                    let role = mval.get("role").and_then(Value::as_str).unwrap_or("");
                    if role == "user" && user_msg_id.is_none() {
                        user_msg_id = Some(mid);
                        if tms > 0 {
                            db_turn_started = Some(epoch_to_iso_ms(tms));
                        }
                    } else if role == "assistant" && asst_msg_id.is_none() {
                        asst_msg_id = Some(mid);
                        if db_model.is_none() {
                            if let Some(m) =
                                mval.get("model").and_then(normalize_model_value).or_else(|| {
                                    let id = mval.get("modelID").and_then(Value::as_str)?;
                                    let prov = mval
                                        .get("providerID")
                                        .or_else(|| mval.get("provider"))
                                        .and_then(Value::as_str);
                                    format_provider_and_model(prov, id)
                                })
                            {
                                db_model = Some(m);
                            }
                        }
                        if db_tokens.is_none() {
                            if let Some(toks) = mval.get("tokens") {
                                let inp = toks.get("input").and_then(Value::as_i64).unwrap_or(0);
                                let out = toks.get("output").and_then(Value::as_i64).unwrap_or(0);
                                if inp + out > 0 {
                                    db_tokens = Some(inp + out);
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(uid) = user_msg_id {
            if let Ok(mut pstmt) = conn.prepare_cached(
                "SELECT data FROM part WHERE message_id = ?1 ORDER BY time_created ASC LIMIT 8",
            ) {
                if let Ok(prows) = pstmt.query_map(rusqlite::params![uid], |r| r.get::<_, String>(0)) {
                    for pstr in prows.flatten() {
                        if let Ok(pv) = serde_json::from_str::<Value>(&pstr) {
                            if pv.get("type").and_then(Value::as_str) == Some("text") {
                                if let Some(txt) = pv.get("text").and_then(Value::as_str) {
                                    let cleaned = clip_clean_chars(&crate::redact_secrets_str(txt), 180);
                                    if !cleaned.is_empty() {
                                        db_prompt = Some(cleaned);
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(aid) = asst_msg_id {
            if let Ok(mut pstmt) = conn.prepare_cached(
                "SELECT data FROM part WHERE message_id = ?1 ORDER BY time_created DESC LIMIT 8",
            ) {
                if let Ok(prows) = pstmt.query_map(rusqlite::params![aid], |r| r.get::<_, String>(0)) {
                    for pstr in prows.flatten() {
                        if let Ok(pv) = serde_json::from_str::<Value>(&pstr) {
                            let pt = pv.get("type").and_then(Value::as_str).unwrap_or("");
                            if pt == "text" && db_agent_says.is_none() {
                                if let Some(txt) = pv.get("text").and_then(Value::as_str) {
                                    let cleaned = clip_clean_chars(&crate::redact_secrets_str(txt), 280);
                                    if !cleaned.is_empty() {
                                        db_agent_says = Some(cleaned);
                                    }
                                }
                            } else if pt == "tool" && db_last_tail.is_none() {
                                let tname = pv.get("tool").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
                                let tst = pv.get("state").and_then(|s| s.get("status")).and_then(Value::as_str).unwrap_or("");
                                if matches!(tname.as_str(), "bash" | "shell" | "task") || tst == "error" {
                                    if let Some(out) = pv.get("state").and_then(|s| s.get("output")).and_then(Value::as_str) {
                                        let tail = extract_tail_lines_redacted(out, 3, 180);
                                        if !tail.is_empty() {
                                            db_last_tail = Some(tail);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if let Ok(mut mmap) = crate::opencode_meta_map().lock() {
        let meta = mmap.entry(awr_sid.to_string()).or_default();
        meta.last_touched_ms = meta_now_ms();
        if meta.parent_session_id.is_none() {
            meta.parent_session_id = db_parent;
        }
        if meta.model_label.is_none() {
            meta.model_label = db_model.as_deref().and_then(normalize_model_label);
        }
        if meta.context_tokens.is_none() || db_tokens.is_some() {
            if let Some(t) = db_tokens {
                meta.context_tokens = Some(t);
            }
        }
        if db_compacting && !historical && meta.sub_state.is_none() {
            meta.sub_state = Some("compacting".to_string());
        }
        if db_todos.is_some() {
            meta.todos = db_todos;
        }
        if db_prompt.is_some() {
            meta.latest_prompt = db_prompt;
        }
        if meta.agent_says.is_none() {
            meta.agent_says = db_agent_says;
        }
        if meta.turn_started_at.is_none() {
            meta.turn_started_at = db_turn_started;
        }
        if meta.live_output_tail.is_none() {
            meta.live_output_tail = db_last_tail;
        }
        prune_opencode_meta(&mut mmap, awr_sid);
    }
}

fn attach_bounded_git_patches(root_str: &str, head_ok: bool, files: &mut [GitDiffFileStat]) {
    if files.is_empty() {
        return;
    }
    let has_non_binary = files.iter().take(12).any(|f| !f.binary);
    if !has_non_binary {
        return;
    }
    let diff_res = if head_ok {
        run_git_bounded(
            root_str,
            &["diff", "--no-color", "--unified=3", "HEAD"],
            2000,
        )
    } else {
        run_git_bounded(
            root_str,
            &["diff", "--no-color", "--unified=3", EMPTY_TREE_HASH],
            2000,
        )
    };
    let raw = match diff_res {
        Some((0, out)) if !out.is_empty() => out,
        _ => return,
    };

    let mut per_file: HashMap<String, String> = HashMap::new();
    let mut cur_path: Option<String> = None;
    let mut cur_buf = String::new();
    let mut total_bytes = 0usize;
    const MAX_PATCH_BYTES_PER_FILE: usize = 4096;
    const MAX_PATCH_BYTES_TOTAL: usize = 49_152;

    let flush = |path_opt: &mut Option<String>,
                 buf: &mut String,
                 map: &mut HashMap<String, String>,
                 total: &mut usize| {
        if let Some(p) = path_opt.take() {
            if !buf.is_empty() && *total < MAX_PATCH_BYTES_TOTAL && map.len() < 12 {
                let redacted = crate::redact_secrets_str(buf);
                let clipped: String = if redacted.len() > MAX_PATCH_BYTES_PER_FILE {
                    let mut s: String = redacted.chars().take(3800).collect();
                    s.push_str("\n…(truncated)");
                    s
                } else {
                    redacted
                };
                *total += clipped.len();
                map.insert(p, clipped);
            }
        }
        buf.clear();
    };

    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("diff --git a/") {
            flush(&mut cur_path, &mut cur_buf, &mut per_file, &mut total_bytes);
            if total_bytes >= MAX_PATCH_BYTES_TOTAL || per_file.len() >= 12 {
                break;
            }
            if let Some((_, b_part)) = rest.rsplit_once(" b/") {
                let cleaned = b_part.trim().trim_matches('"');
                if let Some(vp) = valid_path_str(cleaned) {
                    cur_path = Some(vp);
                }
            }
        } else if cur_path.is_some() {
            if line.starts_with("index ") || line.starts_with("--- ") || line.starts_with("+++ ") {
                continue;
            }
            if cur_buf.len() < MAX_PATCH_BYTES_PER_FILE + 512 {
                if !cur_buf.is_empty() {
                    cur_buf.push('\n');
                }
                cur_buf.push_str(line);
            }
        }
    }
    flush(&mut cur_path, &mut cur_buf, &mut per_file, &mut total_bytes);

    for f in files.iter_mut().take(12) {
        if f.binary {
            continue;
        }
        if let Some(p) = per_file.remove(&f.path) {
            f.patch = Some(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn filter_git_diff_for_session_excludes_unrelated_dirty_files() {
        let root = Path::new(r"C:\repo");
        let repo_snap = GitDiffSnapshot {
            branch: Some("main".to_string()),
            added: 230,
            deleted: 41139,
            files_changed: 3,
            files: vec![
                GitDiffFileStat {
                    path: "apps/notch/src/main.rs".to_string(),
                    added: 16,
                    deleted: 17,
                    binary: false,
                    patch: None,
                },
                GitDiffFileStat {
                    path: "apps/legacy/src/App.tsx".to_string(),
                    added: 0,
                    deleted: 41122,
                    binary: false,
                    patch: None,
                },
                GitDiffFileStat {
                    path: "logs/idle.log".to_string(),
                    added: 214,
                    deleted: 0,
                    binary: false,
                    patch: None,
                },
            ],
            truncated: false,
            computed_at: "2026-12-16T00:00:00Z".to_string(),
        };

        let empty_scoped = filter_git_diff_for_session(&repo_snap, root, &[]);
        assert_eq!(empty_scoped.added, 0);
        assert_eq!(empty_scoped.deleted, 0);
        assert_eq!(empty_scoped.files_changed, 0);
        assert_eq!(empty_scoped.branch.as_deref(), Some("main"));

        let session_paths = vec![r"C:\repo\apps\notch\src\main.rs".to_string()];
        let scoped = filter_git_diff_for_session(&repo_snap, root, &session_paths);
        assert_eq!(scoped.added, 16);
        assert_eq!(scoped.deleted, 17);
        assert_eq!(scoped.files_changed, 1);
        assert_eq!(scoped.files[0].path, "apps/notch/src/main.rs");
    }

    #[test]
    fn filter_git_diff_for_session_matches_canonical_verbatim_and_deleted_paths() {
        let uniq = format!(
            "awr-canon-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let base = std::env::temp_dir().join(uniq);
        let repo = base.join("repo");
        let nested = repo.join("src");
        std::fs::create_dir_all(&nested).unwrap();
        let existing_file = nested.join("mod_0.ts");
        std::fs::write(&existing_file, "export const x = 1;\n").unwrap();

        let canon_repo = std::fs::canonicalize(&repo).unwrap();
        let verbatim_existing = std::fs::canonicalize(&existing_file)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let deleted_file = repo.join("src").join("deleted.ts");

        let repo_snap = GitDiffSnapshot {
            branch: Some("main".to_string()),
            added: 5,
            deleted: 2,
            files_changed: 2,
            files: vec![
                GitDiffFileStat {
                    path: "src/mod_0.ts".to_string(),
                    added: 5,
                    deleted: 0,
                    binary: false,
                    patch: None,
                },
                GitDiffFileStat {
                    path: "src/deleted.ts".to_string(),
                    added: 0,
                    deleted: 2,
                    binary: false,
                    patch: None,
                },
            ],
            truncated: false,
            computed_at: "2026-12-16T00:00:00Z".to_string(),
        };

        let scoped = filter_git_diff_for_session(
            &repo_snap,
            &canon_repo,
            &[
                verbatim_existing,
                deleted_file.to_string_lossy().into_owned(),
            ],
        );
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(scoped.files_changed, 2);
        assert_eq!(scoped.added, 5);
        assert_eq!(scoped.deleted, 2);
    }

    #[test]
    fn filter_git_diff_propagates_truncation_for_unresolved_path_beyond_probe_limit() {
        let root = Path::new(r"C:\repo");
        let repo_snap = GitDiffSnapshot {
            branch: Some("main".to_string()),
            added: 7,
            deleted: 3,
            files_changed: 200,
            files: vec![GitDiffFileStat {
                path: "src/f0.ts".to_string(),
                added: 7,
                deleted: 3,
                binary: false,
                patch: None,
            }],
            truncated: true,
            computed_at: "2026-12-16T00:00:00Z".to_string(),
        };
        let empty = filter_git_diff_for_session(&repo_snap, root, &[]);
        assert!(
            !empty.truncated,
            "empty session must not gain truncation warning"
        );
        assert_eq!(empty.files_changed, 0);

        let mut session_paths: Vec<String> =
            (0..24).map(|i| format!(r"C:\repo\src\f{i}.ts")).collect();
        session_paths.push(r"C:\repo\src\missing_beyond_24.ts".to_string());
        let scoped = filter_git_diff_for_session(&repo_snap, root, &session_paths);
        assert!(
            scoped.truncated,
            "nonempty scoped session with unresolved path beyond 24 probes must propagate truncation"
        );
        assert_eq!(scoped.files_changed, 1);
        assert_eq!(scoped.added, 7);
        assert_eq!(scoped.deleted, 3);
    }

    #[test]
    fn parse_git_porcelain_reports_truncation_at_201st_distinct_valid_path() {
        let mk_porcelain = |count: usize, extra: Option<&str>| {
            let mut lines: Vec<String> = (0..count).map(|i| format!("?? file_{i:03}.ts")).collect();
            if let Some(ex) = extra {
                lines.push(ex.to_string());
            }
            lines.join("\n")
        };
        let (p199, t199) = parse_git_porcelain(&mk_porcelain(199, None));
        assert_eq!(p199.len(), 199);
        assert!(!t199);

        let (p200, t200) = parse_git_porcelain(&mk_porcelain(200, None));
        assert_eq!(p200.len(), 200);
        assert!(!t200);

        let (p200_dup, t200_dup) = parse_git_porcelain(&mk_porcelain(200, Some("?? file_000.ts")));
        assert_eq!(p200_dup.len(), 200);
        assert!(!t200_dup, "duplicate at boundary must not mark truncated");

        let (p201, t201) = parse_git_porcelain(&mk_porcelain(201, None));
        assert_eq!(p201.len(), 200);
        assert!(t201, "201st unique path must mark truncated");
    }

    #[test]
    fn corroborate_git_workspaces_scopes_delta_and_freshness_per_session() {
        let uniq = format!(
            "awr-git-scope-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let dir = std::env::temp_dir().join(uniq);
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let run_git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(&repo)
                .output()
                .expect("git must be installed");
            assert!(
                out.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        std::fs::write(repo.join("a.ts"), "export const a = 1;\n").unwrap();
        std::fs::write(repo.join("b.ts"), "export const b = 1;\n").unwrap();
        std::fs::write(repo.join("shared.ts"), "export const s = 1;\n").unwrap();
        std::fs::write(repo.join("unrelated.ts"), "export const u = 1;\n").unwrap();
        run_git(&["init"]);
        run_git(&["config", "user.email", "test@example.invalid"]);
        run_git(&["config", "user.name", "Test"]);
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "init"]);

        let journal_path = dir.join("journal.jsonl");
        let journal = Journal::open(&journal_path.to_string_lossy()).unwrap();
        let mut reg = MultiTailRegistry::default();
        let repo_str = repo.to_string_lossy().into_owned();
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let t_start = format_iso_ms(now_ms - 30_000);
        let t_edit = format_iso_ms(now_ms - 20_000);
        let t_check = format_iso_ms(now_ms - 10_000);
        let a_path = repo.join("a.ts").to_string_lossy().into_owned();
        let b_path = repo.join("b.ts").to_string_lossy().into_owned();
        let shared_path = repo.join("shared.ts").to_string_lossy().into_owned();

        let seed_session = |sid: &str, edited: Option<&str>, check_id: Option<&str>| {
            journal.set_session_workspace(sid, &repo_str);
            let mut evs = vec![make_generic_envelope(
                "opencode",
                "plugin_spool",
                "sref",
                sid,
                None,
                0,
                &format!("start:{sid}"),
                &t_start,
                Some(t_start.clone()),
                "P",
                "session.started",
                json!({}),
            )];
            if let Some(fp) = edited {
                evs.push(make_generic_envelope(
                    "opencode",
                    "plugin_spool",
                    "sref",
                    sid,
                    None,
                    1,
                    &format!("chg:{sid}:{fp}"),
                    &t_edit,
                    Some(t_edit.clone()),
                    "P",
                    "workspace.change_observed",
                    json!({"paths": [fp], "change_kind": "modified"}),
                ));
            }
            if let Some(cid) = check_id {
                evs.push(make_generic_envelope(
                    "opencode",
                    "plugin_spool",
                    "sref",
                    sid,
                    None,
                    2,
                    cid,
                    &t_check,
                    Some(t_check.clone()),
                    "A",
                    "check.result_reported",
                    build_check_payload("npm test", "passed", Some(0), (Some(1), Some(0), None)),
                ));
            }
            assert_eq!(journal.append_envelopes(&evs).inserted, evs.len());
        };
        seed_session("ses_a", Some(&a_path), Some("chk_a1"));
        seed_session("ses_b", Some(&b_path), Some("chk_b1"));
        seed_session("ses_empty", None, None);

        // Probe 1 establishes the first-probe baseline.
        let _ = corroborate_git_workspaces(&journal, &mut reg);

        // Edit b.ts and unrelated.ts on disk, then probe again.
        std::fs::write(repo.join("b.ts"), "export const b = 2; // session-b-only\n").unwrap();
        std::fs::write(repo.join("unrelated.ts"), "export const u = 2;\n").unwrap();
        let _ = corroborate_git_workspaces(&journal, &mut reg);

        let proj_a = journal.cached_projection("ses_a").unwrap().unwrap();
        let proj_b = journal.cached_projection("ses_b").unwrap().unwrap();
        let proj_e = journal.cached_projection("ses_empty").unwrap().unwrap();
        let diff_a = journal.get_session_git_diff("ses_a");
        let diff_e = journal.get_session_git_diff("ses_empty");
        let handoff_a = crate::generate_handoff(&proj_a, "Session A", diff_a.as_ref());

        assert_eq!(proj_a.checks[0].freshness, "current");
        assert_eq!(proj_b.checks[0].freshness, "stale");
        assert_eq!(proj_a.changed_paths, vec![a_path.clone()]);
        assert!(!proj_a.changed_paths.iter().any(|p| p.contains("b.ts")));
        assert!(!proj_a
            .changed_paths
            .iter()
            .any(|p| p.contains("unrelated.ts")));
        assert!(!handoff_a.contains("b.ts"));
        assert!(!handoff_a.contains("session-b-only"));
        assert!(!handoff_a.contains("unrelated.ts"));
        if let Some(da) = diff_a {
            assert!(!da.files.iter().any(|f| f.path.contains("b.ts")));
            assert!(!da.files.iter().any(|f| f.path.contains("unrelated.ts")));
        }
        assert!(proj_e.changed_paths.is_empty());
        assert_eq!(diff_e.map(|d| d.files_changed).unwrap_or(0), 0);

        // Shared observed path: both A and B receive a scoped delta in their own spelling.
        let t_shared_edit = format_iso_ms(now_ms - 8_000);
        let t_shared_check = format_iso_ms(now_ms - 5_000);
        for (sid, cid) in [("ses_a", "chk_a2"), ("ses_b", "chk_b2")] {
            let evs = vec![
                make_generic_envelope(
                    "opencode",
                    "plugin_spool",
                    "sref",
                    sid,
                    None,
                    3,
                    &format!("chg_shared:{sid}"),
                    &t_shared_edit,
                    Some(t_shared_edit.clone()),
                    "P",
                    "workspace.change_observed",
                    json!({"paths": [shared_path], "change_kind": "modified"}),
                ),
                make_generic_envelope(
                    "opencode",
                    "plugin_spool",
                    "sref",
                    sid,
                    None,
                    4,
                    cid,
                    &t_shared_check,
                    Some(t_shared_check.clone()),
                    "A",
                    "check.result_reported",
                    build_check_payload("npm test", "passed", Some(0), (Some(1), Some(0), None)),
                ),
            ];
            assert_eq!(journal.append_envelopes(&evs).inserted, 2);
        }
        let _ = corroborate_git_workspaces(&journal, &mut reg);
        std::fs::write(repo.join("shared.ts"), "export const s = 2; // shared\n").unwrap();
        let _ = corroborate_git_workspaces(&journal, &mut reg);

        let proj_a2 = journal.cached_projection("ses_a").unwrap().unwrap();
        let proj_b2 = journal.cached_projection("ses_b").unwrap().unwrap();
        assert_eq!(proj_a2.checks.last().unwrap().freshness, "stale");
        assert_eq!(proj_b2.checks.last().unwrap().freshness, "stale");
        assert!(proj_a2.changed_paths.contains(&shared_path));
        assert!(proj_b2.changed_paths.contains(&shared_path));
        let delta_a: Vec<_> = journal
            .all_events()
            .unwrap()
            .into_iter()
            .filter(|e| {
                e.session_id == "ses_a"
                    && e.source.adapter_id == "workspace_git"
                    && e.source.source_kind == "git_delta"
            })
            .collect();
        assert_eq!(delta_a.len(), 1, "{delta_a:?}");
        assert_eq!(delta_a[0].payload["paths"], json!([shared_path]));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enrich_opencode_meta_clears_thinking_on_failed() {
        let _meta_guard = crate::lock_opencode_meta_tests();
        let sid = "ses_test_failed_clear";
        enrich_opencode_meta_from_spool(sid, "prompt", &json!({}), "2026-12-16T10:00:00Z");
        {
            let map = crate::opencode_meta_map().lock().unwrap();
            let m = map.get(sid).unwrap();
            assert_eq!(m.current_action_label.as_deref(), Some("Thinking"));
        }
        enrich_opencode_meta_from_spool(
            sid,
            "failed",
            &json!({"error": "Free usage limit reached"}),
            "2026-12-16T10:00:01Z",
        );
        let map = crate::opencode_meta_map().lock().unwrap();
        let m = map.get(sid).unwrap();
        assert_eq!(m.sub_state.as_deref(), Some("failed"));
        assert_eq!(m.current_action_label, None);
        assert_eq!(m.current_action_detail, None);
        assert_eq!(
            m.failure_summary.as_deref(),
            Some("Free usage limit reached")
        );
    }

    struct TestDir(PathBuf);

    impl TestDir {
        fn create(prefix: &str, tag: &str) -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let dir =
                std::env::temp_dir().join(format!("{prefix}-{tag}-{}-{nanos}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn spool(tag: &str) -> Self {
            Self::create("awr-spool", tag)
        }
    }

    impl std::ops::Deref for TestDir {
        type Target = PathBuf;

        fn deref(&self) -> &Self::Target {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn spool_line(seq: u64, at: i64, kind: &str, sid: &str) -> String {
        json!({
            "v": 1, "boot": 42, "seq": seq, "at": at, "type": kind,
            "sessionID": sid, "title": sid
        })
        .to_string()
    }

    fn spool_line_padded(seq: u64, at: i64, sid: &str, pad_len: usize) -> String {
        json!({
            "v": 1, "boot": 42, "seq": seq, "at": at, "type": "prompt",
            "sessionID": sid, "title": sid, "pad": "x".repeat(pad_len)
        })
        .to_string()
    }

    fn spool_line_exact_len(seq: u64, at: i64, sid: &str, target_len: usize) -> String {
        let empty = json!({
            "v": 1, "boot": 42, "seq": seq, "at": at, "type": "prompt",
            "sessionID": sid, "title": sid, "pad": ""
        })
        .to_string();
        let extra = target_len.saturating_sub(empty.len());
        spool_line_padded(seq, at, sid, extra)
    }

    fn write_spool_lines(path: &Path, lines: &[String]) {
        let mut out = String::new();
        for line in lines {
            out.push_str(line);
            out.push('\n');
        }
        std::fs::write(path, out).unwrap();
    }

    fn append_spool_lines(path: &Path, lines: &[String]) {
        let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
        for line in lines {
            f.write_all(line.as_bytes()).unwrap();
            f.write_all(b"\n").unwrap();
        }
        f.flush().unwrap();
    }

    fn set_spool_mtime(path: &Path, modified: std::time::SystemTime) {
        let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        f.set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
    }

    struct FailingSpoolReader {
        inner: File,
        remaining: usize,
    }

    impl std::io::Read for FailingSpoolReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.remaining == 0 {
                return Err(std::io::Error::other("injected spool read error"));
            }
            let max = buf.len().min(self.remaining);
            let n = self.inner.read(&mut buf[..max])?;
            self.remaining -= n;
            Ok(n)
        }
    }

    impl std::io::Seek for FailingSpoolReader {
        fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
            self.inner.seek(pos)
        }
    }

    fn spool_session_activity_count(journal: &Journal, sid: &str) -> usize {
        journal
            .all_events()
            .unwrap()
            .iter()
            .filter(|e| e.session_id == sid && e.event_type == "session.activity_observed")
            .count()
    }

    fn spool_has_session(journal: &Journal, sid: &str) -> bool {
        journal
            .all_events()
            .unwrap()
            .iter()
            .any(|e| e.session_id == sid)
    }

    #[test]
    fn spool_rotation_drains_unread_tail_from_dot_one_and_reads_new_file_from_zero() {
        let dir = TestDir::spool("rotate-tail");
        let spool_path = dir.join("spool.jsonl");
        let journal_path = dir.join("journal.jsonl");
        let journal = Journal::open(&journal_path.to_string_lossy()).unwrap();
        let mut reg = MultiTailRegistry::default();

        write_spool_lines(
            &spool_path,
            &[
                spool_line(1, 1_000, "prompt", "ses_rot_a1"),
                spool_line(2, 1_001, "prompt", "ses_rot_a2"),
            ],
        );
        let first = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(first.errors, 0);
        let old_offset = reg.opencode_spool_offset;
        assert!(old_offset > 0);

        append_spool_lines(
            &spool_path,
            &[spool_line(3, 1_002, "prompt", "ses_rot_tail")],
        );
        let rotated = rotated_spool_path(&spool_path);
        std::fs::rename(&spool_path, &rotated).unwrap();
        let new_base = spool_line_padded(4, 1_003, "ses_rot_base", 600);
        write_spool_lines(&spool_path, &[new_base]);
        assert!(std::fs::metadata(&spool_path).unwrap().len() > old_offset);

        let second = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(second.errors, 0, "{second:?}");
        assert_eq!(spool_session_activity_count(&journal, "ses_rot_tail"), 1);
        assert_eq!(spool_session_activity_count(&journal, "ses_rot_base"), 1);
        let evs = journal.all_events().unwrap();
        let tail_pos = evs
            .iter()
            .position(|e| e.session_id == "ses_rot_tail")
            .unwrap();
        let base_pos = evs
            .iter()
            .position(|e| e.session_id == "ses_rot_base")
            .unwrap();
        assert!(
            tail_pos < base_pos,
            "rotated tail must be ingested before new base"
        );
        assert_eq!(
            reg.opencode_spool_offset,
            std::fs::metadata(&spool_path).unwrap().len()
        );
        drop(reg);
        drop(journal);
    }

    #[test]
    fn spool_replacement_with_longer_file_resets_to_zero() {
        let dir = TestDir::spool("replace-longer");
        let spool_path = dir.join("spool.jsonl");
        let journal_path = dir.join("journal.jsonl");
        let journal = Journal::open(&journal_path.to_string_lossy()).unwrap();
        let mut reg = MultiTailRegistry::default();

        write_spool_lines(
            &spool_path,
            &[
                spool_line(1, 1_000, "prompt", "ses_rep_a1"),
                spool_line(2, 1_001, "prompt", "ses_rep_a2"),
            ],
        );
        let first = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(first.errors, 0);
        let old_offset = reg.opencode_spool_offset;
        assert!(old_offset > 0);

        let b = vec![
            spool_line_padded(10, 2_000, "ses_rep_b1", 120),
            spool_line_padded(11, 2_001, "ses_rep_b2", 120),
        ];
        write_spool_lines(&spool_path, &b);
        assert!(std::fs::metadata(&spool_path).unwrap().len() >= old_offset);
        assert!(!rotated_spool_path(&spool_path).exists());

        let second = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(second.errors, 0, "{second:?}");
        assert_eq!(second.events_duplicates, 0, "{second:?}");
        assert_eq!(spool_session_activity_count(&journal, "ses_rep_b1"), 1);
        assert_eq!(spool_session_activity_count(&journal, "ses_rep_b2"), 1);
        assert_eq!(
            reg.opencode_spool_offset,
            std::fs::metadata(&spool_path).unwrap().len()
        );
        drop(reg);
        drop(journal);
    }

    #[test]
    fn spool_same_length_overwrite_is_detected() {
        let dir = TestDir::spool("same-len");
        let spool_path = dir.join("spool.jsonl");
        let journal_path = dir.join("journal.jsonl");
        let journal = Journal::open(&journal_path.to_string_lossy()).unwrap();
        let mut reg = MultiTailRegistry::default();

        let a = spool_line_padded(1, 1_000, "ses_same_aaa", 200);
        let b = spool_line_padded(1, 1_000, "ses_same_bbb", 200);
        assert_eq!(a.len(), b.len());
        write_spool_lines(&spool_path, &[a]);
        let first = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(first.errors, 0);
        let old_offset = reg.opencode_spool_offset;
        assert_eq!(old_offset, std::fs::metadata(&spool_path).unwrap().len());

        write_spool_lines(&spool_path, &[b]);
        assert_eq!(
            std::fs::metadata(&spool_path).unwrap().len(),
            old_offset,
            "overwrite must preserve exact byte length"
        );
        let second = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(second.errors, 0, "{second:?}");
        assert_eq!(second.events_duplicates, 0, "{second:?}");
        assert_eq!(spool_session_activity_count(&journal, "ses_same_bbb"), 1);
        assert_eq!(reg.opencode_spool_offset, old_offset);
        drop(reg);
        drop(journal);
    }

    #[test]
    fn spool_truncate_and_regrow_resets_to_zero() {
        let dir = TestDir::spool("truncate-regrow");
        let spool_path = dir.join("spool.jsonl");
        let journal_path = dir.join("journal.jsonl");
        let journal = Journal::open(&journal_path.to_string_lossy()).unwrap();
        let mut reg = MultiTailRegistry::default();

        write_spool_lines(
            &spool_path,
            &[spool_line_padded(1, 1_000, "ses_trunc_a", 200)],
        );
        let first = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(first.errors, 0);
        let old_offset = reg.opencode_spool_offset;

        std::fs::write(&spool_path, b"").unwrap();
        let b = vec![
            spool_line_padded(10, 2_000, "ses_trunc_b1", 180),
            spool_line_padded(11, 2_001, "ses_trunc_b2", 180),
        ];
        write_spool_lines(&spool_path, &b);
        assert!(std::fs::metadata(&spool_path).unwrap().len() >= old_offset);

        let second = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(second.errors, 0, "{second:?}");
        assert_eq!(second.events_duplicates, 0, "{second:?}");
        assert_eq!(spool_session_activity_count(&journal, "ses_trunc_b1"), 1);
        assert_eq!(spool_session_activity_count(&journal, "ses_trunc_b2"), 1);
        assert_eq!(
            reg.opencode_spool_offset,
            std::fs::metadata(&spool_path).unwrap().len()
        );
        drop(reg);
        drop(journal);
    }

    #[test]
    fn spool_rotation_rename_before_append_race_recovers_tail() {
        let dir = TestDir::spool("rename-race");
        let spool_path = dir.join("spool.jsonl");
        let journal_path = dir.join("journal.jsonl");
        let journal = Journal::open(&journal_path.to_string_lossy()).unwrap();
        let mut reg = MultiTailRegistry::default();

        write_spool_lines(&spool_path, &[spool_line(1, 1_000, "prompt", "ses_race_a")]);
        let first = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(first.errors, 0);

        append_spool_lines(
            &spool_path,
            &[spool_line(2, 1_001, "prompt", "ses_race_tail")],
        );
        std::fs::rename(&spool_path, rotated_spool_path(&spool_path)).unwrap();
        assert!(!spool_path.exists());

        let race = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(race.errors, 0, "{race:?}");
        assert_eq!(spool_session_activity_count(&journal, "ses_race_tail"), 1);
        assert_eq!(
            reg.opencode_spool_offset,
            std::fs::metadata(rotated_spool_path(&spool_path))
                .unwrap()
                .len()
        );

        write_spool_lines(
            &spool_path,
            &[spool_line(3, 1_002, "prompt", "ses_race_base")],
        );
        let next = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(next.errors, 0, "{next:?}");
        assert_eq!(next.events_duplicates, 0, "{next:?}");
        assert_eq!(spool_session_activity_count(&journal, "ses_race_tail"), 1);
        assert_eq!(spool_session_activity_count(&journal, "ses_race_base"), 1);
        assert_eq!(
            reg.opencode_spool_offset,
            std::fs::metadata(&spool_path).unwrap().len()
        );
        drop(reg);
        drop(journal);
    }

    #[test]
    fn spool_mismatched_dot_one_is_not_seeked() {
        let dir = TestDir::spool("mismatch-dot-one");
        let spool_path = dir.join("spool.jsonl");
        let journal_path = dir.join("journal.jsonl");
        let journal = Journal::open(&journal_path.to_string_lossy()).unwrap();
        let mut reg = MultiTailRegistry::default();

        write_spool_lines(
            &spool_path,
            &[spool_line_padded(1, 1_000, "ses_mis_a", 200)],
        );
        let first = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(first.errors, 0);
        let old_offset = reg.opencode_spool_offset;

        // First line of the unrelated .1 has length exactly old_offset, so a
        // buggy reader seeking to old_offset would land on the valid second line.
        let unrelated_first =
            spool_line_exact_len(50, 5_000, "ses_unrelated_skip", old_offset as usize);
        let unrelated_second = spool_line(51, 5_001, "prompt", "ses_unrelated_after_seek");
        write_spool_lines(
            &rotated_spool_path(&spool_path),
            &[unrelated_first, unrelated_second],
        );
        write_spool_lines(
            &spool_path,
            &[spool_line_padded(10, 2_000, "ses_mis_b", 200)],
        );

        let second = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(second.errors, 0, "{second:?}");
        assert_eq!(spool_session_activity_count(&journal, "ses_mis_b"), 1);
        assert!(!spool_has_session(&journal, "ses_unrelated_skip"));
        assert!(!spool_has_session(&journal, "ses_unrelated_after_seek"));
        drop(reg);
        drop(journal);
    }

    #[test]
    fn spool_short_prefix_growth_past_4096_does_not_reset() {
        let dir = TestDir::spool("prefix-growth");
        let spool_path = dir.join("spool.jsonl");
        let journal_path = dir.join("journal.jsonl");
        let journal = Journal::open(&journal_path.to_string_lossy()).unwrap();
        let mut reg = MultiTailRegistry::default();

        write_spool_lines(&spool_path, &[spool_line(1, 1_000, "prompt", "ses_grow_a")]);
        let first = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(first.errors, 0);
        let old_offset = reg.opencode_spool_offset;
        assert!(old_offset < SPOOL_PREFIX_BYTES);

        let mut appended = Vec::new();
        appended.push(spool_line_padded(2, 1_001, "ses_grow_b", 4_000));
        for seq in 3..=8 {
            appended.push(spool_line(
                seq,
                1_000 + seq as i64,
                "prompt",
                &format!("ses_grow_{seq}"),
            ));
        }
        append_spool_lines(&spool_path, &appended);
        let new_len = std::fs::metadata(&spool_path).unwrap().len();
        assert!(new_len > SPOOL_PREFIX_BYTES);

        let second = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(second.errors, 0, "{second:?}");
        assert_eq!(second.events_duplicates, 0, "{second:?}");
        assert_eq!(reg.opencode_spool_offset, new_len);
        assert_eq!(
            reg.opencode_spool_stamp.as_ref().unwrap().prefix_len,
            SPOOL_PREFIX_BYTES
        );
        for sid in ["ses_grow_a", "ses_grow_b"] {
            assert_eq!(spool_session_activity_count(&journal, sid), 1, "{sid}");
        }
        for seq in 3..=8 {
            let sid = format!("ses_grow_{seq}");
            assert_eq!(spool_session_activity_count(&journal, &sid), 1, "{sid}");
        }

        append_spool_lines(&spool_path, &[spool_line(9, 1_009, "prompt", "ses_grow_9")]);
        let third = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(third.errors, 0, "{third:?}");
        assert_eq!(third.events_duplicates, 0, "{third:?}");
        assert_eq!(spool_session_activity_count(&journal, "ses_grow_9"), 1);
        drop(reg);
        drop(journal);
    }

    #[test]
    fn spool_rotation_with_empty_base_drains_tail_then_reads_later_base() {
        let dir = TestDir::spool("empty-base");
        let spool_path = dir.join("spool.jsonl");
        let journal_path = dir.join("journal.jsonl");
        let journal = Journal::open(&journal_path.to_string_lossy()).unwrap();
        let mut reg = MultiTailRegistry::default();

        write_spool_lines(
            &spool_path,
            &[spool_line(1, 1_000, "prompt", "ses_empty_a")],
        );
        let first = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(first.errors, 0);
        append_spool_lines(
            &spool_path,
            &[spool_line(2, 1_001, "prompt", "ses_empty_tail")],
        );
        std::fs::rename(&spool_path, rotated_spool_path(&spool_path)).unwrap();
        std::fs::write(&spool_path, b"").unwrap();

        let second = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(second.errors, 0, "{second:?}");
        assert_eq!(spool_session_activity_count(&journal, "ses_empty_tail"), 1);
        assert_eq!(reg.opencode_spool_offset, 0);
        assert!(reg.opencode_spool_stamp.is_none());

        write_spool_lines(
            &spool_path,
            &[spool_line(3, 1_002, "prompt", "ses_empty_base")],
        );
        let third = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(third.errors, 0, "{third:?}");
        assert_eq!(third.events_duplicates, 0, "{third:?}");
        assert_eq!(spool_session_activity_count(&journal, "ses_empty_base"), 1);
        drop(reg);
        drop(journal);
    }

    #[test]
    fn spool_missing_base_with_mismatched_dot_one_preserves_cursor() {
        let dir = TestDir::spool("missing-mismatch");
        let spool_path = dir.join("spool.jsonl");
        let journal_path = dir.join("journal.jsonl");
        let journal = Journal::open(&journal_path.to_string_lossy()).unwrap();
        let mut reg = MultiTailRegistry::default();

        write_spool_lines(
            &spool_path,
            &[spool_line_padded(1, 1_000, "ses_missing_a", 200)],
        );
        let first = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(first.errors, 0);
        let old_offset = reg.opencode_spool_offset;
        reg.active_adapters.clear();
        std::fs::remove_file(&spool_path).unwrap();
        write_spool_lines(
            &rotated_spool_path(&spool_path),
            &[spool_line_padded(50, 5_000, "ses_unrelated_missing", 400)],
        );

        let missing = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(missing.errors, 0, "{missing:?}");
        assert_eq!(reg.opencode_spool_offset, old_offset);
        assert!(reg.opencode_spool_stamp.is_some());
        assert!(
            !reg.active_adapters.contains("opencode"),
            "missing base with nothing drained must not mark adapter active"
        );
        assert!(!spool_has_session(&journal, "ses_unrelated_missing"));

        write_spool_lines(
            &spool_path,
            &[spool_line(2, 1_001, "prompt", "ses_missing_b")],
        );
        let next = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(next.errors, 0, "{next:?}");
        assert_eq!(spool_session_activity_count(&journal, "ses_missing_b"), 1);
        assert!(reg.active_adapters.contains("opencode"));
        assert!(!spool_has_session(&journal, "ses_unrelated_missing"));
        drop(reg);
        drop(journal);
    }

    #[test]
    fn spool_stale_dot_one_ignored_while_base_unchanged() {
        let dir = TestDir::spool("stale-dot-one");
        let spool_path = dir.join("spool.jsonl");
        let journal_path = dir.join("journal.jsonl");
        let journal = Journal::open(&journal_path.to_string_lossy()).unwrap();
        let mut reg = MultiTailRegistry::default();

        write_spool_lines(
            &spool_path,
            &[spool_line(1, 1_000, "prompt", "ses_stale_a")],
        );
        let first = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(first.errors, 0);
        assert!(reg.active_adapters.contains("opencode"));
        reg.active_adapters.clear();
        let old_offset = reg.opencode_spool_offset;
        write_spool_lines(
            &rotated_spool_path(&spool_path),
            &[spool_line_exact_len(
                50,
                5_000,
                "ses_stale_unrelated",
                old_offset as usize,
            )],
        );

        let second = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(second.errors, 0, "{second:?}");
        assert_eq!(second.events_parsed, 0);
        assert!(
            reg.active_adapters.contains("opencode"),
            "no-op poll with an opened base still marks adapter active"
        );
        assert!(!spool_has_session(&journal, "ses_stale_unrelated"));

        append_spool_lines(
            &spool_path,
            &[spool_line(2, 1_001, "prompt", "ses_stale_b")],
        );
        let third = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(third.errors, 0, "{third:?}");
        assert_eq!(third.events_duplicates, 0, "{third:?}");
        assert_eq!(spool_session_activity_count(&journal, "ses_stale_b"), 1);
        assert!(!spool_has_session(&journal, "ses_stale_unrelated"));
        drop(reg);
        drop(journal);
    }

    #[test]
    fn spool_same_prefix_same_length_tail_rewrite_is_detected() {
        let dir = TestDir::spool("same-prefix-tail");
        let spool_path = dir.join("spool.jsonl");
        let journal_path = dir.join("journal.jsonl");
        let journal = Journal::open(&journal_path.to_string_lossy()).unwrap();
        let mut reg = MultiTailRegistry::default();

        let head = spool_line_padded(1, 1_000, "ses_tail_head", 4_500);
        let tail_a = spool_line_padded(2, 1_001, "ses_tail_old", 100);
        write_spool_lines(&spool_path, &[head.clone(), tail_a]);
        let first = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(first.errors, 0);
        let old_len = std::fs::metadata(&spool_path).unwrap().len();
        assert!(old_len > SPOOL_PREFIX_BYTES);
        let prev_modified = reg
            .opencode_spool_stamp
            .as_ref()
            .unwrap()
            .modified
            .expect("stamp records modified time");

        let tail_b = spool_line_padded(2, 1_001, "ses_tail_new", 100);
        write_spool_lines(&spool_path, &[head, tail_b]);
        assert_eq!(std::fs::metadata(&spool_path).unwrap().len(), old_len);
        let bumped_modified = prev_modified + std::time::Duration::from_secs(5);
        set_spool_mtime(&spool_path, bumped_modified);
        assert_ne!(
            reg.opencode_spool_stamp.as_ref().unwrap().modified,
            std::fs::metadata(&spool_path).unwrap().modified().ok()
        );

        let second = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(second.errors, 0, "{second:?}");
        assert_eq!(spool_session_activity_count(&journal, "ses_tail_new"), 1);
        assert_eq!(
            reg.opencode_spool_offset,
            std::fs::metadata(&spool_path).unwrap().len()
        );
        drop(reg);
        drop(journal);
    }

    #[test]
    fn spool_normal_append_with_changed_modified_advances_without_reset() {
        let dir = TestDir::spool("normal-append-mtime");
        let spool_path = dir.join("spool.jsonl");
        let journal_path = dir.join("journal.jsonl");
        let journal = Journal::open(&journal_path.to_string_lossy()).unwrap();
        let mut reg = MultiTailRegistry::default();

        write_spool_lines(
            &spool_path,
            &[spool_line(1, 1_000, "prompt", "ses_append_a")],
        );
        let first = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(first.errors, 0);
        let old_offset = reg.opencode_spool_offset;
        let old_len = std::fs::metadata(&spool_path).unwrap().len();
        assert_eq!(old_offset, old_len);
        let prev_modified = reg
            .opencode_spool_stamp
            .as_ref()
            .unwrap()
            .modified
            .expect("stamp records modified time");

        append_spool_lines(
            &spool_path,
            &[spool_line(2, 1_001, "prompt", "ses_append_b")],
        );
        let new_len = std::fs::metadata(&spool_path).unwrap().len();
        assert!(new_len > old_len);
        let bumped_modified = prev_modified + std::time::Duration::from_secs(5);
        set_spool_mtime(&spool_path, bumped_modified);

        let second = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(second.errors, 0, "{second:?}");
        assert_eq!(second.events_duplicates, 0, "{second:?}");
        assert_eq!(spool_session_activity_count(&journal, "ses_append_a"), 1);
        assert_eq!(spool_session_activity_count(&journal, "ses_append_b"), 1);
        assert!(
            reg.opencode_spool_offset > old_offset,
            "normal append must advance cursor, not reset to 0"
        );
        assert_eq!(reg.opencode_spool_offset, new_len);
        let stamp = reg.opencode_spool_stamp.as_ref().unwrap();
        assert_eq!(stamp.observed_len, new_len);
        assert_ne!(stamp.modified, Some(prev_modified));
        drop(reg);
        drop(journal);
    }

    #[test]
    fn spool_rotated_read_error_increments_errors_and_preserves_unread_offset() {
        let dir = TestDir::spool("rotated-read-error");
        let rotated_path = dir.join("spool.jsonl.1");
        let journal_path = dir.join("journal.jsonl");
        let journal = Journal::open(&journal_path.to_string_lossy()).unwrap();
        let mut reg = MultiTailRegistry::default();

        let line1 = spool_line(1, 1_000, "prompt", "ses_err_a");
        let line2 = spool_line(2, 1_001, "prompt", "ses_err_b");
        write_spool_lines(&rotated_path, &[line1.clone(), line2]);
        let line1_bytes = line1.len() as u64 + 1;
        let reader = FailingSpoolReader {
            inner: File::open(&rotated_path).unwrap(),
            remaining: line1_bytes as usize,
        };
        let mut stats = empty_spool_stats(now_iso());
        let mut sids = HashSet::new();
        let io_error = drain_spool_file(
            reader,
            0,
            "test-sref",
            &journal,
            &mut reg,
            &mut stats,
            &mut sids,
        );
        assert!(io_error);
        assert_eq!(stats.errors, 1, "{stats:?}");
        assert_eq!(reg.opencode_spool_offset, line1_bytes);
        assert_eq!(spool_session_activity_count(&journal, "ses_err_a"), 1);
        assert!(!spool_has_session(&journal, "ses_err_b"));
        drop(reg);
        drop(journal);
    }

    #[test]
    fn spool_rotated_read_errors_retry_indefinitely_and_drain_when_readable() {
        let dir = TestDir::spool("rotated-error-retry");
        let rotated_path = dir.join("spool.jsonl.1");
        let journal_path = dir.join("journal.jsonl");
        let journal = Journal::open(&journal_path.to_string_lossy()).unwrap();
        let mut reg = MultiTailRegistry::default();

        let first = spool_line(1, 1_000, "prompt", "ses_retry_a");
        let second = spool_line(2, 1_001, "prompt", "ses_retry_b");
        write_spool_lines(&rotated_path, &[first, second]);
        let len = std::fs::metadata(&rotated_path).unwrap().len();
        let refreshed = stamp_spool_file(&mut File::open(&rotated_path).unwrap(), len).unwrap();
        let mut stats = empty_spool_stats(now_iso());
        let mut sids = HashSet::new();

        for attempt in 1..=10 {
            let reader = FailingSpoolReader {
                inner: File::open(&rotated_path).unwrap(),
                remaining: 0,
            };
            let proceed = drain_rotated_tail(
                reader,
                refreshed.clone(),
                "test-sref",
                &journal,
                &mut reg,
                &mut stats,
                &mut sids,
            );
            assert!(!proceed, "attempt {attempt} must fail closed");
            assert_eq!(stats.errors, attempt, "{stats:?}");
            assert_eq!(reg.opencode_spool_offset, 0);
            assert_eq!(reg.opencode_spool_stamp.as_ref(), Some(&refreshed));
            assert!(!spool_has_session(&journal, "ses_retry_a"));
            assert!(!spool_has_session(&journal, "ses_retry_b"));
        }

        let proceed = drain_rotated_tail(
            File::open(&rotated_path).unwrap(),
            refreshed.clone(),
            "test-sref",
            &journal,
            &mut reg,
            &mut stats,
            &mut sids,
        );
        assert!(proceed);
        assert_eq!(reg.opencode_spool_offset, len);
        assert_eq!(reg.opencode_spool_stamp.as_ref(), Some(&refreshed));
        assert_eq!(spool_session_activity_count(&journal, "ses_retry_b"), 1);
        drop(reg);
        drop(journal);
    }

    #[test]
    fn spool_rotation_drains_tail_appended_concurrently_before_rename() {
        let dir = TestDir::spool("rotate-concurrent");
        let spool_path = dir.join("spool.jsonl");
        let journal_path = dir.join("journal.jsonl");
        let journal = Journal::open(&journal_path.to_string_lossy()).unwrap();
        let mut reg = MultiTailRegistry::default();

        write_spool_lines(
            &spool_path,
            &[
                spool_line(1, 1_000, "prompt", "ses_conc_a1"),
                spool_line(2, 1_001, "prompt", "ses_conc_a2"),
            ],
        );
        let first = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(first.errors, 0);
        let old_offset = reg.opencode_spool_offset;
        assert!(old_offset > 0);

        append_spool_lines(
            &spool_path,
            &[spool_line(3, 1_002, "prompt", "ses_conc_tail")],
        );
        std::fs::rename(&spool_path, rotated_spool_path(&spool_path)).unwrap();
        let new_base = spool_line_padded(4, 1_003, "ses_conc_base", 600);
        write_spool_lines(&spool_path, &[new_base]);
        assert!(std::fs::metadata(&spool_path).unwrap().len() > old_offset);

        let second = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(second.errors, 0, "{second:?}");
        assert_eq!(spool_session_activity_count(&journal, "ses_conc_tail"), 1);
        assert_eq!(spool_session_activity_count(&journal, "ses_conc_base"), 1);
        let evs = journal.all_events().unwrap();
        let tail_pos = evs
            .iter()
            .position(|e| e.session_id == "ses_conc_tail")
            .unwrap();
        let base_pos = evs
            .iter()
            .position(|e| e.session_id == "ses_conc_base")
            .unwrap();
        assert!(tail_pos < base_pos);
        assert_eq!(
            reg.opencode_spool_offset,
            std::fs::metadata(&spool_path).unwrap().len()
        );
        drop(reg);
        drop(journal);
    }

    #[test]
    #[cfg(feature = "sqlite")]
    fn spool_sqlite_storage_failure_retries_first_record_without_duplicates() {
        let dir = TestDir::spool("fix3a-sqlite-first");
        let spool_path = dir.join("spool.jsonl");
        let journal_path = dir.join("journal.sqlite");
        let journal = Journal::open(&journal_path.to_string_lossy()).unwrap();
        let mut reg = MultiTailRegistry::default();
        let sid = "ses_fix3a_first";
        let waiting = json!({
            "v": 1,
            "type": "waiting",
            "sessionID": sid,
            "at": 1_760_000_001_000_i64,
            "seq": 1,
            "boot": 1,
            "title": "Fix 3a waiting title",
            "cwd": "C:\\fake\\fix3a-ws",
            "waitingKind": "permission",
            "action": "bash"
        })
        .to_string();
        write_spool_lines(&spool_path, &[waiting]);
        let full_len = std::fs::metadata(&spool_path).unwrap().len();

        let Journal::Sqlite(ref store) = journal else {
            panic!("expected sqlite journal");
        };
        store
            .conn
            .lock()
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER abort_waiting_fix3a BEFORE INSERT ON events \
                 WHEN NEW.envelope_json LIKE '%opencode_permission_asked%' \
                 BEGIN SELECT RAISE(ABORT, 'injected_waiting_failure'); END;",
            )
            .unwrap();

        let first = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(
            first.errors, 1,
            "failed write must count one error: {first:?}"
        );
        assert_eq!(first.events_inserted, 0, "{first:?}");
        assert_eq!(
            reg.opencode_spool_offset, 0,
            "failed first line must not advance cursor"
        );
        assert!(
            !reg.opencode_spool_started.contains(sid),
            "opencode_spool_started must wait for successful append"
        );
        assert!(
            journal.all_events().unwrap().is_empty(),
            "rolled-back batch must leave zero events"
        );
        assert!(
            !crate::opencode_meta_map().lock().unwrap().contains_key(sid),
            "metadata mutation must wait for successful append"
        );
        assert!(
            !store.cache.lock().unwrap().dirty_sessions.contains(sid),
            "rolled-back batch must not invalidate cache"
        );

        store
            .conn
            .lock()
            .unwrap()
            .execute_batch("DROP TRIGGER abort_waiting_fix3a;")
            .unwrap();

        let second = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(second.errors, 0, "{second:?}");
        assert_eq!(second.events_inserted, 3, "{second:?}");
        assert_eq!(reg.opencode_spool_offset, full_len);
        assert!(reg.opencode_spool_started.contains(sid));
        let evs = journal.all_events().unwrap();
        assert_eq!(evs.len(), 3, "{evs:?}");
        assert_eq!(
            evs.iter()
                .filter(|e| e.event_type == "session.started")
                .count(),
            1
        );
        assert_eq!(
            evs.iter()
                .filter(|e| e.event_type == "source.health_changed")
                .count(),
            1
        );
        assert_eq!(
            evs.iter()
                .filter(|e| e.event_type == "session.waiting_reported")
                .count(),
            1
        );

        let third = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(third.errors, 0, "{third:?}");
        assert_eq!(third.events_inserted, 0, "{third:?}");
        assert_eq!(third.events_duplicates, 0, "{third:?}");
        assert_eq!(journal.all_events().unwrap().len(), 3);
        drop(reg);
        drop(journal);
    }

    #[test]
    #[cfg(feature = "sqlite")]
    fn spool_rotated_tail_storage_failure_stays_ahead_of_fresh_base() {
        let dir = TestDir::spool("fix3a-rotate-tail");
        let spool_path = dir.join("spool.jsonl");
        let journal_path = dir.join("journal.sqlite");
        let journal = Journal::open(&journal_path.to_string_lossy()).unwrap();
        let mut reg = MultiTailRegistry::default();

        write_spool_lines(
            &spool_path,
            &[spool_line(1, 1_000, "prompt", "ses_fix3a_pre")],
        );
        let initial = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(initial.errors, 0);
        let old_offset = reg.opencode_spool_offset;
        assert!(old_offset > 0);

        let tail_line = json!({
            "v": 1,
            "type": "waiting",
            "sessionID": "ses_fix3a_rot_tail",
            "at": 1_760_000_002_000_i64,
            "seq": 2,
            "boot": 1,
            "waitingKind": "permission",
            "action": "bash"
        })
        .to_string();
        append_spool_lines(&spool_path, &[tail_line]);
        std::fs::rename(&spool_path, rotated_spool_path(&spool_path)).unwrap();
        let new_base = spool_line_padded(3, 1_003, "ses_fix3a_rot_base", 600);
        write_spool_lines(&spool_path, &[new_base]);
        let base_len = std::fs::metadata(&spool_path).unwrap().len();
        assert!(base_len > old_offset);

        let Journal::Sqlite(ref store) = journal else {
            panic!("expected sqlite journal");
        };
        store
            .conn
            .lock()
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER abort_rot_tail_fix3a BEFORE INSERT ON events \
                 WHEN NEW.envelope_json LIKE '%opencode_permission_asked%' \
                 BEGIN SELECT RAISE(ABORT, 'injected_tail_failure'); END;",
            )
            .unwrap();

        let failed = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(failed.errors, 1, "{failed:?}");
        assert_eq!(failed.events_inserted, 0, "{failed:?}");
        assert_eq!(reg.opencode_spool_offset, old_offset);
        assert!(!spool_has_session(&journal, "ses_fix3a_rot_tail"));
        assert!(
            !spool_has_session(&journal, "ses_fix3a_rot_base"),
            "fresh base must not be read before failed rotated tail"
        );

        store
            .conn
            .lock()
            .unwrap()
            .execute_batch("DROP TRIGGER abort_rot_tail_fix3a;")
            .unwrap();

        let retried = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(retried.errors, 0, "{retried:?}");
        assert_eq!(reg.opencode_spool_offset, base_len);
        let evs = journal.all_events().unwrap();
        let tail_pos = evs
            .iter()
            .position(|e| e.session_id == "ses_fix3a_rot_tail")
            .expect("tail session must be ingested on retry");
        let base_pos = evs
            .iter()
            .position(|e| e.session_id == "ses_fix3a_rot_base")
            .expect("base session must be ingested after tail");
        assert!(tail_pos < base_pos);
        assert_eq!(
            evs.iter()
                .filter(|e| {
                    e.session_id == "ses_fix3a_rot_tail"
                        && e.event_type == "session.waiting_reported"
                })
                .count(),
            1
        );
        assert_eq!(
            evs.iter()
                .filter(|e| {
                    e.session_id == "ses_fix3a_rot_tail" && e.event_type == "session.started"
                })
                .count(),
            1
        );
        assert_eq!(
            evs.iter()
                .filter(|e| {
                    e.session_id == "ses_fix3a_rot_tail" && e.event_type == "source.health_changed"
                })
                .count(),
            1
        );

        let third = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(third.errors, 0, "{third:?}");
        assert_eq!(third.events_inserted, 0, "{third:?}");
        assert_eq!(journal.all_events().unwrap().len(), evs.len());
        drop(reg);
        drop(journal);
    }

    #[test]
    fn spool_jsonl_open_failure_retries_without_losing_waiting_event() {
        let dir = TestDir::spool("fix3a-jsonl-open");
        let spool_path = dir.join("spool.jsonl");
        let journal_path = dir.join("journal.jsonl");
        let journal = Journal::open(&journal_path.to_string_lossy()).unwrap();
        let mut reg = MultiTailRegistry::default();
        let sid = "ses_fix3a_jsonl";
        let waiting = json!({
            "v": 1,
            "type": "waiting",
            "sessionID": sid,
            "at": 1_760_000_003_000_i64,
            "seq": 1,
            "boot": 1,
            "waitingKind": "permission",
            "action": "bash"
        })
        .to_string();
        write_spool_lines(&spool_path, &[waiting]);
        let full_len = std::fs::metadata(&spool_path).unwrap().len();

        // Replace destination file path with a directory so OpenOptions::open fails.
        std::fs::create_dir(&journal_path).unwrap();

        let failed = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(failed.errors, 1, "{failed:?}");
        assert_eq!(failed.events_inserted, 0, "{failed:?}");
        assert_eq!(reg.opencode_spool_offset, 0);
        assert!(!reg.opencode_spool_started.contains(sid));
        assert!(journal.all_events().unwrap().is_empty());
        assert!(!crate::opencode_meta_map().lock().unwrap().contains_key(sid));

        std::fs::remove_dir(&journal_path).unwrap();

        let retried = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(retried.errors, 0, "{retried:?}");
        assert_eq!(retried.events_inserted, 3, "{retried:?}");
        assert_eq!(reg.opencode_spool_offset, full_len);
        assert_eq!(journal.all_events().unwrap().len(), 3);

        let third = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(third.errors, 0, "{third:?}");
        assert_eq!(third.events_inserted, 0, "{third:?}");
        assert_eq!(journal.all_events().unwrap().len(), 3);
        drop(reg);
        drop(journal);
    }

    #[test]
    fn spool_ingest_bounds_lines_respects_cutoff_and_recovers_partial_tail() {
        let dir = TestDir::spool("unit");
        let spool_path = dir.join("spool.jsonl");
        let journal_path = dir.join("journal.jsonl");

        let line = |seq: u64, at: i64, kind: &str, sid: &str, title: &str| -> String {
            json!({
                "v": 1, "boot": 42, "seq": seq, "at": at, "type": kind,
                "sessionID": sid, "title": title
            })
            .to_string()
        };
        let mut bytes: Vec<u8> = Vec::new();
        bytes.extend_from_slice(line(1, 1_000, "created", "ses_cut", "Cut").as_bytes());
        bytes.push(b'\n');
        bytes.extend_from_slice(line(2, 1_001, "prompt", "ses_cut", "Cut").as_bytes());
        bytes.push(b'\n');
        bytes.extend_from_slice(line(3, 1_002, "created", "ses_keep", "Keep").as_bytes());
        bytes.push(b'\n');
        bytes.extend_from_slice(&[0xff, 0xfe, b'\n']);
        bytes.extend_from_slice(b"{\"v\":1,\"pad\":\"");
        bytes.extend(std::iter::repeat_n(b'a', MAX_SPOOL_LINE_BYTES + 64));
        bytes.extend_from_slice(b"\"}\n");
        bytes.extend_from_slice(line(4, 1_003, "prompt", "ses_keep", "Keep").as_bytes());
        bytes.push(b'\n');
        let partial = line(5, 1_004, "activity", "ses_keep", "Keep");
        bytes.extend_from_slice(partial.as_bytes());
        std::fs::write(&spool_path, &bytes).unwrap();
        let before_partial_len = bytes.len() as u64 - partial.len() as u64;

        let journal = Journal::open(&journal_path.to_string_lossy()).unwrap();
        let mut reg = MultiTailRegistry::default();
        let stats = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert!(
            stats.errors >= 2,
            "expected invalid+oversize errors: {stats:?}"
        );
        assert!(stats.truncated);
        assert_eq!(reg.opencode_spool_offset, before_partial_len);
        let evs = journal.all_events().unwrap();
        assert!(evs.iter().any(|e| e.session_id == "ses_cut"));
        assert!(evs.iter().any(|e| e.session_id == "ses_keep"));

        // Complete the partial trailing line and make sure it is consumed on the next poll.
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&spool_path)
                .unwrap();
            f.write_all(b"\n").unwrap();
            f.flush().unwrap();
        }
        let _ = ingest_opencode_spool_at(&spool_path, &journal, &mut reg);
        assert_eq!(
            reg.opencode_spool_offset,
            before_partial_len + partial.len() as u64 + 1
        );

        // Delete session -> cutoff persisted; simulated restart replays spool from 0.
        journal.delete_session("ses_cut").unwrap();
        let cutoff = journal.dismissed_cutoff_ms("ses_cut");
        assert!(cutoff > 0);
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&spool_path)
                .unwrap();
            let future_at = cutoff + 60_000;
            f.write_all(line(6, future_at, "prompt", "ses_cut", "Cut").as_bytes())
                .unwrap();
            f.write_all(b"\n").unwrap();
            f.flush().unwrap();
        }
        let reopened = Journal::open(&journal_path.to_string_lossy()).unwrap();
        assert!(reopened.dismissed_cutoff_ms("ses_cut") >= cutoff);
        let mut reg2 = MultiTailRegistry::default();
        let _ = ingest_opencode_spool_at(&spool_path, &reopened, &mut reg2);
        let evs2 = reopened.all_events().unwrap();
        let cut_events2: Vec<&EventEnvelope> =
            evs2.iter().filter(|e| e.session_id == "ses_cut").collect();
        assert!(!cut_events2.is_empty());
        assert!(
            cut_events2.iter().all(|e| e.observed_at.as_str() > "2020"),
            "pre-cutoff spool events must not replay after delete + restart: {cut_events2:?}"
        );
        assert!(cut_events2.iter().any(|e| {
            e.event_type == "session.activity_observed" && e.observed_at.as_str() > "2020"
        }));

        drop(reg2);
        drop(reg);
        drop(reopened);
        drop(journal);
    }

    #[cfg(feature = "sqlite")]
    impl TestDir {
        fn cold(tag: &str) -> Self {
            Self::create("awr-cold", tag)
        }
    }

    #[cfg(feature = "sqlite")]
    fn cold_test_event(session_id: &str, event_id: &str) -> EventEnvelope {
        let payload = json!({});
        EventEnvelope {
            event_id: event_id.to_string(),
            session_id: session_id.to_string(),
            observed_at: now_iso(),
            provenance: "P".to_string(),
            event_type: "session.started".to_string(),
            payload: payload.clone(),
            payload_hash: payload_hash(&payload),
            redaction_state: "no-sensitive-fields".to_string(),
            ..Default::default()
        }
    }

    #[cfg(feature = "sqlite")]
    fn seed_cold_opencode_db(path: &Path, schema: &str, rows: &[(String, i64)]) {
        let conn = rusqlite::Connection::open(path).unwrap();
        if schema == "v2" {
            conn.execute_batch(
                "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, directory TEXT, title TEXT, version TEXT, time_created INTEGER, time_updated INTEGER, time_busy INTEGER, time_idle INTEGER, idle_outcome TEXT, time_archived INTEGER, time_compacting INTEGER, parent_id TEXT, model TEXT, tokens_input INTEGER, tokens_output INTEGER);",
            )
            .unwrap();
            for (idx, (session_id, updated_ms)) in rows.iter().enumerate() {
                // Half the rows still look busy/compacting in the DB; historical
                // projection must not turn those into live states.
                let busy = if idx % 2 == 0 {
                    Some(*updated_ms - 500)
                } else {
                    None
                };
                let idle = if idx % 2 == 0 {
                    None
                } else {
                    Some(*updated_ms)
                };
                let compacting = if idx % 2 == 0 {
                    Some(*updated_ms - 250)
                } else {
                    None
                };
                conn.execute(
                    "INSERT INTO session_v2 (id, directory, title, version, time_created, time_updated, time_busy, time_idle, idle_outcome, time_archived, time_compacting, parent_id, model, tokens_input, tokens_output) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, NULL, ?9, NULL, ?10, 11, 7)",
                    rusqlite::params![
                        session_id,
                        format!("C:\\tmp\\{session_id}"),
                        format!("Cold {session_id}"),
                        "1.2.3",
                        updated_ms - 60_000,
                        updated_ms,
                        busy,
                        idle,
                        compacting,
                        "test/model"
                    ],
                )
                .unwrap();
            }
        } else {
            conn.execute_batch(
                "CREATE TABLE session (id TEXT PRIMARY KEY, directory TEXT, title TEXT, version TEXT, time_created INTEGER, time_updated INTEGER, time_archived INTEGER, summary_diffs TEXT);",
            )
            .unwrap();
            for (session_id, updated_ms) in rows {
                conn.execute(
                    "INSERT INTO session (id, directory, title, version, time_created, time_updated, time_archived, summary_diffs) VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, NULL)",
                    rusqlite::params![
                        session_id,
                        format!("C:\\tmp\\{session_id}"),
                        format!("Cold {session_id}"),
                        "1.2.3",
                        updated_ms - 60_000,
                        updated_ms
                    ],
                )
                .unwrap();
            }
        }
    }

    #[cfg(feature = "sqlite")]
    #[test]
    fn legacy_db_prefers_integer_exit_then_integer_exit_code() {
        let _meta_guard = crate::lock_opencode_meta_tests();
        let dir = TestDir::cold("legacy-exit");
        let db = dir.join("opencode.db");
        let sid = "ses_legacy_exit";
        let now = meta_now_ms();
        seed_cold_opencode_db(&db, "legacy", &[(sid.to_string(), now)]);
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE part (id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, data TEXT);",
        )
        .unwrap();
        for (i, (status, metadata)) in [
            ("completed", json!({"exit": 3})),
            ("completed", json!({"exitCode": 2})),
            ("completed", json!({"exit": 0, "exitCode": 5})),
            ("completed", json!({"exit": 4, "exitCode": 0})),
            ("completed", json!({"exit": null, "exitCode": 6})),
            ("completed", json!({"exit": "0", "exitCode": 7})),
            ("completed", json!({"exit": 1.5, "exitCode": 0})),
            ("error", json!({"exitCode": 0})),
            ("completed", json!({"exit": "0", "exitCode": 1.5})),
            ("error", json!({})),
        ]
        .into_iter()
        .enumerate()
        {
            let part = json!({"type":"tool", "tool":"bash", "state":{
                "status":status, "input":{"command":"npm test"}, "metadata":metadata
            }});
            conn.execute(
                "INSERT INTO part VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![format!("part_{i}"), sid, now + i as i64, part.to_string()],
            )
            .unwrap();
        }
        drop(conn);
        let journal = Journal::open(&dir.join("journal.sqlite").to_string_lossy()).unwrap();
        let stats = ingest_opencode_dbs(
            &journal,
            &[db.to_string_lossy().into_owned()],
            &mut MultiTailRegistry::default(),
        );
        assert_eq!(stats.errors, 0);
        let events = journal.all_events().unwrap();
        let checks: Vec<_> = events
            .iter()
            .filter(|e| e.event_type == "check.result_reported")
            .map(|e| {
                (
                    e.payload["exit_code"].as_i64().unwrap(),
                    e.payload["result"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            checks,
            [
                (3, "failed"),
                (2, "failed"),
                (0, "passed"),
                (4, "failed"),
                (6, "failed"),
                (7, "failed"),
                (0, "passed"),
                (0, "failed")
            ]
        );
    }

    #[cfg(feature = "sqlite")]
    fn cold_rows(prefix: &str, now_ms: i64) -> Vec<(String, i64)> {
        (1..=5)
            .map(|idx| {
                (
                    format!("{prefix}_{idx}"),
                    now_ms - (4 + idx as i64) * 60_000,
                )
            })
            .collect()
    }

    #[cfg(feature = "sqlite")]
    #[test]
    fn cold_empty_journal_backfills_three_most_recent_historical_sessions() {
        let _meta_guard = crate::lock_opencode_meta_tests();
        for schema in ["v2", "legacy"] {
            let dir = TestDir::cold(&format!("backfill-{schema}"));
            let db_path = dir.join("opencode.db");
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            let rows = cold_rows(&format!("ses_cold_{schema}"), now_ms);
            seed_cold_opencode_db(&db_path, schema, &rows);
            let journal = Journal::open(&dir.join("journal.jsonl").to_string_lossy()).unwrap();
            assert!(journal.is_cold_empty(), "{schema}: journal must start cold");

            let db_paths = vec![db_path.to_string_lossy().into_owned()];
            let mut reg = MultiTailRegistry::default();
            let stats = ingest_opencode_dbs(&journal, &db_paths, &mut reg);
            assert!(
                reg.opencode_cold_backfill_done,
                "{schema}: successful pass must mark cold backfill done"
            );
            assert_eq!(stats.sessions_seen, 3, "{schema}: exactly three sessions");

            let events = journal.all_events().unwrap();
            let expected: HashSet<String> = (1..=3)
                .map(|idx| format!("ses_cold_{schema}_{idx}"))
                .collect();
            let backfilled: HashSet<String> = events
                .iter()
                .map(|e| e.session_id.clone())
                .filter(|sid| sid.starts_with(&format!("ses_cold_{schema}_")))
                .collect();
            assert_eq!(
                backfilled, expected,
                "{schema}: only the three most-recent rows backfill"
            );

            for sid in &expected {
                let session_events: Vec<&EventEnvelope> =
                    events.iter().filter(|e| &e.session_id == sid).collect();
                assert!(session_events
                    .iter()
                    .any(|e| e.event_type == "session.started"));
                assert!(session_events
                    .iter()
                    .any(|e| e.event_type == "session.finished_reported"));
                assert!(
                    !session_events
                        .iter()
                        .any(|e| e.event_type == "session.activity_observed"),
                    "{schema}: {sid} must not project live activity"
                );
                assert!(
                    !session_events
                        .iter()
                        .any(|e| e.event_type == "session.waiting_reported"),
                    "{schema}: {sid} must not project a stale permission wait"
                );
                let proj = journal.cached_projection(sid).unwrap().unwrap();
                assert_eq!(
                    proj.lifecycle, "finished_reported",
                    "{schema}: {sid} lifecycle"
                );
                assert!(proj.waiting_kind.is_none(), "{schema}: {sid} waiting");
                assert!(proj.failure_summary.is_none(), "{schema}: {sid} failure");
                assert!(proj.sub_state.is_none(), "{schema}: {sid} sub-state");
                assert!(proj.checks.is_empty(), "{schema}: {sid} checks");
                assert!(
                    proj.unknowns
                        .iter()
                        .any(|u| u.contains("No check observed")),
                    "{schema}: {sid} must keep the no-check honest copy"
                );
            }
            {
                let meta = crate::opencode_meta_map().lock().unwrap();
                for sid in &expected {
                    if let Some(m) = meta.get(sid) {
                        assert!(m.sub_state.is_none(), "{schema}: {sid} meta sub-state");
                        assert!(m.waiting_kind.is_none(), "{schema}: {sid} meta waiting");
                    }
                }
            }

            // Force a re-scan of the same DB: the once-per-daemon flag must
            // keep the backfill from growing.
            let before_len = events.len();
            reg.opencode_db_stamps.clear();
            let _ = ingest_opencode_dbs(&journal, &db_paths, &mut reg);
            let after = journal.all_events().unwrap();
            assert_eq!(
                after.len(),
                before_len,
                "{schema}: second ingest must not add events"
            );
            let after_backfilled: HashSet<String> = after
                .iter()
                .map(|e| e.session_id.clone())
                .filter(|sid| sid.starts_with(&format!("ses_cold_{schema}_")))
                .collect();
            assert_eq!(
                after_backfilled, expected,
                "{schema}: second ingest must not backfill more sessions"
            );
        }
    }

    #[cfg(feature = "sqlite")]
    #[test]
    fn cold_backfill_never_resurrects_cleared_or_non_empty_history() {
        let _meta_guard = crate::lock_opencode_meta_tests();
        for mode in ["non_empty", "cleared"] {
            let dir = TestDir::cold(&format!("no-resurrect-{mode}"));
            let db_path = dir.join("opencode.db");
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            let rows = cold_rows(&format!("ses_cold_{mode}"), now_ms);
            seed_cold_opencode_db(&db_path, "v2", &rows);
            let journal = Journal::open(&dir.join("journal.jsonl").to_string_lossy()).unwrap();
            let dummy = cold_test_event("ses_existing", &format!("cold-{mode}-dummy"));
            assert_eq!(journal.append_envelopes(&[dummy]).inserted, 1);
            if mode == "cleared" {
                journal.delete_all_local_history().unwrap();
            }
            assert!(
                !journal.is_cold_empty(),
                "{mode}: journal must not be considered cold"
            );

            let mut reg = MultiTailRegistry::default();
            let _ = ingest_opencode_dbs(
                &journal,
                &[db_path.to_string_lossy().into_owned()],
                &mut reg,
            );
            assert!(
                !reg.opencode_cold_backfill_done,
                "{mode}: no cold backfill pass should run"
            );
            let resurrected = journal
                .all_events()
                .unwrap()
                .iter()
                .filter(|e| e.session_id.starts_with(&format!("ses_cold_{mode}_")))
                .count();
            assert_eq!(resurrected, 0, "{mode}: history must not be resurrected");
        }
    }

    #[cfg(feature = "sqlite")]
    #[test]
    fn cold_backfill_respects_per_session_dismiss_cutoff() {
        for (journal_file, tag) in [("journal.jsonl", "jsonl"), ("journal.sqlite", "sqlite")] {
            let dir = TestDir::cold(&format!("dismiss-cutoff-{tag}"));
            let db_path = dir.join("opencode.db");
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            let rows = cold_rows("ses_cold_dismiss", now_ms);
            seed_cold_opencode_db(&db_path, "v2", &rows);
            let journal_path = dir.join(journal_file);
            let journal_path_str = journal_path.to_string_lossy().into_owned();
            let dismissed = "ses_cold_dismiss_1";
            {
                let journal = Journal::open(&journal_path_str).unwrap();
                assert!(journal.is_cold_empty(), "{tag}: journal starts cold");
                assert_eq!(
                    journal
                        .append_envelopes(&[cold_test_event(
                            dismissed,
                            &format!("dismiss-me-{tag}")
                        )])
                        .inserted,
                    1
                );
                journal.delete_session(dismissed).unwrap();
                assert!(journal.all_events().unwrap().is_empty());
                assert!(journal.dismissed_cutoff_ms(dismissed) > 0);
                assert!(
                    !journal.is_cold_empty(),
                    "{tag}: a dismissed journal is not cold even with zero events"
                );
            }

            // Simulated daemon restart: reopen the journal from disk with a
            // fresh registry (so opencode_cold_backfill_done is reset).
            let reopened = Journal::open(&journal_path_str).unwrap();
            assert!(reopened.all_events().unwrap().is_empty());
            assert!(
                !reopened.is_cold_empty(),
                "{tag}: dismissal must persist across reopen and block backfill"
            );
            assert!(reopened.dismissed_cutoff_ms(dismissed) > 0);

            let mut reg = MultiTailRegistry::default();
            let _ = ingest_opencode_dbs(
                &reopened,
                &[db_path.to_string_lossy().into_owned()],
                &mut reg,
            );
            assert!(
                !reg.opencode_cold_backfill_done,
                "{tag}: no cold backfill pass should run on a dismissed journal"
            );
            let backfilled: HashSet<String> = reopened
                .all_events()
                .unwrap()
                .iter()
                .map(|e| e.session_id.clone())
                .filter(|sid| sid.starts_with("ses_cold_dismiss_"))
                .collect();
            assert!(
                backfilled.is_empty(),
                "{tag}: dismissed history must not resurrect any sessions: {backfilled:?}"
            );
        }
    }

    #[cfg(feature = "sqlite")]
    #[test]
    fn cold_backfill_retries_failed_row_alongside_successful_sibling_both_schemas() {
        let _meta_guard = crate::lock_opencode_meta_tests();
        for schema in ["v2", "legacy"] {
            let dir = TestDir::cold(&format!("retry-sibling-{schema}"));
            let db_path = dir.join("opencode.db");
            let db_path_str = db_path.to_string_lossy().into_owned();
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            let prefix = format!("ses_cold_retry_{schema}");
            let rows = cold_rows(&prefix, now_ms);
            seed_cold_opencode_db(&db_path, schema, &rows);
            let failing_sid = format!("{prefix}_2");
            let ok_sids = [format!("{prefix}_1"), format!("{prefix}_3")];

            let journal = Journal::open(&dir.join("journal.sqlite").to_string_lossy()).unwrap();
            assert!(journal.is_cold_empty(), "{schema}: journal must start cold");
            let Journal::Sqlite(ref store) = journal else {
                panic!("expected sqlite journal");
            };
            store
                .conn
                .lock()
                .unwrap()
                .execute_batch(&format!(
                    "CREATE TRIGGER abort_cold_row_{schema} BEFORE INSERT ON events \
                     WHEN NEW.session_id = '{failing_sid}' \
                     AND NEW.envelope_json LIKE '%session.finished_reported%' \
                     BEGIN SELECT RAISE(ABORT, 'injected_cold_row_abort'); END;"
                ))
                .unwrap();

            let db_paths = vec![db_path_str.clone()];
            let mut reg = MultiTailRegistry::default();
            let first = ingest_opencode_dbs(&journal, &db_paths, &mut reg);
            assert_eq!(
                first.errors, 1,
                "{schema}: failed row must count 1 error: {first:?}"
            );
            assert!(
                !reg.opencode_db_stamps.contains_key(&db_path_str),
                "{schema}: failed DB append must suppress stamp write"
            );
            assert!(
                !journal.is_cold_empty(),
                "{schema}: successful siblings make journal non-cold"
            );
            let pending = reg
                .opencode_pending_cold_sids
                .get(&db_path_str)
                .expect("failed cold row must stay pending for retry");
            assert_eq!(pending.len(), 1, "{schema}: {pending:?}");
            assert!(
                pending.contains_key(&failing_sid),
                "{schema}: only {failing_sid} should remain pending"
            );
            let fail_cursor_key = if schema == "v2" {
                format!("{db_path_str}::v2::{failing_sid}")
            } else {
                format!("{db_path_str}::{failing_sid}")
            };
            assert!(
                !reg.opencode_cursors.contains_key(&fail_cursor_key),
                "{schema}: failed row cursor must not advance"
            );
            let after_first = journal.all_events().unwrap();
            for ok in &ok_sids {
                assert!(
                    after_first.iter().any(|e| &e.session_id == ok),
                    "{schema}: sibling {ok} must succeed on poll 1"
                );
            }
            assert!(
                !after_first.iter().any(|e| e.session_id == failing_sid),
                "{schema}: failing row {failing_sid} must roll back on poll 1"
            );

            store
                .conn
                .lock()
                .unwrap()
                .execute_batch(&format!("DROP TRIGGER abort_cold_row_{schema};"))
                .unwrap();

            // Poll 2 with unchanged source DB timestamp must retry only the failed row.
            let second = ingest_opencode_dbs(&journal, &db_paths, &mut reg);
            assert_eq!(second.errors, 0, "{schema}: {second:?}");
            assert!(
                reg.opencode_db_stamps.contains_key(&db_path_str),
                "{schema}: successful retry must write DB stamp"
            );
            assert!(
                reg.opencode_pending_cold_sids.is_empty(),
                "{schema}: pending cold IDs must clear after retry succeeds"
            );
            let after_second = journal.all_events().unwrap();
            for sid in [
                ok_sids[0].as_str(),
                failing_sid.as_str(),
                ok_sids[1].as_str(),
            ] {
                assert_eq!(
                    after_second
                        .iter()
                        .filter(|e| e.session_id == sid && e.event_type == "session.started")
                        .count(),
                    1,
                    "{schema}: {sid} must have exactly one session.started"
                );
                assert_eq!(
                    after_second
                        .iter()
                        .filter(|e| {
                            e.session_id == sid && e.event_type == "session.finished_reported"
                        })
                        .count(),
                    1,
                    "{schema}: {sid} must have exactly one session.finished_reported"
                );
            }

            let third = ingest_opencode_dbs(&journal, &db_paths, &mut reg);
            assert_eq!(third.errors, 0, "{schema}: {third:?}");
            assert_eq!(third.events_inserted, 0, "{schema}: {third:?}");
            assert_eq!(journal.all_events().unwrap().len(), after_second.len());
        }
    }

    #[cfg(feature = "sqlite")]
    #[test]
    fn cold_backfill_pending_id_clears_on_dismissal_source_deletion_and_spool_takeover() {
        let _meta_guard = crate::lock_opencode_meta_tests();
        for (mode, schema) in [
            ("dismiss", "v2"),
            ("source_deleted", "v2"),
            ("spool_takeover", "legacy"),
            ("spool_takeover_v2", "v2"),
        ] {
            let dir = TestDir::cold(&format!("clear-pending-{mode}"));
            let db_path = dir.join("opencode.db");
            let db_path_str = db_path.to_string_lossy().into_owned();
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            let prefix = format!("ses_cold_clr_{mode}");
            seed_cold_opencode_db(&db_path, schema, &cold_rows(&prefix, now_ms));
            let failing_sid = format!("{prefix}_2");
            let journal = Journal::open(&dir.join("journal.sqlite").to_string_lossy()).unwrap();
            let Journal::Sqlite(ref store) = journal else {
                panic!("expected sqlite journal");
            };
            store
                .conn
                .lock()
                .unwrap()
                .execute_batch(&format!(
                    "CREATE TRIGGER abort_clr_{mode} BEFORE INSERT ON events \
                     WHEN NEW.session_id = '{failing_sid}' \
                     AND NEW.envelope_json LIKE '%session.finished_reported%' \
                     BEGIN SELECT RAISE(ABORT, 'injected_clr_abort'); END;"
                ))
                .unwrap();

            let db_paths = vec![db_path_str.clone()];
            let mut reg = MultiTailRegistry::default();
            let first = ingest_opencode_dbs(&journal, &db_paths, &mut reg);
            assert_eq!(first.errors, 1, "{mode}: {first:?}");
            assert!(
                reg.opencode_pending_cold_sids
                    .get(&db_path_str)
                    .is_some_and(|m| m.contains_key(&failing_sid)),
                "{mode}: failed row must be pending after poll 1"
            );

            store
                .conn
                .lock()
                .unwrap()
                .execute_batch(&format!("DROP TRIGGER abort_clr_{mode};"))
                .unwrap();

            let next_dbs = match mode {
                "dismiss" => {
                    journal.delete_session(&failing_sid).unwrap();
                    db_paths.clone()
                }
                "source_deleted" => Vec::new(),
                "spool_takeover" | "spool_takeover_v2" => {
                    reg.opencode_spool_started.insert(failing_sid.clone());
                    db_paths.clone()
                }
                _ => unreachable!(),
            };

            let second = ingest_opencode_dbs(&journal, &next_dbs, &mut reg);
            assert_eq!(second.errors, 0, "{mode}: {second:?}");
            assert!(
                reg.opencode_pending_cold_sids.is_empty(),
                "{mode}: pending ID must clear on {mode}"
            );
            if mode != "spool_takeover_v2" {
                assert!(
                    !journal
                        .all_events()
                        .unwrap()
                        .iter()
                        .any(|e| e.session_id == failing_sid),
                    "{mode}: {failing_sid} must not be emitted from DB after {mode}"
                );
            }
        }
    }

    #[test]
    fn h6_spool_failed_then_clean_idle_clears_stale_failure_and_live_meta_preserves_agent_says() {
        let _meta_guard = crate::lock_opencode_meta_tests();
        let dir = TestDir::spool("h6-clean-idle");
        let spool = dir.join("events.jsonl");
        let journal = Journal::open(&dir.join("journal.jsonl").to_string_lossy()).unwrap();
        let sid = "ses_h6_spool_clean_idle";
        let base_at = 1_797_415_200_000i64;
        let lines = [
            json!({"v":1,"boot":1,"seq":1,"at":base_at,"type":"prompt","sessionID":sid,"title":"H6 clean"}),
            json!({"v":1,"boot":1,"seq":2,"at":base_at + 100,"type":"tool_after","sessionID":sid,"tool":"bash","status":"completed","command":"echo hi","outputTail":["line 1","line 2"]}),
            json!({"v":1,"boot":1,"seq":3,"at":base_at + 200,"type":"failed","sessionID":sid,"error":"boom old error"}),
            json!({"v":1,"boot":1,"seq":4,"at":base_at + 300,"type":"text_end","sessionID":sid,"agentSays":"Final reply text."}),
            json!({"v":1,"boot":1,"seq":5,"at":base_at + 400,"type":"idle","sessionID":sid,"outcome":"succeeded","outputTail":["stray tail"]}),
        ];
        std::fs::write(
            &spool,
            lines
                .iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join("\n")
                + "\n",
        )
        .unwrap();

        let mut reg = MultiTailRegistry::default();
        let _ = ingest_opencode_spool_at(&spool, &journal, &mut reg);

        {
            let map = crate::opencode_meta_map().lock().unwrap();
            let m = map.get(sid).unwrap();
            assert_eq!(m.failure_summary, None);
            assert_eq!(m.sub_state, None);
            assert_eq!(m.live_output_tail, None);
            assert_eq!(m.current_action_label, None);
            assert_eq!(m.current_action_detail, None);
            assert_eq!(m.agent_says.as_deref(), Some("Final reply text."));
        }

        let proj = journal.cached_projection(sid).unwrap().unwrap();
        assert_eq!(proj.lifecycle, "finished_reported");
        assert_eq!(proj.sub_state, None);
        assert_eq!(proj.failure_summary, None);

        let mut dto = crate::projection_to_dto(&proj);
        crate::apply_opencode_meta_to_receipt(&mut dto);
        assert_eq!(dto.sub_state, None);
        assert_eq!(dto.failure_summary, None);
        assert_eq!(dto.live_output_tail, None);
        assert_eq!(dto.current_action_label, None);
        assert_eq!(dto.agent_says.as_deref(), Some("Final reply text."));
    }

    #[test]
    fn h6_spool_failed_then_interrupted_clears_failure_keeps_interrupted() {
        let _meta_guard = crate::lock_opencode_meta_tests();
        let dir = TestDir::spool("h6-interrupted");
        let spool = dir.join("events.jsonl");
        let journal = Journal::open(&dir.join("journal.jsonl").to_string_lossy()).unwrap();
        let sid = "ses_h6_spool_interrupted";
        let base_at = 1_797_415_210_000i64;
        let lines = [
            json!({"v":1,"boot":1,"seq":1,"at":base_at,"type":"tool_after","sessionID":sid,"tool":"bash","status":"error","outputTail":["err line"]}),
            json!({"v":1,"boot":1,"seq":2,"at":base_at + 100,"type":"failed","sessionID":sid,"error":"rate limited"}),
            json!({"v":1,"boot":1,"seq":3,"at":base_at + 200,"type":"idle","sessionID":sid,"outcome":"interrupted"}),
        ];
        std::fs::write(
            &spool,
            lines
                .iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join("\n")
                + "\n",
        )
        .unwrap();

        let mut reg = MultiTailRegistry::default();
        let _ = ingest_opencode_spool_at(&spool, &journal, &mut reg);

        {
            let map = crate::opencode_meta_map().lock().unwrap();
            let m = map.get(sid).unwrap();
            assert_eq!(m.failure_summary, None);
            assert_eq!(m.sub_state.as_deref(), Some("interrupted"));
            assert_eq!(m.live_output_tail, None);
        }

        let proj = journal.cached_projection(sid).unwrap().unwrap();
        assert_eq!(proj.lifecycle, "finished_reported");
        assert_eq!(proj.sub_state.as_deref(), Some("interrupted"));
        assert_eq!(proj.failure_summary, None);
    }

    #[test]
    fn h6_spool_failed_then_resume_and_messageless_failure_clear_stale_summary() {
        let _meta_guard = crate::lock_opencode_meta_tests();
        let dir = TestDir::spool("h6-resume");
        let spool = dir.join("events.jsonl");
        let journal = Journal::open(&dir.join("journal.jsonl").to_string_lossy()).unwrap();
        let sid_prompt = "ses_h6_spool_resume_prompt";
        let sid_act = "ses_h6_spool_resume_activity";
        let sid_retry = "ses_h6_spool_resume_retry";
        let sid_compact = "ses_h6_spool_resume_compact";
        let sid_nomsg = "ses_h6_spool_failed_nomsg";
        let base_at = 1_797_415_220_000i64;
        let lines = [
            json!({"v":1,"boot":1,"seq":1,"at":base_at,"type":"failed","sessionID":sid_prompt,"error":"old fail 1"}),
            json!({"v":1,"boot":1,"seq":2,"at":base_at + 100,"type":"prompt","sessionID":sid_prompt}),
            json!({"v":1,"boot":1,"seq":3,"at":base_at,"type":"failed","sessionID":sid_act,"error":"old fail 2"}),
            json!({"v":1,"boot":1,"seq":4,"at":base_at + 100,"type":"activity","sessionID":sid_act}),
            json!({"v":1,"boot":1,"seq":5,"at":base_at,"type":"failed","sessionID":sid_retry,"error":"old fail 3"}),
            json!({"v":1,"boot":1,"seq":6,"at":base_at + 100,"type":"retrying","sessionID":sid_retry}),
            json!({"v":1,"boot":1,"seq":7,"at":base_at,"type":"failed","sessionID":sid_compact,"error":"old fail 4"}),
            json!({"v":1,"boot":1,"seq":8,"at":base_at + 100,"type":"compacting","sessionID":sid_compact}),
            json!({"v":1,"boot":1,"seq":9,"at":base_at,"type":"failed","sessionID":sid_nomsg,"error":"old fail 5"}),
            json!({"v":1,"boot":1,"seq":10,"at":base_at + 100,"type":"failed","sessionID":sid_nomsg}),
        ];
        std::fs::write(
            &spool,
            lines
                .iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join("\n")
                + "\n",
        )
        .unwrap();

        let mut reg = MultiTailRegistry::default();
        let _ = ingest_opencode_spool_at(&spool, &journal, &mut reg);

        {
            let map = crate::opencode_meta_map().lock().unwrap();
            for sid in [sid_prompt, sid_act, sid_retry, sid_compact, sid_nomsg] {
                let m = map.get(sid).unwrap();
                assert_eq!(
                    m.failure_summary, None,
                    "{sid} failure_summary must be cleared"
                );
            }
            assert_eq!(
                map.get(sid_retry).unwrap().sub_state.as_deref(),
                Some("retrying")
            );
            assert_eq!(
                map.get(sid_compact).unwrap().sub_state.as_deref(),
                Some("compacting")
            );
            assert_eq!(
                map.get(sid_nomsg).unwrap().sub_state.as_deref(),
                Some("failed")
            );
        }

        // Direct enrich_opencode_meta_from_spool message-less session_error must not carry over stale error.
        let sid_direct = "ses_h6_direct_session_error";
        enrich_opencode_meta_from_spool(
            sid_direct,
            "failed",
            &json!({"error": "old direct boom"}),
            "2026-12-16T10:00:00Z",
        );
        enrich_opencode_meta_from_spool(
            sid_direct,
            "session_error",
            &json!({}),
            "2026-12-16T10:00:01Z",
        );
        {
            let map = crate::opencode_meta_map().lock().unwrap();
            let m = map.get(sid_direct).unwrap();
            assert_eq!(m.sub_state.as_deref(), Some("failed"));
            assert_eq!(m.failure_summary, None);
        }
    }

    #[cfg(feature = "sqlite")]
    #[test]
    fn h6_db_v2_transitions_clear_stale_failure_and_live_tail() {
        let _meta_guard = crate::lock_opencode_meta_tests();
        let dir = TestDir::cold("h6-db-v2");
        let db_path = dir.join("opencode.db");
        let journal = Journal::open(&dir.join("journal.jsonl").to_string_lossy()).unwrap();
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);

        let sid_ok = "ses_h6_v2_ok";
        let sid_fail = "ses_h6_v2_fail";
        let sid_reactivate = "ses_h6_v2_reactivate";
        let sid_poll = "ses_h6_v2_active_poll";

        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, directory TEXT, title TEXT, version TEXT, time_created INTEGER, time_updated INTEGER, time_busy INTEGER, time_idle INTEGER, idle_outcome TEXT, time_archived INTEGER, time_compacting INTEGER, parent_id TEXT, model TEXT, tokens_input INTEGER, tokens_output INTEGER);",
        )
        .unwrap();

        let insert_row = |id: &str,
                          busy: Option<i64>,
                          idle: Option<i64>,
                          outcome: Option<&str>,
                          upd: i64| {
            conn.execute(
                "INSERT INTO session_v2 (id, directory, title, version, time_created, time_updated, time_busy, time_idle, idle_outcome, time_archived, time_compacting, parent_id, model, tokens_input, tokens_output) VALUES (?1, 'C:\\tmp\\h6', ?1, '1.2.3', ?2, ?3, ?4, ?5, ?6, NULL, NULL, NULL, 'test/model', 10, 5)",
                rusqlite::params![id, now_ms - 60_000, upd, busy, idle, outcome],
            )
            .unwrap();
        };

        // Seed stale failed metadata for all four sessions.
        {
            let mut map = crate::opencode_meta_map().lock().unwrap();
            for (sid, keep_active_tail) in [
                (sid_ok, false),
                (sid_fail, false),
                (sid_reactivate, false),
                (sid_poll, true),
            ] {
                let m = map.entry(sid.to_string()).or_default();
                m.failure_summary = Some("stale boom".to_string());
                m.sub_state = Some("failed".to_string());
                m.live_output_tail = Some(vec!["tail line".to_string()]);
                m.agent_says = Some("keep me".to_string());
                if keep_active_tail {
                    m.failure_summary = None;
                    m.sub_state = None;
                }
            }
        }

        // Seed journal so sid_reactivate starts as finished_reported and sid_poll starts as active.
        let _ = journal.append_envelopes(&[
            make_generic_envelope(
                "opencode",
                "plugin_spool",
                "s",
                sid_reactivate,
                None,
                1,
                "h6_react_1",
                &epoch_to_iso_ms(now_ms - 10_000),
                Some(epoch_to_iso_ms(now_ms - 10_000)),
                "P",
                "session.finished_reported",
                json!({"failed": true, "error": "prior boom"}),
            ),
            make_generic_envelope(
                "opencode",
                "plugin_spool",
                "s",
                sid_poll,
                None,
                1,
                "h6_poll_1",
                &epoch_to_iso_ms(now_ms - 10_000),
                Some(epoch_to_iso_ms(now_ms - 10_000)),
                "P",
                "session.activity_observed",
                json!({}),
            ),
        ]);

        insert_row(
            sid_ok,
            Some(now_ms - 5_000),
            Some(now_ms - 2_000),
            Some("succeeded"),
            now_ms - 2_000,
        );
        insert_row(
            sid_fail,
            Some(now_ms - 5_000),
            Some(now_ms - 2_000),
            Some("failed"),
            now_ms - 2_000,
        );
        insert_row(
            sid_reactivate,
            Some(now_ms - 1_000),
            Some(now_ms - 5_000),
            Some("failed"),
            now_ms - 1_000,
        );
        insert_row(sid_poll, Some(now_ms - 2_000), None, None, now_ms - 2_000);
        drop(conn);

        let mut reg = MultiTailRegistry {
            opencode_db_min_ms: now_ms - 30_000,
            ..Default::default()
        };
        let db_key = db_path.to_string_lossy().into_owned();
        // Pre-seed cursor for sid_poll so the poll is unchanged (state_cursor <= prev_cursor).
        reg.opencode_cursors
            .insert(format!("{db_key}::v2::{sid_poll}"), now_ms - 2_000);

        let _ = ingest_opencode_dbs(&journal, &[db_key], &mut reg);

        let map = crate::opencode_meta_map().lock().unwrap();
        let m_ok = map.get(sid_ok).unwrap();
        assert_eq!(m_ok.failure_summary, None);
        assert_eq!(m_ok.sub_state, None);
        assert_eq!(m_ok.live_output_tail, None);
        assert_eq!(m_ok.agent_says.as_deref(), Some("keep me"));

        let m_fail = map.get(sid_fail).unwrap();
        assert_eq!(m_fail.failure_summary, None);
        assert_eq!(m_fail.sub_state.as_deref(), Some("failed"));
        assert_eq!(m_fail.live_output_tail, None);

        let m_re = map.get(sid_reactivate).unwrap();
        assert_eq!(m_re.failure_summary, None);
        assert_eq!(m_re.sub_state, None);
        assert_eq!(m_re.live_output_tail, None);

        let m_poll = map.get(sid_poll).unwrap();
        assert_eq!(m_poll.live_output_tail, Some(vec!["tail line".to_string()]));

        drop(map);
    }

    #[cfg(feature = "sqlite")]
    #[test]
    fn h6_db_v2_reactivation_with_compacting_clears_stale_state() {
        let _meta_guard = crate::lock_opencode_meta_tests();
        let dir = TestDir::cold("h6-db-v2-react-compact");
        let db_path = dir.join("opencode.db");
        let journal = Journal::open(&dir.join("journal.jsonl").to_string_lossy()).unwrap();
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let sid = "ses_h6_v2_react_compact";

        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, directory TEXT, title TEXT, version TEXT, time_created INTEGER, time_updated INTEGER, time_busy INTEGER, time_idle INTEGER, idle_outcome TEXT, time_archived INTEGER, time_compacting INTEGER, parent_id TEXT, model TEXT, tokens_input INTEGER, tokens_output INTEGER);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_v2 (id, directory, title, version, time_created, time_updated, time_busy, time_idle, idle_outcome, time_archived, time_compacting, parent_id, model, tokens_input, tokens_output) VALUES (?1, 'C:\\tmp\\h6', ?1, '1.2.3', ?2, ?3, ?4, ?5, 'failed', NULL, ?6, NULL, 'test/model', 10, 5)",
            rusqlite::params![
                sid,
                now_ms - 60_000,
                now_ms - 1_000,
                now_ms - 1_000,
                now_ms - 5_000,
                now_ms - 1_000
            ],
        )
        .unwrap();
        drop(conn);

        {
            let mut map = crate::opencode_meta_map().lock().unwrap();
            let m = map.entry(sid.to_string()).or_default();
            m.waiting_kind = Some("permission".to_string());
            m.waiting_detail = Some("stale approval".to_string());
            m.failure_summary = Some("stale boom".to_string());
            m.sub_state = Some("failed".to_string());
            m.live_output_tail = Some(vec!["stale tail".to_string()]);
            m.current_action_label = Some("Running".to_string());
            m.current_action_detail = Some("old".to_string());
        }

        let _ = journal.append_envelopes(&[make_generic_envelope(
            "opencode",
            "plugin_spool",
            "s",
            sid,
            None,
            1,
            "h6_rc_1",
            &epoch_to_iso_ms(now_ms - 10_000),
            Some(epoch_to_iso_ms(now_ms - 10_000)),
            "P",
            "session.finished_reported",
            json!({"failed": true, "error": "prior boom"}),
        )]);

        let mut reg = MultiTailRegistry {
            opencode_db_min_ms: now_ms - 30_000,
            ..Default::default()
        };
        let _ = ingest_opencode_dbs(
            &journal,
            &[db_path.to_string_lossy().into_owned()],
            &mut reg,
        );

        let map = crate::opencode_meta_map().lock().unwrap();
        let m = map.get(sid).unwrap();
        assert_eq!(m.waiting_kind, None);
        assert_eq!(m.waiting_detail, None);
        assert_eq!(m.failure_summary, None);
        assert_eq!(m.live_output_tail, None);
        assert_eq!(m.current_action_label, None);
        assert_eq!(m.current_action_detail, None);
        assert_eq!(m.sub_state.as_deref(), Some("compacting"));
        drop(map);
    }

    #[test]
    fn h6_spool_failed_then_waiting_and_tool_after_clear_stale_state() {
        let _meta_guard = crate::lock_opencode_meta_tests();
        let dir = TestDir::spool("h6-waiting-tool");
        let spool = dir.join("events.jsonl");
        let journal = Journal::open(&dir.join("journal.jsonl").to_string_lossy()).unwrap();
        let sid_wait = "ses_h6_spool_failed_wait";
        let sid_tool = "ses_h6_spool_failed_tool";
        let base_at = 1_797_415_240_000i64;
        let lines = [
            json!({"v":1,"boot":1,"seq":1,"at":base_at,"type":"failed","sessionID":sid_wait,"error":"old wait fail","outputTail":["err tail"]}),
            json!({"v":1,"boot":1,"seq":2,"at":base_at + 100,"type":"waiting","sessionID":sid_wait,"waitingKind":"permission","action":"run cargo test"}),
            json!({"v":1,"boot":1,"seq":3,"at":base_at,"type":"failed","sessionID":sid_tool,"error":"old tool fail"}),
            json!({"v":1,"boot":1,"seq":4,"at":base_at + 100,"type":"tool_after","sessionID":sid_tool,"tool":"bash","status":"completed","command":"echo ok"}),
        ];
        std::fs::write(
            &spool,
            lines
                .iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join("\n")
                + "\n",
        )
        .unwrap();

        let mut reg = MultiTailRegistry::default();
        let _ = ingest_opencode_spool_at(&spool, &journal, &mut reg);

        {
            let map = crate::opencode_meta_map().lock().unwrap();
            let mw = map.get(sid_wait).unwrap();
            assert_eq!(mw.failure_summary, None);
            assert_eq!(mw.sub_state, None);
            assert_eq!(mw.live_output_tail, None);
            let mt = map.get(sid_tool).unwrap();
            assert_eq!(mt.failure_summary, None);
            assert_eq!(mt.sub_state, None);
        }

        let proj_w = journal.cached_projection(sid_wait).unwrap().unwrap();
        assert_eq!(proj_w.lifecycle, "waiting_reported");
        let mut dto_w = crate::projection_to_dto(&proj_w);
        crate::apply_opencode_meta_to_receipt(&mut dto_w);
        assert_eq!(dto_w.failure_summary, None);
        assert_eq!(dto_w.sub_state, None);
        assert_eq!(dto_w.live_output_tail, None);

        // Direct enrich_opencode_meta_from_spool checks for session_error tail & failed -> waiting.
        let sid_dir = "ses_h6_direct_fail_wait";
        enrich_opencode_meta_from_spool(
            sid_dir,
            "session_error",
            &json!({"message": "boom", "outputTail": ["stray err tail"]}),
            "2026-12-16T10:00:00Z",
        );
        {
            let map = crate::opencode_meta_map().lock().unwrap();
            let m = map.get(sid_dir).unwrap();
            assert_eq!(m.live_output_tail, None);
            assert_eq!(m.sub_state.as_deref(), Some("failed"));
            assert_eq!(m.failure_summary.as_deref(), Some("boom"));
        }
        enrich_opencode_meta_from_spool(
            sid_dir,
            "waiting",
            &json!({"waitingKind": "question", "detail": "Proceed?"}),
            "2026-12-16T10:00:01Z",
        );
        {
            let map = crate::opencode_meta_map().lock().unwrap();
            let m = map.get(sid_dir).unwrap();
            assert_eq!(m.failure_summary, None);
            assert_eq!(m.sub_state, None);
            assert_eq!(m.live_output_tail, None);
        }
    }

    #[test]
    fn h6_out_of_order_late_failed_does_not_leak_onto_active_or_waiting() {
        let _meta_guard = crate::lock_opencode_meta_tests();
        let dir = TestDir::spool("h6-ooo-failed");
        let spool = dir.join("events.jsonl");
        let journal = Journal::open(&dir.join("journal.jsonl").to_string_lossy()).unwrap();
        let sid_act = "ses_h6_ooo_active";
        let sid_wait = "ses_h6_ooo_waiting";
        let base_at = 1_797_415_260_000i64;
        let lines = [
            json!({"v":1,"boot":1,"seq":1,"at":base_at + 500,"type":"prompt","sessionID":sid_act,"title":"Active"}),
            json!({"v":1,"boot":1,"seq":2,"at":base_at + 100,"type":"failed","sessionID":sid_act,"error":"late boom"}),
            json!({"v":1,"boot":1,"seq":3,"at":base_at + 500,"type":"waiting","sessionID":sid_wait,"waitingKind":"permission","action":"approve?"}),
            json!({"v":1,"boot":1,"seq":4,"at":base_at + 100,"type":"failed","sessionID":sid_wait,"error":"late wait boom"}),
        ];
        std::fs::write(
            &spool,
            lines
                .iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join("\n")
                + "\n",
        )
        .unwrap();

        let mut reg = MultiTailRegistry::default();
        let _ = ingest_opencode_spool_at(&spool, &journal, &mut reg);

        let (sums, _) = journal.cached_summaries_and_sources().unwrap();
        for (sid, expected_lc) in [(sid_act, "active"), (sid_wait, "waiting_reported")] {
            let proj = journal.cached_projection(sid).unwrap().unwrap();
            assert_eq!(proj.lifecycle, expected_lc);
            let mut dto = crate::projection_to_dto(&proj);
            crate::apply_opencode_meta_to_receipt(&mut dto);
            assert_eq!(dto.failure_summary, None, "{sid} receipt failure_summary");
            assert_eq!(dto.sub_state, None, "{sid} receipt sub_state");

            let mut sum = sums.iter().find(|s| s.session_id == sid).unwrap().clone();
            crate::apply_opencode_meta_to_summary(&mut sum);
            assert_eq!(sum.sub_state, None, "{sid} summary sub_state");
        }
    }

    #[test]
    fn git_timeout_backoff_scales_exponentially_and_resets_on_success() {
        let mut backoffs: HashMap<String, GitBackoffState> = HashMap::new();
        let t0 = std::time::Instant::now();
        let key = "c:/repo/huge";
        assert!(!should_skip_git_repo(&backoffs, key, t0));

        assert_eq!(
            record_git_failure(&mut backoffs, key, t0),
            std::time::Duration::from_secs(30)
        );
        assert!(should_skip_git_repo(
            &backoffs,
            key,
            t0 + std::time::Duration::from_secs(29)
        ));
        assert!(!should_skip_git_repo(
            &backoffs,
            key,
            t0 + std::time::Duration::from_secs(30)
        ));

        let t1 = t0 + std::time::Duration::from_secs(30);
        assert_eq!(
            record_git_failure(&mut backoffs, key, t1),
            std::time::Duration::from_secs(120)
        );
        assert!(should_skip_git_repo(
            &backoffs,
            key,
            t1 + std::time::Duration::from_secs(119)
        ));

        let t2 = t1 + std::time::Duration::from_secs(120);
        assert_eq!(
            record_git_failure(&mut backoffs, key, t2),
            std::time::Duration::from_secs(600)
        );
        assert_eq!(
            record_git_failure(&mut backoffs, key, t2),
            std::time::Duration::from_secs(600)
        );

        record_git_success(&mut backoffs, key);
        assert!(!should_skip_git_repo(&backoffs, key, t2));
    }

    #[test]
    fn normalize_model_label_parses_json_and_drops_malformed_json() {
        assert_eq!(
            normalize_model_label(r#"{"id":"hy4-flash-free","providerID":"opencode"}"#).as_deref(),
            Some("opencode/hy4-flash-free")
        );
        assert_eq!(
            normalize_model_label(r#"{"id":"hy4-flash-free"}"#).as_deref(),
            Some("hy4-flash-free")
        );
        assert_eq!(
            normalize_model_label(r#"{"id":"opencode/hy4-flash-free","providerID":"opencode"}"#)
                .as_deref(),
            Some("opencode/hy4-flash-free")
        );
        assert_eq!(normalize_model_label(r#"{"id":"hy4-flash-free","p"#), None);
        assert_eq!(
            normalize_model_label("anthropic/claude-sonnet-4").as_deref(),
            Some("anthropic/claude-sonnet-4")
        );
        assert_eq!(
            normalize_model_label("hy4-flash-free").as_deref(),
            Some("hy4-flash-free")
        );
        assert_eq!(normalize_model_label(""), None);
        assert_eq!(normalize_model_label("{}"), None);
        assert_eq!(
            normalize_model_value(&json!({"id": "hy4-flash-free", "providerID": "opencode"}))
                .as_deref(),
            Some("opencode/hy4-flash-free")
        );
    }

    #[test]
    fn extract_test_runner_matches_executable_tokens_and_rejects_shell_operators() {
        for rejected in [
            "echo npm test",
            "cat jest.config.js",
            "npm testing",
            "npm test ||true",
            "npm test | tee out",
            "git status",
            "npm test && echo ok",
            "npm test; true",
            "`npm test`",
            "$(npm test)",
            "npm test\necho ok",
            "npm test\recho ok",
            "npm test\n",
            "\rnpm test",
            "npx npx vitest",
            "npx cargo test",
            "",
            "   ",
        ] {
            assert_eq!(
                extract_test_runner(rejected),
                None,
                "must reject command: {rejected:?}"
            );
            let (verb, _) = format_opencode_tool_action("bash", Some(rejected), None, None, None);
            assert_ne!(
                verb, "Running tests",
                "activity label must not claim tests are running for {rejected:?}"
            );
        }

        let (verb, detail) =
            format_opencode_tool_action("bash", None, None, Some("npm test"), None);
        assert_eq!(verb, "Running");
        assert_eq!(detail.as_deref(), Some("npm test"));

        for (cmd, expected) in [
            ("npm test", "npm test"),
            ("npm run test", "npm test"),
            ("pnpm test", "pnpm test"),
            ("cargo test --locked", "cargo test"),
            ("npx vitest run", "vitest"),
            ("python -m pytest", "pytest"),
            ("python3 -m unittest", "unittest"),
            ("  \tnpm\t  test  --watch  ", "npm test"),
            ("NPM RUN TEST -- --run", "npm test"),
            ("py.test -q", "pytest"),
        ] {
            assert_eq!(
                extract_test_runner(cmd),
                Some(expected),
                "must accept command: {cmd:?}"
            );
        }
    }

    #[test]
    fn resolve_spool_activity_detail_preserves_query_and_drops_bare_tool_echo() {
        assert_eq!(
            resolve_spool_activity_detail(
                &json!({"tool": "websearch", "detail": "rust ReadDirectoryChangesW", "toolTitle": "websearch"}),
                "websearch",
                &["filePath", "command", "detail", "target", "toolTitle"],
            )
            .as_deref(),
            Some("rust ReadDirectoryChangesW")
        );
        assert_eq!(
            resolve_spool_activity_detail(
                &json!({"tool": "websearch", "toolTitle": "websearch"}),
                "websearch",
                &["filePath", "command", "detail", "target", "toolTitle"],
            ),
            None
        );
        assert_eq!(
            resolve_spool_activity_detail(
                &json!({"tool": "webfetch", "target": "https://example.com/docs"}),
                "webfetch",
                &["filePath", "command", "detail", "target", "toolTitle"],
            )
            .as_deref(),
            Some("https://example.com/docs")
        );
    }
}
