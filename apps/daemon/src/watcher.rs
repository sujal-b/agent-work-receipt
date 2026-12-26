use std::ffi::c_void;
use std::path::Path;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED,
    FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
    FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, ResetEvent, WaitForMultipleObjects, WaitForSingleObject,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

const WATCH_FILTER: u32 = FILE_NOTIFY_CHANGE_FILE_NAME
    | FILE_NOTIFY_CHANGE_DIR_NAME
    | FILE_NOTIFY_CHANGE_SIZE
    | FILE_NOTIFY_CHANGE_LAST_WRITE;
const MAX_WATCH_HANDLES: usize = 60;
const ERROR_IO_PENDING: u32 = 997;
const COALESCE_QUIET_MS: u32 = 30;
const COALESCE_MAX_MS: u32 = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WatchSpec {
    pub path: String,
    pub recursive: bool,
    pub allow_exact: Vec<String>,
    pub allow_prefixes: Vec<String>,
}

impl WatchSpec {
    pub(crate) fn for_spool(spool_path: &Path) -> Option<Self> {
        let parent = spool_path.parent()?;
        if !parent.is_dir() {
            return None;
        }
        let fname = spool_path
            .file_name()?
            .to_string_lossy()
            .to_ascii_lowercase();
        if fname.is_empty() {
            return None;
        }
        Some(Self {
            path: parent.to_string_lossy().into_owned(),
            recursive: false,
            allow_exact: vec![fname.clone(), format!("{fname}.1")],
            allow_prefixes: Vec::new(),
        })
    }

    pub(crate) fn for_opencode_db(db_path: &Path) -> Option<Self> {
        let parent = db_path.parent()?;
        if !parent.is_dir() {
            return None;
        }
        let fname = db_path.file_name()?.to_string_lossy().to_ascii_lowercase();
        if fname.is_empty() {
            return None;
        }
        Some(Self {
            path: parent.to_string_lossy().into_owned(),
            recursive: false,
            allow_exact: Vec::new(),
            allow_prefixes: vec![fname],
        })
    }

    fn merge_from(&mut self, other: &Self) {
        self.recursive = self.recursive || other.recursive;
        let self_allow_all = self.allow_exact.is_empty() && self.allow_prefixes.is_empty();
        let other_allow_all = other.allow_exact.is_empty() && other.allow_prefixes.is_empty();
        if self_allow_all || other_allow_all {
            self.allow_exact.clear();
            self.allow_prefixes.clear();
            return;
        }
        for e in &other.allow_exact {
            if !self.allow_exact.iter().any(|x| x == e) {
                self.allow_exact.push(e.clone());
            }
        }
        for p in &other.allow_prefixes {
            if !self.allow_prefixes.iter().any(|x| x == p) {
                self.allow_prefixes.push(p.clone());
            }
        }
    }
}

pub(crate) fn push_or_merge_watch_spec(out: &mut Vec<WatchSpec>, spec: WatchSpec) {
    if let Some(existing) = out
        .iter_mut()
        .find(|w| w.path.eq_ignore_ascii_case(&spec.path))
    {
        existing.merge_from(&spec);
    } else {
        out.push(spec);
    }
}

/// Parse Windows `FILE_NOTIFY_INFORMATION` records from a `ReadDirectoryChangesW` buffer.
pub(crate) fn parse_file_notify_buffer(bytes: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    let mut offset = 0usize;
    while offset + 12 <= bytes.len() {
        let next_entry_offset =
            u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
        let file_name_length =
            u32::from_le_bytes(bytes[offset + 8..offset + 12].try_into().unwrap()) as usize;
        let name_start = offset + 12;
        let name_end = match name_start.checked_add(file_name_length) {
            Some(end) if end <= bytes.len() && file_name_length.is_multiple_of(2) => end,
            _ => break,
        };
        let utf16_iter = bytes[name_start..name_end]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c));
        let name: String = std::char::decode_utf16(utf16_iter)
            .map(|r| r.unwrap_or(std::char::REPLACEMENT_CHARACTER))
            .collect();
        if !name.is_empty() {
            names.push(name);
        }
        if next_entry_offset == 0 {
            break;
        }
        match offset.checked_add(next_entry_offset) {
            Some(next) if next > offset && next <= bytes.len() => offset = next,
            _ => break,
        }
    }
    names
}

pub(crate) fn notify_matches_spec(rel_name: &str, spec: &WatchSpec) -> bool {
    if !spec.recursive && (rel_name.contains('\\') || rel_name.contains('/')) {
        return false;
    }
    if spec.allow_exact.is_empty() && spec.allow_prefixes.is_empty() {
        return true;
    }
    let lower = rel_name.to_ascii_lowercase();
    spec.allow_exact.contains(&lower) || spec.allow_prefixes.iter().any(|p| lower.starts_with(p))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CompleteResult {
    Relevant,
    Ignored,
    Failed,
}

struct DirWatch {
    spec: WatchSpec,
    dir_handle: HANDLE,
    event_handle: HANDLE,
    overlapped: Box<OVERLAPPED>,
    buffer: Box<[u32; 4096]>,
    armed: bool,
}

impl DirWatch {
    fn open(spec: WatchSpec) -> Option<Self> {
        let mut wide: Vec<u16> = spec.path.encode_utf16().collect();
        wide.push(0);
        let dir_handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                FILE_LIST_DIRECTORY,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                std::ptr::null_mut(),
            )
        };
        if dir_handle == INVALID_HANDLE_VALUE || dir_handle.is_null() {
            return None;
        }
        let event_handle = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if event_handle.is_null() {
            unsafe { CloseHandle(dir_handle) };
            return None;
        }
        let mut overlapped = Box::new(unsafe { std::mem::zeroed::<OVERLAPPED>() });
        overlapped.hEvent = event_handle;
        let mut w = Self {
            spec,
            dir_handle,
            event_handle,
            overlapped,
            buffer: Box::new([0u32; 4096]),
            armed: false,
        };
        w.arm();
        Some(w)
    }

    fn arm(&mut self) -> bool {
        if self.armed {
            return true;
        }
        unsafe {
            ResetEvent(self.event_handle);
            std::ptr::write_bytes(&mut *self.overlapped, 0, 1);
        }
        self.overlapped.hEvent = self.event_handle;
        let mut bytes: u32 = 0;
        let watch_subtree = if self.spec.recursive { 1 } else { 0 };
        let ok = unsafe {
            ReadDirectoryChangesW(
                self.dir_handle,
                self.buffer.as_mut_ptr() as *mut c_void,
                (self.buffer.len() * 4) as u32,
                watch_subtree,
                WATCH_FILTER,
                &mut bytes,
                self.overlapped.as_mut(),
                None,
            )
        };
        if ok != 0 {
            self.armed = true;
        } else {
            let err = unsafe { GetLastError() };
            self.armed = err == ERROR_IO_PENDING;
        }
        self.armed
    }

    /// Drain a completed overlapped operation, inspect filenames against `spec`, and re-arm.
    fn complete_and_rearm(&mut self) -> CompleteResult {
        if !self.armed {
            let _ = self.arm();
            return CompleteResult::Ignored;
        }
        let mut transferred: u32 = 0;
        let ok = unsafe {
            GetOverlappedResult(
                self.dir_handle,
                self.overlapped.as_mut(),
                &mut transferred,
                1,
            )
        };
        self.armed = false;
        if ok == 0 {
            // The request failed (for example a watched directory was removed).
            return CompleteResult::Failed;
        }
        let relevant = if transferred == 0 {
            // Windows signals buffer overflow with ok != 0 and transferred == 0; treat as relevant.
            true
        } else {
            let len = (transferred as usize).min(self.buffer.len() * 4);
            let raw = unsafe { std::slice::from_raw_parts(self.buffer.as_ptr() as *const u8, len) };
            let names = parse_file_notify_buffer(raw);
            if names.is_empty() {
                true
            } else {
                names.iter().any(|n| notify_matches_spec(n, &self.spec))
            }
        };
        let _ = self.arm();
        if relevant {
            CompleteResult::Relevant
        } else {
            CompleteResult::Ignored
        }
    }

    fn cancel_and_wait(&mut self) {
        if !self.armed {
            return;
        }
        let mut transferred: u32 = 0;
        unsafe {
            CancelIoEx(self.dir_handle, self.overlapped.as_mut());
            // Wait for the kernel to release the OVERLAPPED and buffer before freeing them.
            let _ = GetOverlappedResult(
                self.dir_handle,
                self.overlapped.as_mut(),
                &mut transferred,
                1,
            );
        }
        self.armed = false;
    }
}

impl Drop for DirWatch {
    fn drop(&mut self) {
        self.cancel_and_wait();
        unsafe {
            CloseHandle(self.event_handle);
            CloseHandle(self.dir_handle);
        }
    }
}

pub(crate) struct MultiDirWatcher {
    watches: Vec<DirWatch>,
    rr_cursor: usize,
}

impl MultiDirWatcher {
    pub(crate) fn new() -> Self {
        Self {
            watches: Vec::new(),
            rr_cursor: 0,
        }
    }

    pub(crate) fn sync_targets(&mut self, specs: &[WatchSpec]) {
        let mut want: Vec<WatchSpec> = Vec::new();
        for s in specs {
            if !Path::new(&s.path).is_dir() {
                continue;
            }
            if let Some(existing) = want
                .iter_mut()
                .find(|x| x.path.eq_ignore_ascii_case(&s.path))
            {
                existing.merge_from(s);
            } else if want.len() < MAX_WATCH_HANDLES {
                want.push(s.clone());
            }
        }
        // Drop watches whose directory disappeared or whose `recursive` flag changed.
        self.watches.retain(|w| {
            want.iter().any(|x| {
                x.path.eq_ignore_ascii_case(&w.spec.path) && x.recursive == w.spec.recursive
            })
        });
        for s in want {
            if let Some(existing) = self
                .watches
                .iter_mut()
                .find(|w| w.spec.path.eq_ignore_ascii_case(&s.path))
            {
                existing.spec = s;
            } else if let Some(w) = DirWatch::open(s) {
                self.watches.push(w);
            }
        }
        if self.watches.is_empty() {
            self.rr_cursor = 0;
        } else {
            self.rr_cursor %= self.watches.len();
        }
    }

    pub(crate) fn wait_for_change(&mut self, timeout_ms: u32) -> bool {
        if self.watches.is_empty() {
            std::thread::sleep(Duration::from_millis(timeout_ms as u64));
            return false;
        }
        let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
        let mut relevant = false;
        let mut coalesce_deadline: Option<Instant> = None;

        loop {
            let now = Instant::now();
            let wait_ms = if relevant {
                let cd = coalesce_deadline.unwrap_or(now);
                if now >= cd || now >= deadline {
                    return true;
                }
                let rem = cd.min(deadline).saturating_duration_since(now);
                (rem.as_millis() as u32).min(COALESCE_QUIET_MS)
            } else {
                if now >= deadline {
                    return false;
                }
                let rem = deadline.saturating_duration_since(now);
                rem.as_millis().min(u32::MAX as u128) as u32
            };

            let len = self.watches.len();
            let start = self.rr_cursor % len;
            let mut handles: Vec<(usize, HANDLE)> = Vec::with_capacity(len);
            for offset in 0..len {
                let idx = (start + offset) % len;
                let w = &mut self.watches[idx];
                if !w.armed && !w.arm() {
                    continue;
                }
                if w.armed {
                    handles.push((idx, w.event_handle));
                }
            }
            if handles.is_empty() {
                if relevant {
                    return true;
                }
                let sleep_rem = deadline.saturating_duration_since(Instant::now());
                if !sleep_rem.is_zero() {
                    std::thread::sleep(sleep_rem);
                }
                return false;
            }

            let handle_vec: Vec<HANDLE> = handles.iter().map(|(_, h)| *h).collect();
            let res = unsafe {
                WaitForMultipleObjects(handle_vec.len() as u32, handle_vec.as_ptr(), 0, wait_ms)
            };
            if res < WAIT_OBJECT_0 + handle_vec.len() as u32 {
                let signaled = (res - WAIT_OBJECT_0) as usize;
                let mut last_idx = handles[signaled].0;
                // Only complete handles that are actually signaled; re-arming pending
                // handles would reuse an in-flight OVERLAPPED/buffer.
                if self.watches[last_idx].complete_and_rearm() == CompleteResult::Relevant {
                    relevant = true;
                }
                for (pos, &(other_idx, h)) in handles.iter().enumerate() {
                    if pos == signaled {
                        continue;
                    }
                    if unsafe { WaitForSingleObject(h, 0) } == WAIT_OBJECT_0 {
                        if self.watches[other_idx].complete_and_rearm() == CompleteResult::Relevant
                        {
                            relevant = true;
                        }
                        last_idx = other_idx;
                    }
                }
                self.rr_cursor = (last_idx + 1) % self.watches.len();
                if relevant && coalesce_deadline.is_none() {
                    let cap = Instant::now()
                        + Duration::from_millis(COALESCE_MAX_MS.min(timeout_ms) as u64);
                    coalesce_deadline = Some(cap.min(deadline));
                }
            } else if res == WAIT_TIMEOUT {
                return relevant;
            } else {
                if relevant {
                    return true;
                }
                let rem = deadline.saturating_duration_since(Instant::now());
                if rem.is_zero() {
                    return false;
                }
                std::thread::sleep(rem.min(Duration::from_millis(50)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_notify_records(entries: &[(u32, &str)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (i, (action, name)) in entries.iter().enumerate() {
            let utf16: Vec<u16> = name.encode_utf16().collect();
            let name_bytes = utf16.len() * 2;
            let raw_len = 12 + name_bytes;
            let padded_len = (raw_len + 3) & !3;
            let next_offset = if i + 1 == entries.len() {
                0u32
            } else {
                padded_len as u32
            };
            out.extend_from_slice(&next_offset.to_le_bytes());
            out.extend_from_slice(&action.to_le_bytes());
            out.extend_from_slice(&(name_bytes as u32).to_le_bytes());
            for u in utf16 {
                out.extend_from_slice(&u.to_le_bytes());
            }
            out.resize(out.len() + (padded_len - raw_len), 0);
        }
        out
    }

    #[test]
    fn parse_and_filter_spool_and_opencode_db_notifications() {
        let spool_spec = WatchSpec {
            path: r"C:\Users\demo\AppData\Local\AgentWorkReceipt".to_string(),
            recursive: false,
            allow_exact: vec![
                "opencode-spool.jsonl".to_string(),
                "opencode-spool.jsonl.1".to_string(),
            ],
            allow_prefixes: Vec::new(),
        };
        let db_spec = WatchSpec {
            path: r"C:\Users\demo\.local\share\opencode".to_string(),
            recursive: false,
            allow_exact: Vec::new(),
            allow_prefixes: vec!["opencode.db".to_string()],
        };

        let ignored_buf = encode_notify_records(&[
            (3, "journal.sqlite"),
            (3, "journal.sqlite-wal"),
            (3, "journal.sqlite-shm"),
            (3, "notch-prefs.json"),
            (3, r"webview2-profile\EBWebView\Default\Cache\data_1"),
            (3, "opencode-spool.jsonl.rotlock"),
        ]);
        let ignored_names = parse_file_notify_buffer(&ignored_buf);
        assert_eq!(ignored_names.len(), 6);
        assert!(!ignored_names
            .iter()
            .any(|n| notify_matches_spec(n, &spool_spec)));
        assert!(!ignored_names
            .iter()
            .any(|n| notify_matches_spec(n, &db_spec)));

        let spool_buf =
            encode_notify_records(&[(3, "journal.sqlite-wal"), (3, "opencode-spool.jsonl")]);
        assert!(parse_file_notify_buffer(&spool_buf)
            .iter()
            .any(|n| notify_matches_spec(n, &spool_spec)));

        assert!(notify_matches_spec("OPENCODE-SPOOL.JSONL.1", &spool_spec));
        assert!(notify_matches_spec("opencode.db", &db_spec));
        assert!(notify_matches_spec("opencode.db-wal", &db_spec));
        assert!(notify_matches_spec("opencode.db-shm", &db_spec));
        assert!(!notify_matches_spec(r"nested\opencode.db-wal", &db_spec));

        // Merged spec when spool and opencode.db share the same directory.
        let mut merged = spool_spec.clone();
        merged.merge_from(&db_spec);
        assert!(!merged.recursive);
        assert!(notify_matches_spec("opencode-spool.jsonl", &merged));
        assert!(notify_matches_spec("opencode.db-wal", &merged));
        assert!(!notify_matches_spec("journal.sqlite-wal", &merged));
        assert!(!notify_matches_spec(r"webview2-profile\foo", &merged));
    }

    #[test]
    fn parse_file_notify_buffer_handles_truncated_and_zero_progress() {
        assert!(parse_file_notify_buffer(&[]).is_empty());
        assert!(parse_file_notify_buffer(&[0u8; 8]).is_empty());
        let mut bad = Vec::new();
        bad.extend_from_slice(&0u32.to_le_bytes());
        bad.extend_from_slice(&3u32.to_le_bytes());
        bad.extend_from_slice(&100u32.to_le_bytes());
        assert!(parse_file_notify_buffer(&bad).is_empty());
    }
}
