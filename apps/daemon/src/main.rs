mod adapters;
mod watcher;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(feature = "sqlite")]
use std::sync::Mutex as StdMutex2;
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_BROKEN_PIPE, ERROR_IO_PENDING,
    ERROR_PIPE_NOT_CONNECTED, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    MoveFileExW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, MOVEFILE_REPLACE_EXISTING,
    MOVEFILE_WRITE_THROUGH,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;
const MAX_LINE_BYTES: usize = 1024 * 1024;
const MAX_PIPE_INSTANCES: u32 = 16;
const MAX_PIPE_CLIENTS: usize = 16;
const MAX_REQUESTS_PER_CONNECTION: usize = 4096;
const PIPE_CONNECT_TIMEOUT_MS: u32 = 30_000;
const PIPE_READ_TIMEOUT_MS: u32 = 30_000;
const PIPE_WRITE_TIMEOUT_MS: u32 = 10_000;
static ACTIVE_PIPE_CLIENTS: AtomicUsize = AtomicUsize::new(0);
const UNKNOWN_ID: &str = "unknown";
const ERROR_PIPE_CONNECTED: u32 = 535;
const MAX_CHANGED_PATHS: usize = 200;
const MAX_EVENTS_FOR_PROJECTION: usize = 10000;
const PROJECTION_CACHE_CAP: usize = 64;
const DEFAULT_MAX_SQLITE_EVENTS: usize = 250_000;
const DEFAULT_RETENTION_DAYS: u64 = 90;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct EventSource {
    #[serde(default)]
    adapter_id: String,
    #[serde(default)]
    adapter_version: String,
    #[serde(default)]
    agent_version: Option<String>,
    #[serde(default)]
    source_kind: String,
    #[serde(default)]
    source_ref_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct EventEnvelope {
    #[serde(default)]
    event_id: String,
    #[serde(default)]
    schema_version: Option<Value>,
    #[serde(default)]
    source: EventSource,
    #[serde(default)]
    session_id: String,
    #[serde(default)]
    observed_at: String,
    #[serde(default)]
    source_at: Option<String>,
    #[serde(default)]
    provenance: String,
    #[serde(default)]
    event_type: String,
    #[serde(default)]
    payload: Value,
    #[serde(default)]
    payload_hash: String,
    #[serde(default)]
    redaction_state: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct GitDiffFileStat {
    path: String,
    added: i64,
    deleted: i64,
    binary: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    patch: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct GitDiffSnapshot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    branch: Option<String>,
    added: i64,
    deleted: i64,
    files_changed: usize,
    files: Vec<GitDiffFileStat>,
    #[serde(default)]
    truncated: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    computed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct OpenCodeActivityDto {
    label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    status: String,
    at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub(crate) struct OpenCodeTodoDto {
    pub content: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct OpenCodeSessionMeta {
    pub model_label: Option<String>,
    pub waiting_kind: Option<String>,
    pub waiting_detail: Option<String>,
    pub failure_summary: Option<String>,
    pub sub_state: Option<String>,
    pub parent_session_id: Option<String>,
    pub recent_activities: Vec<OpenCodeActivityDto>,
    pub latest_prompt: Option<String>,
    pub current_action_label: Option<String>,
    pub current_action_detail: Option<String>,
    pub live_output_tail: Option<Vec<String>>,
    pub todos: Option<Vec<OpenCodeTodoDto>>,
    pub context_tokens: Option<i64>,
    pub agent_says: Option<String>,
    pub turn_started_at: Option<String>,
    pub last_touched_ms: i64,
}

static OPENCODE_META: std::sync::OnceLock<Mutex<HashMap<String, OpenCodeSessionMeta>>> =
    std::sync::OnceLock::new();

pub(crate) fn opencode_meta_map() -> &'static Mutex<HashMap<String, OpenCodeSessionMeta>> {
    OPENCODE_META.get_or_init(|| Mutex::new(HashMap::new()))
}

#[cfg(test)]
pub(crate) fn lock_opencode_meta_tests() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::OnceLock<Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn redact_secrets_str(input: &str) -> String {
    if input.is_empty() {
        return String::new();
    }
    // Linear O(n) single-pass scanner: zero regex backtracking, safe against 10 MB adversarial payloads.
    let bytes = input.as_bytes();
    let n = bytes.len();
    let mut out = String::with_capacity(n.min(8192));
    let mut i = 0usize;

    let is_token_char = |b: u8| -> bool {
        b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'+' | b'/' | b'=')
    };
    let is_key_word_char = |b: u8| -> bool { b.is_ascii_alphanumeric() || b == b'_' };
    let contains_secret_kw = |kw: &[u8]| -> bool {
        let upper = String::from_utf8_lossy(kw).to_ascii_uppercase();
        upper.contains("KEY")
            || upper.contains("TOKEN")
            || upper.contains("SECRET")
            || upper.contains("PASSWORD")
            || upper == "PWD"
            || upper == "SIG"
            || upper == "SIGNATURE"
            || upper.contains("CREDENTIAL")
            || upper.contains("AUTH")
    };

    while i < n {
        let rem = &bytes[i..];

        // 0. PEM private-key blocks
        if rem.starts_with(b"-----BEGIN ") {
            let header_window = &rem[..rem.len().min(80)];
            if let Some(rel) = header_window
                .windows(b"PRIVATE KEY-----".len())
                .position(|w| w == b"PRIVATE KEY-----")
            {
                let after_header = &rem[rel + b"PRIVATE KEY-----".len()..];
                let block_end = after_header
                    .windows(b"-----END ".len())
                    .position(|w| w == b"-----END ")
                    .and_then(|end_start| {
                        let search_from =
                            end_start + 9.min(after_header.len().saturating_sub(end_start));
                        after_header
                            .get(search_from..)
                            .and_then(|rest| rest.windows(5).position(|w| w == b"-----"))
                            .map(|tail| rel + b"PRIVATE KEY-----".len() + search_from + tail + 5)
                    })
                    .unwrap_or(rem.len());
                out.push_str("[REDACTED_PRIVATE_KEY]");
                i += block_end;
                continue;
            }
        }

        // 0b. JWT tokens (three dot-separated base64url segments)
        let token_boundary = i == 0 || !is_token_char(bytes[i - 1]);
        if token_boundary && rem.starts_with(b"eyJ") {
            let mut end = 0usize;
            while end < rem.len() && end < 4096 && is_token_char(rem[end]) {
                end += 1;
            }
            let candidate = &rem[..end];
            let dots = candidate.iter().filter(|&&b| b == b'.').count();
            if dots >= 2 && end >= 24 {
                out.push_str("[REDACTED]");
                i += end;
                continue;
            }
        }

        // 1. Authorization Bearer / Basic scheme
        let auth_prefix_len = if rem.len() >= 7 && rem[..7].eq_ignore_ascii_case(b"bearer ") {
            Some(7)
        } else if rem.len() >= 6 && rem[..6].eq_ignore_ascii_case(b"basic ") {
            Some(6)
        } else {
            None
        };
        if let Some(plen) = auth_prefix_len {
            let boundary_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            if boundary_ok && i + plen < n && is_token_char(bytes[i + plen]) {
                out.push_str(&String::from_utf8_lossy(&bytes[i..i + plen]));
                out.push_str("[REDACTED]");
                i += plen;
                while i < n && is_token_char(bytes[i]) {
                    i += 1;
                }
                continue;
            }
        }

        // 2. Embedded credentials in URLs: https://user:pass@host
        if rem.starts_with(b"https://")
            || rem.starts_with(b"http://")
            || rem.starts_with(b"postgresql://")
            || rem.starts_with(b"postgres://")
            || rem.starts_with(b"mysql://")
            || rem.starts_with(b"redis://")
        {
            let scheme_end = bytes[i..]
                .iter()
                .position(|&b| b == b':')
                .map(|p| i + p + 3)
                .unwrap_or(i);
            let mut j = scheme_end;
            let mut colon_pos = None;
            let mut at_pos = None;
            while j < n
                && j - scheme_end < 256
                && !bytes[j].is_ascii_whitespace()
                && !matches!(bytes[j], b'/' | b'?' | b'#' | b'"' | b'\'' | b')' | b']')
            {
                if bytes[j] == b':' && colon_pos.is_none() {
                    colon_pos = Some(j);
                } else if bytes[j] == b'@' {
                    at_pos = Some(j);
                    break;
                }
                j += 1;
            }
            if let (Some(_), Some(at)) = (colon_pos, at_pos) {
                out.push_str(&String::from_utf8_lossy(&bytes[i..scheme_end]));
                out.push_str("[REDACTED]");
                i = at;
                continue;
            }
        }

        // 3. Known provider key prefixes (boundary checked)
        let prefix_boundary =
            i == 0 || !is_token_char(bytes[i - 1]) || bytes[i - 1] == b'=' || bytes[i - 1] == b':';
        if prefix_boundary {
            let known_prefixes: &[&[u8]] = &[
                b"sk-ant-",
                b"sk-proj-",
                b"sk_live_",
                b"sk_test_",
                b"rk_live_",
                b"rk_test_",
                b"sk-",
                b"ghp_",
                b"gho_",
                b"ghu_",
                b"ghs_",
                b"ghr_",
                b"github_pat_",
                b"glpat-",
                b"xoxb-",
                b"xoxp-",
                b"xoxa-",
                b"AKIA",
                b"AIza",
                b"npm_",
            ];
            let mut matched_len = None;
            for kp in known_prefixes {
                if rem.starts_with(kp) {
                    let mut end = kp.len();
                    while end < rem.len() && end < 256 && is_token_char(rem[end]) {
                        end += 1;
                    }
                    if end >= kp.len() + 8 {
                        matched_len = Some(end);
                    }
                    break;
                }
            }
            if let Some(mlen) = matched_len {
                out.push_str("[REDACTED]");
                i += mlen;
                continue;
            }
        }

        // 4. Env / key=value assignments: MY_API_KEY=xyz or token: "xyz"
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let key_start = i;
            let mut k = i;
            while k < n && k - key_start < 64 && is_key_word_char(bytes[k]) {
                k += 1;
            }
            let kw = &bytes[key_start..k];
            if kw.len() >= 3 && contains_secret_kw(kw) {
                let mut eq = k;
                while eq < n && eq - k < 3 && bytes[eq] == b' ' {
                    eq += 1;
                }
                if eq < n && (bytes[eq] == b'=' || bytes[eq] == b':') {
                    let mut val_start = eq + 1;
                    while val_start < n && val_start - eq < 4 && bytes[val_start] == b' ' {
                        val_start += 1;
                    }
                    let quote = if val_start < n
                        && (bytes[val_start] == b'"' || bytes[val_start] == b'\'')
                    {
                        let q = bytes[val_start];
                        val_start += 1;
                        Some(q)
                    } else {
                        None
                    };
                    if quote.is_none() && val_start < n {
                        let vrem = &bytes[val_start..];
                        if vrem.len() >= 7 && vrem[..7].eq_ignore_ascii_case(b"bearer ") {
                            val_start += 7;
                            while val_start < n && bytes[val_start] == b' ' {
                                val_start += 1;
                            }
                        } else if vrem.len() >= 6 && vrem[..6].eq_ignore_ascii_case(b"basic ") {
                            val_start += 6;
                            while val_start < n && bytes[val_start] == b' ' {
                                val_start += 1;
                            }
                        }
                    }
                    let mut val_end = val_start;
                    while val_end < n && val_end - val_start < 512 {
                        let ch = bytes[val_end];
                        if let Some(q) = quote {
                            if ch == q {
                                break;
                            }
                        } else if ch.is_ascii_whitespace()
                            || matches!(ch, b',' | b';' | b'&' | b')' | b']' | b'}')
                        {
                            break;
                        }
                        val_end += 1;
                    }
                    while val_end > val_start && !input.is_char_boundary(val_end) {
                        val_end -= 1;
                    }
                    if val_end > val_start {
                        out.push_str(&String::from_utf8_lossy(&bytes[key_start..val_start]));
                        out.push_str("[REDACTED]");
                        if let Some(q) = quote {
                            if val_end < n && bytes[val_end] == q {
                                out.push(q as char);
                                i = val_end + 1;
                            } else {
                                i = val_end;
                            }
                        } else {
                            i = val_end;
                        }
                        continue;
                    }
                }
            }
            // Copy scanned identifier cleanly so we stay O(n)
            if k > i {
                let ch_slice = std::str::from_utf8(&bytes[i..k]).unwrap_or("");
                if !ch_slice.is_empty() {
                    out.push_str(ch_slice);
                    i = k;
                    continue;
                }
            }
        }

        // Advance one UTF-8 char
        let ch = input[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn apply_opencode_meta_to_summary_from(s: &mut SessionSummaryDto, m: &OpenCodeSessionMeta) {
    let is_finished = s.lifecycle == "finished_reported";
    if m.model_label.is_some() {
        s.model_label = m.model_label.clone();
    }
    if m.waiting_kind.is_some() {
        s.waiting_kind = m.waiting_kind.clone();
    }
    if m.waiting_detail.is_some() {
        s.waiting_detail = m.waiting_detail.clone();
    }
    if !is_finished {
        if let Some(ss) = m
            .sub_state
            .as_deref()
            .filter(|ss| matches!(*ss, "retrying" | "compacting"))
        {
            s.sub_state = Some(ss.to_string());
        }
    }
    if m.parent_session_id.is_some() {
        s.parent_session_id = m.parent_session_id.clone();
    }
    if m.latest_prompt.is_some() {
        s.latest_prompt = m.latest_prompt.clone();
    }
    if !is_finished {
        if m.current_action_label.is_some() {
            s.current_action_label = m.current_action_label.clone();
        }
        if m.current_action_detail.is_some() {
            s.current_action_detail = m.current_action_detail.clone();
        }
    }
    if m.turn_started_at.is_some() {
        s.turn_started_at = m.turn_started_at.clone();
    }
    if m.context_tokens.is_some() {
        s.context_tokens = m.context_tokens;
    }
    if let Some(todos) = &m.todos {
        if !todos.is_empty() {
            let done = todos.iter().filter(|t| t.status == "completed").count();
            s.todo_done = Some(done);
            s.todo_total = Some(todos.len());
        } else {
            s.todo_done = None;
            s.todo_total = None;
        }
    }
}

fn apply_opencode_meta_to_summary(s: &mut SessionSummaryDto) {
    if let Ok(map) = opencode_meta_map().lock() {
        if let Some(m) = map.get(&s.session_id) {
            apply_opencode_meta_to_summary_from(s, m);
        }
    }
}

fn apply_opencode_meta_to_receipt_from(d: &mut ReceiptDto, m: &OpenCodeSessionMeta) {
    let is_finished = d.lifecycle == "finished_reported";
    if m.model_label.is_some() {
        d.model_label = m.model_label.clone();
    }
    if m.waiting_kind.is_some() {
        d.waiting_kind = m.waiting_kind.clone();
    }
    if m.waiting_detail.is_some() {
        d.waiting_detail = m.waiting_detail.clone();
    }
    if !is_finished {
        if let Some(ss) = m
            .sub_state
            .as_deref()
            .filter(|ss| matches!(*ss, "retrying" | "compacting"))
        {
            d.sub_state = Some(ss.to_string());
        }
    }
    if m.parent_session_id.is_some() {
        d.parent_session_id = m.parent_session_id.clone();
    }
    if m.latest_prompt.is_some() {
        d.latest_prompt = m.latest_prompt.clone();
    }
    if !is_finished {
        if m.current_action_label.is_some() {
            d.current_action_label = m.current_action_label.clone();
        }
        if m.current_action_detail.is_some() {
            d.current_action_detail = m.current_action_detail.clone();
        }
        if m.live_output_tail.is_some() {
            d.live_output_tail = m.live_output_tail.clone();
        }
    }
    if m.todos.is_some() {
        d.todos = m.todos.clone();
    }
    if m.context_tokens.is_some() {
        d.context_tokens = m.context_tokens;
    }
    if m.agent_says.is_some() {
        d.agent_says = m.agent_says.clone();
    }
    if m.turn_started_at.is_some() {
        d.turn_started_at = m.turn_started_at.clone();
    }
    if !m.recent_activities.is_empty() {
        d.recent_activities = Some(m.recent_activities.clone());
    }
}

fn apply_opencode_meta_to_receipt(d: &mut ReceiptDto) {
    if let Ok(map) = opencode_meta_map().lock() {
        if let Some(m) = map.get(&d.session_id) {
            apply_opencode_meta_to_receipt_from(d, m);
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SessionSummaryDto {
    session_id: String,
    lifecycle: String,
    lifecycle_certainty: String,
    title: Option<String>,
    workspace_label_hash: Option<String>,
    started_at: Option<String>,
    last_observed_at: Option<String>,
    finished_at: Option<String>,
    health: String,
    association_confidence: String,
    source_adapter_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    git_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    diff_added: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    diff_deleted: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    diff_files: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    waiting_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    waiting_detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sub_state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parent_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    latest_prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    current_action_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    current_action_detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    todo_done: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    todo_total: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    context_tokens: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    turn_started_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ReceiptCheckDto {
    check_id: String,
    runner: Option<String>,
    status: String,
    status_label: String,
    freshness: String,
    freshness_label: String,
    source_at: Option<String>,
    passed: Option<i64>,
    failed: Option<i64>,
    skipped: Option<i64>,
    asserted: bool,
    rule_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ReceiptDto {
    session_id: String,
    revision: i64,
    lifecycle: String,
    lifecycle_certainty: String,
    workspace_label_hash: Option<String>,
    changed_paths: Vec<String>,
    checks: Vec<ReceiptCheckDto>,
    unknowns: Vec<String>,
    last_observed_at: Option<String>,
    health: String,
    rules_applied: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    git_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    diff_stat: Option<GitDiffSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    waiting_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    waiting_detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failure_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sub_state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parent_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recent_activities: Option<Vec<OpenCodeActivityDto>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    latest_prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    current_action_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    current_action_detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    live_output_tail: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    todos: Option<Vec<OpenCodeTodoDto>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    context_tokens: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent_says: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    turn_started_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SourceDto {
    source_id: String,
    adapter_id: String,
    adapter_version: String,
    agent_version: Option<String>,
    source_kind: String,
    source_ref_hash: String,
    health: String,
    last_observed_at: Option<String>,
    capabilities: Option<Value>,
}

#[derive(Debug, Clone, Serialize)]
struct AppStatusDto {
    version: i64,
    ready: bool,
    source_count: i64,
    session_count: i64,
    last_observed_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct AdapterHealthDto {
    adapter_id: String,
    adapter_version: Option<String>,
    health: String,
    last_observed_at: Option<String>,
    source_ref_hash: Option<String>,
    capabilities: AdapterCapabilities,
    last_ingest: Option<Value>,
}

#[derive(Debug, Clone, Serialize)]
struct AdapterCapabilities {
    discovery: bool,
    session_identity: bool,
    workspace_association: bool,
    lifecycle: bool,
    file_changes: bool,
    check_evidence: bool,
    permission_wait: bool,
}

#[derive(Debug, Clone, Serialize)]
struct IngestStats {
    files_discovered: usize,
    files_processed: usize,
    files_capped: usize,
    events_parsed: usize,
    events_inserted: usize,
    events_duplicates: usize,
    sessions_seen: usize,
    errors: usize,
    error_messages: Vec<String>,
    truncated: bool,
    started_at: String,
    finished_at: String,
    duration_ms: i64,
}

fn canonical_json(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string()),
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(canonical_json).collect();
            format!("[{}]", parts.join(","))
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .iter()
                .map(|k| {
                    format!(
                        "{}:{}",
                        serde_json::to_string(k).unwrap_or_default(),
                        canonical_json(&map[*k])
                    )
                })
                .collect();
            format!("{{{}}}", parts.join(","))
        }
    }
}

fn sha256_hex(text: &str) -> String {
    let mut h = Sha256::new();
    h.update(text.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn payload_hash(payload: &Value) -> String {
    sha256_hex(&canonical_json(payload))
}

fn verify_payload_hash(ev: &EventEnvelope) -> bool {
    payload_hash(&ev.payload) == ev.payload_hash
}

pub(crate) fn sanitize_payload(value: &Value) -> (Value, bool) {
    const SENSITIVE: [&str; 5] = ["prompt", "response", "content", "command", "output"];
    fn walk(v: &Value, redacted: &mut bool) -> Value {
        match v {
            Value::Array(items) => Value::Array(items.iter().map(|i| walk(i, redacted)).collect()),
            Value::Object(map) => {
                let mut out = serde_json::Map::new();
                for (k, item) in map {
                    if SENSITIVE.contains(&k.to_lowercase().as_str()) {
                        *redacted = true;
                        continue;
                    }
                    out.insert(k.clone(), walk(item, redacted));
                }
                Value::Object(out)
            }
            Value::String(s) => {
                let cleaned = redact_secrets_str(s);
                if cleaned != *s {
                    *redacted = true;
                }
                Value::String(cleaned)
            }
            other => other.clone(),
        }
    }
    let mut redacted = false;
    let cleaned = walk(value, &mut redacted);
    (cleaned, redacted)
}

fn sanitize_envelope(ev: &EventEnvelope) -> EventEnvelope {
    let (cleaned, redacted) = sanitize_payload(&ev.payload);
    if redacted {
        let mut out = ev.clone();
        out.payload_hash = payload_hash(&cleaned);
        out.payload = cleaned;
        out.redaction_state = "redacted".to_string();
        out
    } else {
        ev.clone()
    }
}

fn source_id_for(source: &EventSource) -> String {
    format!(
        "src_{}",
        sha256_hex(&format!(
            "{}\u{1f}{}\u{1f}{}",
            source.adapter_id, source.source_kind, source.source_ref_hash
        ))
    )
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let yy = if m <= 2 { y - 1 } else { y };
    let era = if yy >= 0 { yy } else { yy - 399 } / 400;
    let yoe = yy - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

fn parse_time_ms(value: &str) -> Option<i64> {
    let s = value.trim();
    if s.is_empty() {
        return None;
    }
    let b = s.as_bytes();
    if b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let num =
        |from: usize, to: usize, s: &str| -> Option<i64> { s.get(from..to)?.parse::<i64>().ok() };
    let year = num(0, 4, s)?;
    let month = num(5, 7, s)?;
    let day = num(8, 10, s)?;
    if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return None;
    }
    let mut idx = 10usize;
    let (mut hh, mut mm, mut ss, mut frac_ms) = (0i64, 0i64, 0i64, 0i64);
    if idx < b.len() {
        if b[idx] != b'T' && b[idx] != b't' && b[idx] != b' ' {
            return None;
        }
        idx += 1;
        if idx + 5 > b.len() {
            return None;
        }
        hh = num(idx, idx + 2, s)?;
        if b[idx + 2] != b':' {
            return None;
        }
        mm = num(idx + 3, idx + 5, s)?;
        idx += 5;
        if idx < b.len() && b[idx] == b':' {
            if idx + 3 > b.len() {
                return None;
            }
            ss = num(idx + 1, idx + 3, s)?;
            idx += 3;
        }
        if idx < b.len() && b[idx] == b'.' {
            let start = idx + 1;
            let mut end = start;
            while end < b.len() && b[end].is_ascii_digit() {
                end += 1;
            }
            if end == start {
                return None;
            }
            let frac = &s[start..end];
            let mut padded = frac.to_string();
            while padded.len() < 3 {
                padded.push('0');
            }
            frac_ms = padded[..3].parse::<i64>().ok()?;
            idx = end;
        }
    }
    if hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    let mut offset_ms: i64 = 0;
    if idx < b.len() {
        match b[idx] {
            b'Z' | b'z' => {
                idx += 1;
            }
            b'+' | b'-' => {
                let sign: i64 = if b[idx] == b'-' { -1 } else { 1 };
                let rest = &s[idx + 1..];
                if !rest.is_ascii() {
                    return None;
                }
                let (oh, om) = if rest.len() >= 5 && rest.as_bytes().get(2) == Some(&b':') {
                    (
                        rest[..2].parse::<i64>().ok()?,
                        rest[3..5].parse::<i64>().ok()?,
                    )
                } else if rest.len() >= 4 {
                    (
                        rest[..2].parse::<i64>().ok()?,
                        rest[2..4].parse::<i64>().ok()?,
                    )
                } else if rest.len() >= 2 {
                    (rest[..2].parse::<i64>().ok()?, 0i64)
                } else {
                    return None;
                };
                if oh > 23 || om > 59 {
                    return None;
                }
                offset_ms = sign * (oh * 3600 + om * 60) * 1000;
                idx = b.len();
            }
            _ => return None,
        }
    }
    if idx != b.len() {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some(days * 86_400_000 + ((hh * 3600 + mm * 60 + ss) * 1000) + frac_ms - offset_ms)
}

fn non_empty_string(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

fn non_empty_str(s: &str) -> Option<String> {
    if !s.is_empty() {
        Some(s.to_string())
    } else {
        None
    }
}

const ADAPTER_HEALTH_VALUES: &[&str] = &[
    "healthy",
    "partial",
    "degraded",
    "unsupported_version",
    "permission_denied",
    "unavailable",
    "disabled",
];

fn to_adapter_health(v: &str) -> String {
    if ADAPTER_HEALTH_VALUES.contains(&v) {
        v.to_string()
    } else {
        "unavailable".to_string()
    }
}

fn evidence_label(code: &str) -> String {
    match code {
        "observed_pass" => "Observed pass",
        "observed_failure" => "Observed failure",
        "stale" => "Stale",
        "no_check_observed" => "No check observed",
        "unclear" => "Unclear",
        "not_evaluated" => "Not evaluated",
        _ => "Unclear",
    }
    .to_string()
}

fn freshness_label(code: &str) -> String {
    match code {
        "current" => "Current relative to observed changes",
        "stale" => "Stale",
        "unknown" => "Unknown",
        _ => "Unknown",
    }
    .to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct ProjectedCheck {
    check_id: String,
    runner: Option<String>,
    status: String,
    freshness: String,
    source_at: Option<String>,
    passed: Option<i64>,
    failed: Option<i64>,
    skipped: Option<i64>,
    asserted: bool,
    rule_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct ReceiptProjection {
    session_id: String,
    revision: i64,
    lifecycle: String,
    lifecycle_certainty: String,
    workspace_label_hash: Option<String>,
    changed_paths: Vec<String>,
    checks: Vec<ProjectedCheck>,
    unknowns: Vec<String>,
    last_observed_at: Option<String>,
    health: String,
    rules_applied: Vec<String>,
    #[serde(default)]
    sub_state: Option<String>,
    #[serde(default)]
    failure_summary: Option<String>,
    #[serde(default)]
    waiting_kind: Option<String>,
    #[serde(default)]
    waiting_detail: Option<String>,
}

fn derive_persisted_hints(
    sorted: &[EventEnvelope],
) -> (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    let latest_lc = sorted.iter().rev().find(|e| {
        matches!(
            e.event_type.as_str(),
            "session.started"
                | "session.activity_observed"
                | "session.waiting_reported"
                | "session.finished_reported"
        )
    });
    let Some(ev) = latest_lc else {
        return (None, None, None, None);
    };
    let Some(p) = payload_obj(ev) else {
        return (None, None, None, None);
    };
    match ev.event_type.as_str() {
        "session.finished_reported" => {
            if p.get("failed").and_then(Value::as_bool) == Some(true) {
                let err = p
                    .get("error")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(redact_secrets_str);
                (Some("failed".to_string()), err, None, None)
            } else if p.get("outcome").and_then(Value::as_str) == Some("interrupted") {
                (Some("interrupted".to_string()), None, None, None)
            } else {
                (None, None, None, None)
            }
        }
        "session.waiting_reported" => {
            let wk = p
                .get("kind")
                .or_else(|| p.get("waiting_kind"))
                .and_then(Value::as_str)
                .map(|s| s.to_string())
                .or_else(|| Some("permission".to_string()));
            let wd = p
                .get("action")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(redact_secrets_str);
            (None, None, wk, wd)
        }
        _ => (None, None, None, None),
    }
}

fn payload_obj(ev: &EventEnvelope) -> Option<&serde_json::Map<String, Value>> {
    ev.payload.as_object()
}

fn valid_count(v: Option<&Value>) -> (Option<i64>, bool) {
    match v {
        None => (None, false),
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                if i >= 0 {
                    return (Some(i), false);
                }
            }
            if let Some(u) = n.as_u64() {
                if u <= i64::MAX as u64 {
                    return (Some(u as i64), false);
                }
            }
            if let Some(f) = n.as_f64() {
                if f.is_finite() && f.fract() == 0.0 && f >= 0.0 && f <= i64::MAX as f64 {
                    return (Some(f as i64), false);
                }
            }
            (None, true)
        }
        Some(_) => (None, true),
    }
}

fn build_projected_checks(
    check_events: &[EventEnvelope],
    change_stamps: &[(String, Option<i64>)],
) -> (Vec<ProjectedCheck>, bool) {
    let mut checks = Vec::new();
    let mut malformed_seen = false;
    for event in check_events {
        let empty_map = serde_json::Map::new();
        let payload: &serde_json::Map<String, Value> = payload_obj(event).unwrap_or(&empty_map);
        let mut malformed = false;

        let mut runner: Option<String> = None;
        if let Some(raw) = payload.get("runner") {
            match non_empty_string(Some(raw)) {
                Some(v) => runner = Some(v),
                None => malformed = true,
            }
        }
        let (passed, p_mal) = valid_count(payload.get("passed"));
        let (failed, f_mal) = valid_count(payload.get("failed"));
        let (skipped, s_mal) = valid_count(payload.get("skipped"));
        if p_mal || f_mal || s_mal {
            malformed = true;
        }
        if let Some(raw) = payload.get("exit_code") {
            if !raw.is_null() {
                let ok_int = raw.as_i64().is_some()
                    || raw
                        .as_f64()
                        .map(|f| f.is_finite() && f.fract() == 0.0)
                        .unwrap_or(false);
                if !ok_int {
                    malformed = true;
                }
            }
        }
        if let Some(raw) = payload.get("truncated") {
            match raw {
                Value::Bool(true) => malformed = true,
                Value::Bool(false) => {}
                _ => malformed = true,
            }
        }
        let exit_code_val = payload.get("exit_code").and_then(|v| v.as_i64());
        if !malformed
            && payload.get("result") == Some(&Value::String("passed".to_string()))
            && failed.map(|f| f > 0).unwrap_or(false)
        {
            malformed = true;
        }
        if !malformed
            && payload.get("result") == Some(&Value::String("failed".to_string()))
            && failed == Some(0)
            && exit_code_val == Some(0)
        {
            malformed = true;
        }
        let result_raw = payload.get("result");
        let base_status: &str =
            if !malformed && result_raw == Some(&Value::String("passed".to_string())) {
                "observed_pass"
            } else if !malformed && result_raw == Some(&Value::String("failed".to_string())) {
                "observed_failure"
            } else {
                malformed = true;
                "unclear"
            };
        if malformed {
            malformed_seen = true;
        }
        let source_at_string: Option<String> = event.source_at.clone().filter(|s| !s.is_empty());
        let source_ms = event.source_at.as_deref().and_then(parse_time_ms);
        let freshness: &str = match source_ms {
            None => "unknown",
            Some(ms) => {
                let stale = change_stamps.iter().any(|(sid, oms)| {
                    sid == &event.session_id && oms.map(|o| o > ms).unwrap_or(false)
                });
                if stale {
                    "stale"
                } else {
                    "current"
                }
            }
        };
        let status: &str = if base_status == "unclear" {
            "unclear"
        } else if freshness == "stale" {
            "stale"
        } else {
            base_status
        };
        checks.push(ProjectedCheck {
            check_id: event.event_id.clone(),
            runner,
            status: status.to_string(),
            freshness: freshness.to_string(),
            source_at: source_at_string,
            passed,
            failed,
            skipped,
            asserted: event.provenance == "A",
            rule_ids: vec!["RULE-CHECK-1".to_string(), "RULE-FRESH-1".to_string()],
        });
    }
    (checks, malformed_seen)
}

fn project_receipt(
    events: &[EventEnvelope],
    revision: i64,
    truncated: Option<(i64, i64)>,
) -> ReceiptProjection {
    let session_id = events
        .first()
        .map(|e| e.session_id.clone())
        .unwrap_or_default();
    let mut lifecycle = "unknown".to_string();
    let mut lifecycle_certainty = "unknown".to_string();
    let mut workspace_label_hash: Option<String> = None;
    let mut last_observed_at: Option<String> = None;
    let mut changed_paths: Vec<String> = Vec::new();
    let mut changed_set: HashSet<String> = HashSet::new();
    let mut changed_truncated = false;
    let mut malformed_change_paths = false;
    let mut change_stamps: Vec<(String, Option<i64>)> = Vec::new();
    let mut check_events: Vec<EventEnvelope> = Vec::new();
    let mut health_seen = false;
    let mut latest_health: Option<String> = None;
    let mut latest_health_malformed = false;
    let mut unsupported: Vec<(String, i64, Option<String>)> = Vec::new();
    let note_unsupported = |groups: &mut Vec<(String, i64, Option<String>)>,
                            source_type: String,
                            reason: Option<String>| {
        if let Some(g) = groups.iter_mut().find(|g| g.0 == source_type) {
            g.1 += 1;
            if g.2.is_none() && reason.is_some() {
                g.2 = reason;
            }
        } else {
            groups.push((source_type, 1, reason));
        }
    };

    for event in events {
        let empty_map = serde_json::Map::new();
        let payload: &serde_json::Map<String, Value> = payload_obj(event).unwrap_or(&empty_map);
        if let Some(oa) = non_empty_str(&event.observed_at) {
            last_observed_at = Some(oa);
        }
        match event.event_type.as_str() {
            "session.started" => {
                lifecycle = "active".to_string();
                lifecycle_certainty = "explicit".to_string();
                if let Some(h) = non_empty_string(payload.get("workspace_label_hash")) {
                    workspace_label_hash = Some(h);
                }
            }
            "session.activity_observed" => {
                lifecycle = "active".to_string();
                lifecycle_certainty = "inferred".to_string();
            }
            "session.waiting_reported" => {
                lifecycle = "waiting_reported".to_string();
                lifecycle_certainty = if event.provenance == "I" {
                    "inferred".to_string()
                } else {
                    "explicit".to_string()
                };
            }
            "session.finished_reported" => {
                lifecycle = "finished_reported".to_string();
                lifecycle_certainty = "explicit".to_string();
            }
            "workspace.association_observed" => {
                if let Some(h) = non_empty_string(payload.get("workspace_label_hash")) {
                    workspace_label_hash = Some(h);
                }
            }
            "workspace.change_observed" => {
                if event.source.adapter_id == "workspace_git"
                    && event.source.source_kind == "git_status"
                {
                    continue;
                }
                if event.source.adapter_id == "workspace_git"
                    && event.source.source_kind == "git_delta"
                {
                    // Keep Git deltas out of changed_paths; only apply their freshness
                    // timestamp when a delta path matches earlier non-Git session evidence.
                    let matches_prior = match payload.get("paths") {
                        Some(Value::Array(paths)) => paths.iter().any(|entry| {
                            entry
                                .as_str()
                                .filter(|s| !s.is_empty())
                                .is_some_and(|p| changed_set.contains(p))
                        }),
                        Some(_) => {
                            malformed_change_paths = true;
                            false
                        }
                        None => false,
                    };
                    if matches_prior {
                        change_stamps
                            .push((event.session_id.clone(), parse_time_ms(&event.observed_at)));
                    }
                    continue;
                }
                change_stamps.push((event.session_id.clone(), parse_time_ms(&event.observed_at)));
                match payload.get("paths") {
                    Some(Value::Array(paths)) => {
                        for entry in paths {
                            let p = match entry.as_str() {
                                Some(s) if !s.is_empty() => s.to_string(),
                                _ => continue,
                            };
                            if changed_set.contains(&p) {
                                continue;
                            }
                            if changed_paths.len() >= MAX_CHANGED_PATHS {
                                changed_truncated = true;
                                continue;
                            }
                            changed_set.insert(p.clone());
                            changed_paths.push(p);
                        }
                    }
                    Some(_) => malformed_change_paths = true,
                    None => {}
                }
            }
            "source.health_changed" => {
                health_seen = true;
                match payload.get("health").and_then(Value::as_str) {
                    Some(h) if ADAPTER_HEALTH_VALUES.contains(&h) => {
                        latest_health = Some(h.to_string());
                        latest_health_malformed = false;
                    }
                    _ => {
                        latest_health = None;
                        latest_health_malformed = true;
                    }
                }
            }
            "check.result_reported" => check_events.push(event.clone()),
            "observation.unsupported_event" => {
                let st = non_empty_string(payload.get("source_type"))
                    .unwrap_or_else(|| "unknown".to_string());
                let reason = non_empty_string(payload.get("reason"));
                note_unsupported(&mut unsupported, st, reason);
            }
            "source.discovered"
            | "git.commit_observed"
            | "observation.gap_detected"
            | "receipt.revision_created"
            | "user.handoff_edited"
            | "user.receipt_exported" => {}
            other => {
                let st = if !other.is_empty() {
                    other.to_string()
                } else {
                    "unknown".to_string()
                };
                note_unsupported(&mut unsupported, st, None);
            }
        }
    }

    let (checks, malformed_check_seen) = build_projected_checks(&check_events, &change_stamps);
    let health = if health_seen && !latest_health_malformed {
        latest_health
            .clone()
            .unwrap_or_else(|| "unavailable".to_string())
    } else {
        "unavailable".to_string()
    };

    let mut unknowns: Vec<String> = Vec::new();
    for (source_type, count, reason) in &unsupported {
        let suffix = match reason {
            Some(r) => format!(" - {r}"),
            None => String::new(),
        };
        unknowns.push(format!(
            "Unsupported event ({source_type}): observed {count} time(s){suffix}"
        ));
    }
    if workspace_label_hash.is_none() {
        unknowns.push("Workspace association not observed.".to_string());
    }
    if !health_seen {
        unknowns.push("Adapter health not observed; reported as unavailable.".to_string());
    } else if latest_health_malformed {
        unknowns.push(
            "Latest adapter health event was malformed; reported as unavailable.".to_string(),
        );
    } else if health != "healthy" {
        unknowns.push(format!("Adapter health is {health}."));
    }
    if check_events.is_empty() {
        unknowns.push("No check observed in the observed events.".to_string());
    }
    if malformed_check_seen {
        unknowns.push(
            "One or more check results were malformed or truncated and marked unclear.".to_string(),
        );
    }
    if malformed_change_paths {
        unknowns.push(
            "One or more workspace change events had malformed paths and were ignored.".to_string(),
        );
    }
    if changed_truncated {
        unknowns.push(format!(
            "Changed paths truncated at {MAX_CHANGED_PATHS} entries."
        ));
    }
    let truncation_surfaced = truncated
        .map(|(total, evaluated)| total > evaluated)
        .unwrap_or(false);
    if truncation_surfaced {
        let (total, evaluated) = truncated.unwrap();
        let message = format!("Evidence truncated: this receipt covers the latest {evaluated} of {total} events; earlier events were not evaluated.");
        if !unknowns.contains(&message) {
            unknowns.push(message);
        }
    }
    let mut rules_applied: Vec<String> = if !check_events.is_empty() {
        vec!["RULE-CHECK-1".to_string(), "RULE-FRESH-1".to_string()]
    } else {
        Vec::new()
    };
    if truncation_surfaced {
        rules_applied.push("RULE-TRUNC-1".to_string());
    }

    let (sub_state, failure_summary, waiting_kind, waiting_detail) = derive_persisted_hints(events);
    ReceiptProjection {
        session_id,
        revision,
        lifecycle,
        lifecycle_certainty,
        workspace_label_hash,
        changed_paths,
        checks,
        unknowns,
        last_observed_at,
        health,
        rules_applied,
        sub_state,
        failure_summary,
        waiting_kind,
        waiting_detail,
    }
}

fn projection_to_dto(p: &ReceiptProjection) -> ReceiptDto {
    ReceiptDto {
        session_id: p.session_id.clone(),
        revision: p.revision,
        lifecycle: p.lifecycle.clone(),
        lifecycle_certainty: p.lifecycle_certainty.clone(),
        workspace_label_hash: p.workspace_label_hash.clone(),
        changed_paths: p.changed_paths.clone(),
        checks: p
            .checks
            .iter()
            .map(|c| ReceiptCheckDto {
                check_id: c.check_id.clone(),
                runner: c.runner.clone(),
                status: c.status.clone(),
                status_label: evidence_label(&c.status),
                freshness: c.freshness.clone(),
                freshness_label: freshness_label(&c.freshness),
                source_at: c.source_at.clone(),
                passed: c.passed,
                failed: c.failed,
                skipped: c.skipped,
                asserted: c.asserted,
                rule_ids: c.rule_ids.clone(),
            })
            .collect(),
        unknowns: p.unknowns.clone(),
        last_observed_at: p.last_observed_at.clone(),
        health: p.health.clone(),
        rules_applied: p.rules_applied.clone(),
        git_branch: None,
        diff_stat: None,
        model_label: None,
        waiting_kind: p.waiting_kind.clone(),
        waiting_detail: p.waiting_detail.clone(),
        failure_summary: p.failure_summary.clone(),
        sub_state: p.sub_state.clone(),
        parent_session_id: None,
        recent_activities: None,
        latest_prompt: None,
        current_action_label: None,
        current_action_detail: None,
        live_output_tail: None,
        todos: None,
        context_tokens: None,
        agent_says: None,
        turn_started_at: None,
    }
}

fn apply_git_diff_to_summary(s: &mut SessionSummaryDto, diff: Option<&GitDiffSnapshot>) {
    if let Some(d) = diff {
        s.git_branch = d.branch.clone();
        if d.files_changed > 0 || d.added > 0 || d.deleted > 0 {
            s.diff_added = Some(d.added);
            s.diff_deleted = Some(d.deleted);
            s.diff_files = Some(d.files_changed);
        } else {
            s.diff_added = None;
            s.diff_deleted = None;
            s.diff_files = None;
        }
    } else {
        s.git_branch = None;
        s.diff_added = None;
        s.diff_deleted = None;
        s.diff_files = None;
    }
}

fn sanitize_export_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len().min(240));
    let mut last_space = false;
    for ch in s.chars() {
        if ch == '\r' || ch == '\n' {
            if !last_space && !out.is_empty() {
                out.push(' ');
                last_space = true;
            }
            continue;
        }
        if ch.is_control() {
            continue;
        }
        out.push(ch);
        last_space = ch == ' ';
        if out.chars().count() >= 240 {
            break;
        }
    }
    out.trim().to_string()
}

fn generate_resume_prompt(
    p: &ReceiptProjection,
    title: Option<&str>,
    adapter_id: Option<&str>,
    diff: Option<&GitDiffSnapshot>,
) -> String {
    let label = sanitize_export_field(
        &title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| p.session_id.clone()),
    );
    let branch_note = diff
        .and_then(|d| d.branch.as_deref())
        .map(|b| format!(" on branch `{}`", sanitize_export_field(b)))
        .unwrap_or_default();
    let adapter_note = adapter_id
        .filter(|a| !a.is_empty())
        .map(|a| format!(" (via {})", sanitize_export_field(a)))
        .unwrap_or_default();
    let mut lines: Vec<String> = Vec::new();
    lines.push(format!(
        "Resume task in `{label}`{branch_note}{adapter_note}:"
    ));
    let obs = p.last_observed_at.as_deref().unwrap_or("unknown");
    lines.push(format!(
        "- State: {} ({}) · Last observed: {}",
        p.lifecycle, p.lifecycle_certainty, obs
    ));
    if let Some(d) = diff {
        if d.files_changed > 0 {
            let mut delta_line = format!(
                "- Workspace delta: +{} / -{} across {} file(s)",
                d.added, d.deleted, d.files_changed
            );
            if !d.computed_at.is_empty() {
                delta_line.push_str(&format!(" (snapshot as of {})", d.computed_at));
            }
            delta_line.push(':');
            lines.push(delta_line);
            for f in d.files.iter().take(12) {
                if f.binary {
                    lines.push(format!("  - {} (binary)", sanitize_export_field(&f.path)));
                } else {
                    lines.push(format!(
                        "  - {} (+{}/-{})",
                        sanitize_export_field(&f.path),
                        f.added,
                        f.deleted
                    ));
                }
            }
            if d.files_changed > 12 {
                lines.push(format!("  - ... +{} more file(s)", d.files_changed - 12));
            }
        } else if !p.changed_paths.is_empty() {
            lines.push(format!(
                "- Observed changed paths ({}):",
                p.changed_paths.len()
            ));
            for path in p.changed_paths.iter().take(12) {
                lines.push(format!("  - {}", sanitize_export_field(path)));
            }
        } else {
            lines.push("- Workspace delta: clean / no local edits observed.".to_string());
        }
        if d.truncated {
            lines.push(
                "  - (File list may be incomplete. Totals cover the scoped snapshot.)".to_string(),
            );
        }
    } else if !p.changed_paths.is_empty() {
        lines.push(format!(
            "- Observed changed paths ({}):",
            p.changed_paths.len()
        ));
        for path in p.changed_paths.iter().take(12) {
            lines.push(format!("  - {}", sanitize_export_field(path)));
        }
    } else {
        lines.push(
            "- Workspace delta: not observed (no git snapshot for this session).".to_string(),
        );
    }
    if p.checks.is_empty() {
        lines.push("- Checks: No check observed.".to_string());
    } else {
        lines.push("- Checks:".to_string());
        for c in &p.checks {
            let runner = c.runner.as_deref().unwrap_or("check");
            let mut metrics: Vec<String> = Vec::new();
            if let Some(n) = c.passed {
                metrics.push(format!("{n} passed"));
            }
            if let Some(n) = c.failed {
                metrics.push(format!("{n} failed"));
            }
            if let Some(n) = c.skipped {
                metrics.push(format!("{n} skipped"));
            }
            let counts_str = if metrics.is_empty() {
                String::new()
            } else {
                format!(" ({})", metrics.join(", "))
            };
            lines.push(format!(
                "  - {}: {}{} [{}]",
                sanitize_export_field(runner),
                evidence_label(&c.status),
                counts_str,
                freshness_label(&c.freshness)
            ));
        }
    }
    if !p.unknowns.is_empty() {
        lines.push("- Open unknowns / risks:".to_string());
        for u in &p.unknowns {
            lines.push(format!("  - {}", sanitize_export_field(u)));
        }
    }
    lines.push("Next: Review these files and checks first, re-run any stale or failing check, and continue from this state.".to_string());
    lines.join("\n")
}

fn count_text(v: Option<i64>) -> String {
    match v {
        None => "unknown".to_string(),
        Some(n) => n.to_string(),
    }
}

fn generate_handoff(p: &ReceiptProjection, title: &str, diff: Option<&GitDiffSnapshot>) -> String {
    let mut sanitized = String::new();
    let mut in_run = false;
    for ch in title.chars() {
        if ch == '\r' || ch == '\n' {
            if !in_run {
                sanitized.push(' ');
                in_run = true;
            }
        } else {
            sanitized.push(ch);
            in_run = false;
        }
    }
    let safe_title = {
        let t = sanitized.trim();
        if t.is_empty() {
            "Untitled".to_string()
        } else {
            t.to_string()
        }
    };
    let mut lines: Vec<String> = Vec::new();
    lines.push(format!("# {safe_title}"));
    lines.push(String::new());
    lines.push(format!(
        "Workspace: {}",
        sanitize_export_field(
            &p.workspace_label_hash
                .clone()
                .unwrap_or_else(|| "unknown (no workspace association observed)".to_string())
        )
    ));
    lines.push(format!("Session: {}", sanitize_export_field(&p.session_id)));
    lines.push(format!("Revision: {}", p.revision));
    lines.push(format!(
        "Lifecycle: {} ({})",
        p.lifecycle, p.lifecycle_certainty
    ));
    lines.push(format!("Adapter health: {}", p.health));
    lines.push(String::new());
    lines.push("## Observed changes".to_string());
    if let Some(d) = diff.filter(|x| x.files_changed > 0) {
        let mut delta_line = format!(
            "- Workspace delta: +{} / -{} across {} file(s)",
            d.added, d.deleted, d.files_changed
        );
        if !d.computed_at.is_empty() {
            delta_line.push_str(&format!(" (snapshot as of {})", d.computed_at));
        }
        delta_line.push(':');
        lines.push(delta_line);
        for f in d.files.iter().take(12) {
            if f.binary {
                lines.push(format!("  - {} (binary)", sanitize_export_field(&f.path)));
            } else {
                lines.push(format!(
                    "  - {} (+{}/-{})",
                    sanitize_export_field(&f.path),
                    f.added,
                    f.deleted
                ));
            }
        }
        if d.files_changed > 12 {
            lines.push(format!("  - ... +{} more file(s)", d.files_changed - 12));
        }
    } else if !p.changed_paths.is_empty() {
        for path in &p.changed_paths {
            lines.push(format!("- {}", sanitize_export_field(path)));
        }
    } else if diff.is_some() {
        lines.push("- Workspace delta: clean / no local edits observed.".to_string());
    } else {
        lines.push(
            "- Workspace delta: not observed (no git snapshot for this session).".to_string(),
        );
    }
    if diff.is_some_and(|d| d.truncated) {
        lines.push(
            "  - (File list may be incomplete. Totals cover the scoped snapshot.)".to_string(),
        );
    }
    lines.push(String::new());
    lines.push("## Checks".to_string());
    if p.checks.is_empty() {
        lines.push("- No check observed.".to_string());
    } else {
        for c in &p.checks {
            let runner = c
                .runner
                .clone()
                .map(|s| sanitize_export_field(&s))
                .unwrap_or_else(|| "unknown runner".to_string());
            let asserted = if c.asserted { " (agent-asserted)" } else { "" };
            let source_at = c
                .source_at
                .clone()
                .map(|s| sanitize_export_field(&s))
                .unwrap_or_else(|| "unknown".to_string());
            lines.push(format!(
                "- {runner}{asserted}: {}; freshness: {}; source_at: {}; passed: {}, failed: {}, skipped: {}; rules: {}",
                evidence_label(&c.status),
                freshness_label(&c.freshness),
                source_at,
                count_text(c.passed),
                count_text(c.failed),
                count_text(c.skipped),
                c.rule_ids.join(", ")
            ));
        }
    }
    lines.push(String::new());
    lines.push("## Known failures".to_string());
    let failures: Vec<&ProjectedCheck> = p
        .checks
        .iter()
        .filter(|c| {
            c.status == "observed_failure"
                || (c.status == "stale" && c.failed.map(|f| f > 0).unwrap_or(false))
        })
        .collect();
    if failures.is_empty() {
        lines.push("- None observed.".to_string());
    } else {
        for c in failures {
            let runner = c
                .runner
                .clone()
                .map(|s| sanitize_export_field(&s))
                .unwrap_or_else(|| "unknown runner".to_string());
            let source_at = c
                .source_at
                .clone()
                .map(|s| sanitize_export_field(&s))
                .unwrap_or_else(|| "unknown".to_string());
            lines.push(format!(
                "- {runner}: {} at {} (failed: {})",
                evidence_label(&c.status),
                source_at,
                count_text(c.failed)
            ));
        }
    }
    lines.push(String::new());
    lines.push("## Unknowns".to_string());
    if p.unknowns.is_empty() {
        lines.push("- None recorded.".to_string());
    } else {
        for u in &p.unknowns {
            lines.push(format!("- {}", sanitize_export_field(u)));
        }
    }
    lines.push(String::new());
    lines.push("## Not evaluated".to_string());
    lines.push(
        "Not evaluated: no independent test run or task-correctness evaluation was performed."
            .to_string(),
    );
    lines.push(String::new());
    let next = if p.checks.iter().any(|c| c.freshness == "stale") {
        "Next: review the later change and rerun relevant tests in your normal workflow."
    } else if p.checks.iter().any(|c| c.status == "observed_failure") {
        "Next: review the observed failures above in your normal workflow."
    } else if p.checks.is_empty() {
        "Next: run relevant checks in your normal workflow if needed."
    } else if p.checks.iter().any(|c| c.status == "unclear") {
        "Next: review the unclear check result above in your normal workflow."
    } else {
        "Next: review the observed changes above in your normal workflow."
    };
    lines.push(next.to_string());
    format!("{}\n", lines.join("\n"))
}

#[derive(Default)]
struct JournalCache {
    initialized: bool,
    synced_seq: i64,
    dirty_sessions: HashSet<String>,
    dirty_sources: bool,
    summaries_by_id: HashMap<String, SessionSummaryDto>,
    sorted_summaries: Vec<SessionSummaryDto>,
    sources: Vec<SourceDto>,
    projections: HashMap<String, ReceiptProjection>,
    projection_lru: VecDeque<String>,
    titles: HashMap<String, String>,
    workspaces: HashMap<String, String>,
    git_diffs: HashMap<String, GitDiffSnapshot>,
}

impl JournalCache {
    fn touch_projection_lru(&mut self, session_id: &str) {
        if self.projection_lru.back().map(String::as_str) == Some(session_id) {
            return;
        }
        self.projection_lru.retain(|id| id != session_id);
        self.projection_lru.push_back(session_id.to_string());
    }

    fn get_projection(&mut self, session_id: &str) -> Option<ReceiptProjection> {
        let proj = self.projections.get(session_id).cloned()?;
        self.touch_projection_lru(session_id);
        Some(proj)
    }

    fn put_projection(&mut self, session_id: String, proj: ReceiptProjection) {
        if self.projections.contains_key(&session_id) {
            self.projections.insert(session_id.clone(), proj);
            self.touch_projection_lru(&session_id);
            return;
        }
        while self.projections.len() >= PROJECTION_CACHE_CAP {
            if let Some(evicted) = self.projection_lru.pop_front() {
                self.projections.remove(&evicted);
            } else {
                self.projections.clear();
                break;
            }
        }
        self.projection_lru.push_back(session_id.clone());
        self.projections.insert(session_id, proj);
    }

    fn remove_projection(&mut self, session_id: &str) {
        if self.projections.remove(session_id).is_some() {
            self.projection_lru.retain(|id| id != session_id);
        }
    }
}

fn extract_workspace_label_hash(ev: &EventEnvelope) -> Option<String> {
    if !matches!(
        ev.event_type.as_str(),
        "session.started" | "workspace.association_observed"
    ) {
        return None;
    }
    payload_obj(ev).and_then(|p| non_empty_string(p.get("workspace_label_hash")))
}

fn backfill_workspace_label_hash(proj: &mut ReceiptProjection, hash: String) {
    proj.workspace_label_hash = Some(hash);
    proj.unknowns
        .retain(|u| u != "Workspace association not observed.");
}

struct AppendOutcome {
    inserted: usize,
    duplicates: usize,
    rejected: Vec<Value>,
    storage_failed: bool,
}

enum Journal {
    Jsonl(Box<JsonlStore>),
    #[cfg(feature = "sqlite")]
    Sqlite(Box<SqliteStore>),
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct JsonlMeta {
    #[serde(default)]
    titles: HashMap<String, String>,
    #[serde(default)]
    workspaces: HashMap<String, String>,
    #[serde(default)]
    git_diffs: HashMap<String, GitDiffSnapshot>,
    #[serde(default)]
    dismissed: HashMap<String, i64>,
    #[serde(default)]
    cleared_before_ms: i64,
}

struct JsonlStore {
    path: String,
    meta_path: String,
    events: Mutex<Vec<EventEnvelope>>,
    ids: Mutex<HashSet<String>>,
    meta: Mutex<JsonlMeta>,
    cache: Mutex<JournalCache>,
}

fn atomic_write_bytes(path: &str, bytes: &[u8]) -> io::Result<()> {
    let p = Path::new(path);
    if let Some(parent) = p.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let tmp = format!("{path}.tmp.{}", std::process::id());
    {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    let tmp_wide = wide_null(&tmp);
    let dst_wide = wide_null(path);
    let moved = unsafe {
        MoveFileExW(
            tmp_wide.as_ptr(),
            dst_wide.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if moved == 0 {
        let err = unsafe { GetLastError() };
        let _ = std::fs::remove_file(&tmp);
        return Err(io::Error::from_raw_os_error(err as i32));
    }
    Ok(())
}

fn persist_jsonl_meta(path: &str, meta: &JsonlMeta) {
    let bytes = match serde_json::to_vec(meta) {
        Ok(b) => b,
        Err(_) => return,
    };
    if let Err(e) = atomic_write_bytes(path, &bytes) {
        eprintln!("awr-daemon: failed to persist journal metadata: {e}");
    }
}

#[cfg(feature = "sqlite")]
struct SqliteStore {
    conn: StdMutex2<rusqlite::Connection>,
    cache: Mutex<JournalCache>,
}

fn resolve_backend(path: &str) -> Result<String, String> {
    match std::env::var("AWR_RUST_JOURNAL_BACKEND") {
        Ok(v) if !v.trim().is_empty() => {
            let b = v.trim().to_lowercase();
            if b == "sqlite" {
                #[cfg(feature = "sqlite")]
                {
                    return Ok(b);
                }
                #[cfg(not(feature = "sqlite"))]
                {
                    return Err(
                        "AWR_RUST_JOURNAL_BACKEND=sqlite but binary built without sqlite feature"
                            .to_string(),
                    );
                }
            }
            if b == "jsonl" {
                return Ok(b);
            }
            Err(format!(
                "unknown AWR_RUST_JOURNAL_BACKEND '{v}' (expected jsonl|sqlite)"
            ))
        }
        _ => {
            #[cfg(feature = "sqlite")]
            {
                if path.ends_with(".sqlite") || path.ends_with(".db") || path.ends_with(".sqlite3")
                {
                    return Ok("sqlite".to_string());
                }
            }
            Ok("jsonl".to_string())
        }
    }
}

impl Journal {
    fn open(path: &str) -> Result<Journal, String> {
        let backend = resolve_backend(path)?;
        match backend.as_str() {
            "sqlite" => {
                #[cfg(feature = "sqlite")]
                {
                    if let Some(parent) = std::path::Path::new(path).parent() {
                        if !parent.as_os_str().is_empty() {
                            let _ = std::fs::create_dir_all(parent);
                        }
                    }
                    let conn = rusqlite::Connection::open(path)
                        .map_err(|e| format!("sqlite open '{path}' failed: {e}"))?;
                    conn.execute_batch(
                        "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA busy_timeout=5000; PRAGMA temp_store=MEMORY; PRAGMA cache_size=-1024; PRAGMA mmap_size=0; PRAGMA foreign_keys=ON; PRAGMA secure_delete=ON;\
                         CREATE TABLE IF NOT EXISTS events (seq INTEGER PRIMARY KEY AUTOINCREMENT, event_id TEXT NOT NULL UNIQUE, session_id TEXT NOT NULL, observed_at TEXT NOT NULL, envelope_json TEXT NOT NULL);\
                         CREATE INDEX IF NOT EXISTS idx_events_session ON events(session_id, observed_at, event_id);\
                         CREATE TABLE IF NOT EXISTS session_titles (session_id TEXT PRIMARY KEY, title TEXT NOT NULL);\
                         CREATE TABLE IF NOT EXISTS session_workspaces (session_id TEXT PRIMARY KEY, cwd TEXT NOT NULL);\
                         CREATE TABLE IF NOT EXISTS dismissed_sessions (session_id TEXT PRIMARY KEY, dismissed_at_ms INTEGER NOT NULL);\
                         CREATE TABLE IF NOT EXISTS session_git_diffs (session_id TEXT PRIMARY KEY, diff_json TEXT NOT NULL);\
                         CREATE TABLE IF NOT EXISTS daemon_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
                    )
                    .map_err(|e| format!("sqlite init failed: {e}"))?;
                    Ok(Journal::Sqlite(Box::new(SqliteStore {
                        conn: StdMutex2::new(conn),
                        cache: Mutex::new(JournalCache::default()),
                    })))
                }
                #[cfg(not(feature = "sqlite"))]
                {
                    Err("sqlite backend requested but feature disabled".to_string())
                }
            }
            _ => {
                if let Some(parent) = std::path::Path::new(path).parent() {
                    if !parent.as_os_str().is_empty() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                }
                let mut events: Vec<EventEnvelope> = Vec::new();
                let mut ids: HashSet<String> = HashSet::new();
                if std::path::Path::new(path).exists() {
                    let bytes = std::fs::read(path)
                        .map_err(|e| format!("cannot read journal '{path}': {e}"))?;
                    let text = String::from_utf8_lossy(&bytes);
                    let mut skipped = 0usize;
                    for line in text.lines() {
                        if line.trim().is_empty() {
                            continue;
                        }
                        match serde_json::from_str::<EventEnvelope>(line) {
                            Ok(ev) if !ev.event_id.is_empty() => {
                                ids.insert(ev.event_id.clone());
                                events.push(ev);
                            }
                            _ => {
                                skipped += 1;
                            }
                        }
                    }
                    if skipped > 0 {
                        eprintln!("awr-daemon: journal '{path}' skipped {skipped} corrupt/partial record(s)");
                    }
                }
                let meta_path = format!("{path}.meta.json");
                let meta = std::fs::read(&meta_path)
                    .ok()
                    .and_then(|b| serde_json::from_slice::<JsonlMeta>(&b).ok())
                    .unwrap_or_default();
                Ok(Journal::Jsonl(Box::new(JsonlStore {
                    path: path.to_string(),
                    meta_path,
                    events: Mutex::new(events),
                    ids: Mutex::new(ids),
                    meta: Mutex::new(meta),
                    cache: Mutex::new(JournalCache::default()),
                })))
            }
        }
    }

    fn append_envelopes(&self, envelopes: &[EventEnvelope]) -> AppendOutcome {
        match self {
            Journal::Jsonl(store) => {
                let mut inserted = 0usize;
                let mut duplicates = 0usize;
                let mut rejected: Vec<Value> = Vec::new();
                let mut storage_failed = false;
                let mut events = store.events.lock().unwrap();
                let mut ids = store.ids.lock().unwrap();
                let mut cache = store.cache.lock().unwrap();
                let mut pending: Vec<(EventEnvelope, String)> = Vec::new();
                for ev in envelopes {
                    if !verify_payload_hash(ev) {
                        rejected.push(
                            json!({"event_id": ev.event_id, "reason": "payload_hash_mismatch"}),
                        );
                        continue;
                    }
                    if ids.contains(&ev.event_id) {
                        duplicates += 1;
                        continue;
                    }
                    let stored = sanitize_envelope(ev);
                    let line = match serde_json::to_string(&stored) {
                        Ok(line) => line,
                        Err(e) => {
                            rejected.push(json!({"event_id": ev.event_id, "reason": format!("serialize_failed: {e}")}));
                            continue;
                        }
                    };
                    ids.insert(stored.event_id.clone());
                    pending.push((stored, line));
                }
                if !pending.is_empty() {
                    let mut payload = String::new();
                    for (_, line) in &pending {
                        payload.push_str(line);
                        payload.push('\n');
                    }
                    let result = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&store.path)
                        .and_then(|mut f| {
                            f.write_all(payload.as_bytes())?;
                            f.flush()?;
                            f.sync_data()
                        });
                    match result {
                        Ok(()) => {
                            for (stored, _) in pending {
                                let touched_sid = stored.session_id.clone();
                                events.push(stored);
                                inserted += 1;
                                cache.dirty_sessions.insert(touched_sid.clone());
                                cache.remove_projection(&touched_sid);
                            }
                        }
                        Err(e) => {
                            let reason = format!("journal_write_failed: {e}");
                            for (stored, _) in pending {
                                ids.remove(&stored.event_id);
                                rejected
                                    .push(json!({"event_id": stored.event_id, "reason": reason}));
                            }
                            storage_failed = true;
                        }
                    }
                }
                AppendOutcome {
                    inserted,
                    duplicates,
                    rejected,
                    storage_failed,
                }
            }
            #[cfg(feature = "sqlite")]
            Journal::Sqlite(store) => {
                let mut conn = store.conn.lock().unwrap();
                let mut inserted = 0usize;
                let mut duplicates = 0usize;
                let mut rejected: Vec<Value> = Vec::new();
                let mut touched: HashSet<String> = HashSet::new();
                let mut committed = false;
                let mut storage_failed = false;
                match conn.transaction() {
                    Ok(tx) => {
                        {
                            let mut stmt = match tx.prepare_cached(
                                "INSERT OR IGNORE INTO events (event_id, session_id, observed_at, envelope_json) VALUES (?1, ?2, ?3, ?4)",
                            ) {
                                Ok(s) => s,
                                Err(e) => {
                                    return AppendOutcome {
                                        inserted: 0,
                                        duplicates: 0,
                                        rejected: vec![json!({"event_id": "", "reason": format!("sqlite_prepare_failed: {e}")})],
                                        storage_failed: true,
                                    };
                                }
                            };
                            for ev in envelopes {
                                if !verify_payload_hash(ev) {
                                    rejected.push(json!({"event_id": ev.event_id, "reason": "payload_hash_mismatch"}));
                                    continue;
                                }
                                let stored = sanitize_envelope(ev);
                                let text = match serde_json::to_string(&stored) {
                                    Ok(t) => t,
                                    Err(e) => {
                                        rejected.push(json!({"event_id": ev.event_id, "reason": format!("serialize_failed: {e}")}));
                                        continue;
                                    }
                                };
                                match stmt.execute(rusqlite::params![
                                    ev.event_id,
                                    ev.session_id,
                                    ev.observed_at,
                                    text
                                ]) {
                                    Ok(1) => {
                                        inserted += 1;
                                        touched.insert(ev.session_id.clone());
                                    }
                                    Ok(_) => duplicates += 1,
                                    Err(e) => {
                                        rejected.push(json!({"event_id": ev.event_id, "reason": format!("sqlite_insert_failed: {e}")}));
                                        storage_failed = true;
                                        break;
                                    }
                                }
                            }
                        }
                        if storage_failed {
                            let _ = tx.rollback();
                        } else {
                            match tx.commit() {
                                Ok(()) => committed = true,
                                Err(e) => {
                                    rejected.push(json!({"event_id": "", "reason": format!("sqlite_commit_failed: {e}")}));
                                    storage_failed = true;
                                }
                            }
                        }
                    }
                    Err(e) => {
                        rejected.push(
                            json!({"event_id": "", "reason": format!("sqlite_tx_failed: {e}")}),
                        );
                        storage_failed = true;
                    }
                }
                if !committed {
                    inserted = 0;
                    duplicates = 0;
                }
                if committed && !touched.is_empty() {
                    let mut cache = store.cache.lock().unwrap();
                    for sid in touched {
                        cache.dirty_sessions.insert(sid.clone());
                        cache.remove_projection(&sid);
                    }
                    // New events only add sources; the incremental refresh merges them.
                }
                AppendOutcome {
                    inserted,
                    duplicates,
                    rejected,
                    storage_failed,
                }
            }
        }
    }

    fn set_session_title(&self, session_id: &str, title: &str) {
        let trimmed = title.trim();
        if session_id.is_empty() || trimmed.is_empty() {
            return;
        }
        match self {
            Journal::Jsonl(store) => {
                {
                    let mut meta = store.meta.lock().unwrap();
                    meta.titles
                        .insert(session_id.to_string(), trimmed.to_string());
                    persist_jsonl_meta(&store.meta_path, &meta);
                }
                let mut cache = store.cache.lock().unwrap();
                cache
                    .titles
                    .insert(session_id.to_string(), trimmed.to_string());
                if let Some(s) = cache.summaries_by_id.get_mut(session_id) {
                    s.title = Some(trimmed.to_string());
                }
                for s in &mut cache.sorted_summaries {
                    if s.session_id == session_id {
                        s.title = Some(trimmed.to_string());
                    }
                }
            }
            #[cfg(feature = "sqlite")]
            Journal::Sqlite(store) => {
                {
                    let conn = store.conn.lock().unwrap();
                    let _ = conn.execute(
                        "INSERT INTO session_titles (session_id, title) VALUES (?1, ?2) ON CONFLICT(session_id) DO UPDATE SET title = excluded.title",
                        rusqlite::params![session_id, trimmed],
                    );
                }
                let mut cache = store.cache.lock().unwrap();
                cache
                    .titles
                    .insert(session_id.to_string(), trimmed.to_string());
                if let Some(s) = cache.summaries_by_id.get_mut(session_id) {
                    s.title = Some(trimmed.to_string());
                }
                for s in &mut cache.sorted_summaries {
                    if s.session_id == session_id {
                        s.title = Some(trimmed.to_string());
                    }
                }
            }
        }
    }

    fn set_session_workspace(&self, session_id: &str, cwd: &str) {
        let trimmed = cwd.trim();
        if session_id.is_empty() || !valid_workspace_dir(trimmed) {
            return;
        }
        match self {
            Journal::Jsonl(store) => {
                {
                    let mut meta = store.meta.lock().unwrap();
                    meta.workspaces
                        .insert(session_id.to_string(), trimmed.to_string());
                    persist_jsonl_meta(&store.meta_path, &meta);
                }
                store
                    .cache
                    .lock()
                    .unwrap()
                    .workspaces
                    .insert(session_id.to_string(), trimmed.to_string());
            }
            #[cfg(feature = "sqlite")]
            Journal::Sqlite(store) => {
                {
                    let conn = store.conn.lock().unwrap();
                    let _ = conn.execute(
                        "INSERT INTO session_workspaces (session_id, cwd) VALUES (?1, ?2) ON CONFLICT(session_id) DO UPDATE SET cwd = excluded.cwd",
                        rusqlite::params![session_id, trimmed],
                    );
                }
                store
                    .cache
                    .lock()
                    .unwrap()
                    .workspaces
                    .insert(session_id.to_string(), trimmed.to_string());
            }
        }
    }

    fn set_session_git_diff(&self, session_id: &str, diff: &GitDiffSnapshot) {
        if session_id.is_empty() {
            return;
        }
        match self {
            Journal::Jsonl(store) => {
                {
                    let mut meta = store.meta.lock().unwrap();
                    meta.git_diffs.insert(session_id.to_string(), diff.clone());
                    persist_jsonl_meta(&store.meta_path, &meta);
                }
                let mut cache = store.cache.lock().unwrap();
                cache.git_diffs.insert(session_id.to_string(), diff.clone());
                if let Some(s) = cache.summaries_by_id.get_mut(session_id) {
                    apply_git_diff_to_summary(s, Some(diff));
                }
                for s in &mut cache.sorted_summaries {
                    if s.session_id == session_id {
                        apply_git_diff_to_summary(s, Some(diff));
                    }
                }
            }
            #[cfg(feature = "sqlite")]
            Journal::Sqlite(store) => {
                if let Ok(text) = serde_json::to_string(diff) {
                    let conn = store.conn.lock().unwrap();
                    let _ = conn.execute(
                        "INSERT INTO session_git_diffs (session_id, diff_json) VALUES (?1, ?2) ON CONFLICT(session_id) DO UPDATE SET diff_json = excluded.diff_json",
                        rusqlite::params![session_id, text],
                    );
                }
                let mut cache = store.cache.lock().unwrap();
                cache.git_diffs.insert(session_id.to_string(), diff.clone());
                if let Some(s) = cache.summaries_by_id.get_mut(session_id) {
                    apply_git_diff_to_summary(s, Some(diff));
                }
                for s in &mut cache.sorted_summaries {
                    if s.session_id == session_id {
                        apply_git_diff_to_summary(s, Some(diff));
                    }
                }
            }
        }
    }

    fn get_session_git_diff(&self, session_id: &str) -> Option<GitDiffSnapshot> {
        if session_id.is_empty() {
            return None;
        }
        match self {
            Journal::Jsonl(store) => store
                .meta
                .lock()
                .unwrap()
                .git_diffs
                .get(session_id)
                .cloned(),
            #[cfg(feature = "sqlite")]
            Journal::Sqlite(store) => {
                if let Some(d) = store
                    .cache
                    .lock()
                    .unwrap()
                    .git_diffs
                    .get(session_id)
                    .cloned()
                {
                    return Some(d);
                }
                let conn = store.conn.lock().unwrap();
                conn.query_row(
                    "SELECT diff_json FROM session_git_diffs WHERE session_id = ?1",
                    rusqlite::params![session_id],
                    |r| r.get::<_, String>(0),
                )
                .ok()
                .and_then(|s| serde_json::from_str::<GitDiffSnapshot>(&s).ok())
            }
        }
    }

    fn get_session_workspace(&self, session_id: &str) -> Option<String> {
        if session_id.is_empty() {
            return None;
        }
        match self {
            Journal::Jsonl(store) => store
                .meta
                .lock()
                .unwrap()
                .workspaces
                .get(session_id)
                .cloned(),
            #[cfg(feature = "sqlite")]
            Journal::Sqlite(store) => {
                if let Some(p) = store
                    .cache
                    .lock()
                    .unwrap()
                    .workspaces
                    .get(session_id)
                    .cloned()
                {
                    return Some(p);
                }
                let conn = store.conn.lock().unwrap();
                conn.query_row(
                    "SELECT cwd FROM session_workspaces WHERE session_id = ?1",
                    rusqlite::params![session_id],
                    |r| r.get::<_, String>(0),
                )
                .ok()
            }
        }
    }

    fn dismissed_cutoff_ms(&self, session_id: &str) -> i64 {
        match self {
            Journal::Jsonl(store) => {
                let meta = store.meta.lock().unwrap();
                let per = meta.dismissed.get(session_id).copied().unwrap_or(0);
                meta.cleared_before_ms.max(per)
            }
            #[cfg(feature = "sqlite")]
            Journal::Sqlite(store) => {
                let conn = store.conn.lock().unwrap();
                let global: i64 = conn
                    .query_row(
                        "SELECT value FROM daemon_meta WHERE key = 'cleared_before_ms'",
                        [],
                        |r| r.get::<_, String>(0),
                    )
                    .ok()
                    .and_then(|s| s.parse::<i64>().ok())
                    .unwrap_or(0);
                let per: i64 = conn
                    .query_row(
                        "SELECT dismissed_at_ms FROM dismissed_sessions WHERE session_id = ?1",
                        rusqlite::params![session_id],
                        |r| r.get::<_, i64>(0),
                    )
                    .unwrap_or(0);
                global.max(per)
            }
        }
    }

    /// True only when this journal has never recorded history or user curation:
    /// zero events, no "clear all history" marker, and no per-session
    /// dismissals. A dismissal is evidence the user already curated history, so
    /// an empty journal left behind by dismissing its only session is not cold
    /// and must never trigger day-0 backfill again. Any lock or query
    /// uncertainty reports `false` so callers fail closed.
    fn is_cold_empty(&self) -> bool {
        match self {
            Journal::Jsonl(store) => {
                let events_empty = match store.events.lock() {
                    Ok(events) => events.is_empty(),
                    Err(_) => return false,
                };
                if !events_empty {
                    return false;
                }
                match store.meta.lock() {
                    Ok(meta) => meta.cleared_before_ms == 0 && meta.dismissed.is_empty(),
                    Err(_) => false,
                }
            }
            #[cfg(feature = "sqlite")]
            Journal::Sqlite(store) => {
                let conn = match store.conn.lock() {
                    Ok(conn) => conn,
                    Err(_) => return false,
                };
                let has_events: i64 =
                    match conn.query_row("SELECT EXISTS(SELECT 1 FROM events LIMIT 1)", [], |r| {
                        r.get(0)
                    }) {
                        Ok(v) => v,
                        Err(_) => return false,
                    };
                if has_events != 0 {
                    return false;
                }
                let cleared_is_zero = match conn.query_row(
                    "SELECT value FROM daemon_meta WHERE key = 'cleared_before_ms'",
                    [],
                    |r| r.get::<_, String>(0),
                ) {
                    Ok(raw) => match raw.parse::<i64>() {
                        Ok(v) => v == 0,
                        Err(_) => return false,
                    },
                    Err(rusqlite::Error::QueryReturnedNoRows) => true,
                    Err(_) => return false,
                };
                if !cleared_is_zero {
                    return false;
                }
                let has_dismissals: i64 = match conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM dismissed_sessions LIMIT 1)",
                    [],
                    |r| r.get(0),
                ) {
                    Ok(v) => v,
                    Err(_) => return false,
                };
                has_dismissals == 0
            }
        }
    }

    fn delete_session(&self, session_id: &str) -> Result<bool, String> {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        match self {
            Journal::Jsonl(store) => {
                let mut evs = store.events.lock().unwrap();
                let mut ids = store.ids.lock().unwrap();
                let mut meta = store.meta.lock().unwrap();
                let mut cache = store.cache.lock().unwrap();
                let before = evs.len();
                let kept: Vec<EventEnvelope> = evs
                    .iter()
                    .filter(|e| e.session_id != session_id)
                    .cloned()
                    .collect();
                let deleted = kept.len() < before;
                let mut body = String::new();
                for e in &kept {
                    if let Ok(line) = serde_json::to_string(e) {
                        body.push_str(&line);
                        body.push('\n');
                    }
                }
                atomic_write_bytes(&store.path, body.as_bytes()).map_err(|e| e.to_string())?;
                *evs = kept;
                ids.clear();
                for e in evs.iter() {
                    ids.insert(e.event_id.clone());
                }
                meta.titles.remove(session_id);
                meta.workspaces.remove(session_id);
                meta.git_diffs.remove(session_id);
                meta.dismissed.insert(session_id.to_string(), now_ms);
                persist_jsonl_meta(&store.meta_path, &meta);
                cache.summaries_by_id.remove(session_id);
                cache
                    .sorted_summaries
                    .retain(|s| s.session_id != session_id);
                cache.remove_projection(session_id);
                cache.titles.remove(session_id);
                cache.workspaces.remove(session_id);
                cache.git_diffs.remove(session_id);
                cache.dirty_sessions.remove(session_id);
                cache.dirty_sources = true;
                if let Ok(mut m) = opencode_meta_map().lock() {
                    m.remove(session_id);
                }
                Ok(deleted)
            }
            #[cfg(feature = "sqlite")]
            Journal::Sqlite(store) => {
                let deleted = {
                    let mut conn = store.conn.lock().unwrap();
                    let tx = conn.transaction().map_err(|e| e.to_string())?;
                    let n = tx
                        .execute(
                            "DELETE FROM events WHERE session_id = ?1",
                            rusqlite::params![session_id],
                        )
                        .map_err(|e| e.to_string())?;
                    tx.execute(
                        "DELETE FROM session_titles WHERE session_id = ?1",
                        rusqlite::params![session_id],
                    )
                    .map_err(|e| e.to_string())?;
                    tx.execute(
                        "DELETE FROM session_workspaces WHERE session_id = ?1",
                        rusqlite::params![session_id],
                    )
                    .map_err(|e| e.to_string())?;
                    tx.execute(
                        "DELETE FROM session_git_diffs WHERE session_id = ?1",
                        rusqlite::params![session_id],
                    )
                    .map_err(|e| e.to_string())?;
                    tx.execute(
                        "INSERT INTO dismissed_sessions (session_id, dismissed_at_ms) VALUES (?1, ?2) ON CONFLICT(session_id) DO UPDATE SET dismissed_at_ms = excluded.dismissed_at_ms",
                        rusqlite::params![session_id, now_ms],
                    )
                    .map_err(|e| e.to_string())?;
                    tx.commit().map_err(|e| e.to_string())?;
                    let _ = conn.execute_batch(
                        "PRAGMA wal_checkpoint(TRUNCATE); VACUUM; PRAGMA wal_checkpoint(TRUNCATE);",
                    );
                    n > 0
                };
                let mut cache = store.cache.lock().unwrap();
                cache.summaries_by_id.remove(session_id);
                cache
                    .sorted_summaries
                    .retain(|s| s.session_id != session_id);
                cache.remove_projection(session_id);
                cache.titles.remove(session_id);
                cache.workspaces.remove(session_id);
                cache.git_diffs.remove(session_id);
                cache.dirty_sessions.remove(session_id);
                cache.dirty_sources = true;
                if let Ok(mut m) = opencode_meta_map().lock() {
                    m.remove(session_id);
                }
                Ok(deleted)
            }
        }
    }

    fn delete_all_local_history(&self) -> Result<i64, String> {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        match self {
            Journal::Jsonl(store) => {
                let mut evs = store.events.lock().unwrap();
                let mut ids = store.ids.lock().unwrap();
                let mut meta = store.meta.lock().unwrap();
                let mut cache = store.cache.lock().unwrap();
                let count = evs.len() as i64;
                atomic_write_bytes(&store.path, b"").map_err(|e| e.to_string())?;
                evs.clear();
                ids.clear();
                *meta = JsonlMeta {
                    cleared_before_ms: now_ms.max(0),
                    ..JsonlMeta::default()
                };
                persist_jsonl_meta(&store.meta_path, &meta);
                *cache = JournalCache::default();
                cache.initialized = true;
                if let Ok(mut m) = opencode_meta_map().lock() {
                    m.clear();
                }
                Ok(count)
            }
            #[cfg(feature = "sqlite")]
            Journal::Sqlite(store) => {
                let count = {
                    let mut conn = store.conn.lock().unwrap();
                    let tx = conn.transaction().map_err(|e| e.to_string())?;
                    let n = tx
                        .execute("DELETE FROM events", [])
                        .map_err(|e| e.to_string())?;
                    tx.execute("DELETE FROM session_titles", [])
                        .map_err(|e| e.to_string())?;
                    tx.execute("DELETE FROM session_workspaces", [])
                        .map_err(|e| e.to_string())?;
                    tx.execute("DELETE FROM session_git_diffs", [])
                        .map_err(|e| e.to_string())?;
                    tx.execute("DELETE FROM dismissed_sessions", [])
                        .map_err(|e| e.to_string())?;
                    tx.execute(
                        "INSERT INTO daemon_meta (key, value) VALUES ('cleared_before_ms', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                        rusqlite::params![now_ms.to_string()],
                    )
                    .map_err(|e| e.to_string())?;
                    tx.commit().map_err(|e| e.to_string())?;
                    let _ = conn.execute_batch(
                        "PRAGMA wal_checkpoint(TRUNCATE); VACUUM; PRAGMA wal_checkpoint(TRUNCATE);",
                    );
                    n as i64
                };
                let mut cache = store.cache.lock().unwrap();
                *cache = JournalCache::default();
                cache.initialized = true;
                if let Ok(mut m) = opencode_meta_map().lock() {
                    m.clear();
                }
                Ok(count)
            }
        }
    }

    fn all_events(&self) -> Result<Vec<EventEnvelope>, String> {
        match self {
            Journal::Jsonl(store) => Ok(store.events.lock().unwrap().clone()),
            #[cfg(feature = "sqlite")]
            Journal::Sqlite(store) => {
                let conn = store.conn.lock().unwrap();
                let mut stmt = conn
                    .prepare("SELECT envelope_json FROM events ORDER BY seq ASC")
                    .map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map([], |r| r.get::<_, String>(0))
                    .map_err(|e| e.to_string())?;
                let mut out = Vec::new();
                for row in rows {
                    let text = row.map_err(|e| e.to_string())?;
                    out.push(serde_json::from_str(&text).map_err(|e| e.to_string())?);
                }
                Ok(out)
            }
        }
    }

    /// Conservative retention helper: only prunes non-live sessions older than
    /// `max_age_days` when total stored events strictly exceed `max_events`.
    fn prune_old_events_if_needed(
        &self,
        max_events: usize,
        max_age_days: u64,
    ) -> Result<usize, String> {
        if max_events == 0 {
            return Ok(0);
        }
        #[cfg(feature = "sqlite")]
        if let Journal::Sqlite(store) = self {
            let total: usize = {
                let conn = store.conn.lock().unwrap();
                conn.query_row("SELECT COUNT(*) FROM events", [], |r| r.get::<_, i64>(0))
                    .map_err(|e| e.to_string())? as usize
            };
            if total <= max_events {
                return Ok(0);
            }
            let live_sids: HashSet<String> = self
                .cached_summaries_and_sources()
                .map(|(sums, _)| {
                    sums.into_iter()
                        .filter(|s| matches!(s.lifecycle.as_str(), "active" | "waiting_reported"))
                        .map(|s| s.session_id)
                        .collect()
                })
                .unwrap_or_default();
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            let age_ms = (max_age_days as i64).saturating_mul(86_400_000);
            let cutoff_ms = now_ms.saturating_sub(age_ms);

            let (pruned_sids, deleted_events) = {
                let mut conn = store.conn.lock().unwrap();
                let candidates: Vec<(String, String, usize)> = {
                    let mut stmt = conn
                        .prepare(
                            "SELECT session_id, MAX(observed_at), COUNT(*) FROM events GROUP BY session_id ORDER BY MAX(observed_at) ASC",
                        )
                        .map_err(|e| e.to_string())?;
                    let rows = stmt
                        .query_map([], |r| {
                            Ok((
                                r.get::<_, String>(0)?,
                                r.get::<_, String>(1)?,
                                r.get::<_, i64>(2)? as usize,
                            ))
                        })
                        .map_err(|e| e.to_string())?;
                    rows.flatten().collect()
                };
                let mut remaining = total;
                let mut to_prune: Vec<String> = Vec::new();
                for (sid, max_obs, count) in candidates {
                    if remaining <= max_events {
                        break;
                    }
                    if live_sids.contains(&sid) {
                        continue;
                    }
                    let Some(obs_ms) = parse_time_ms(&max_obs) else {
                        continue;
                    };
                    if obs_ms >= cutoff_ms {
                        continue;
                    }
                    to_prune.push(sid);
                    remaining = remaining.saturating_sub(count);
                }
                if to_prune.is_empty() {
                    return Ok(0);
                }
                let tx = conn.transaction().map_err(|e| e.to_string())?;
                let mut removed = 0usize;
                for sid in &to_prune {
                    removed += tx
                        .execute(
                            "DELETE FROM events WHERE session_id = ?1",
                            rusqlite::params![sid],
                        )
                        .map_err(|e| e.to_string())?;
                    tx.execute(
                        "DELETE FROM session_titles WHERE session_id = ?1",
                        rusqlite::params![sid],
                    )
                    .map_err(|e| e.to_string())?;
                    tx.execute(
                        "DELETE FROM session_workspaces WHERE session_id = ?1",
                        rusqlite::params![sid],
                    )
                    .map_err(|e| e.to_string())?;
                    tx.execute(
                        "DELETE FROM session_git_diffs WHERE session_id = ?1",
                        rusqlite::params![sid],
                    )
                    .map_err(|e| e.to_string())?;
                }
                tx.commit().map_err(|e| e.to_string())?;
                (to_prune, removed)
            };

            let mut cache = store.cache.lock().unwrap();
            let pruned_set: HashSet<String> = pruned_sids.iter().cloned().collect();
            for sid in &pruned_sids {
                cache.summaries_by_id.remove(sid);
                cache.remove_projection(sid);
                cache.titles.remove(sid);
                cache.workspaces.remove(sid);
                cache.git_diffs.remove(sid);
                cache.dirty_sessions.remove(sid);
            }
            cache
                .sorted_summaries
                .retain(|s| !pruned_set.contains(&s.session_id));
            cache.dirty_sources = true;
            if let Ok(mut m) = opencode_meta_map().lock() {
                for sid in &pruned_sids {
                    m.remove(sid);
                }
            }
            return Ok(deleted_events);
        }
        let _ = max_age_days;
        Ok(0)
    }

    fn events_for_session(&self, session_id: &str) -> Result<(Vec<EventEnvelope>, usize), String> {
        match self {
            Journal::Jsonl(store) => {
                let mut out: Vec<EventEnvelope> = store
                    .events
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|e| e.session_id == session_id)
                    .cloned()
                    .collect();
                let total = out.len();
                out.sort_by(|a, b| {
                    a.observed_at
                        .cmp(&b.observed_at)
                        .then(event_lifecycle_rank(a).cmp(&event_lifecycle_rank(b)))
                });
                if out.len() > MAX_EVENTS_FOR_PROJECTION {
                    let drop_n = out.len() - MAX_EVENTS_FOR_PROJECTION;
                    out.drain(0..drop_n);
                }
                Ok((out, total))
            }
            #[cfg(feature = "sqlite")]
            Journal::Sqlite(store) => {
                let conn = store.conn.lock().unwrap();
                let total: i64 = conn
                    .query_row(
                        "SELECT COUNT(*) FROM events WHERE session_id = ?1",
                        rusqlite::params![session_id],
                        |r| r.get(0),
                    )
                    .map_err(|e| e.to_string())?;
                // Fetch the newest MAX_EVENTS_FOR_PROJECTION events so long sessions stay live,
                // then reverse back into chronological ascending order.
                let mut stmt = conn
                    .prepare_cached("SELECT envelope_json FROM events WHERE session_id = ?1 ORDER BY observed_at DESC, seq DESC LIMIT ?2")
                    .map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map(
                        rusqlite::params![session_id, MAX_EVENTS_FOR_PROJECTION as i64],
                        |r| r.get::<_, String>(0),
                    )
                    .map_err(|e| e.to_string())?;
                let mut out = Vec::new();
                for row in rows {
                    let text = row.map_err(|e| e.to_string())?;
                    out.push(serde_json::from_str(&text).map_err(|e| e.to_string())?);
                }
                out.reverse();
                Ok((out, total as usize))
            }
        }
    }

    fn earliest_workspace_label_hash(&self, session_id: &str) -> Option<String> {
        match self {
            Journal::Jsonl(store) => {
                let mut evs: Vec<EventEnvelope> = store
                    .events
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|e| e.session_id == session_id)
                    .cloned()
                    .collect();
                evs.sort_by(|a, b| {
                    a.observed_at
                        .cmp(&b.observed_at)
                        .then(event_lifecycle_rank(a).cmp(&event_lifecycle_rank(b)))
                });
                evs.iter().find_map(extract_workspace_label_hash)
            }
            #[cfg(feature = "sqlite")]
            Journal::Sqlite(store) => {
                let conn = store.conn.lock().unwrap();
                let raw: String = conn
                    .query_row(
                        "SELECT envelope_json FROM events WHERE session_id = ?1 ORDER BY observed_at ASC, seq ASC LIMIT 1",
                        rusqlite::params![session_id],
                        |r| r.get(0),
                    )
                    .ok()?;
                let ev: EventEnvelope = serde_json::from_str(&raw).ok()?;
                extract_workspace_label_hash(&ev)
            }
        }
    }

    fn cached_projection(&self, session_id: &str) -> Result<Option<ReceiptProjection>, String> {
        match self {
            Journal::Jsonl(store) => {
                let (events, total) = self.events_for_session(session_id)?;
                if total == 0 {
                    return Ok(None);
                }
                let truncated = if total > MAX_EVENTS_FOR_PROJECTION {
                    Some((total as i64, MAX_EVENTS_FOR_PROJECTION as i64))
                } else {
                    None
                };
                let mut proj = project_receipt(&events, 1, truncated);
                if truncated.is_some() && proj.workspace_label_hash.is_none() {
                    if let Some(hash) = self.earliest_workspace_label_hash(session_id) {
                        backfill_workspace_label_hash(&mut proj, hash);
                    }
                }
                {
                    let mut cache = store.cache.lock().unwrap();
                    cache.put_projection(session_id.to_string(), proj.clone());
                }
                Ok(Some(proj))
            }
            #[cfg(feature = "sqlite")]
            Journal::Sqlite(store) => {
                let current_max: i64 = {
                    let conn = store.conn.lock().unwrap();
                    conn.query_row(
                        "SELECT COALESCE(MAX(seq), 0) FROM events WHERE session_id = ?1",
                        rusqlite::params![session_id],
                        |r| r.get(0),
                    )
                    .unwrap_or(0)
                };
                if current_max == 0 {
                    return Ok(None);
                }
                {
                    let mut cache = store.cache.lock().unwrap();
                    if cache.initialized
                        && !cache.dirty_sessions.contains(session_id)
                        && current_max <= cache.synced_seq
                    {
                        if let Some(proj) = cache.get_projection(session_id) {
                            return Ok(Some(proj));
                        }
                    }
                }
                let (events, total) = self.events_for_session(session_id)?;
                if total == 0 {
                    return Ok(None);
                }
                let truncated = if total > MAX_EVENTS_FOR_PROJECTION {
                    Some((total as i64, MAX_EVENTS_FOR_PROJECTION as i64))
                } else {
                    None
                };
                let mut proj = project_receipt(&events, 1, truncated);
                if truncated.is_some() && proj.workspace_label_hash.is_none() {
                    if let Some(hash) = self.earliest_workspace_label_hash(session_id) {
                        backfill_workspace_label_hash(&mut proj, hash);
                    }
                }
                {
                    let mut cache = store.cache.lock().unwrap();
                    cache.put_projection(session_id.to_string(), proj.clone());
                }
                Ok(Some(proj))
            }
        }
    }

    fn cached_summaries_and_sources(
        &self,
    ) -> Result<(Vec<SessionSummaryDto>, Vec<SourceDto>), String> {
        match self {
            Journal::Jsonl(store) => {
                let evs = store.events.lock().unwrap().clone();
                let (titles, diffs) = {
                    let meta = store.meta.lock().unwrap();
                    (meta.titles.clone(), meta.git_diffs.clone())
                };
                let mut summaries = derive_summaries(&evs);
                for s in &mut summaries {
                    if s.title.is_none() {
                        s.title = titles.get(&s.session_id).cloned();
                    }
                    apply_git_diff_to_summary(s, diffs.get(&s.session_id));
                }
                let sources = derive_sources(&evs);
                Ok((summaries, sources))
            }
            #[cfg(feature = "sqlite")]
            Journal::Sqlite(store) => {
                let db_max_seq: i64 = {
                    let conn = store.conn.lock().unwrap();
                    conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM events", [], |r| r.get(0))
                        .unwrap_or(0)
                };
                let needs_full = {
                    let cache = store.cache.lock().unwrap();
                    if cache.initialized
                        && db_max_seq == cache.synced_seq
                        && cache.dirty_sessions.is_empty()
                        && !cache.dirty_sources
                    {
                        return Ok((cache.sorted_summaries.clone(), cache.sources.clone()));
                    }
                    !cache.initialized
                };

                if needs_full {
                    let (titles, diffs, all) = {
                        let conn = store.conn.lock().unwrap();
                        let mut titles: HashMap<String, String> = HashMap::new();
                        if let Ok(mut tstmt) =
                            conn.prepare("SELECT session_id, title FROM session_titles")
                        {
                            if let Ok(trows) = tstmt.query_map([], |r| {
                                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                            }) {
                                for tr in trows.flatten() {
                                    titles.insert(tr.0, tr.1);
                                }
                            }
                        }
                        let mut diffs: HashMap<String, GitDiffSnapshot> = HashMap::new();
                        if let Ok(mut dstmt) =
                            conn.prepare("SELECT session_id, diff_json FROM session_git_diffs")
                        {
                            if let Ok(drows) = dstmt.query_map([], |r| {
                                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                            }) {
                                for dr in drows.flatten() {
                                    if let Ok(parsed) =
                                        serde_json::from_str::<GitDiffSnapshot>(&dr.1)
                                    {
                                        diffs.insert(dr.0, parsed);
                                    }
                                }
                            }
                        }
                        let mut stmt = conn
                            .prepare("SELECT envelope_json FROM events ORDER BY seq ASC")
                            .map_err(|e| e.to_string())?;
                        let rows = stmt
                            .query_map([], |r| r.get::<_, String>(0))
                            .map_err(|e| e.to_string())?;
                        let mut all = Vec::new();
                        for row in rows {
                            let text = row.map_err(|e| e.to_string())?;
                            all.push(
                                serde_json::from_str::<EventEnvelope>(&text)
                                    .map_err(|e| e.to_string())?,
                            );
                        }
                        (titles, diffs, all)
                    };
                    let mut summaries = derive_summaries(&all);
                    for s in &mut summaries {
                        if let Some(t) = titles.get(&s.session_id) {
                            s.title = Some(t.clone());
                        }
                        apply_git_diff_to_summary(s, diffs.get(&s.session_id));
                    }
                    let sources = derive_sources(&all);
                    let mut cache = store.cache.lock().unwrap();
                    cache.titles = titles;
                    cache.git_diffs = diffs;
                    cache.summaries_by_id.clear();
                    for s in &summaries {
                        cache
                            .summaries_by_id
                            .insert(s.session_id.clone(), s.clone());
                    }
                    cache.sorted_summaries = summaries.clone();
                    cache.sources = sources.clone();
                    cache.synced_seq = db_max_seq;
                    cache.dirty_sessions.clear();
                    cache.dirty_sources = false;
                    cache.initialized = true;
                    return Ok((summaries, sources));
                }

                let (mut dirty_sids, synced, dirty_sources) = {
                    let cache = store.cache.lock().unwrap();
                    (
                        cache.dirty_sessions.clone(),
                        cache.synced_seq,
                        cache.dirty_sources,
                    )
                };
                let mut new_sources_events: Vec<EventEnvelope> = Vec::new();
                {
                    let conn = store.conn.lock().unwrap();
                    if db_max_seq > synced {
                        let mut stmt = conn
                            .prepare_cached("SELECT session_id, envelope_json FROM events WHERE seq > ?1 ORDER BY seq ASC")
                            .map_err(|e| e.to_string())?;
                        let rows = stmt
                            .query_map(rusqlite::params![synced], |r| {
                                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                            })
                            .map_err(|e| e.to_string())?;
                        for r in rows.flatten() {
                            dirty_sids.insert(r.0);
                            if let Ok(ev) = serde_json::from_str::<EventEnvelope>(&r.1) {
                                new_sources_events.push(ev);
                            }
                        }
                    }
                }

                let mut updated_map: HashMap<String, SessionSummaryDto> = HashMap::new();
                for sid in &dirty_sids {
                    let (evs, total) = self.events_for_session(sid)?;
                    if total == 0 {
                        continue;
                    }
                    if let Some(summary) = derive_summaries(&evs).into_iter().next() {
                        updated_map.insert(sid.clone(), summary);
                    }
                }

                // Compute any full source rebuild before taking the cache lock so we
                // never hold the cache lock while acquiring the SQLite connection lock.
                let full_sources: Option<Vec<SourceDto>> = if dirty_sources {
                    Some(derive_sources(&self.all_events()?))
                } else {
                    None
                };

                let mut cache = store.cache.lock().unwrap();
                for (sid, mut sum) in updated_map {
                    if let Some(t) = cache.titles.get(&sid) {
                        sum.title = Some(t.clone());
                    }
                    let diff_opt = cache.git_diffs.get(&sid).cloned();
                    apply_git_diff_to_summary(&mut sum, diff_opt.as_ref());
                    cache.summaries_by_id.insert(sid.clone(), sum);
                    cache.remove_projection(&sid);
                }
                let mut sorted: Vec<SessionSummaryDto> =
                    cache.summaries_by_id.values().cloned().collect();
                sorted.sort_by(|a, b| {
                    let ao = a.last_observed_at.clone().unwrap_or_default();
                    let bo = b.last_observed_at.clone().unwrap_or_default();
                    bo.cmp(&ao).then(a.session_id.cmp(&b.session_id))
                });
                cache.sorted_summaries = sorted.clone();

                if let Some(full) = full_sources {
                    cache.sources = full;
                } else if !new_sources_events.is_empty() {
                    for src in derive_sources(&new_sources_events) {
                        if let Some(pos) = cache
                            .sources
                            .iter()
                            .position(|x| x.source_id == src.source_id)
                        {
                            let prev_health = cache.sources[pos].health.clone();
                            let prev_obs = cache.sources[pos].last_observed_at.clone();
                            let mut merged = src;
                            if merged.health == "unknown" && prev_health != "unknown" {
                                merged.health = prev_health;
                            }
                            if let (Some(a), Some(b)) = (&prev_obs, &merged.last_observed_at) {
                                if a > b {
                                    merged.last_observed_at = Some(a.clone());
                                }
                            } else if merged.last_observed_at.is_none() {
                                merged.last_observed_at = prev_obs;
                            }
                            cache.sources[pos] = merged;
                        } else {
                            cache.sources.push(src);
                        }
                    }
                }
                cache.synced_seq = db_max_seq;
                cache.dirty_sessions.clear();
                cache.dirty_sources = false;
                Ok((sorted, cache.sources.clone()))
            }
        }
    }
}

fn event_lifecycle_rank(e: &EventEnvelope) -> u8 {
    match e.event_type.as_str() {
        "session.started" => 0,
        "session.activity_observed" | "workspace.change_observed" => 1,
        "session.waiting_reported" => 2,
        "session.finished_reported" => 3,
        _ => 1,
    }
}

fn derive_summaries(all: &[EventEnvelope]) -> Vec<SessionSummaryDto> {
    let mut order: Vec<String> = Vec::new();
    let mut by_session: HashMap<String, Vec<EventEnvelope>> = HashMap::new();
    for ev in all {
        if !by_session.contains_key(&ev.session_id) {
            order.push(ev.session_id.clone());
        }
        by_session
            .entry(ev.session_id.clone())
            .or_default()
            .push(ev.clone());
    }
    let mut out: Vec<SessionSummaryDto> = Vec::new();
    for sid in &order {
        let journal_events = &by_session[sid];
        let mut sorted = journal_events.clone();
        sorted.sort_by(|a, b| {
            a.observed_at
                .cmp(&b.observed_at)
                .then(event_lifecycle_rank(a).cmp(&event_lifecycle_rank(b)))
        });
        let proj = project_receipt(&sorted, 1, None);
        let first = sorted.first();
        let started_at = first.and_then(|e| {
            let cand = e
                .source_at
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| e.observed_at.clone());
            if cand.is_empty() {
                None
            } else {
                Some(cand)
            }
        });
        let finished_at = sorted
            .iter()
            .rev()
            .find(|e| e.event_type == "session.finished_reported")
            .and_then(|e| non_empty_str(&e.observed_at));
        let source_adapter_id = first.and_then(|e| {
            if e.source.adapter_id.is_empty() {
                None
            } else {
                Some(e.source.adapter_id.clone())
            }
        });
        out.push(SessionSummaryDto {
            session_id: sid.clone(),
            lifecycle: proj.lifecycle,
            lifecycle_certainty: proj.lifecycle_certainty,
            title: None,
            workspace_label_hash: proj.workspace_label_hash,
            started_at,
            last_observed_at: proj.last_observed_at,
            finished_at,
            health: proj.health,
            association_confidence: "unknown".to_string(),
            source_adapter_id,
            git_branch: None,
            diff_added: None,
            diff_deleted: None,
            diff_files: None,
            model_label: None,
            waiting_kind: proj.waiting_kind,
            waiting_detail: proj.waiting_detail,
            sub_state: proj.sub_state,
            parent_session_id: None,
            latest_prompt: None,
            current_action_label: None,
            current_action_detail: None,
            todo_done: None,
            todo_total: None,
            context_tokens: None,
            turn_started_at: None,
        });
    }
    out.sort_by(|a, b| {
        let ao = a.last_observed_at.clone().unwrap_or_default();
        let bo = b.last_observed_at.clone().unwrap_or_default();
        bo.cmp(&ao).then(a.session_id.cmp(&b.session_id))
    });
    out
}

fn derive_sources(all: &[EventEnvelope]) -> Vec<SourceDto> {
    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, Vec<EventEnvelope>> = HashMap::new();
    for ev in all {
        let sid = source_id_for(&ev.source);
        if !groups.contains_key(&sid) {
            order.push(sid.clone());
        }
        groups.entry(sid).or_default().push(ev.clone());
    }
    let mut out = Vec::new();
    for sid in &order {
        let evs = &groups[sid];
        let last = evs.last().unwrap();
        let mut health_state = "unknown".to_string();
        for ev in evs {
            if ev.event_type == "source.health_changed" {
                if let Some(h) = payload_obj(ev)
                    .and_then(|p| p.get("health"))
                    .and_then(Value::as_str)
                {
                    if ADAPTER_HEALTH_VALUES.contains(&h) {
                        health_state = h.to_string();
                    }
                }
            }
        }
        let last_observed = evs
            .iter()
            .map(|e| e.observed_at.clone())
            .filter(|s| !s.is_empty())
            .max();
        out.push(SourceDto {
            source_id: sid.clone(),
            adapter_id: last.source.adapter_id.clone(),
            adapter_version: last.source.adapter_version.clone(),
            agent_version: last.source.agent_version.clone(),
            source_kind: last.source.source_kind.clone(),
            source_ref_hash: last.source.source_ref_hash.clone(),
            health: to_adapter_health(&health_state),
            last_observed_at: last_observed,
            capabilities: None,
        });
    }
    out
}

fn ok_response(id: &str, result: Value) -> Value {
    json!({"id": id, "ok": true, "result": result})
}
fn err_response(id: &str, code: &str, message: &str) -> Value {
    json!({"id": id, "ok": false, "error": {"code": code, "message": message}})
}
fn bad_request(id: &str, message: &str) -> Value {
    err_response(id, "bad_request", message)
}

fn params_absent_or_empty(params: Option<&Value>) -> bool {
    match params {
        None => true,
        Some(p) => p.as_object().map(|o| o.is_empty()).unwrap_or(false),
    }
}

fn valid_session_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 256 && !s.chars().any(|c| c.is_control())
}

fn valid_workspace_dir(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.encode_utf16().count() > 1024 {
        return false;
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return false;
    }
    let p = Path::new(trimmed);
    p.is_absolute() && p.is_dir()
}

fn session_id_param(pobj: &serde_json::Map<String, Value>, id: &str) -> Result<String, Value> {
    for key in pobj.keys() {
        if key != "session_id" {
            return Err(bad_request(id, "params has unknown field"));
        }
    }
    match pobj.get("session_id").and_then(Value::as_str) {
        Some(s) if valid_session_id(s) => Ok(s.to_string()),
        _ => Err(bad_request(
            id,
            "params.session_id must be a non-empty string",
        )),
    }
}

fn find_trusted_editor() -> Option<std::path::PathBuf> {
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let base = Path::new(local.trim()).join("Programs");
        candidates.push(base.join("Microsoft VS Code").join("Code.exe"));
        candidates.push(base.join("cursor").join("Cursor.exe"));
        candidates.push(base.join("Windsurf").join("Windsurf.exe"));
    }
    if let Ok(pf) = std::env::var("ProgramFiles") {
        let base = Path::new(pf.trim());
        candidates.push(base.join("Microsoft VS Code").join("Code.exe"));
        candidates.push(base.join("Cursor").join("Cursor.exe"));
    }
    for c in candidates {
        if c.is_absolute() && c.is_file() {
            return Some(c);
        }
    }
    // Only bare .exe names from absolute PATH entries; never execute .cmd/.bat shims.
    let names = ["code.exe", "cursor.exe", "windsurf.exe"];
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            if !dir.is_absolute() {
                continue;
            }
            for name in names {
                let c = dir.join(name);
                if c.is_file() {
                    return Some(c);
                }
            }
        }
    }
    None
}

fn system_explorer_exe() -> Option<std::path::PathBuf> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_string());
    let p = Path::new(windir.trim()).join("explorer.exe");
    if p.is_absolute() && p.is_file() {
        Some(p)
    } else {
        None
    }
}

fn handle_line(
    line: &[u8],
    journal: &Journal,
    ingest_stats: &Mutex<Option<IngestStats>>,
    multi_reg: &Mutex<adapters::MultiTailRegistry>,
) -> (String, bool) {
    let text = match std::str::from_utf8(line) {
        Ok(t) => t.trim_end_matches(['\n', '\r']),
        Err(_) => {
            return (
                err_response(UNKNOWN_ID, "bad_request", "Request line is not valid UTF-8")
                    .to_string(),
                false,
            )
        }
    };
    if text.trim().is_empty() {
        return (
            err_response(UNKNOWN_ID, "bad_request", "Empty request line").to_string(),
            false,
        );
    }
    let value: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(_) => {
            return (
                err_response(UNKNOWN_ID, "bad_request", "Request is not valid JSON").to_string(),
                false,
            )
        }
    };
    let obj = match value.as_object() {
        Some(o) => o,
        None => {
            return (
                bad_request(UNKNOWN_ID, "Request must be a JSON object").to_string(),
                false,
            )
        }
    };
    let id = match obj.get("id").and_then(Value::as_str) {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => {
            return (
                bad_request(UNKNOWN_ID, "Request id must be a non-empty string").to_string(),
                false,
            )
        }
    };
    let method = match obj.get("method").and_then(Value::as_str) {
        Some(m) => m.to_string(),
        _ => {
            return (
                bad_request(&id, "Request method must be a string").to_string(),
                false,
            )
        }
    };
    let params: Option<&Value> = obj.get("params");
    match method.as_str() {
        "ping" => {
            if !params_absent_or_empty(params) {
                return (
                    bad_request(&id, "ping params must be absent or {}").to_string(),
                    false,
                );
            }
            (
                ok_response(&id, json!({"pong": true, "version": 1})).to_string(),
                false,
            )
        }
        "get_app_status" => {
            if !params_absent_or_empty(params) {
                return (
                    bad_request(&id, "get_app_status params must be absent or {}").to_string(),
                    false,
                );
            }
            match journal.cached_summaries_and_sources() {
                Ok((sessions, sources)) => {
                    let dto = AppStatusDto {
                        version: 1,
                        ready: true,
                        source_count: sources.len() as i64,
                        session_count: sessions.len() as i64,
                        last_observed_at: sessions.first().and_then(|s| s.last_observed_at.clone()),
                    };
                    (
                        ok_response(&id, serde_json::to_value(&dto).unwrap_or(Value::Null))
                            .to_string(),
                        false,
                    )
                }
                Err(e) => (err_response(&id, "internal_error", &e).to_string(), false),
            }
        }
        "list_sessions" => {
            let mut limit: usize = 50;
            let mut cursor: Option<String> = None;
            if let Some(p) = params {
                let pobj = match p.as_object() {
                    Some(o) => o,
                    None => {
                        return (
                            bad_request(&id, "list_sessions params must be an object").to_string(),
                            false,
                        )
                    }
                };
                for key in pobj.keys() {
                    if key != "limit" && key != "cursor" {
                        return (
                            bad_request(&id, "list_sessions params has unknown field").to_string(),
                            false,
                        );
                    }
                }
                if let Some(l) = pobj.get("limit") {
                    match l.as_u64() {
                        Some(n) if (1..=200).contains(&n) => limit = n as usize,
                        _ => {
                            return (
                                bad_request(
                                    &id,
                                    "list_sessions limit must be an integer in 1..=200",
                                )
                                .to_string(),
                                false,
                            )
                        }
                    }
                }
                if let Some(c) = pobj.get("cursor") {
                    match c.as_str() {
                        Some(s) if !s.is_empty() => cursor = Some(s.to_string()),
                        _ => {
                            return (
                                bad_request(
                                    &id,
                                    "list_sessions cursor must be a non-empty session_id string",
                                )
                                .to_string(),
                                false,
                            )
                        }
                    }
                }
            }
            match journal.cached_summaries_and_sources() {
                Ok((mut summaries, _)) => {
                    if let Some(cur) = &cursor {
                        match summaries.iter().position(|s| &s.session_id == cur) {
                            Some(pos) => summaries = summaries[pos + 1..].to_vec(),
                            None => return (bad_request(&id, "Invalid cursor").to_string(), false),
                        }
                    }
                    summaries.truncate(limit);
                    for s in &mut summaries {
                        apply_opencode_meta_to_summary(s);
                    }
                    (
                        ok_response(&id, serde_json::to_value(&summaries).unwrap_or(Value::Null))
                            .to_string(),
                        false,
                    )
                }
                Err(e) => (err_response(&id, "internal_error", &e).to_string(), false),
            }
        }
        "get_receipt" | "export_receipt_markdown" | "export_resume_prompt" => {
            let pobj = match params.and_then(Value::as_object) {
                Some(o) => o.clone(),
                None => {
                    return (
                        bad_request(&id, "params.session_id is required").to_string(),
                        false,
                    )
                }
            };
            let session_id = match session_id_param(&pobj, &id) {
                Ok(s) => s,
                Err(v) => return (v.to_string(), false),
            };
            match journal.cached_projection(&session_id) {
                Ok(None) => (
                    err_response(&id, "not_found", "Session not found").to_string(),
                    false,
                ),
                Ok(Some(proj)) => {
                    let gdiff = journal.get_session_git_diff(&session_id);
                    if method == "get_receipt" {
                        let mut dto = projection_to_dto(&proj);
                        if let Some(d) = gdiff {
                            dto.git_branch = d.branch.clone();
                            dto.diff_stat = Some(d);
                        }
                        apply_opencode_meta_to_receipt(&mut dto);
                        (
                            ok_response(&id, serde_json::to_value(dto).unwrap_or(Value::Null))
                                .to_string(),
                            false,
                        )
                    } else if method == "export_receipt_markdown" {
                        let sum_title = journal
                            .cached_summaries_and_sources()
                            .ok()
                            .and_then(|(sums, _)| {
                                sums.into_iter()
                                    .find(|s| s.session_id == session_id)
                                    .and_then(|s| s.title)
                            })
                            .filter(|t| !t.trim().is_empty());
                        let title =
                            sum_title.unwrap_or_else(|| format!("Agent work receipt {session_id}"));
                        let md = generate_handoff(&proj, &title, gdiff.as_ref());
                        (ok_response(&id, json!({"markdown": md})).to_string(), false)
                    } else {
                        let (sum_title, sum_adapter) = journal
                            .cached_summaries_and_sources()
                            .ok()
                            .and_then(|(sums, _)| {
                                sums.into_iter()
                                    .find(|s| s.session_id == session_id)
                                    .map(|s| (s.title, s.source_adapter_id))
                            })
                            .unwrap_or((None, None));
                        let prompt = generate_resume_prompt(
                            &proj,
                            sum_title.as_deref(),
                            sum_adapter.as_deref(),
                            gdiff.as_ref(),
                        );
                        (
                            ok_response(
                                &id,
                                json!({
                                    "prompt": prompt,
                                    "branch": gdiff.as_ref().and_then(|d| d.branch.clone()),
                                    "added": gdiff.as_ref().map(|d| d.added),
                                    "deleted": gdiff.as_ref().map(|d| d.deleted),
                                    "files_changed": gdiff.as_ref().map(|d| d.files_changed),
                                }),
                            )
                            .to_string(),
                            false,
                        )
                    }
                }
                Err(e) => (err_response(&id, "internal_error", &e).to_string(), false),
            }
        }
        "list_sources" => {
            if !params_absent_or_empty(params) {
                return (
                    bad_request(&id, "list_sources params must be absent or {}").to_string(),
                    false,
                );
            }
            match journal.cached_summaries_and_sources() {
                Ok((_, sources)) => (
                    ok_response(&id, serde_json::to_value(&sources).unwrap_or(Value::Null))
                        .to_string(),
                    false,
                ),
                Err(e) => (err_response(&id, "internal_error", &e).to_string(), false),
            }
        }
        "get_adapter_health" => {
            let pobj = match params.and_then(Value::as_object) {
                Some(o) => o.clone(),
                None => {
                    return (
                        bad_request(&id, "params.adapter_id is required").to_string(),
                        false,
                    )
                }
            };
            for key in pobj.keys() {
                if key != "adapter_id" {
                    return (
                        bad_request(&id, "params has unknown field").to_string(),
                        false,
                    );
                }
            }
            let adapter_id = match pobj.get("adapter_id").and_then(Value::as_str) {
                Some(s) if !s.is_empty() => s.to_string(),
                _ => {
                    return (
                        bad_request(&id, "params.adapter_id must be a non-empty string")
                            .to_string(),
                        false,
                    )
                }
            };
            let multi_st = multi_reg
                .lock()
                .unwrap()
                .adapter_stats
                .get(&adapter_id)
                .cloned();
            let stats_snapshot = multi_st.or_else(|| {
                if adapter_id == ADAPTER_ID {
                    ingest_stats.lock().unwrap().clone()
                } else {
                    None
                }
            });
            let src = journal
                .cached_summaries_and_sources()
                .ok()
                .and_then(|(_, sources)| sources.into_iter().find(|s| s.adapter_id == adapter_id));
            let (lo, sref) = match &src {
                Some(s) => (s.last_observed_at.clone(), Some(s.source_ref_hash.clone())),
                None => (None, None),
            };
            let (health, last_ingest_value) = match &stats_snapshot {
                None => ("unavailable".to_string(), None),
                Some(st) => {
                    let h = if st.errors > 0 { "degraded" } else { "healthy" }.to_string();
                    (h, Some(serde_json::to_value(st).unwrap_or(Value::Null)))
                }
            };
            let known_adapter =
                adapter_id == ADAPTER_ID || stats_snapshot.is_some() || src.is_some();
            let caps = if known_adapter {
                adapters::capabilities_for_adapter(&adapter_id)
            } else {
                adapters::capabilities_for_adapter("__unknown__")
            };
            let dto = AdapterHealthDto {
                adapter_id: adapter_id.clone(),
                adapter_version: if known_adapter {
                    Some(ADAPTER_VERSION.to_string())
                } else {
                    None
                },
                health,
                last_observed_at: lo,
                source_ref_hash: sref,
                capabilities: caps,
                last_ingest: last_ingest_value,
            };
            (
                ok_response(&id, serde_json::to_value(&dto).unwrap_or(Value::Null)).to_string(),
                false,
            )
        }
        "delete_session" => {
            let pobj = match params.and_then(Value::as_object) {
                Some(o) => o.clone(),
                None => {
                    return (
                        bad_request(&id, "params.session_id is required").to_string(),
                        false,
                    )
                }
            };
            let session_id = match session_id_param(&pobj, &id) {
                Ok(s) => s,
                Err(v) => return (v.to_string(), false),
            };
            match journal.delete_session(&session_id) {
                Ok(deleted) => (
                    ok_response(&id, json!({"deleted": deleted})).to_string(),
                    false,
                ),
                Err(e) => (err_response(&id, "internal_error", &e).to_string(), false),
            }
        }
        "delete_all_local_history" => {
            if !params_absent_or_empty(params) {
                return (
                    bad_request(&id, "delete_all_local_history params must be absent or {}")
                        .to_string(),
                    false,
                );
            }
            match journal.delete_all_local_history() {
                Ok(deleted_events) => {
                    {
                        let mut reg = multi_reg.lock().unwrap();
                        reg.git_snapshots.clear();
                        reg.git_repo_files.clear();
                        reg.git_session_sigs.clear();
                        reg.git_backoffs.clear();
                        reg.git_epoch = reg.git_epoch.wrapping_add(1);
                    }
                    (
                        ok_response(&id, json!({"deleted_events": deleted_events})).to_string(),
                        false,
                    )
                }
                Err(e) => (err_response(&id, "internal_error", &e).to_string(), false),
            }
        }
        "open_workspace" => {
            let pobj = match params.and_then(Value::as_object) {
                Some(o) => o.clone(),
                None => {
                    return (
                        bad_request(&id, "params.session_id is required").to_string(),
                        false,
                    )
                }
            };
            for key in pobj.keys() {
                if key != "session_id" && key != "mode" {
                    return (
                        bad_request(&id, "params has unknown field").to_string(),
                        false,
                    );
                }
            }
            let session_id = match pobj.get("session_id").and_then(Value::as_str) {
                Some(s) if valid_session_id(s) => s.to_string(),
                _ => {
                    return (
                        bad_request(&id, "params.session_id must be a non-empty string")
                            .to_string(),
                        false,
                    )
                }
            };
            let mode = match pobj.get("mode") {
                None => "folder",
                Some(Value::String(m)) if m == "folder" || m == "editor" => m.as_str(),
                _ => {
                    return (
                        bad_request(&id, "params.mode must be \"folder\" or \"editor\"")
                            .to_string(),
                        false,
                    )
                }
            };
            match journal.get_session_workspace(&session_id) {
                Some(cwd) if valid_workspace_dir(&cwd) => {
                    use std::os::windows::process::CommandExt;
                    let editor_exe = if mode == "editor" {
                        find_trusted_editor()
                    } else {
                        None
                    };
                    let exe = editor_exe.or_else(system_explorer_exe);
                    let Some(exe) = exe else {
                        return (
                            err_response(
                                &id,
                                "internal_error",
                                "No trusted file browser or editor executable found",
                            )
                            .to_string(),
                            false,
                        );
                    };
                    let launched = std::process::Command::new(&exe)
                        .arg(&cwd)
                        .creation_flags(0x0800_0000)
                        .spawn();
                    match launched {
                        Ok(_) => (
                            ok_response(&id, json!({"opened": true, "mode": mode})).to_string(),
                            false,
                        ),
                        Err(e) => (
                            err_response(&id, "internal_error", &format!("open failed: {e}"))
                                .to_string(),
                            false,
                        ),
                    }
                }
                _ => (
                    err_response(
                        &id,
                        "not_found",
                        "Workspace directory unavailable for this session",
                    )
                    .to_string(),
                    false,
                ),
            }
        }
        _ => (
            err_response(&id, "method_not_found", "Unknown method").to_string(),
            false,
        ),
    }
}

struct PipeConn {
    handle: HANDLE,
    event: HANDLE,
    ov: Box<OVERLAPPED>,
}

impl PipeConn {
    fn new(handle: HANDLE) -> Option<Self> {
        let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if event.is_null() {
            return None;
        }
        let mut ov = Box::new(unsafe { std::mem::zeroed::<OVERLAPPED>() });
        ov.hEvent = event;
        Some(Self { handle, event, ov })
    }

    unsafe fn begin_op(&mut self) {
        ResetEvent(self.event);
        std::ptr::write_bytes(self.ov.as_mut(), 0, 1);
        self.ov.hEvent = self.event;
    }

    unsafe fn wait_pending(&mut self, timeout_ms: u32) -> io::Result<u32> {
        let wait = WaitForSingleObject(self.event, timeout_ms);
        if wait == WAIT_OBJECT_0 {
            let mut n: u32 = 0;
            if GetOverlappedResult(self.handle, self.ov.as_mut(), &mut n, 0) == 0 {
                return Err(io::Error::from_raw_os_error(GetLastError() as i32));
            }
            return Ok(n);
        }
        let wait_err = GetLastError();
        CancelIoEx(self.handle, self.ov.as_mut());
        let mut n: u32 = 0;
        // Wait for the canceled operation to release the OVERLAPPED/buffer before reuse.
        let _ = GetOverlappedResult(self.handle, self.ov.as_mut(), &mut n, 1);
        if wait == WAIT_TIMEOUT {
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "pipe I/O timed out",
            ))
        } else {
            Err(io::Error::from_raw_os_error(wait_err as i32))
        }
    }

    fn read_into(&mut self, out: &mut Vec<u8>, timeout_ms: u32) -> io::Result<usize> {
        let mut buf = [0u8; 8192];
        unsafe {
            self.begin_op();
            let mut n: u32 = 0;
            let ok = ReadFile(
                self.handle,
                buf.as_mut_ptr(),
                buf.len() as u32,
                &mut n,
                self.ov.as_mut(),
            );
            if ok == 0 {
                let err = GetLastError();
                if err != ERROR_IO_PENDING {
                    if err == ERROR_BROKEN_PIPE || err == ERROR_PIPE_NOT_CONNECTED {
                        return Ok(0);
                    }
                    return Err(io::Error::from_raw_os_error(err as i32));
                }
                n = self.wait_pending(timeout_ms)?;
            }
            let n = n as usize;
            out.extend_from_slice(&buf[..n]);
            Ok(n)
        }
    }

    fn write_all_timeout(&mut self, mut data: &[u8], timeout_ms: u32) -> io::Result<()> {
        while !data.is_empty() {
            let chunk = &data[..data.len().min(16 * 1024)];
            unsafe {
                self.begin_op();
                let mut n: u32 = 0;
                let ok = WriteFile(
                    self.handle,
                    chunk.as_ptr(),
                    chunk.len() as u32,
                    &mut n,
                    self.ov.as_mut(),
                );
                if ok == 0 {
                    let err = GetLastError();
                    if err != ERROR_IO_PENDING {
                        return Err(io::Error::from_raw_os_error(err as i32));
                    }
                    n = self.wait_pending(timeout_ms)?;
                }
                if n == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::WriteZero,
                        "pipe write returned 0 bytes",
                    ));
                }
                data = &data[n as usize..];
            }
        }
        Ok(())
    }
}

impl Drop for PipeConn {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.event);
            CloseHandle(self.handle);
        }
    }
}

fn connect_pipe_with_timeout(handle: HANDLE, timeout_ms: u32) -> bool {
    let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
    if event.is_null() {
        return false;
    }
    let mut ov = unsafe { std::mem::zeroed::<OVERLAPPED>() };
    ov.hEvent = event;
    let mut ok = false;
    unsafe {
        let r = ConnectNamedPipe(handle, &mut ov);
        if r != 0 {
            ok = true;
        } else {
            let err = GetLastError();
            if err == ERROR_PIPE_CONNECTED {
                ok = true;
            } else if err == ERROR_IO_PENDING {
                let wait = WaitForSingleObject(event, timeout_ms);
                if wait == WAIT_OBJECT_0 {
                    let mut n = 0u32;
                    ok = GetOverlappedResult(handle, &ov, &mut n, 0) != 0;
                } else {
                    CancelIoEx(handle, &ov);
                    let mut n = 0u32;
                    let _ = GetOverlappedResult(handle, &ov, &mut n, 1);
                }
            }
        }
        CloseHandle(event);
    }
    ok
}

fn serve_pipe_connection(
    mut conn: PipeConn,
    journal: &Journal,
    ingest_stats: &Mutex<Option<IngestStats>>,
    multi_reg: &Mutex<adapters::MultiTailRegistry>,
) -> io::Result<()> {
    let mut pending: Vec<u8> = Vec::new();
    let mut requests = 0usize;
    loop {
        while let Some(pos) = pending.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = pending.drain(..=pos).collect();
            let content = &line[..line.len() - 1];
            if content.len() <= 2 && content.iter().all(|b| matches!(b, b'\r' | b' ' | b'\t')) {
                continue;
            }
            let (response, close_after) = handle_line(content, journal, ingest_stats, multi_reg);
            conn.write_all_timeout(response.as_bytes(), PIPE_WRITE_TIMEOUT_MS)?;
            conn.write_all_timeout(b"\n", PIPE_WRITE_TIMEOUT_MS)?;
            requests += 1;
            if close_after || requests >= MAX_REQUESTS_PER_CONNECTION {
                return Ok(());
            }
        }
        if pending.len() > MAX_LINE_BYTES {
            let line = err_response(
                UNKNOWN_ID,
                "message_too_large",
                "Request line exceeds 1 MiB",
            )
            .to_string();
            let _ = conn.write_all_timeout(line.as_bytes(), PIPE_WRITE_TIMEOUT_MS);
            let _ = conn.write_all_timeout(b"\n", PIPE_WRITE_TIMEOUT_MS);
            return Ok(());
        }
        match conn.read_into(&mut pending, PIPE_READ_TIMEOUT_MS) {
            Ok(0) => return Ok(()),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::TimedOut => return Ok(()),
            Err(e) => return Err(e),
        }
    }
}

const ADAPTER_ID: &str = "opencode";
const ADAPTER_VERSION: &str = "0.1.0";
const MAX_PATHS_PER_CHANGE: usize = 200;
const MAX_PATH_UTF16: usize = 1024;
const HASH_TRUNCATED_HEX_CHARS: usize = 32;

fn truncated_sha256_hex(value: &str) -> String {
    sha256_hex(value)[..HASH_TRUNCATED_HEX_CHARS].to_string()
}
fn derive_workspace_label_hash(workspace_value: &str) -> String {
    truncated_sha256_hex(workspace_value)
}

fn civil_from_days(z_in: i64) -> (i64, i64, i64) {
    let z = z_in + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn format_iso_ms(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    let rem = ms.rem_euclid(86_400_000);
    let (y, mo, d) = civil_from_days(days);
    let hh = rem / 3_600_000;
    let mm = (rem % 3_600_000) / 60_000;
    let ss = (rem % 60_000) / 1000;
    let mmm = rem % 1000;
    format!("{y:04}-{mo:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}.{mmm:03}Z")
}

fn now_iso() -> String {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    format_iso_ms(ms)
}

fn valid_path_str(s: &str) -> Option<String> {
    if !s.is_empty() && s.encode_utf16().count() <= MAX_PATH_UTF16 {
        Some(s.to_string())
    } else {
        None
    }
}

fn live_tail_watch_enabled() -> bool {
    match std::env::var("AWR_RUST_WATCH") {
        Ok(v) => {
            let t = v.trim().to_ascii_lowercase();
            !(t == "0" || t == "false" || t == "off" || t == "no")
        }
        Err(_) => true,
    }
}

fn fnv1a32_hex(s: &str) -> String {
    let mut h: u32 = 0x811c9dc5;
    for &b in s.as_bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x01000193);
    }
    format!("{h:08x}")
}

fn open_daemon_update_event(pipe_name: &str) -> Option<windows_sys::Win32::Foundation::HANDLE> {
    use windows_sys::Win32::System::Threading::CreateEventW;
    let bare = pipe_name.trim_start_matches(r"\\.\pipe\");
    let ev_name = format!(r"Local\AwrDaemonUpdate_{}", fnv1a32_hex(bare));
    let wide = wide_null(&ev_name);
    let h = unsafe { CreateEventW(std::ptr::null(), 0, 0, wide.as_ptr()) };
    if h.is_null() {
        None
    } else {
        Some(h)
    }
}

fn parse_retention_config() -> (usize, u64) {
    let max_events = std::env::var("AWR_RUST_MAX_EVENTS")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(DEFAULT_MAX_SQLITE_EVENTS);
    let max_age_days = std::env::var("AWR_RUST_RETENTION_DAYS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_RETENTION_DAYS);
    (max_events, max_age_days)
}

fn start_auto_watcher(
    journal: Arc<Journal>,
    registry: Arc<Mutex<adapters::MultiTailRegistry>>,
    initial_homes: adapters::DiscoveredHomes,
    pipe_name: String,
    auto_discover: bool,
) {
    let wait_ms = match std::env::var("AWR_RUST_WATCH_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
    {
        Some(ms) => ms.clamp(100, 30_000),
        None => 15_000,
    };
    let (max_events, retention_days) = parse_retention_config();
    eprintln!(
        "AUTO_WATCH enabled wait_ms={wait_ms} dirs={} auto_discover={auto_discover}",
        initial_homes.watch_targets.len()
    );
    std::thread::spawn(move || {
        let mut watcher = watcher::MultiDirWatcher::new();
        let mut cached_homes = initial_homes;
        let mut last_discover = std::time::Instant::now();
        let mut last_git_probe = std::time::Instant::now();
        let mut last_prune = std::time::Instant::now();
        let update_ev = open_daemon_update_event(&pipe_name);
        let enabled = adapters::enabled_adapters();
        let signal_update = |ev: Option<windows_sys::Win32::Foundation::HANDLE>| {
            if let Some(h) = ev {
                unsafe {
                    windows_sys::Win32::System::Threading::SetEvent(h);
                }
            }
        };
        loop {
            watcher.sync_targets(&cached_homes.watch_targets);
            let triggered = watcher.wait_for_change(wait_ms);
            let mut signaled = false;
            let mut spool_ins = 0usize;
            if enabled.opencode {
                spool_ins = adapters::ingest_opencode_spool_fast(&journal, &registry);
                if spool_ins > 0 {
                    signal_update(update_ev);
                    signaled = true;
                }
            }
            if auto_discover {
                if !triggered || last_discover.elapsed() >= std::time::Duration::from_secs(30) {
                    cached_homes = adapters::discover_local_homes();
                    last_discover = std::time::Instant::now();
                }
                let db_ins =
                    adapters::ingest_opencode_dbs_with_homes(&journal, &registry, &cached_homes);
                if db_ins > 0 && !signaled {
                    signal_update(update_ev);
                    signaled = true;
                }
                // Run git probing off the hot spool/DB ingestion path and without holding
                // the registry mutex across subprocess execution.
                let git_due = !triggered
                    || last_git_probe.elapsed() >= std::time::Duration::from_secs(2)
                    || (spool_ins == 0 && db_ins == 0);
                if git_due {
                    let git_ins =
                        adapters::corroborate_git_workspaces_detached(&journal, &registry);
                    last_git_probe = std::time::Instant::now();
                    if git_ins > 0 && !signaled {
                        signal_update(update_ev);
                    }
                }
                if !triggered && last_prune.elapsed() >= std::time::Duration::from_secs(3600) {
                    let _ = journal.prune_old_events_if_needed(max_events, retention_days);
                    last_prune = std::time::Instant::now();
                }
            }
        }
    });
}

fn resolve_default_journal_path() -> String {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let t = local.trim();
        if !t.is_empty() {
            return Path::new(t)
                .join("AgentWorkReceipt")
                .join("journal.sqlite")
                .to_string_lossy()
                .into_owned();
        }
    }
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        let t = home.trim();
        if !t.is_empty() {
            return Path::new(t)
                .join(".agent-work-receipt")
                .join("journal.sqlite")
                .to_string_lossy()
                .into_owned();
        }
    }
    std::env::temp_dir()
        .join("agent-work-receipt-journal.sqlite")
        .to_string_lossy()
        .into_owned()
}

fn acquire_daemon_mutex(pipe_name: &str) -> bool {
    use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
    let name = format!("Local\\AwrDaemon_{}", truncated_sha256_hex(pipe_name));
    let wide = wide_null(&name);
    unsafe {
        let handle = CreateMutexW(std::ptr::null(), 0, wide.as_ptr());
        if handle.is_null() {
            return true;
        }
        let r = WaitForSingleObject(handle, 0);
        if r == windows_sys::Win32::Foundation::WAIT_OBJECT_0
            || r == windows_sys::Win32::Foundation::WAIT_ABANDONED
        {
            true
        } else {
            windows_sys::Win32::Foundation::CloseHandle(handle);
            false
        }
    }
}

fn journal_path_from_env() -> Result<String, String> {
    match std::env::var("AWR_RUST_JOURNAL") {
        Ok(v) if !v.trim().is_empty() => Ok(v),
        _ => Err("AWR_RUST_JOURNAL is required (journal file/db path)".to_string()),
    }
}

fn run_append(envelopes_path: &str) -> i32 {
    let journal_path = match journal_path_from_env() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("awr-daemon: --append: {e}");
            return 2;
        }
    };
    let meta_len = std::fs::metadata(envelopes_path)
        .map(|m| m.len())
        .unwrap_or(u64::MAX);
    if meta_len > 32 * 1024 * 1024 {
        eprintln!("awr-daemon: --append envelopes file exceeds 32 MiB limit");
        return 1;
    }
    let text = match std::fs::read_to_string(envelopes_path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("awr-daemon: --append cannot read '{envelopes_path}': {e}");
            return 1;
        }
    };
    let envelopes: Vec<EventEnvelope> = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("awr-daemon: --append envelopes file is not a JSON array of envelopes: {e}");
            return 1;
        }
    };
    let journal = match Journal::open(&journal_path) {
        Ok(j) => j,
        Err(e) => {
            eprintln!("awr-daemon: --append journal open failed: {e}");
            return 1;
        }
    };
    let outcome = journal.append_envelopes(&envelopes);
    let rejected_empty = outcome.rejected.is_empty();
    println!(
        "APPEND_RESULT {}",
        json!({"inserted": outcome.inserted, "duplicates": outcome.duplicates, "rejected": outcome.rejected})
    );
    if rejected_empty {
        0
    } else {
        1
    }
}

fn wide_null(s: &str) -> Vec<u16> {
    let mut v: Vec<u16> = s.encode_utf16().collect();
    v.push(0);
    v
}

fn run_dump_events() -> i32 {
    let journal_path = match journal_path_from_env() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("awr-daemon: --dump-events: {e}");
            return 2;
        }
    };
    let journal = match Journal::open(&journal_path) {
        Ok(j) => j,
        Err(e) => {
            eprintln!("awr-daemon: --dump-events journal open failed: {e}");
            return 1;
        }
    };
    match journal.all_events() {
        Ok(events) => {
            for ev in &events {
                println!("{}", serde_json::to_string(ev).unwrap_or_default());
            }
            let _ = io::stdout().flush();
            0
        }
        Err(e) => {
            eprintln!("awr-daemon: --dump-events failed: {e}");
            1
        }
    }
}

fn current_user_sid_string() -> Option<String> {
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_USER};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), 0x0008, &mut token) == 0 {
            return None;
        }
        let mut needed: u32 = 0;
        let _ = GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed);
        if needed == 0 {
            CloseHandle(token);
            return None;
        }
        // TOKEN_USER contains pointers, so the buffer must be pointer-aligned.
        let words = (needed as usize).div_ceil(std::mem::size_of::<usize>());
        let mut buf: Vec<usize> = vec![0; words.max(1)];
        let ok = GetTokenInformation(
            token,
            TokenUser,
            buf.as_mut_ptr() as *mut std::ffi::c_void,
            needed,
            &mut needed,
        );
        CloseHandle(token);
        if ok == 0 {
            return None;
        }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let sid = user.User.Sid;
        let mut pw: windows_sys::core::PWSTR = std::ptr::null_mut();
        if ConvertSidToStringSidW(sid, &mut pw) == 0 || pw.is_null() {
            return None;
        }
        let mut len = 0usize;
        while *pw.add(len) != 0 {
            len += 1;
        }
        let wide_slice = std::slice::from_raw_parts(pw, len);
        let out = String::from_utf16_lossy(wide_slice);
        LocalFree(pw as *mut std::ffi::c_void);
        Some(out)
    }
}

struct ActiveClientGuard;
impl Drop for ActiveClientGuard {
    fn drop(&mut self) {
        ACTIVE_PIPE_CLIENTS.fetch_sub(1, Ordering::SeqCst);
    }
}

struct SendHandle(HANDLE);
// OWNERSHIP: the handle is moved exclusively into the connection worker thread.
unsafe impl Send for SendHandle {}
impl SendHandle {
    fn into_inner(self) -> HANDLE {
        self.0
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 3 && args[1] == "--append" {
        std::process::exit(run_append(&args[2]));
    }
    if args.len() >= 2 && args[1] == "--dump-events" {
        std::process::exit(run_dump_events());
    }
    if args.len() > 1 {
        eprintln!("usage: awr-daemon [--append <envelopes.json> | --dump-events]  (env AWR_RUST_JOURNAL, AWR_RUST_JOURNAL_BACKEND, AWR_RUST_PIPE_NAME, AWR_OPENCODE_SPOOL)");
        std::process::exit(2);
    }
    let explicit_journal = std::env::var("AWR_RUST_JOURNAL")
        .ok()
        .filter(|v| !v.trim().is_empty());
    let force_auto = std::env::var("AWR_RUST_AUTO_DISCOVER")
        .map(|v| v == "1")
        .unwrap_or(false);
    let disable_auto = std::env::var("AWR_RUST_AUTO_DISCOVER")
        .map(|v| v == "0")
        .unwrap_or(false);
    let auto_discover = !disable_auto && (force_auto || explicit_journal.is_none());

    let pipe_raw = std::env::var("AWR_RUST_PIPE_NAME")
        .unwrap_or_else(|_| r"\\.\pipe\agent-work-receipt".to_string());
    let pipe_name = if pipe_raw.starts_with(r"\\") {
        pipe_raw.clone()
    } else {
        format!(r"\\.\pipe\{pipe_raw}")
    };
    if !acquire_daemon_mutex(&pipe_name) {
        eprintln!("DAEMON_ALREADY_RUNNING pipe={pipe_name}");
        std::process::exit(0);
    }

    let journal_path = explicit_journal.unwrap_or_else(resolve_default_journal_path);
    let journal = match Journal::open(&journal_path) {
        Ok(j) => Arc::new(j),
        Err(e) => {
            eprintln!("awr-daemon: failed to open journal: {e}");
            std::process::exit(1);
        }
    };
    let ingest_stats: Arc<Mutex<Option<IngestStats>>> = Arc::new(Mutex::new(None));
    let multi_reg = Arc::new(Mutex::new(adapters::MultiTailRegistry::default()));
    let spool_env_explicit = std::env::var("AWR_OPENCODE_SPOOL")
        .map(|v| !v.trim().is_empty() && v.trim() != "off")
        .unwrap_or(false);
    if auto_discover || spool_env_explicit {
        let mut reg = multi_reg.lock().unwrap();
        let spool_stats = adapters::ingest_opencode_spool(&journal, &mut reg);
        if spool_stats.files_processed > 0 {
            eprintln!(
                "opencode spool ingest parsed={} inserted={} errors={}",
                spool_stats.events_parsed, spool_stats.events_inserted, spool_stats.errors
            );
        }
    }
    let watch_enabled = live_tail_watch_enabled();

    let mut auto_homes = adapters::DiscoveredHomes::default();
    if auto_discover {
        let (inserted, homes) = adapters::ingest_all_auto(&journal, &multi_reg);
        auto_homes = homes;
        eprintln!(
            "awr-daemon: auto-discover opencode={} inserted={}",
            auto_homes.opencode_dbs.len(),
            inserted
        );
    }

    let wide = wide_null(&pipe_name);
    println!("READY {pipe_name}");
    let _ = io::stdout().flush();
    eprintln!("awr-daemon: listening on {pipe_name} journal={journal_path}");

    if (auto_discover || spool_env_explicit) && watch_enabled {
        if !auto_discover && spool_env_explicit {
            if let Some(spool_path) = adapters::opencode_spool_path() {
                if let Some(spec) = watcher::WatchSpec::for_spool(&spool_path) {
                    watcher::push_or_merge_watch_spec(&mut auto_homes.watch_targets, spec);
                }
            }
        }
        start_auto_watcher(
            Arc::clone(&journal),
            Arc::clone(&multi_reg),
            auto_homes,
            pipe_name.clone(),
            auto_discover,
        );
    }

    // Fail closed: the pipe must always carry a current-user-only DACL.
    let sid = match current_user_sid_string() {
        Some(sid) => sid,
        None => {
            eprintln!(
                "awr-daemon: failed to resolve current user SID for pipe DACL; refusing to start"
            );
            std::process::exit(1);
        }
    };
    let sddl = format!("D:P(A;;GA;;;{sid})");
    let sddl_wide = wide_null(&sddl);
    let mut dacl_desc: *mut std::ffi::c_void = std::ptr::null_mut();
    let sd_ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl_wide.as_ptr(),
            1,
            &mut dacl_desc,
            std::ptr::null_mut(),
        )
    };
    if sd_ok == 0 || dacl_desc.is_null() {
        eprintln!(
            "awr-daemon: failed to build pipe DACL (GetLastError={}); refusing to start",
            unsafe { GetLastError() }
        );
        std::process::exit(1);
    }
    let dacl_sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: dacl_desc,
        bInheritHandle: 0,
    };
    let sa_ptr: *const SECURITY_ATTRIBUTES = &dacl_sa;
    eprintln!("awr-daemon: pipe DACL restricted to current user");

    loop {
        while ACTIVE_PIPE_CLIENTS.load(Ordering::Acquire) >= MAX_PIPE_CLIENTS {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let handle = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                MAX_PIPE_INSTANCES,
                65536,
                65536,
                PIPE_CONNECT_TIMEOUT_MS,
                sa_ptr,
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            eprintln!(
                "awr-daemon: CreateNamedPipeW failed, GetLastError={}",
                unsafe { GetLastError() }
            );
            std::thread::sleep(std::time::Duration::from_millis(200));
            continue;
        }
        if !connect_pipe_with_timeout(handle, PIPE_CONNECT_TIMEOUT_MS) {
            unsafe { CloseHandle(handle) };
            continue;
        }
        ACTIVE_PIPE_CLIENTS.fetch_add(1, Ordering::SeqCst);
        let journal2 = Arc::clone(&journal);
        let stats2 = Arc::clone(&ingest_stats);
        let multi2 = Arc::clone(&multi_reg);
        let send_handle = SendHandle(handle);
        std::thread::spawn(move || {
            let _guard = ActiveClientGuard;
            let handle = send_handle.into_inner();
            let Some(conn) = PipeConn::new(handle) else {
                eprintln!("awr-daemon: failed to initialize pipe connection event");
                unsafe { CloseHandle(handle) };
                return;
            };
            if let Err(e) = serve_pipe_connection(conn, &journal2, &stats2, &multi2) {
                let noisy = !matches!(
                    e.raw_os_error(),
                    Some(x) if x == ERROR_BROKEN_PIPE as i32 || x == ERROR_PIPE_NOT_CONNECTED as i32
                );
                if noisy {
                    eprintln!("awr-daemon: connection ended: {e}");
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_receipt_ignores_legacy_workspace_git_status_dump() {
        let legacy_ev = EventEnvelope {
            event_id: "ev1".to_string(),
            source: EventSource {
                adapter_id: "workspace_git".to_string(),
                source_kind: "git_status".to_string(),
                source_ref_hash: "ref1".to_string(),
                ..Default::default()
            },
            session_id: "ses_test".to_string(),
            observed_at: "2026-12-16T10:00:00Z".to_string(),
            source_at: Some("2026-12-16T10:00:00Z".to_string()),
            provenance: "P".to_string(),
            event_type: "workspace.change_observed".to_string(),
            payload: json!({"paths": ["logs/idle.log"], "change_kind": "modified"}),
            ..Default::default()
        };
        let session_ev = EventEnvelope {
            event_id: "ev2".to_string(),
            source: EventSource {
                adapter_id: "opencode".to_string(),
                source_kind: "plugin_spool".to_string(),
                source_ref_hash: "ref2".to_string(),
                ..Default::default()
            },
            session_id: "ses_test".to_string(),
            observed_at: "2026-12-16T10:01:00Z".to_string(),
            source_at: Some("2026-12-16T10:01:00Z".to_string()),
            provenance: "P".to_string(),
            event_type: "workspace.change_observed".to_string(),
            payload: json!({"paths": ["apps/notch/src/main.rs"], "change_kind": "modified"}),
            ..Default::default()
        };
        let proj = project_receipt(&[legacy_ev, session_ev], 1, None);
        assert_eq!(
            proj.changed_paths,
            vec!["apps/notch/src/main.rs".to_string()]
        );
    }

    #[test]
    fn project_receipt_excludes_git_delta_paths_and_stales_only_matching_prior_evidence() {
        let mk_change = |id: &str, sid: &str, adapter: &str, kind: &str, at: &str, paths: Value| {
            EventEnvelope {
                event_id: id.to_string(),
                source: EventSource {
                    adapter_id: adapter.to_string(),
                    source_kind: kind.to_string(),
                    source_ref_hash: format!("ref-{id}"),
                    ..Default::default()
                },
                session_id: sid.to_string(),
                observed_at: at.to_string(),
                source_at: Some(at.to_string()),
                provenance: "P".to_string(),
                event_type: "workspace.change_observed".to_string(),
                payload: json!({"paths": paths, "change_kind": "modified"}),
                ..Default::default()
            }
        };
        let pass_check = EventEnvelope {
            event_id: "chk1".to_string(),
            source: EventSource {
                adapter_id: "opencode".to_string(),
                source_kind: "plugin_spool".to_string(),
                source_ref_hash: "ref-chk1".to_string(),
                ..Default::default()
            },
            session_id: "ses_a".to_string(),
            observed_at: "2026-12-16T10:02:00Z".to_string(),
            source_at: Some("2026-12-16T10:02:00Z".to_string()),
            provenance: "A".to_string(),
            event_type: "check.result_reported".to_string(),
            payload: json!({"runner": "npm test", "result": "passed", "exit_code": 0}),
            ..Default::default()
        };
        let a_edit = mk_change(
            "e1",
            "ses_a",
            "opencode",
            "plugin_spool",
            "2026-12-16T10:01:00Z",
            json!([r"C:\repo\a.ts"]),
        );
        let unrelated_delta = mk_change(
            "d1",
            "ses_a",
            "workspace_git",
            "git_delta",
            "2026-12-16T10:03:00Z",
            json!(["b.ts", "other.ts"]),
        );
        let proj_unrelated = project_receipt(
            &[a_edit.clone(), pass_check.clone(), unrelated_delta],
            1,
            None,
        );
        assert_eq!(proj_unrelated.changed_paths, vec![r"C:\repo\a.ts"]);
        assert_eq!(proj_unrelated.checks.len(), 1);
        assert_eq!(proj_unrelated.checks[0].freshness, "current");
        assert_eq!(proj_unrelated.checks[0].status, "observed_pass");

        let mixed_delta = mk_change(
            "d2",
            "ses_a",
            "workspace_git",
            "git_delta",
            "2026-12-16T10:04:00Z",
            json!([r"C:\repo\a.ts", r"C:\repo\b.ts"]),
        );
        let proj_mixed = project_receipt(&[a_edit, pass_check, mixed_delta], 2, None);
        assert_eq!(proj_mixed.changed_paths, vec![r"C:\repo\a.ts"]);
        assert_eq!(proj_mixed.checks.len(), 1);
        assert_eq!(proj_mixed.checks[0].freshness, "stale");
        assert_eq!(proj_mixed.checks[0].status, "stale");

        let empty_delta = mk_change(
            "d3",
            "ses_empty",
            "workspace_git",
            "git_delta",
            "2026-12-16T10:05:00Z",
            json!(["b.ts"]),
        );
        let proj_empty = project_receipt(&[empty_delta], 1, None);
        assert!(proj_empty.changed_paths.is_empty());
    }

    #[test]
    fn handoff_and_resume_warn_on_truncated_scoped_snapshot_even_with_zero_files() {
        let mut proj = project_receipt(&[], 1, None);
        proj.session_id = "ses_trunc".to_string();
        proj.lifecycle = "active".to_string();
        proj.lifecycle_certainty = "explicit".to_string();
        proj.health = "healthy".to_string();
        proj.changed_paths = vec!["src/missing_201.ts".to_string()];

        let mut empty_proj = project_receipt(&[], 1, None);
        empty_proj.session_id = "ses_empty".to_string();
        empty_proj.lifecycle = "active".to_string();
        empty_proj.lifecycle_certainty = "explicit".to_string();
        empty_proj.health = "healthy".to_string();

        let zero_partial = GitDiffSnapshot {
            branch: Some("main".to_string()),
            added: 0,
            deleted: 0,
            files_changed: 0,
            files: Vec::new(),
            truncated: true,
            computed_at: "2026-12-16T10:00:00Z".to_string(),
        };
        let warning = "File list may be incomplete. Totals cover the scoped snapshot.";
        let handoff_zero = generate_handoff(&proj, "Truncated Zero", Some(&zero_partial));
        let resume_zero = generate_resume_prompt(
            &proj,
            Some("Truncated Zero"),
            Some("opencode"),
            Some(&zero_partial),
        );
        assert!(handoff_zero.contains(warning), "{handoff_zero}");
        assert!(resume_zero.contains(warning), "{resume_zero}");
        assert!(!handoff_zero.contains("totals cover all files"));
        assert!(!resume_zero.contains("totals cover all files"));

        let nonzero_partial = GitDiffSnapshot {
            branch: Some("main".to_string()),
            added: 5,
            deleted: 2,
            files_changed: 1,
            files: vec![GitDiffFileStat {
                path: "src/a.ts".to_string(),
                added: 5,
                deleted: 2,
                binary: false,
                patch: None,
            }],
            truncated: true,
            computed_at: "2026-12-16T10:00:00Z".to_string(),
        };
        let handoff_nz = generate_handoff(&proj, "Truncated One", Some(&nonzero_partial));
        let resume_nz = generate_resume_prompt(
            &proj,
            Some("Truncated One"),
            Some("opencode"),
            Some(&nonzero_partial),
        );
        assert!(handoff_nz.contains(warning), "{handoff_nz}");
        assert!(resume_nz.contains(warning), "{resume_nz}");
        assert!(handoff_nz.contains("+5 / -2 across 1 file(s)"));
        assert!(resume_nz.contains("+5 / -2 across 1 file(s)"));

        let clean_empty = GitDiffSnapshot {
            truncated: false,
            ..zero_partial
        };
        assert!(!generate_handoff(&empty_proj, "Empty", Some(&clean_empty)).contains(warning));
        assert!(!generate_resume_prompt(
            &empty_proj,
            Some("Empty"),
            Some("opencode"),
            Some(&clean_empty),
        )
        .contains(warning));
    }

    #[test]
    fn journal_is_cold_empty_requires_zero_events_and_no_clear_marker() {
        let _meta_guard = lock_opencode_meta_tests();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("awr-cold-empty-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let make_event = || EventEnvelope {
            event_id: format!("cold-test-{nanos}"),
            session_id: "ses_cold_test".to_string(),
            observed_at: now_iso(),
            source_at: Some(now_iso()),
            provenance: "P".to_string(),
            event_type: "session.started".to_string(),
            payload: json!({}),
            payload_hash: payload_hash(&json!({})),
            redaction_state: "no-sensitive-fields".to_string(),
            ..Default::default()
        };

        for name in ["journal.jsonl", "journal.sqlite"] {
            let path = dir.join(name);
            let journal = Journal::open(&path.to_string_lossy()).unwrap();
            assert!(
                journal.is_cold_empty(),
                "{name}: a fresh journal must be cold"
            );
            let outcome = journal.append_envelopes(&[make_event()]);
            assert_eq!(outcome.inserted, 1, "{name}: event must be stored");
            assert!(
                !journal.is_cold_empty(),
                "{name}: a journal with events is not cold"
            );
            journal.delete_all_local_history().unwrap();
            assert!(
                !journal.is_cold_empty(),
                "{name}: a cleared journal must never be cold again"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn journal_is_cold_empty_is_false_after_dismissal_and_reopen() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("awr-cold-dismiss-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        for (idx, name) in ["dismiss.jsonl", "dismiss.sqlite"].iter().enumerate() {
            let path = dir.join(name);
            let path_str = path.to_string_lossy().into_owned();
            let session_id = format!("ses_cold_dismiss_{idx}");
            {
                let journal = Journal::open(&path_str).unwrap();
                assert!(
                    journal.is_cold_empty(),
                    "{name}: a fresh journal must be cold"
                );
                let payload = json!({});
                let event = EventEnvelope {
                    event_id: format!("cold-dismiss-{nanos}-{idx}"),
                    session_id: session_id.clone(),
                    observed_at: now_iso(),
                    provenance: "P".to_string(),
                    event_type: "session.started".to_string(),
                    payload: payload.clone(),
                    payload_hash: payload_hash(&payload),
                    redaction_state: "no-sensitive-fields".to_string(),
                    ..Default::default()
                };
                assert_eq!(journal.append_envelopes(&[event]).inserted, 1);
                journal.delete_session(&session_id).unwrap();
                assert!(journal.all_events().unwrap().is_empty());
                assert!(
                    journal.dismissed_cutoff_ms(&session_id) > 0,
                    "{name}: dismissal must be recorded"
                );
                assert!(
                    !journal.is_cold_empty(),
                    "{name}: a dismissed journal is not cold even with zero events"
                );
            }
            // Simulated daemon restart: reopen from disk with a fresh cache.
            let reopened = Journal::open(&path_str).unwrap();
            assert!(reopened.all_events().unwrap().is_empty());
            assert!(
                !reopened.is_cold_empty(),
                "{name}: dismissal must persist across reopen and stay non-cold"
            );
            assert!(reopened.dismissed_cutoff_ms(&session_id) > 0);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn derive_summaries_same_ms_prefers_finished_over_activity() {
        let fin_ev = EventEnvelope {
            event_id: "0001_fin".to_string(),
            session_id: "ses_tie".to_string(),
            observed_at: "2026-12-16T10:00:00.000Z".to_string(),
            event_type: "session.finished_reported".to_string(),
            payload: json!({"outcome": "succeeded"}),
            ..Default::default()
        };
        let act_ev = EventEnvelope {
            event_id: "zzzz_act".to_string(),
            session_id: "ses_tie".to_string(),
            observed_at: "2026-12-16T10:00:00.000Z".to_string(),
            event_type: "session.activity_observed".to_string(),
            payload: json!({}),
            ..Default::default()
        };
        let summaries = derive_summaries(&[fin_ev, act_ev]);
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].lifecycle, "finished_reported");
    }

    #[test]
    fn redaction_handles_utf8_boundaries_and_modern_secret_shapes() {
        let boundary = format!(
            "{}API_TOKEN=abcdefghijklmnop{}",
            "é".repeat(300),
            "x".repeat(600)
        );
        let out = redact_secrets_str(&boundary);
        assert!(!out.contains("abcdefghijklmnop"));
        assert!(out.contains("[REDACTED]"));

        let pem = "-----BEGIN PRIVATE KEY-----\nMIIEowIBAAKCAQEAtestkeymaterial\n-----END PRIVATE KEY-----";
        let red_pem = redact_secrets_str(pem);
        assert!(!red_pem.contains("MIIEowIBAAKCAQEAtestkeymaterial"));
        assert!(red_pem.contains("[REDACTED_PRIVATE_KEY]"));

        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
        assert!(!redact_secrets_str(jwt).contains("SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV"));

        let url = "https://example.test/cb?token=abc123&sig=deadbeef999";
        let red_url = redact_secrets_str(url);
        assert!(!red_url.contains("abc123"));
        assert!(!red_url.contains("deadbeef999"));

        let live_key = "sk_live_0123456789abcdef0123456789abcdef";
        assert!(!redact_secrets_str(live_key).contains("0123456789abcdef"));
    }

    #[test]
    fn parse_time_ms_rejects_hostile_non_ascii_offset_without_panicking() {
        assert_eq!(parse_time_ms("2026-01-01T00:00:00+€abc"), None);
        assert_eq!(parse_time_ms("2026-01-01T00:00:00+99:99"), None);
        assert!(parse_time_ms("2026-01-01T00:00:00Z").is_some());
        assert!(parse_time_ms("2026-01-01T00:00:00.123+02:00").is_some());
    }

    #[test]
    fn sanitize_payload_redacts_recursively_and_updates_state() {
        let payload = json!({
            "nested": {"deep": ["keep", "Bearer abcdefghijklmnopqrstuvwxyz0123456789"]},
            "output": "dropped",
            "safe": 1
        });
        let (cleaned, redacted) = sanitize_payload(&payload);
        assert!(redacted);
        let text = serde_json::to_string(&cleaned).unwrap();
        assert!(!text.contains("abcdefghijklmnopqrstuvwxyz"));
        assert!(!text.contains("\"output\""));
        assert!(text.contains("\"safe\":1"));
        let ev = EventEnvelope {
            event_id: "ev".to_string(),
            payload: payload.clone(),
            payload_hash: payload_hash(&payload),
            redaction_state: "no-sensitive-fields".to_string(),
            ..Default::default()
        };
        let san = sanitize_envelope(&ev);
        assert_eq!(san.redaction_state, "redacted");
        assert!(verify_payload_hash(&san));
    }

    #[test]
    fn h6_apply_opencode_meta_guards_finished_receipts_and_summaries() {
        let mk_summary = |sid: &str, lifecycle: &str, sub_state: Option<&str>| SessionSummaryDto {
            session_id: sid.to_string(),
            lifecycle: lifecycle.to_string(),
            lifecycle_certainty: "reported".to_string(),
            title: None,
            workspace_label_hash: None,
            started_at: None,
            last_observed_at: None,
            finished_at: None,
            health: "healthy".to_string(),
            association_confidence: "exact".to_string(),
            source_adapter_id: None,
            git_branch: None,
            diff_added: None,
            diff_deleted: None,
            diff_files: None,
            model_label: None,
            waiting_kind: None,
            waiting_detail: None,
            sub_state: sub_state.map(str::to_string),
            parent_session_id: None,
            latest_prompt: None,
            current_action_label: None,
            current_action_detail: None,
            turn_started_at: None,
            context_tokens: None,
            todo_done: None,
            todo_total: None,
        };
        let mk_receipt = |sid: &str,
                          lifecycle: &str,
                          sub_state: Option<&str>,
                          failure_summary: Option<&str>| ReceiptDto {
            session_id: sid.to_string(),
            revision: 1,
            lifecycle: lifecycle.to_string(),
            lifecycle_certainty: "reported".to_string(),
            workspace_label_hash: None,
            changed_paths: Vec::new(),
            checks: Vec::new(),
            unknowns: Vec::new(),
            last_observed_at: None,
            health: "healthy".to_string(),
            rules_applied: Vec::new(),
            git_branch: None,
            diff_stat: None,
            model_label: None,
            waiting_kind: None,
            waiting_detail: None,
            failure_summary: failure_summary.map(str::to_string),
            sub_state: sub_state.map(str::to_string),
            parent_session_id: None,
            recent_activities: None,
            latest_prompt: None,
            current_action_label: None,
            current_action_detail: None,
            live_output_tail: None,
            todos: None,
            context_tokens: None,
            agent_says: None,
            turn_started_at: None,
        };

        let stale_failed_meta = OpenCodeSessionMeta {
            failure_summary: Some("stale boom".to_string()),
            sub_state: Some("failed".to_string()),
            live_output_tail: Some(vec!["running...".to_string()]),
            current_action_label: Some("Running".to_string()),
            current_action_detail: Some("cargo test".to_string()),
            agent_says: Some("Done summary.".to_string()),
            ..Default::default()
        };

        // Clean finished_reported: suppress all stale fields, keep agent_says.
        let mut s_clean = mk_summary("ses_h6_guard_clean", "finished_reported", None);
        apply_opencode_meta_to_summary_from(&mut s_clean, &stale_failed_meta);
        assert_eq!(s_clean.sub_state, None);
        assert_eq!(s_clean.current_action_label, None);
        assert_eq!(s_clean.current_action_detail, None);

        let mut d_clean = mk_receipt("ses_h6_guard_clean", "finished_reported", None, None);
        apply_opencode_meta_to_receipt_from(&mut d_clean, &stale_failed_meta);
        assert_eq!(d_clean.sub_state, None);
        assert_eq!(d_clean.failure_summary, None);
        assert_eq!(d_clean.live_output_tail, None);
        assert_eq!(d_clean.current_action_label, None);
        assert_eq!(d_clean.current_action_detail, None);
        assert_eq!(d_clean.agent_says.as_deref(), Some("Done summary."));

        // Interrupted finished_reported: keep interrupted, suppress failure_summary & live fields.
        let mut s_int = mk_summary(
            "ses_h6_guard_interrupted",
            "finished_reported",
            Some("interrupted"),
        );
        apply_opencode_meta_to_summary_from(&mut s_int, &stale_failed_meta);
        assert_eq!(s_int.sub_state.as_deref(), Some("interrupted"));
        assert_eq!(s_int.current_action_label, None);

        let mut d_int = mk_receipt(
            "ses_h6_guard_interrupted",
            "finished_reported",
            Some("interrupted"),
            None,
        );
        apply_opencode_meta_to_receipt_from(&mut d_int, &stale_failed_meta);
        assert_eq!(d_int.sub_state.as_deref(), Some("interrupted"));
        assert_eq!(d_int.failure_summary, None);
        assert_eq!(d_int.live_output_tail, None);
        assert_eq!(d_int.current_action_label, None);

        // Failed finished_reported with persisted summary: keep persisted summary, suppress live fields.
        let mut d_fail_p = mk_receipt(
            "ses_h6_guard_failed_persisted",
            "finished_reported",
            Some("failed"),
            Some("persisted err"),
        );
        apply_opencode_meta_to_receipt_from(&mut d_fail_p, &stale_failed_meta);
        assert_eq!(d_fail_p.sub_state.as_deref(), Some("failed"));
        assert_eq!(d_fail_p.failure_summary.as_deref(), Some("persisted err"));
        assert_eq!(d_fail_p.live_output_tail, None);
        assert_eq!(d_fail_p.current_action_label, None);

        // Failed finished_reported without persisted summary: must NOT fall back to stale meta.
        let mut d_fail_f = mk_receipt(
            "ses_h6_guard_failed_fallback",
            "finished_reported",
            Some("failed"),
            None,
        );
        apply_opencode_meta_to_receipt_from(&mut d_fail_f, &stale_failed_meta);
        assert_eq!(d_fail_f.sub_state.as_deref(), Some("failed"));
        assert_eq!(d_fail_f.failure_summary, None);
        assert_eq!(d_fail_f.live_output_tail, None);

        // Active: live action/tail overlaid, but terminal failed/interrupted sub_state & failure_summary blocked.
        let mut s_act = mk_summary("ses_h6_guard_active", "active", None);
        apply_opencode_meta_to_summary_from(&mut s_act, &stale_failed_meta);
        assert_eq!(s_act.sub_state, None);
        assert_eq!(s_act.current_action_label.as_deref(), Some("Running"));
        assert_eq!(s_act.current_action_detail.as_deref(), Some("cargo test"));

        let mut d_act = mk_receipt("ses_h6_guard_active", "active", None, None);
        apply_opencode_meta_to_receipt_from(&mut d_act, &stale_failed_meta);
        assert_eq!(d_act.sub_state, None);
        assert_eq!(d_act.failure_summary, None);
        assert_eq!(d_act.current_action_label.as_deref(), Some("Running"));
        assert_eq!(d_act.current_action_detail.as_deref(), Some("cargo test"));
        assert_eq!(d_act.live_output_tail, Some(vec!["running...".to_string()]));

        // Waiting: terminal failed sub_state & failure_summary blocked too.
        let mut s_wait = mk_summary("ses_h6_guard_active", "waiting_reported", None);
        apply_opencode_meta_to_summary_from(&mut s_wait, &stale_failed_meta);
        assert_eq!(s_wait.sub_state, None);

        let mut d_wait = mk_receipt("ses_h6_guard_active", "waiting_reported", None, None);
        apply_opencode_meta_to_receipt_from(&mut d_wait, &stale_failed_meta);
        assert_eq!(d_wait.sub_state, None);
        assert_eq!(d_wait.failure_summary, None);

        // Active with interrupted meta: blocked; retrying & compacting: still overlaid.
        let int_meta = OpenCodeSessionMeta {
            sub_state: Some("interrupted".to_string()),
            ..Default::default()
        };
        let retry_meta = OpenCodeSessionMeta {
            sub_state: Some("retrying".to_string()),
            ..Default::default()
        };
        let compact_meta = OpenCodeSessionMeta {
            sub_state: Some("compacting".to_string()),
            ..Default::default()
        };
        let mut s_ia = mk_summary("ses_h6_guard_int_active", "active", None);
        apply_opencode_meta_to_summary_from(&mut s_ia, &int_meta);
        assert_eq!(s_ia.sub_state, None);
        let mut d_ia = mk_receipt("ses_h6_guard_int_active", "active", None, None);
        apply_opencode_meta_to_receipt_from(&mut d_ia, &int_meta);
        assert_eq!(d_ia.sub_state, None);

        let mut s_r = mk_summary("ses_h6_guard_retrying", "active", None);
        apply_opencode_meta_to_summary_from(&mut s_r, &retry_meta);
        assert_eq!(s_r.sub_state.as_deref(), Some("retrying"));
        let mut d_r = mk_receipt("ses_h6_guard_retrying", "active", None, None);
        apply_opencode_meta_to_receipt_from(&mut d_r, &retry_meta);
        assert_eq!(d_r.sub_state.as_deref(), Some("retrying"));

        let mut s_c = mk_summary("ses_h6_guard_compacting", "active", None);
        apply_opencode_meta_to_summary_from(&mut s_c, &compact_meta);
        assert_eq!(s_c.sub_state.as_deref(), Some("compacting"));
        let mut d_c = mk_receipt("ses_h6_guard_compacting", "active", None, None);
        apply_opencode_meta_to_receipt_from(&mut d_c, &compact_meta);
        assert_eq!(d_c.sub_state.as_deref(), Some("compacting"));
    }

    #[test]
    fn events_for_session_keeps_newest_tail_and_preserves_workspace_hash() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("awr-tail-trunc-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("journal.sqlite");
        let journal = Journal::open(&db_path.to_string_lossy()).unwrap();
        let sid = "ses_tail_10050";
        let total = MAX_EVENTS_FOR_PROJECTION + 50;
        let base_ms = 1_797_415_000_000i64;
        let mut batch = Vec::with_capacity(total);
        for i in 0..total {
            let (event_type, payload) = if i == 0 {
                (
                    "session.started",
                    json!({"workspace_label_hash": "ws_hash_earliest"}),
                )
            } else if i + 1 == total {
                ("session.finished_reported", json!({"outcome": "succeeded"}))
            } else {
                (
                    "workspace.change_observed",
                    json!({"paths": [format!("src/f_{i}.ts")]}),
                )
            };
            batch.push(EventEnvelope {
                event_id: format!("ev_{i:06}"),
                session_id: sid.to_string(),
                observed_at: format_iso_ms(base_ms + i as i64),
                provenance: "P".to_string(),
                event_type: event_type.to_string(),
                payload_hash: payload_hash(&payload),
                payload,
                redaction_state: "no-sensitive-fields".to_string(),
                ..Default::default()
            });
        }
        assert_eq!(journal.append_envelopes(&batch).inserted, total);

        let (tail, seen_total) = journal.events_for_session(sid).unwrap();
        assert_eq!(seen_total, total);
        assert_eq!(tail.len(), MAX_EVENTS_FOR_PROJECTION);
        assert_eq!(tail.first().unwrap().event_id, "ev_000050");
        assert_eq!(
            tail.last().unwrap().event_id,
            format!("ev_{:06}", total - 1)
        );

        let proj = journal.cached_projection(sid).unwrap().unwrap();
        assert_eq!(proj.lifecycle, "finished_reported");
        assert_eq!(
            proj.workspace_label_hash.as_deref(),
            Some("ws_hash_earliest")
        );
        assert!(proj
            .unknowns
            .iter()
            .any(|u| u.contains("latest 10000 of 10050")));
        assert!(!proj
            .unknowns
            .iter()
            .any(|u| u == "Workspace association not observed."));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn projection_cache_evicts_lru_instead_of_clearing_all() {
        let mut cache = JournalCache::default();
        let make_proj = |sid: &str| ReceiptProjection {
            session_id: sid.to_string(),
            revision: 1,
            lifecycle: "active".to_string(),
            lifecycle_certainty: "explicit".to_string(),
            workspace_label_hash: None,
            changed_paths: Vec::new(),
            checks: Vec::new(),
            unknowns: Vec::new(),
            last_observed_at: None,
            health: "healthy".to_string(),
            rules_applied: Vec::new(),
            sub_state: None,
            failure_summary: None,
            waiting_kind: None,
            waiting_detail: None,
        };
        for i in 0..PROJECTION_CACHE_CAP {
            let sid = format!("ses_{i:03}");
            cache.put_projection(sid.clone(), make_proj(&sid));
        }
        // Touch ses_000 so ses_001 becomes the least-recently-used entry.
        assert!(cache.get_projection("ses_000").is_some());

        // Adding a 65th session must evict only ses_001 while keeping ses_000 and the rest.
        cache.put_projection("ses_new".to_string(), make_proj("ses_new"));
        assert_eq!(cache.projections.len(), PROJECTION_CACHE_CAP);
        assert!(cache.projections.contains_key("ses_000"));
        assert!(!cache.projections.contains_key("ses_001"));
        assert!(cache.projections.contains_key("ses_new"));
        assert!(cache.projections.contains_key("ses_063"));

        cache.remove_projection("ses_000");
        assert!(!cache.projections.contains_key("ses_000"));
        assert_eq!(cache.projection_lru.len(), cache.projections.len());
    }

    #[test]
    fn prune_old_events_respects_cap_age_and_live_sessions() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("awr-prune-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let journal = Journal::open(&dir.join("journal.sqlite").to_string_lossy()).unwrap();
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let old_ms = now_ms - 120 * 86_400_000;
        let recent_ms = now_ms - 5 * 86_400_000;
        let mk = |id: &str, sid: &str, ts: i64, et: &str| {
            let p = json!({});
            EventEnvelope {
                event_id: id.to_string(),
                session_id: sid.to_string(),
                observed_at: format_iso_ms(ts),
                provenance: "P".to_string(),
                event_type: et.to_string(),
                payload_hash: payload_hash(&p),
                payload: p,
                redaction_state: "no-sensitive-fields".to_string(),
                ..Default::default()
            }
        };
        let events = vec![
            mk("e1", "ses_old_done", old_ms, "session.finished_reported"),
            mk(
                "e2",
                "ses_old_live",
                old_ms + 1000,
                "session.waiting_reported",
            ),
            mk(
                "e3",
                "ses_recent_done",
                recent_ms,
                "session.finished_reported",
            ),
        ];
        assert_eq!(journal.append_envelopes(&events).inserted, 3);
        // Under cap: never deletes.
        assert_eq!(journal.prune_old_events_if_needed(10, 90).unwrap(), 0);
        // Over cap: deletes only old non-live session.
        assert_eq!(journal.prune_old_events_if_needed(2, 90).unwrap(), 1);
        let left: HashSet<String> = journal
            .all_events()
            .unwrap()
            .into_iter()
            .map(|e| e.session_id)
            .collect();
        assert!(!left.contains("ses_old_done"));
        assert!(left.contains("ses_old_live"));
        assert!(left.contains("ses_recent_done"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(feature = "sqlite")]
    fn sqlite_append_envelopes_rolls_back_entire_batch_on_insert_error() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "awr-sqlite-rollback-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("journal.sqlite");
        let journal = Journal::open(&path.to_string_lossy()).unwrap();
        let Journal::Sqlite(ref store) = journal else {
            panic!("expected sqlite journal");
        };
        store
            .conn
            .lock()
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER abort_batch_item BEFORE INSERT ON events \
                 WHEN NEW.envelope_json LIKE '%abort_me%' \
                 BEGIN SELECT RAISE(ABORT, 'injected_batch_abort'); END;",
            )
            .unwrap();
        let mk = |id: &str, payload: Value| EventEnvelope {
            event_id: id.to_string(),
            session_id: "ses_rollback".to_string(),
            observed_at: now_iso(),
            provenance: "P".to_string(),
            event_type: "session.activity_observed".to_string(),
            payload_hash: payload_hash(&payload),
            payload,
            redaction_state: "no-sensitive-fields".to_string(),
            ..Default::default()
        };
        let valid = mk("rb-1", json!({"tag": "ok"}));
        let abort_ev = mk("rb-2", json!({"tag": "abort_me"}));
        let failed = journal.append_envelopes(&[valid.clone(), abort_ev.clone()]);
        assert!(
            failed.storage_failed,
            "insert abort must set storage_failed"
        );
        assert_eq!(failed.inserted, 0, "rolled-back batch must count 0 inserts");
        assert_eq!(failed.duplicates, 0);
        assert!(!failed.rejected.is_empty());
        assert!(
            journal.all_events().unwrap().is_empty(),
            "earlier row in failed batch must be rolled back"
        );
        assert!(
            !store
                .cache
                .lock()
                .unwrap()
                .dirty_sessions
                .contains("ses_rollback"),
            "rolled-back batch must not invalidate cache"
        );

        let mut bad_hash = mk("rb-bad", json!({"tag": "tampered"}));
        bad_hash.payload_hash = "0000".to_string();
        let validation = journal.append_envelopes(&[bad_hash]);
        assert!(
            !validation.storage_failed,
            "validation rejection must stay distinct from storage failure"
        );
        assert_eq!(validation.rejected.len(), 1);

        store
            .conn
            .lock()
            .unwrap()
            .execute_batch("DROP TRIGGER abort_batch_item;")
            .unwrap();
        let retried = journal.append_envelopes(&[valid, abort_ev]);
        assert!(!retried.storage_failed);
        assert_eq!(retried.inserted, 2);
        assert!(retried.rejected.is_empty());
        assert_eq!(journal.all_events().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
