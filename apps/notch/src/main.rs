#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod native_notch;

use native_notch::{
    contains_pt, format_adapter_short, parse_iso_utc_ms, update_shadow_layered, NativeCheckTone,
    NativeLamp, NativeNotchData, NativePeekInfo, NativeRenderer, ShadowKey, SpringVal,
};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::io::{self, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::sync::atomic::{AtomicBool, AtomicIsize};
use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    core::*,
    Win32::{
        Foundation::{
            CloseHandle, GetLastError, LocalFree, COLORREF, ERROR_IO_PENDING, ERROR_PIPE_BUSY,
            GENERIC_READ, GENERIC_WRITE, HANDLE, HLOCAL, HWND, LPARAM, LRESULT, POINT, RECT,
            WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM,
        },
        Graphics::{
            Dwm::{
                DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_BORDER_COLOR,
                DWMWA_COLOR_NONE, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
            },
            Gdi::{
                CreateRoundRectRgn, DeleteObject, GetMonitorInfoW, MonitorFromWindow, SetWindowRgn,
                HGDIOBJ, HRGN, MONITORINFO, MONITOR_DEFAULTTONEAREST,
            },
        },
        Storage::FileSystem::{
            CreateFileW, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OVERLAPPED,
            FILE_SHARE_NONE, OPEN_EXISTING,
        },
        System::{
            Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
            Console::{GetConsoleWindow, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE},
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
                SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            },
            Pipes::WaitNamedPipeW,
            RemoteDesktop::{
                WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
                NOTIFY_FOR_THIS_SESSION,
            },
            Threading::{
                CreateEventW, CreateMutexW, OpenProcess, QueryFullProcessImageNameW, ResetEvent,
                SetEvent, WaitForMultipleObjects, WaitForSingleObject, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        },
        UI::{
            Controls::{MARGINS, WM_MOUSELEAVE},
            HiDpi::{
                GetDpiForWindow, SetProcessDpiAwareness, SetProcessDpiAwarenessContext,
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE,
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, PROCESS_PER_MONITOR_DPI_AWARE,
            },
            Input::KeyboardAndMouse::{
                ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
            },
            Shell::{
                SHCreateMemStream, SHQueryUserNotificationState, QUNS_PRESENTATION_MODE,
                QUNS_RUNNING_D3D_FULL_SCREEN,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
                DestroyWindow, DispatchMessageW, FindWindowW, GetClientRect, GetCursorPos,
                GetMessageW, GetWindowRect, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
                KillTimer, LoadCursorW, PeekMessageW, PostMessageW, PostQuitMessage,
                RegisterClassW, RegisterWindowMessageW, SendMessageTimeoutW, SetCursor,
                SetForegroundWindow, SetLayeredWindowAttributes, SetTimer, SetWindowPos,
                SetWindowTextW, ShowWindow, SystemParametersInfoW, TrackPopupMenuEx,
                TranslateMessage, HTCLIENT, HTTRANSPARENT, IDC_HAND, LWA_ALPHA, MA_NOACTIVATE,
                MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED,
                PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PM_REMOVE, SMTO_ABORTIFHUNG,
                SPI_GETCLIENTAREAANIMATION, SPI_SETWORKAREA, SWP_NOACTIVATE, SWP_NOMOVE,
                SWP_NOREDRAW, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOW, SW_SHOWNOACTIVATE,
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, TPM_RETURNCMD, TPM_RIGHTBUTTON, WA_INACTIVE,
                WINDOW_EX_STYLE, WM_ACTIVATE, WM_APP, WM_CAPTURECHANGED, WM_CLOSE, WM_DESTROY,
                WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP,
                WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCHITTEST, WM_NULL, WM_POWERBROADCAST, WM_QUIT,
                WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_SETTINGCHANGE, WM_SIZE, WM_TIMER,
                WM_WTSSESSION_CHANGE, WNDCLASSW, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
                WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
                WS_EX_TRANSPARENT, WS_POPUP, WTS_SESSION_UNLOCK,
            },
        },
    },
};

type BoxResult<T> = std::result::Result<T, Box<dyn std::error::Error>>;

thread_local! {
    static CONTROLLER: RefCell<Option<ICoreWebView2Controller>> = const { RefCell::new(None) };
    static NOTCH_HWND: RefCell<Option<HWND>> = const { RefCell::new(None) };
    static BRIDGE_HWND: Cell<Option<HWND>> = const { Cell::new(None) };
    static BRIDGE_WEBVIEW: RefCell<Option<ICoreWebView2>> = const { RefCell::new(None) };
    static BRIDGE_TOKEN: Cell<i64> = const { Cell::new(0) };
    static NOTCH_WORK: RefCell<Option<RECT>> = const { RefCell::new(None) };
    static NOTCH_TARGET_EXPANDED: Cell<bool> = const { Cell::new(false) };
    static NOTCH_METRICS_W: Cell<f64> = const { Cell::new(DEFAULT_NOTCH_W as f64) };
    static NOTCH_METRICS_H: Cell<f64> = const { Cell::new(DEFAULT_NOTCH_H as f64) };
    static NOTCH_PEEKING: Cell<bool> = const { Cell::new(false) };
    static NOTCH_PEEK_W: Cell<f64> = const { Cell::new(456.0) };
    static NOTCH_PEEK_H: Cell<f64> = const { Cell::new(76.0) };
}

const NOTCH_ORIGIN: &str = "https://awr-notch.local/";
const IPC_MAX_MESSAGE: usize = 128 * 1024;
const IPC_MAX_LINE: usize = 64 * 1024;
const IPC_QUEUE_CAP: usize = 32;
const IPC_REPLIES_CAP: usize = 128;
const PIPE_MAX_LINE: usize = 2 * 1024 * 1024;
const PIPE_IO_TIMEOUT_MS: u32 = 5000;
const PIPE_OPEN_TIMEOUT_MS: u32 = 2000;
const WEBVIEW_ADDITIONAL_ARGS: &str = "--disable-background-networking --disable-default-apps --disable-extensions --disable-sync --no-first-run --renderer-process-limit=1 --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection";

const WM_APP_IPC_REPLY: u32 = WM_APP + 1;
const WM_APP_NATIVE_DATA: u32 = WM_APP + 2;
const WM_APP_ACTIVATE_EXPAND: u32 = WM_APP + 3;
const WM_APP_SHELL_STATE: u32 = WM_APP + 4;

macro_rules! logf {
    ($($arg:tt)*) => {
        log_line(StdStream::Out, &format!($($arg)*))
    };
}

macro_rules! logerr {
    ($($arg:tt)*) => {
        log_line(StdStream::Err, &format!($($arg)*))
    };
}

const NOTCH_BUILD_VERSION: i64 = 3;

static NOTCH_ACTIVATE_MSG: OnceLock<u32> = OnceLock::new();

fn notch_activate_msg() -> u32 {
    *NOTCH_ACTIVATE_MSG.get_or_init(|| unsafe { RegisterWindowMessageW(w!("AwrNotchActivate")) })
}

fn notch_build_version() -> i64 {
    if test_mode() {
        if let Some(v) = std::env::var("AWR_SHELL_FAKE_VERSION")
            .ok()
            .and_then(|v| v.trim().parse::<i64>().ok())
        {
            return v;
        }
    }
    NOTCH_BUILD_VERSION
}

fn test_mode() -> bool {
    cfg!(debug_assertions)
        || std::env::var("AWR_SHELL_TEST")
            .map(|v| v == "1")
            .unwrap_or(false)
}

fn fnv1a32_hex(s: &str) -> String {
    let mut h: u32 = 0x811c9dc5;
    for b in s.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x01000193);
    }
    format!("{h:08x}")
}

fn win32_code(e: &windows::core::Error) -> u32 {
    (e.code().0 as u32) & 0xFFFF
}

fn is_io_pending(e: &windows::core::Error) -> bool {
    win32_code(e) == ERROR_IO_PENDING.0
}

fn ipc_method_allowed(method: &str) -> bool {
    matches!(
        method,
        "ping"
            | "list_sessions"
            | "get_receipt"
            | "delete_session"
            | "delete_all_local_history"
            | "open_workspace"
            | "export_resume_prompt"
            | "export_receipt_markdown"
    )
}

fn valid_session_id(sid: &str) -> bool {
    !sid.is_empty()
        && sid.len() <= 128
        && sid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_notch_uri(uri: &str) -> bool {
    uri == "https://awr-notch.local" || uri.starts_with(NOTCH_ORIGIN)
}

fn devtools_enabled() -> bool {
    test_mode()
        && std::env::var("AWR_SHELL_DEVTOOLS")
            .map(|v| v == "1")
            .unwrap_or(false)
}

fn valid_bridge_token(token: &str) -> bool {
    let Some(rest) = token.strip_prefix("shell-") else {
        return false;
    };
    !rest.is_empty() && rest.len() <= 20 && rest.bytes().all(|b| b.is_ascii_digit())
}

fn looks_like_secret(token: &str) -> bool {
    let lower = token.to_ascii_lowercase();
    if lower.starts_with("-----begin") {
        return true;
    }
    if lower.starts_with("sk-")
        || lower.starts_with("sk_live_")
        || lower.starts_with("pk_live_")
        || lower.starts_with("ghp_")
        || lower.starts_with("github_pat_")
        || lower.starts_with("xoxb-")
        || lower.starts_with("xoxp-")
        || (lower.starts_with("akia") && token.len() >= 20)
    {
        return true;
    }
    let dots = token.bytes().filter(|b| *b == b'.').count();
    if dots >= 2
        && token.len() >= 40
        && token
            .split('.')
            .next()
            .map(|h| h.starts_with("eyJ"))
            .unwrap_or(false)
    {
        return true;
    }
    if let Some((k, v)) = token.split_once('=') {
        let key = k
            .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
            .to_ascii_lowercase();
        let secret_key = [
            "token",
            "secret",
            "password",
            "passwd",
            "api_key",
            "apikey",
            "authorization",
            "auth",
            "access_key",
            "private_key",
            "client_secret",
            "sig",
        ]
        .iter()
        .any(|s| key == *s || key.ends_with(s));
        if secret_key && v.len() >= 4 {
            return true;
        }
    }
    false
}

fn redact_log_text(input: &str, max: usize) -> String {
    let mut out = String::with_capacity(input.len().min(max));
    let mut in_pem = false;
    let mut redact_next = false;
    for raw in input.split_whitespace() {
        if out.len() >= max {
            break;
        }
        let mut token = raw.to_string();
        if in_pem {
            if raw.contains("-----END") {
                in_pem = false;
            }
            token = "[redacted-pem]".to_string();
        } else if raw.contains("-----BEGIN") {
            in_pem = !raw.contains("-----END");
            token = "[redacted-pem]".to_string();
        } else if redact_next || looks_like_secret(&token) {
            token = "[redacted]".to_string();
        }
        redact_next = raw.eq_ignore_ascii_case("bearer")
            || raw.eq_ignore_ascii_case("authorization:")
            || raw.eq_ignore_ascii_case("authorization=");
        if !out.is_empty() {
            out.push(' ');
        }
        let rem = max.saturating_sub(out.len());
        if token.len() <= rem {
            out.push_str(&token);
        } else {
            for ch in token.chars() {
                if out.len() + ch.len_utf8() > max {
                    break;
                }
                out.push(ch);
            }
            break;
        }
    }
    out
}

enum NotchGuard {
    Owned,
    Blocked,
}

fn normalize_exe_path(path: &str) -> String {
    let p = path.strip_prefix(r"\\?\").unwrap_or(path);
    p.replace('/', "\\").to_ascii_lowercase()
}

fn window_belongs_to_current_exe(hwnd: HWND) -> bool {
    unsafe {
        let mut pid: u32 = 0;
        let tid = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if tid == 0 || pid == 0 {
            return false;
        }
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        if result.is_err() {
            return false;
        }
        let owner = String::from_utf16_lossy(&buf[..len as usize]);
        let Ok(current) = std::env::current_exe() else {
            return false;
        };
        normalize_exe_path(&owner) == normalize_exe_path(&current.to_string_lossy())
    }
}

fn find_existing_notch_window() -> Option<HWND> {
    for cls in ["AwrNativeNotch", "AwrWebViewShellNotch"] {
        let wide: Vec<u16> = cls.encode_utf16().chain(std::iter::once(0)).collect();
        if let Ok(hwnd) = unsafe { FindWindowW(PCWSTR(wide.as_ptr()), PCWSTR::null()) } {
            if !hwnd.is_invalid() && !hwnd.0.is_null() && window_belongs_to_current_exe(hwnd) {
                return Some(hwnd);
            }
        }
    }
    None
}

fn activate_existing_notch() -> bool {
    let no_window_deadline = Instant::now() + Duration::from_millis(2000);
    let busy_deadline = Instant::now() + Duration::from_millis(8000);
    loop {
        if let Some(hwnd) = find_existing_notch_window() {
            let mut result: usize = 0;
            let r = unsafe {
                SendMessageTimeoutW(
                    hwnd,
                    notch_activate_msg(),
                    WPARAM(0),
                    LPARAM(0),
                    SMTO_ABORTIFHUNG,
                    2000,
                    Some(&mut result),
                )
            };
            if r.0 != 0 {
                let v = result as i64;
                logf!(
                    "SINGLE_INSTANCE_ACTIVATE_REPLY version={v} mine={}",
                    notch_build_version()
                );
                return v == notch_build_version();
            }
            logf!("SINGLE_INSTANCE_ACTIVATE_TIMEOUT");
            if Instant::now() >= busy_deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(250));
            continue;
        }
        if Instant::now() >= no_window_deadline {
            logf!("SINGLE_INSTANCE_ACTIVATE_NO_WINDOW");
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn acquire_notch_guard(pipe_name: &str) -> NotchGuard {
    let name = format!(r"Local\AwrNotch_{}", fnv1a32_hex(pipe_name));
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let handle = match unsafe { CreateMutexW(None, false, PCWSTR(wide.as_ptr())) } {
        Ok(h) => h,
        Err(e) => {
            logerr!("SINGLE_INSTANCE_MUTEX_FAILED name={name} error={e}");
            if find_existing_notch_window().is_some() && activate_existing_notch() {
                logf!("SINGLE_INSTANCE_BLOCKED name={name} action=activate_fallback");
                return NotchGuard::Blocked;
            }
            return NotchGuard::Owned;
        }
    };
    let r = unsafe { WaitForSingleObject(handle, 0) };
    if r == WAIT_OBJECT_0 {
        return NotchGuard::Owned;
    }
    if r == WAIT_ABANDONED {
        logf!("SINGLE_INSTANCE_ABANDONED name={name}");
        return NotchGuard::Owned;
    }
    if activate_existing_notch() {
        logf!("SINGLE_INSTANCE_BLOCKED name={name} action=activate");
        return NotchGuard::Blocked;
    }
    logf!("SINGLE_INSTANCE_TAKEOVER name={name}");
    let budget_ms: u64 = if test_mode() {
        std::env::var("AWR_SHELL_TAKEOVER_MS")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(12_000)
    } else {
        12_000
    };
    let Some(hwnd) = find_existing_notch_window() else {
        // Avoid looping 12s with no matching window to close; allow a short
        // grace period in case a sibling instance is mid-startup.
        let grace_deadline = Instant::now() + Duration::from_millis(budget_ms.min(500));
        loop {
            let r = unsafe { WaitForSingleObject(handle, 100) };
            if r == WAIT_OBJECT_0 || r == WAIT_ABANDONED {
                logf!("SINGLE_INSTANCE_TAKEOVER_ACQUIRED name={name}");
                return NotchGuard::Owned;
            }
            if let Some(h) = find_existing_notch_window() {
                let _ = unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) };
                break;
            }
            if Instant::now() >= grace_deadline {
                logf!("SINGLE_INSTANCE_TAKEOVER_FAILED name={name} reason=no_matching_window");
                return NotchGuard::Blocked;
            }
        }
        let deadline = Instant::now() + Duration::from_millis(budget_ms);
        loop {
            let r = unsafe { WaitForSingleObject(handle, 200) };
            if r == WAIT_OBJECT_0 || r == WAIT_ABANDONED {
                logf!("SINGLE_INSTANCE_TAKEOVER_ACQUIRED name={name}");
                return NotchGuard::Owned;
            }
            if Instant::now() >= deadline {
                logf!("SINGLE_INSTANCE_TAKEOVER_FAILED name={name}");
                return NotchGuard::Blocked;
            }
        }
    };
    let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    let deadline = Instant::now() + Duration::from_millis(budget_ms);
    loop {
        let r = unsafe { WaitForSingleObject(handle, 200) };
        if r == WAIT_OBJECT_0 || r == WAIT_ABANDONED {
            logf!("SINGLE_INSTANCE_TAKEOVER_ACQUIRED name={name}");
            return NotchGuard::Owned;
        }
        if Instant::now() >= deadline {
            logf!("SINGLE_INSTANCE_TAKEOVER_FAILED name={name}");
            return NotchGuard::Blocked;
        }
    }
}

struct IpcJob {
    token: String,
    line: String,
}

struct IpcReply {
    token: String,
    status: u16,
    body: String,
}

static IPC_REPLIES: OnceLock<Mutex<VecDeque<IpcReply>>> = OnceLock::new();
static IPC_TX: OnceLock<mpsc::SyncSender<IpcJob>> = OnceLock::new();
static DACL_PROBED: AtomicBool = AtomicBool::new(false);

static DETAIL_SEEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static REDUCED_MOTION: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static NOTCH_DPI: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(96);

#[derive(Clone, Copy)]
enum StdStream {
    Out,
    Err,
}

static LOG_FILE: OnceLock<Option<std::sync::Mutex<std::fs::File>>> = OnceLock::new();

fn configured_log_path() -> Option<std::path::PathBuf> {
    match std::env::var("AWR_SHELL_LOG") {
        Ok(p) if !p.is_empty() => Some(std::path::PathBuf::from(p)),
        _ => None,
    }
}

fn log_file() -> Option<&'static std::sync::Mutex<std::fs::File>> {
    LOG_FILE
        .get_or_init(|| {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(configured_log_path()?)
                .ok()
                .map(std::sync::Mutex::new)
        })
        .as_ref()
}

fn log_write_handle(stream: StdStream, bytes: &[u8]) {
    let which = match stream {
        StdStream::Out => STD_OUTPUT_HANDLE,
        StdStream::Err => STD_ERROR_HANDLE,
    };
    unsafe {
        if let Ok(handle) = GetStdHandle(which) {
            if !handle.is_invalid() {
                let mut written: u32 = 0;
                let _ = WriteFile(handle, Some(bytes), Some(&mut written), None);
            }
        }
    }
}

fn log_line(stream: StdStream, text: &str) {
    let mut line = String::with_capacity(text.len() + 2);
    line.push_str(text);
    line.push_str("\r\n");
    if let Some(mutex) = log_file() {
        if let Ok(mut f) = mutex.lock() {
            let _ = f.write_all(line.as_bytes());
            let _ = f.flush();
        }
    }
    log_write_handle(stream, line.as_bytes());
}

fn log_panic_line(text: &str) {
    let mut line = String::with_capacity(text.len() + 2);
    line.push_str(text);
    line.push_str("\r\n");
    if let Some(mutex) = LOG_FILE.get().and_then(|o| o.as_ref()) {
        if let Ok(mut f) = mutex.try_lock() {
            let _ = f.write_all(line.as_bytes());
            let _ = f.flush();
        }
    }
    log_write_handle(StdStream::Err, line.as_bytes());
}

fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        log_panic_line(&format!("PANIC {info}"));
    }));
}

fn set_dpi_awareness_v2() {
    unsafe {
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_err()
            && SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE).is_err()
        {
            let _ = SetProcessDpiAwareness(PROCESS_PER_MONITOR_DPI_AWARE);
        }
    }
}

fn query_reduced_motion() -> bool {
    let mut anim_enabled: i32 = 1;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut anim_enabled as *mut i32 as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok() && anim_enabled == 0
}

const DWMSBT_TRANSIENTWINDOW: i32 = 3;
const WCA_ACCENT_POLICY: i32 = 19;
const ACCENT_ENABLE_ACRYLICBLURBEHIND: i32 = 4;
const ACCENT_TINT_ABGR: u32 = 0xCC1C_211E;

#[repr(C)]
struct AccentPolicy {
    accent_state: i32,
    accent_flags: i32,
    gradient_color: u32,
    animation_id: i32,
}

#[repr(C)]
struct WindowCompositionAttributeData {
    attribute: i32,
    data: *mut c_void,
    size_of_data: usize,
}

type SetWindowCompositionAttributeFn =
    unsafe extern "system" fn(HWND, *mut WindowCompositionAttributeData) -> i32;

fn resolve_set_window_composition_attribute() -> Option<SetWindowCompositionAttributeFn> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(lp_module_name: *const u16) -> *mut c_void;
        fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *const c_void;
    }
    unsafe {
        let hmod = GetModuleHandleW(w!("user32.dll").as_ptr());
        if hmod.is_null() {
            return None;
        }
        let proc = GetProcAddress(hmod, c"SetWindowCompositionAttribute".as_ptr().cast::<u8>());
        if proc.is_null() {
            return None;
        }
        Some(std::mem::transmute::<
            *const c_void,
            SetWindowCompositionAttributeFn,
        >(proc))
    }
}

fn glass_dwm(hwnd: HWND) -> std::result::Result<(), i32> {
    let margins = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    let extend = unsafe { DwmExtendFrameIntoClientArea(hwnd, &margins) };
    logf!(
        "NOTCH_GLASS_EXTEND hresult=0x{:08X}",
        extend.map(|_| 0u32).unwrap_or_else(|e| e.code().0 as u32)
    );
    let dark: i32 = 1;
    let dark_hr = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const i32 as *const c_void,
            std::mem::size_of::<i32>() as u32,
        )
    };
    logf!(
        "NOTCH_GLASS_DARK hresult=0x{:08X}",
        dark_hr.map(|_| 0u32).unwrap_or_else(|e| e.code().0 as u32)
    );
    let border: u32 = DWMWA_COLOR_NONE;
    let border_hr = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &border as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        )
    };
    logf!(
        "NOTCH_GLASS_BORDER hresult=0x{:08X}",
        border_hr
            .map(|_| 0u32)
            .unwrap_or_else(|e| e.code().0 as u32)
    );
    let backdrop: i32 = DWMSBT_TRANSIENTWINDOW;
    match unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &backdrop as *const i32 as *const c_void,
            std::mem::size_of::<i32>() as u32,
        )
    } {
        Ok(()) => Ok(()),
        Err(e) => Err(e.code().0),
    }
}

fn glass_accent(hwnd: HWND) -> std::result::Result<(), u32> {
    let mut policy = AccentPolicy {
        accent_state: ACCENT_ENABLE_ACRYLICBLURBEHIND,
        accent_flags: 2,
        gradient_color: ACCENT_TINT_ABGR,
        animation_id: 0,
    };
    let mut data = WindowCompositionAttributeData {
        attribute: WCA_ACCENT_POLICY,
        data: &mut policy as *mut AccentPolicy as *mut c_void,
        size_of_data: std::mem::size_of::<AccentPolicy>(),
    };
    let Some(set_wca) = resolve_set_window_composition_attribute() else {
        return Err(127);
    };
    let ok = unsafe { set_wca(hwnd, &mut data) };
    if ok != 0 {
        Ok(())
    } else {
        Err(unsafe { GetLastError().0 })
    }
}

fn transparent_dwm(hwnd: HWND) -> std::result::Result<(), i32> {
    let margins = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    if let Err(e) = unsafe { DwmExtendFrameIntoClientArea(hwnd, &margins) } {
        return Err(e.code().0);
    }
    let _ = unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA) };
    let dark: i32 = 1;
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const i32 as *const c_void,
            std::mem::size_of::<i32>() as u32,
        )
    };
    let border: u32 = DWMWA_COLOR_NONE;
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &border as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        )
    };
    Ok(())
}

fn apply_glass(hwnd: HWND, glass_requested: bool, forced_solid: bool) -> (&'static str, u32) {
    if forced_solid {
        logf!("NOTCH_GLASS_SKIPPED reason=forced_solid");
        return ("page", 0);
    }
    if !glass_requested {
        return match transparent_dwm(hwnd) {
            Ok(()) => ("transparent", 0),
            Err(hr) => {
                logf!("NOTCH_TRANSPARENT_DWM_FAILED hresult=0x{hr:08X}");
                ("page", hr as u32)
            }
        };
    }
    match glass_dwm(hwnd) {
        Ok(()) => ("dwm-acrylic", 0),
        Err(hr) => {
            logf!("NOTCH_GLASS_DWM_FAILED hresult=0x{hr:08X}");
            match glass_accent(hwnd) {
                Ok(()) => ("accent-acrylic", 0),
                Err(code) => {
                    logf!("NOTCH_GLASS_ACCENT_FAILED win32_error={code}");
                    let zero = MARGINS {
                        cxLeftWidth: 0,
                        cxRightWidth: 0,
                        cyTopHeight: 0,
                        cyBottomHeight: 0,
                    };
                    let reset = unsafe { DwmExtendFrameIntoClientArea(hwnd, &zero) };
                    logf!(
                        "NOTCH_GLASS_EXTEND_RESET hresult=0x{:08X}",
                        reset.map(|_| 0u32).unwrap_or_else(|e| e.code().0 as u32)
                    );
                    ("page", code)
                }
            }
        }
    }
}

const NOTCH_PAD_X: f64 = 28.0;
const NOTCH_PAD_TOP: f64 = 8.0;
const NOTCH_PAD_BOTTOM_COLLAPSED: f64 = 18.0;
const NOTCH_PAD_BOTTOM_PEEK: f64 = 28.0;
const NOTCH_PAD_BOTTOM_EXPANDED: f64 = 48.0;
const NOTCH_PEEK_W_MIN: f64 = 320.0;
const NOTCH_PEEK_W_MAX: f64 = 560.0;
const NOTCH_PEEK_H_MIN: f64 = 60.0;
const NOTCH_PEEK_H_MAX: f64 = 128.0;

const DEFAULT_NOTCH_W: i32 = 540;
const DEFAULT_NOTCH_H: i32 = 300;
const NOTCH_W_MIN: f64 = 380.0;
const NOTCH_W_MAX: f64 = 680.0;
const NOTCH_H_MIN: f64 = 140.0;
const NOTCH_H_MAX: f64 = 480.0;
const NOTCH_COLLAPSED_W_DEFAULT: f64 = 340.0;
const NOTCH_COLLAPSED_W_MIN: f64 = 170.0;
const NOTCH_COLLAPSED_W_MAX: f64 = 560.0;
const NOTCH_H_COLLAPSED: f64 = 38.0;
const NOTCH_H_COLLAPSED_MIN: f64 = 32.0;
const NOTCH_H_COLLAPSED_MAX: f64 = 48.0;
const NOTCH_R_CARD: f64 = 20.0;
const NOTCH_SETTLE_TIMER_ID: usize = 2;
const NOTCH_SETTLE_FALLBACK_MS: u32 = 550;

static NOTCH_TRANSPARENT_CANVAS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(true);
static NOTCH_COLLAPSE_PENDING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static NATIVE_HOST_ACTIVE: AtomicBool = AtomicBool::new(false);
static NATIVE_STOP: AtomicBool = AtomicBool::new(false);
static SUPPRESS_QUIT_ON_DESTROY: AtomicBool = AtomicBool::new(false);
static NATIVE_SHARED_DATA: OnceLock<Mutex<Option<NativeNotchData>>> = OnceLock::new();
static NATIVE_POLL_WAKE: OnceLock<Arc<(Mutex<bool>, Condvar)>> = OnceLock::new();
static NATIVE_WAKE_EVENT: AtomicIsize = AtomicIsize::new(0);

const NATIVE_SPRING_TIMER_ID: usize = 10;
const NATIVE_IDLE_DESTROY_TIMER_ID: usize = 11;
const NATIVE_AUTOEXPAND_TIMER_ID: usize = 12;
const NATIVE_FIRST_RUN_TIMER_ID: usize = 13;
const NATIVE_FULLSCREEN_TIMER_ID: usize = 14;
const NATIVE_FIRST_RUN_DELAY_MS: u32 = 500;
const NATIVE_FULLSCREEN_CHECK_MS: u32 = 1500;
const NATIVE_DEFAULT_IDLE_DESTROY_MS: u32 = 60_000;
const NATIVE_PEEK_W: f64 = 456.0;
const NATIVE_PEEK_H: f64 = 74.0;
const NATIVE_PEEK_TTL_MS: u64 = 4800;
const NOTCH_W_TUCKED: f64 = 108.0;
const NOTCH_H_TUCKED: f64 = 9.0;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct NotchPrefs {
    mute_peeks: bool,
    tuck_when_idle: bool,
    tucked_manual: bool,
    first_run_seen: bool,
}

static STARTUP_ENABLED_CACHE: AtomicBool = AtomicBool::new(false);
static SHELL_LAST_ERROR: OnceLock<Mutex<Option<String>>> = OnceLock::new();

fn set_shell_last_error(err: Option<String>) {
    let lock = SHELL_LAST_ERROR.get_or_init(|| Mutex::new(None));
    if let Ok(mut g) = lock.lock() {
        *g = err;
    }
}

fn get_shell_last_error() -> Option<String> {
    SHELL_LAST_ERROR
        .get()
        .and_then(|m| m.lock().ok().and_then(|g| g.clone()))
}

fn normalize_pipe_name(raw: &str) -> String {
    let trimmed = raw.trim();
    const PREFIX: &str = r"\\.\pipe\";
    if let Some(prefix) = trimmed.get(..PREFIX.len()) {
        if prefix.eq_ignore_ascii_case(PREFIX) {
            if let Some(rest) = trimmed.get(PREFIX.len()..) {
                return rest.to_string();
            }
        }
    }
    trimmed.to_string()
}

fn can_manage_system_integrations(pipe_name: &str) -> bool {
    !test_mode() && normalize_pipe_name(pipe_name) == "agent-work-receipt"
}

fn notch_prefs_path(pipe_name: &str) -> Option<std::path::PathBuf> {
    if !can_manage_system_integrations(pipe_name) {
        return None;
    }
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(
        std::path::PathBuf::from(local)
            .join("AgentWorkReceipt")
            .join("notch-prefs.json"),
    )
}

fn parse_notch_prefs(raw: &str) -> Option<NotchPrefs> {
    let v = serde_json::from_str::<serde_json::Value>(raw).ok()?;
    Some(NotchPrefs {
        mute_peeks: v
            .get("mute_peeks")
            .and_then(|x| x.as_bool())
            .unwrap_or(false),
        tuck_when_idle: v
            .get("tuck_when_idle")
            .and_then(|x| x.as_bool())
            .unwrap_or(false),
        tucked_manual: v
            .get("tucked_manual")
            .and_then(|x| x.as_bool())
            .unwrap_or(false),
        first_run_seen: v
            .get("first_run_seen")
            .and_then(|x| x.as_bool())
            .unwrap_or(false),
    })
}

fn encode_notch_prefs(prefs: NotchPrefs) -> String {
    serde_json::json!({
        "mute_peeks": prefs.mute_peeks,
        "tuck_when_idle": prefs.tuck_when_idle,
        "tucked_manual": prefs.tucked_manual,
        "first_run_seen": prefs.first_run_seen,
    })
    .to_string()
}

fn load_notch_prefs(pipe_name: &str) -> NotchPrefs {
    let Some(path) = notch_prefs_path(pipe_name) else {
        return NotchPrefs::default();
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return NotchPrefs::default();
    };
    parse_notch_prefs(&raw).unwrap_or_default()
}

fn save_notch_prefs(pipe_name: &str, prefs: NotchPrefs) {
    let Some(path) = notch_prefs_path(pipe_name) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, encode_notch_prefs(prefs));
}

fn find_bundled_plugin_and_helper() -> (Option<std::path::PathBuf>, Option<std::path::PathBuf>) {
    let mut roots: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        let mut cur = exe.parent().map(|p| p.to_path_buf());
        for _ in 0..5 {
            if let Some(dir) = cur {
                roots.push(dir.clone());
                cur = dir.parent().map(|p| p.to_path_buf());
            } else {
                break;
            }
        }
    }
    let mut plugin: Option<std::path::PathBuf> = None;
    let mut helper: Option<std::path::PathBuf> = None;
    for r in roots {
        if plugin.is_none() {
            let p = r.join("plugins").join("opencode").join("awr-bridge.js");
            if p.is_file() {
                plugin = Some(p);
            }
        }
        if helper.is_none() {
            let h = r.join("tools").join("awr-opencode.ps1");
            if h.is_file() {
                helper = Some(h);
            }
        }
        if plugin.is_some() && helper.is_some() {
            break;
        }
    }
    (plugin, helper)
}

type PluginStateSnapshot = (&'static str, bool, bool, bool);
const PLUGIN_CACHE_TTL: Duration = Duration::from_secs(10);
static PLUGIN_STATE_CACHE: OnceLock<Mutex<Option<(Instant, PluginStateSnapshot)>>> =
    OnceLock::new();
static PLUGIN_REFRESH_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

fn detect_opencode_plugin_state() -> (&'static str, bool, bool) {
    let profile = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    let Some(home) = profile else {
        return ("unknown", false, false);
    };
    let home_path = std::path::PathBuf::from(home);
    let oc_dir = home_path.join(".config").join("opencode");
    let oc_found = oc_dir.is_dir();
    let dest = oc_dir.join("plugins").join("awr-bridge.js");
    let spool_found = std::env::var_os("AWR_OPENCODE_SPOOL")
        .filter(|s| !s.is_empty() && s != "off")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("LOCALAPPDATA").map(|l| {
                std::path::PathBuf::from(l)
                    .join("AgentWorkReceipt")
                    .join("opencode-spool.jsonl")
            })
        })
        .map(|p| p.is_file())
        .unwrap_or(false);

    if !dest.is_file() {
        return ("missing", oc_found, spool_found);
    }
    let (bundled_opt, _) = find_bundled_plugin_and_helper();
    if let Some(bundled) = bundled_opt {
        match (std::fs::read(&dest), std::fs::read(&bundled)) {
            (Ok(a), Ok(b)) if a == b => ("connected", oc_found, spool_found),
            (Ok(_), Ok(_)) => ("outdated", oc_found, spool_found),
            _ => ("unknown", oc_found, spool_found),
        }
    } else {
        ("unknown", oc_found, spool_found)
    }
}

fn probe_plugin_state_full() -> PluginStateSnapshot {
    let (state, oc_found, spool_found) = detect_opencode_plugin_state();
    let (_, helper_opt) = find_bundled_plugin_and_helper();
    (state, oc_found, spool_found, helper_opt.is_some())
}

fn update_plugin_state_cache() -> PluginStateSnapshot {
    let snap = probe_plugin_state_full();
    let lock = PLUGIN_STATE_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(mut g) = lock.lock() {
        *g = Some((Instant::now(), snap));
    }
    snap
}

fn refresh_plugin_state_async() {
    if PLUGIN_REFRESH_IN_FLIGHT
        .compare_exchange(
            false,
            true,
            std::sync::atomic::Ordering::SeqCst,
            std::sync::atomic::Ordering::SeqCst,
        )
        .is_err()
    {
        return;
    }
    std::thread::spawn(|| {
        let _ = update_plugin_state_cache();
        PLUGIN_REFRESH_IN_FLIGHT.store(false, std::sync::atomic::Ordering::SeqCst);
    });
}

fn cached_plugin_state() -> PluginStateSnapshot {
    let lock = PLUGIN_STATE_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(g) = lock.lock() {
        if let Some((at, snap)) = *g {
            if at.elapsed() > PLUGIN_CACHE_TTL {
                refresh_plugin_state_async();
            }
            return snap;
        }
    }
    refresh_plugin_state_async();
    ("unknown", false, false, false)
}

fn startup_enabled(pipe_name: &str) -> bool {
    use std::os::windows::process::CommandExt;
    if !can_manage_system_integrations(pipe_name) {
        return false;
    }
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("reg.exe")
        .args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            "AgentWorkReceipt",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    matches!(out, Ok(o) if o.status.success())
}

fn set_startup_enabled(pipe_name: &str, enable: bool) -> bool {
    use std::os::windows::process::CommandExt;
    if !can_manage_system_integrations(pipe_name) {
        return false;
    }
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    if enable {
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        let val = format!("\"{}\"", exe.display());
        let out = std::process::Command::new("reg.exe")
            .args([
                "add",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "AgentWorkReceipt",
                "/t",
                "REG_SZ",
                "/d",
                &val,
                "/f",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        matches!(out, Ok(o) if o.status.success())
    } else {
        let out = std::process::Command::new("reg.exe")
            .args([
                "delete",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "AgentWorkReceipt",
                "/f",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        matches!(out, Ok(o) if o.status.success())
    }
}

fn run_plugin_helper(pipe_name: &str, action: &str) -> (bool, Option<String>) {
    use std::os::windows::process::CommandExt;
    if !can_manage_system_integrations(pipe_name) {
        return (false, Some("Disabled in test mode".to_string()));
    }
    let (_, helper_opt) = find_bundled_plugin_and_helper();
    let Some(helper) = helper_opt else {
        return (false, Some("Plugin helper script not found".to_string()));
    };
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&helper)
        .args([action, "-Quiet"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    match out {
        Ok(o) if o.status.success() => (true, None),
        Ok(o) => {
            let txt = format!(
                "{} {}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            );
            let msg = txt
                .lines()
                .find(|l| l.contains("AWR_PLUGIN_ERROR"))
                .map(|l| l.replace("AWR_PLUGIN_ERROR", "").trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    format!(
                        "Plugin helper exited with code {}",
                        o.status.code().unwrap_or(-1)
                    )
                });
            (false, Some(msg))
        }
        Err(e) => (false, Some(format!("Failed to run PowerShell: {e}"))),
    }
}

fn spawn_shell_action(hwnd: HWND, pipe_name: String, action: &'static str) {
    let hwnd_raw = hwnd.0 as isize;
    std::thread::spawn(move || {
        match action {
            "refresh_startup" => {
                let on = startup_enabled(&pipe_name);
                STARTUP_ENABLED_CACHE.store(on, std::sync::atomic::Ordering::SeqCst);
            }
            "toggle_startup" => {
                let cur = startup_enabled(&pipe_name);
                let ok = set_startup_enabled(&pipe_name, !cur);
                let on = startup_enabled(&pipe_name);
                STARTUP_ENABLED_CACHE.store(on, std::sync::atomic::Ordering::SeqCst);
                set_shell_last_error(if ok {
                    None
                } else {
                    Some("Could not update Windows startup setting".to_string())
                });
            }
            "install_plugin" => {
                let (_, err) = run_plugin_helper(&pipe_name, "install");
                set_shell_last_error(err);
                let _ = update_plugin_state_cache();
            }
            "remove_plugin" => {
                let (_, err) = run_plugin_helper(&pipe_name, "remove");
                set_shell_last_error(err);
                let _ = update_plugin_state_cache();
            }
            "refresh_plugin" => {
                let _ = update_plugin_state_cache();
            }
            _ => {}
        }
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd_raw as *mut c_void)),
                WM_APP_SHELL_STATE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    });
}

fn build_shell_state_json(pipe_name: &str, prefs: NotchPrefs) -> String {
    let can_manage = can_manage_system_integrations(pipe_name);
    let (plugin_state, opencode_found, spool_found, has_plugin_helper) = cached_plugin_state();
    let startup = STARTUP_ENABLED_CACHE.load(std::sync::atomic::Ordering::SeqCst);
    let last_err = get_shell_last_error();
    serde_json::json!({
        "type": "awr-shell-state",
        "mute_peeks": prefs.mute_peeks,
        "tuck_when_idle": prefs.tuck_when_idle,
        "tucked_manual": prefs.tucked_manual,
        "startup_enabled": startup,
        "can_manage": can_manage,
        "has_plugin_helper": has_plugin_helper,
        "plugin_state": plugin_state,
        "opencode_found": opencode_found,
        "spool_found": spool_found,
        "last_error": last_err,
    })
    .to_string()
}

fn push_shell_state_to_webview() {
    let json_opt = NATIVE_HOST.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|st| build_shell_state_json(&st.pipe_name, st.prefs))
    });
    if let Some(json) = json_opt {
        BRIDGE_WEBVIEW.with(|w| {
            if let Some(wv) = w.borrow().as_ref() {
                post_web_message_json(wv, &json);
            }
        });
    }
}

fn native_is_idle_or_empty(data: &NativeNotchData) -> bool {
    matches!(data.lamp, NativeLamp::Quiet)
}

fn native_is_tucked(st: &NativeHostState) -> bool {
    !st.expanded
        && !st.peeking
        && !st.hovered
        && (st.prefs.tucked_manual
            || (st.prefs.tuck_when_idle && native_is_idle_or_empty(&st.data)))
}

fn native_apply_collapsed_targets(st: &mut NativeHostState) {
    if st.expanded || st.peeking {
        return;
    }
    if native_is_tucked(st) {
        st.spring_w.target = NOTCH_W_TUCKED;
        st.spring_h.target = NOTCH_H_TUCKED;
        st.spring_r.target = NOTCH_H_TUCKED * 0.5;
    } else {
        st.spring_w.target = st.collapsed_w;
        st.spring_h.target = NOTCH_H_COLLAPSED;
        st.spring_r.target = NOTCH_H_COLLAPSED * 0.5;
    }
}

fn show_native_context_menu(hwnd: HWND) {
    let snap = NATIVE_HOST.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|st| (st.expanded, st.prefs, st.pipe_name.clone()))
    });
    let Some((expanded, prefs, pipe_name)) = snap else {
        return;
    };
    let can_manage = can_manage_system_integrations(&pipe_name);
    let startup_on = STARTUP_ENABLED_CACHE.load(std::sync::atomic::Ordering::SeqCst);
    let (plugin_state, _, _, has_plugin_helper) = cached_plugin_state();

    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };

    let append_item = |id: usize, label: &str, checked: bool, disabled: bool| {
        let mut flags = MF_STRING;
        if checked {
            flags |= MF_CHECKED;
        } else {
            flags |= MF_UNCHECKED;
        }
        if disabled {
            flags |= MF_GRAYED;
        }
        let w: Vec<u16> = label.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let _ = AppendMenuW(menu, flags, id, PCWSTR(w.as_ptr()));
        }
    };
    let append_sep = || unsafe {
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    };

    append_item(
        1001,
        if expanded {
            "Collapse receipt"
        } else {
            "Expand receipt"
        },
        false,
        false,
    );
    append_sep();
    append_item(1002, "Mute pop-up alerts", prefs.mute_peeks, false);
    append_item(1003, "Tuck when idle", prefs.tuck_when_idle, false);
    append_item(
        1004,
        if prefs.tucked_manual {
            "Show full strip"
        } else {
            "Tuck to top edge"
        },
        prefs.tucked_manual,
        false,
    );
    append_sep();
    append_item(1005, "Start with Windows", startup_on, !can_manage);
    match plugin_state {
        "connected" => {
            append_item(1006, "OpenCode plugin: Connected", true, true);
            if can_manage && has_plugin_helper {
                append_item(1007, "Remove OpenCode plugin", false, false);
            }
        }
        "outdated" => append_item(
            1006,
            "Update OpenCode plugin",
            false,
            !can_manage || !has_plugin_helper,
        ),
        _ => append_item(
            1006,
            "Install OpenCode plugin",
            false,
            !can_manage || !has_plugin_helper,
        ),
    }
    append_sep();
    append_item(1009, "Quit Agent Work Receipt", false, false);

    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
    }
    let cmd = unsafe {
        TrackPopupMenuEx(
            menu,
            (TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
            pt.x,
            pt.y,
            hwnd,
            None,
        )
    };
    unsafe {
        let _ = DestroyMenu(menu);
        // KB135788: force a benign task-switch message so popup menu dismissal cleans up cleanly.
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
    }

    match cmd.0 {
        1001 => {
            if expanded {
                native_collapse();
            } else {
                native_expand();
            }
        }
        1002 => {
            let mut timer_op = None;
            NATIVE_HOST.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.prefs.mute_peeks = !st.prefs.mute_peeks;
                    if st.prefs.mute_peeks && st.peeking {
                        st.peeking = false;
                        st.first_run_peek = false;
                        st.peek_deadline = None;
                        native_apply_collapsed_targets(st);
                        timer_op = native_plan_timer(st, 8);
                    }
                    save_notch_prefs(&st.pipe_name, st.prefs);
                }
            });
            if let Some((h, ms)) = timer_op {
                native_apply_timer(h, ms);
                native_render();
            }
            push_shell_state_to_webview();
        }
        1003 => {
            let timer_op = NATIVE_HOST.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.prefs.tuck_when_idle = !st.prefs.tuck_when_idle;
                    save_notch_prefs(&st.pipe_name, st.prefs);
                    native_apply_collapsed_targets(st);
                    st.last_tick = Instant::now();
                    return native_plan_timer(st, 8);
                }
                None
            });
            if let Some((h, ms)) = timer_op {
                native_apply_timer(h, ms);
            }
            native_render();
            push_shell_state_to_webview();
        }
        1004 => {
            let timer_op = NATIVE_HOST.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.prefs.tucked_manual = !st.prefs.tucked_manual;
                    save_notch_prefs(&st.pipe_name, st.prefs);
                    native_apply_collapsed_targets(st);
                    st.last_tick = Instant::now();
                    return native_plan_timer(st, 8);
                }
                None
            });
            if let Some((h, ms)) = timer_op {
                native_apply_timer(h, ms);
            }
            native_render();
            push_shell_state_to_webview();
        }
        1005 => {
            spawn_shell_action(hwnd, pipe_name, "toggle_startup");
        }
        1006 => {
            spawn_shell_action(hwnd, pipe_name, "install_plugin");
        }
        1007 => {
            spawn_shell_action(hwnd, pipe_name, "remove_plugin");
        }
        1009 => unsafe {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        },
        _ => {}
    }
}

struct NativeHostState {
    renderer: NativeRenderer,
    hwnd: HWND,
    shadow_hwnd: Option<HWND>,
    child_hwnd: Option<HWND>,
    child_w: i32,
    child_h: i32,
    notch_dir: Option<std::path::PathBuf>,
    work: RECT,
    solid: bool,
    pipe_name: String,
    prefs: NotchPrefs,
    com_initialized: bool,
    webview_initializing: bool,
    expanded: bool,
    peeking: bool,
    first_run_peek: bool,
    hovered: bool,
    mouse_tracked: bool,
    lbutton_down: bool,
    rbutton_down: bool,
    fullscreen_hidden: bool,
    need_topmost: bool,
    peek_deadline: Option<Instant>,
    peek_paused_rem_ms: u64,
    spring_w: SpringVal,
    spring_h: SpringVal,
    spring_r: SpringVal,
    collapsed_w: f64,
    expanded_w: f64,
    expanded_h: f64,
    last_tick: Instant,
    t0: Instant,
    idle_destroy_ms: u32,
    data: NativeNotchData,
    card_bounds_px: RECT,
    last_rect: Option<(i32, i32, i32, i32)>,
    last_rgn: Option<(i32, i32, i32)>,
    last_shadow_key: Option<ShadowKey>,
    last_shadow_pos: Option<(i32, i32)>,
    last_window_title: String,
    autoexpand_pending: bool,
    autoexpand_done: bool,
    timer_ms: u32,
}

fn format_accessible_title(data: &NativeNotchData) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(4);
    if !data.status_word.is_empty() {
        parts.push(data.status_word.clone());
    }
    if data.quiet_archive_only {
        parts.push(format!("{} archived", data.archived_count));
    } else if !data.action_target.is_empty() {
        parts.push(data.action_target.clone());
    }
    if !data.check_text.is_empty() {
        parts.push(data.check_text.clone());
    }
    if !data.elapsed_text.is_empty() {
        parts.push(data.elapsed_text.clone());
    }
    if parts.is_empty() {
        "Agent Work Receipt".to_string()
    } else {
        format!("Agent Work Receipt — {}", parts.join(" · "))
    }
}

thread_local! {
    static NATIVE_HOST: RefCell<Option<NativeHostState>> = const { RefCell::new(None) };
}

type RegionKey = (i32, i32, i32, i32, i32);

thread_local! {
    static NOTCH_COLLAPSED_W: Cell<f64> = const { Cell::new(NOTCH_COLLAPSED_W_DEFAULT) };
    static NOTCH_COLLAPSED_H: Cell<f64> = const { Cell::new(NOTCH_H_COLLAPSED) };
    static WEBVIEW_LAST_RGN: Cell<Option<RegionKey>> = const { Cell::new(None) };
}

const NOTCH_HTML: &str = include_str!("../notch.html");

fn notch_phys_f(logical: f64) -> i32 {
    let dpi = NOTCH_DPI.load(std::sync::atomic::Ordering::SeqCst) as f64;
    (logical * dpi / 96.0).round() as i32
}

fn notch_radius_px(expanded: bool, h_phys: i32) -> i32 {
    if expanded {
        (h_phys / 2).min(notch_phys_f(NOTCH_R_CARD))
    } else {
        h_phys / 2
    }
}

fn apply_exact_round_rgn(hwnd: HWND, x: i32, y: i32, w: i32, h: i32, r: i32, redraw: bool) -> bool {
    if w <= 0 || h <= 0 {
        return false;
    }
    let rr = r.max(1);
    let rgn: HRGN = unsafe { CreateRoundRectRgn(x, y, x + w + 1, y + h + 1, rr * 2, rr * 2) };
    if rgn.is_invalid() {
        return false;
    }
    let ok = unsafe { SetWindowRgn(hwnd, Some(rgn), redraw) };
    if ok == 0 {
        let _ = unsafe { DeleteObject(HGDIOBJ(rgn.0)) };
        return false;
    }
    true
}

fn apply_notch_region(hwnd: HWND, w: i32, h: i32, expanded: bool, log_it: bool) {
    if w <= 0 || h <= 0 {
        return;
    }
    let transparent = NOTCH_TRANSPARENT_CANVAS.load(std::sync::atomic::Ordering::SeqCst);
    let (cx, cy, cw, ch) = if transparent {
        let peeking = !expanded && NOTCH_PEEKING.with(|p| p.get());
        let pad_b = if expanded {
            NOTCH_PAD_BOTTOM_EXPANDED
        } else if peeking {
            NOTCH_PAD_BOTTOM_PEEK
        } else {
            NOTCH_PAD_BOTTOM_COLLAPSED
        };
        let px = notch_phys_f(NOTCH_PAD_X);
        let pt = notch_phys_f(NOTCH_PAD_TOP);
        let pb = notch_phys_f(pad_b);
        (px, pt, (w - px * 2).max(1), (h - pt - pb).max(1))
    } else {
        (0, 0, w, h)
    };
    let r = notch_radius_px(expanded, ch).max(1);
    let key = (cx, cy, cw, ch, r);
    if WEBVIEW_LAST_RGN.with(|c| c.get()) == Some(key) {
        return;
    }
    if apply_exact_round_rgn(hwnd, cx, cy, cw, ch, r, false) {
        WEBVIEW_LAST_RGN.with(|c| c.set(Some(key)));
        if log_it {
            logf!("NOTCH_REGION x={cx} y={cy} w={cw} h={ch} r={r} expanded={expanded}");
        }
    } else if log_it {
        logf!("NOTCH_REGION_FAILED x={cx} y={cy} w={cw} h={ch} r={r}");
    }
}

fn notch_metrics() -> (f64, f64) {
    (
        NOTCH_METRICS_W.with(|c| c.get()),
        NOTCH_METRICS_H.with(|c| c.get()),
    )
}

fn notch_collapsed_metrics() -> (f64, f64) {
    (
        NOTCH_COLLAPSED_W.with(|c| c.get()),
        NOTCH_COLLAPSED_H.with(|c| c.get()),
    )
}

fn set_notch_metrics(width: f64, height: f64) {
    NOTCH_METRICS_W.with(|c| c.set(width.clamp(NOTCH_W_MIN, NOTCH_W_MAX)));
    NOTCH_METRICS_H.with(|c| c.set(height.clamp(NOTCH_H_MIN, NOTCH_H_MAX)));
}

fn set_notch_collapsed_metrics(width: f64, height: f64) {
    NOTCH_COLLAPSED_W.with(|c| c.set(width.clamp(NOTCH_COLLAPSED_W_MIN, NOTCH_COLLAPSED_W_MAX)));
    NOTCH_COLLAPSED_H.with(|c| c.set(height.clamp(NOTCH_H_COLLAPSED_MIN, NOTCH_H_COLLAPSED_MAX)));
}

fn notch_target_size(expanded: bool) -> (i32, i32) {
    let transparent = NOTCH_TRANSPARENT_CANVAS.load(std::sync::atomic::Ordering::SeqCst);
    let (ew, eh) = notch_metrics();
    let (cw, ch) = notch_collapsed_metrics();
    let peeking = !expanded && NOTCH_PEEKING.with(|p| p.get());
    let (pw, ph) = (
        NOTCH_PEEK_W.with(|w| w.get()),
        NOTCH_PEEK_H.with(|h| h.get()),
    );
    if transparent {
        let (iw, ih, pad_b) = if expanded {
            (ew.max(cw), eh, NOTCH_PAD_BOTTOM_EXPANDED)
        } else if peeking {
            (pw.max(cw), ph, NOTCH_PAD_BOTTOM_PEEK)
        } else {
            (cw, ch, NOTCH_PAD_BOTTOM_COLLAPSED)
        };
        let pw = notch_phys_f(iw + 2.0 * NOTCH_PAD_X);
        let ph = notch_phys_f(ih + NOTCH_PAD_TOP + pad_b);
        (pw, ph)
    } else {
        let (iw, ih) = if expanded {
            (ew, eh)
        } else if peeking {
            (pw.max(cw), ph)
        } else {
            (cw, ch)
        };
        (notch_phys_f(iw), notch_phys_f(ih))
    }
}

fn centered_x(work: RECT, w: i32) -> i32 {
    work.left + ((work.right - work.left) - w) / 2
}

fn notch_work_rect(hwnd: HWND) -> RECT {
    unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !mon.0.is_null() && GetMonitorInfoW(mon, &mut mi).as_bool() {
            return mi.rcWork;
        }
    }
    logf!("NOTCH_WORKAREA_FALLBACK rect=0,0,1920,1080");
    RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    }
}

fn notch_place(hwnd: HWND, work: RECT, expanded: bool) {
    let (w, h) = notch_target_size(expanded);
    let x = centered_x(work, w);
    let y = work.top;
    let topmost = HWND(-1_isize as *mut c_void);
    let _ = unsafe { SetWindowPos(hwnd, Some(topmost), x, y, w, h, SWP_NOACTIVATE) };
    apply_notch_region(hwnd, w, h, expanded, true);
    NOTCH_TARGET_EXPANDED.with(|e| e.set(expanded));
    logf!(
        "NOTCH_RECT expanded={expanded} x={x} y={y} w={w} h={h} work={},{},{},{}",
        work.left,
        work.top,
        work.right,
        work.bottom
    );
}

fn current_rect(hwnd: HWND) -> RECT {
    let mut rect = RECT::default();
    let _ = unsafe { GetWindowRect(hwnd, &mut rect) };
    rect
}

fn notch_snap_window(hwnd: HWND, expanded: bool) {
    let work = NOTCH_WORK.with(|w| *w.borrow()).unwrap_or(RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    });
    let (to_w, to_h) = notch_target_size(expanded);
    let cur = current_rect(hwnd);
    let cur_w = cur.right - cur.left;
    let cur_h = cur.bottom - cur.top;
    let x = centered_x(work, to_w);
    if (cur_w - to_w).abs() > 0 || (cur_h - to_h).abs() > 0 || cur.left != x || cur.top != work.top
    {
        let topmost = HWND(-1_isize as *mut c_void);
        let _ =
            unsafe { SetWindowPos(hwnd, Some(topmost), x, work.top, to_w, to_h, SWP_NOACTIVATE) };
    }
    apply_notch_region(hwnd, to_w, to_h, expanded, true);
    logf!(
        "NOTCH_RECT expanded={expanded} x={x} y={} w={to_w} h={to_h} work={},{},{},{}",
        work.top,
        work.left,
        work.top,
        work.right,
        work.bottom
    );
}

fn notch_request_with(expanded: bool, immediate: bool) {
    NOTCH_HWND.with(|h| {
        let hwnd = match *h.borrow() {
            Some(hwnd) => hwnd,
            None => return,
        };
        if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            logf!("NOTCH_ANIM_CANCELLED_DESTROYED");
            return;
        }
        unsafe {
            let _ = KillTimer(Some(hwnd), NOTCH_SETTLE_TIMER_ID);
        }
        let cur = current_rect(hwnd);
        let from_w = (cur.right - cur.left).max(0);
        let from_h = (cur.bottom - cur.top).max(0);
        let (to_w, to_h) = notch_target_size(expanded);
        NOTCH_TARGET_EXPANDED.with(|e| e.set(expanded));
        let reduced = REDUCED_MOTION.load(std::sync::atomic::Ordering::SeqCst);

        if expanded || reduced || immediate {
            NOTCH_COLLAPSE_PENDING.store(false, std::sync::atomic::Ordering::SeqCst);
            notch_snap_window(hwnd, expanded);
            logf!(
                "NOTCH_ANIM mode={} from_h={} to_h={} from_w={} to_w={} expanded={expanded}",
                if reduced || immediate {
                    "instant"
                } else {
                    "compositor-spring"
                },
                from_h,
                to_h,
                from_w,
                to_w
            );
            return;
        }

        NOTCH_COLLAPSE_PENDING.store(true, std::sync::atomic::Ordering::SeqCst);
        unsafe {
            SetTimer(
                Some(hwnd),
                NOTCH_SETTLE_TIMER_ID,
                NOTCH_SETTLE_FALLBACK_MS,
                None,
            );
        }
        logf!(
            "NOTCH_ANIM mode=compositor-spring from_h={} to_h={} from_w={} to_w={} expanded=false",
            from_h,
            to_h,
            from_w,
            to_w
        );
    });
}

fn notch_request(expanded: bool) {
    notch_request_with(expanded, false);
}

fn notch_settle_collapse() {
    NOTCH_HWND.with(|h| {
        let hwnd = match *h.borrow() {
            Some(hwnd) => hwnd,
            None => return,
        };
        unsafe {
            let _ = KillTimer(Some(hwnd), NOTCH_SETTLE_TIMER_ID);
        }
        NOTCH_COLLAPSE_PENDING.store(false, std::sync::atomic::Ordering::SeqCst);
        if NOTCH_TARGET_EXPANDED.with(|e| e.get()) {
            return;
        }
        notch_snap_window(hwnd, false);
        logf!("NOTCH_ANIM_DONE expanded=false");
    });
}

fn handle_metrics(
    width: f64,
    height: f64,
    collapsed_width: Option<f64>,
    collapsed_height: Option<f64>,
    immediate: bool,
) {
    if NATIVE_HOST_ACTIVE.load(std::sync::atomic::Ordering::SeqCst) {
        let mut need_snap = false;
        NATIVE_HOST.with(|cell| {
            if let Some(st) = cell.borrow_mut().as_mut() {
                let dpi = NOTCH_DPI.load(std::sync::atomic::Ordering::SeqCst).max(96);
                let (cw, ch) = clamp_viewport_dims(width, height, st.work, dpi);
                set_notch_metrics(cw, ch);
                if (st.expanded_w - cw).abs() > 0.5 || (st.expanded_h - ch).abs() > 0.5 {
                    st.expanded_w = cw;
                    st.expanded_h = ch;
                    if st.expanded {
                        st.spring_w.target = cw;
                        st.spring_h.target = ch;
                        need_snap = true;
                    }
                }
            }
        });
        if need_snap {
            native_snap_and_render();
        }
        return;
    }
    let (old_w, old_h) = notch_metrics();
    let (old_cw, old_ch) = notch_collapsed_metrics();
    let cw = width.clamp(NOTCH_W_MIN, NOTCH_W_MAX);
    let ch = height.clamp(NOTCH_H_MIN, NOTCH_H_MAX);
    set_notch_metrics(cw, ch);
    if let Some(col_w) = collapsed_width {
        if col_w.is_finite() {
            set_notch_collapsed_metrics(
                col_w,
                collapsed_height.filter(|v| v.is_finite()).unwrap_or(old_ch),
            );
        }
    } else if let Some(col_h) = collapsed_height {
        if col_h.is_finite() {
            set_notch_collapsed_metrics(old_cw, col_h);
        }
    }
    let (new_cw, new_ch) = notch_collapsed_metrics();
    let expanded = NOTCH_TARGET_EXPANDED.with(|e| e.get());
    logf!(
        "NOTCH_METRICS recv_w={width} recv_h={height} width={cw} height={ch} cw={new_cw} ch={new_ch} expanded={expanded}"
    );
    let changed = if expanded {
        (cw - old_w).abs() > 0.5 || (ch - old_h).abs() > 0.5 || (new_cw - old_cw).abs() > 0.5
    } else {
        (new_cw - old_cw).abs() > 0.5 || (new_ch - old_ch).abs() > 0.5
    };
    if changed && (expanded || immediate || new_cw > old_cw) {
        NOTCH_HWND.with(|h| {
            if let Some(hwnd) = *h.borrow() {
                if !NOTCH_COLLAPSE_PENDING.load(std::sync::atomic::Ordering::SeqCst) {
                    notch_snap_window(hwnd, expanded);
                }
            }
        });
    }
}

fn create_notch_window(transparent: bool) -> BoxResult<HWND> {
    let class_name = w!("AwrWebViewShellNotch");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        lpszClassName: class_name,
        ..Default::default()
    };
    let mut ex_style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
    if transparent {
        ex_style |= WS_EX_LAYERED;
    }
    unsafe {
        RegisterClassW(&wc);
        let (win_w, win_h) = notch_target_size(false);
        let hwnd = CreateWindowExW(
            ex_style,
            class_name,
            w!("Agent Work Receipt"),
            WS_POPUP,
            0,
            0,
            win_w,
            win_h,
            None,
            None,
            None,
            None,
        )?;
        Ok(hwnd)
    }
}

extern "system" fn window_proc(hwnd: HWND, msg: u32, w_param: WPARAM, l_param: LPARAM) -> LRESULT {
    unsafe {
        if msg == notch_activate_msg() {
            let _ = PostMessageW(Some(hwnd), WM_APP_ACTIVATE_EXPAND, WPARAM(0), LPARAM(0));
            let _ = SetForegroundWindow(hwnd);
            return LRESULT(notch_build_version() as isize);
        }
        match msg {
            WM_TIMER => {
                if w_param.0 == NOTCH_SETTLE_TIMER_ID {
                    notch_settle_collapse();
                    return LRESULT(0);
                }
                DefWindowProcW(hwnd, msg, w_param, l_param)
            }
            WM_APP_IPC_REPLY => {
                drain_ipc_replies();
                LRESULT(0)
            }
            WM_APP_ACTIVATE_EXPAND => {
                notch_request(true);
                let _ = SetForegroundWindow(hwnd);
                LRESULT(0)
            }
            WM_SIZE => {
                let cx = (l_param.0 & 0xFFFF) as i32;
                let cy = ((l_param.0 >> 16) & 0xFFFF) as i32;
                CONTROLLER.with(|c| {
                    if let Some(ctrl) = c.borrow().as_ref() {
                        let _ = ctrl.SetBounds(RECT {
                            left: 0,
                            top: 0,
                            right: cx,
                            bottom: cy,
                        });
                    }
                });
                logf!("RESIZE {cx}x{cy}");
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, w_param, l_param),
        }
    }
}

fn client_size(hwnd: HWND) -> (i32, i32) {
    let mut rect = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rect);
    }
    (rect.right - rect.left, rect.bottom - rect.top)
}

const SHIM_JS: &str = include_str!("../shim.js");

fn probe_pipe_dacl(handle: HANDLE) {
    use windows::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, GetSecurityInfo, SE_KERNEL_OBJECT,
    };
    use windows::Win32::Security::{
        DACL_SECURITY_INFORMATION, GROUP_SECURITY_INFORMATION, OBJECT_SECURITY_INFORMATION,
        OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
    };
    let flags: OBJECT_SECURITY_INFORMATION =
        OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    let mut sd = PSECURITY_DESCRIPTOR(std::ptr::null_mut());
    let err = unsafe {
        GetSecurityInfo(
            handle,
            SE_KERNEL_OBJECT,
            flags,
            None,
            None,
            None,
            None,
            Some(&mut sd),
        )
    };
    if err.0 != 0 {
        logf!("PIPE_DACL_PROBE_FAILED error={err:?} code={}", err.0);
        return;
    }
    let mut pw = PWSTR(std::ptr::null_mut());
    let conv = unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(sd, 1, flags, &mut pw, None)
    };
    match conv {
        Ok(()) => {
            let s = unsafe { pw.to_string() }.unwrap_or_default();
            unsafe {
                let _ = LocalFree(Some(HLOCAL(pw.0 as *mut c_void)));
                let _ = LocalFree(Some(HLOCAL(sd.0)));
            }
            logf!("PIPE_DACL_PROBE sddl={s}");
        }
        Err(e) => {
            unsafe {
                let _ = LocalFree(Some(HLOCAL(sd.0)));
            }
            logf!("PIPE_DACL_PROBE_FAILED convert_error={e:?}");
        }
    }
}

struct PipeConn {
    handle: HANDLE,
    event: HANDLE,
    ov: Box<OVERLAPPED>,
    buf: Vec<u8>,
}

impl PipeConn {
    fn new(handle: HANDLE) -> BoxResult<Self> {
        let event = match unsafe { CreateEventW(None, true, false, PCWSTR::null()) } {
            Ok(e) => e,
            Err(e) => {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return Err(e.into());
            }
        };
        let mut ov = Box::new(unsafe { std::mem::zeroed::<OVERLAPPED>() });
        ov.hEvent = event;
        Ok(Self {
            handle,
            event,
            ov,
            buf: Vec::with_capacity(16 * 1024),
        })
    }

    unsafe fn begin_op(&mut self) {
        let _ = ResetEvent(self.event);
        std::ptr::write_bytes(self.ov.as_mut(), 0, 1);
        self.ov.hEvent = self.event;
    }

    unsafe fn wait_pending(&mut self, timeout_ms: u32) -> io::Result<u32> {
        let wait = WaitForSingleObject(self.event, timeout_ms);
        if wait == WAIT_OBJECT_0 {
            let mut n: u32 = 0;
            GetOverlappedResult(self.handle, self.ov.as_ref(), &mut n, false)
                .map_err(|e| io::Error::from_raw_os_error(win32_code(&e) as i32))?;
            return Ok(n);
        }
        if wait == WAIT_TIMEOUT {
            let _ = CancelIoEx(self.handle, Some(self.ov.as_ref()));
            let mut n: u32 = 0;
            let _ = GetOverlappedResult(self.handle, self.ov.as_ref(), &mut n, true);
            return Err(io::Error::new(io::ErrorKind::TimedOut, "pipe io timeout"));
        }
        Err(io::Error::last_os_error())
    }

    unsafe fn write_all(&mut self, mut data: &[u8]) -> io::Result<()> {
        while !data.is_empty() {
            self.begin_op();
            let mut n: u32 = 0;
            match WriteFile(
                self.handle,
                Some(data),
                Some(&mut n),
                Some(self.ov.as_mut()),
            ) {
                Ok(()) => {}
                Err(e) if is_io_pending(&e) => {
                    n = self.wait_pending(PIPE_IO_TIMEOUT_MS)?;
                }
                Err(e) => return Err(io::Error::from_raw_os_error(win32_code(&e) as i32)),
            }
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "pipe write returned 0",
                ));
            }
            data = &data[n as usize..];
        }
        Ok(())
    }

    unsafe fn read_chunk(&mut self) -> io::Result<usize> {
        let mut chunk = [0u8; 16 * 1024];
        self.begin_op();
        let mut n: u32 = 0;
        match ReadFile(
            self.handle,
            Some(&mut chunk),
            Some(&mut n),
            Some(self.ov.as_mut()),
        ) {
            Ok(()) => {}
            Err(e) if is_io_pending(&e) => {
                n = self.wait_pending(PIPE_IO_TIMEOUT_MS)?;
            }
            Err(e) => return Err(io::Error::from_raw_os_error(win32_code(&e) as i32)),
        }
        self.buf.extend_from_slice(&chunk[..n as usize]);
        Ok(n as usize)
    }

    fn read_line_bounded(&mut self) -> io::Result<String> {
        loop {
            if let Some(pos) = self.buf.iter().position(|b| *b == b'\n') {
                let mut line: Vec<u8> = self.buf.drain(..=pos).collect();
                line.pop();
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                return String::from_utf8(line).map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidData, "pipe line is not utf-8")
                });
            }
            if self.buf.len() > PIPE_MAX_LINE {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "pipe line too large",
                ));
            }
            let n = unsafe { self.read_chunk()? };
            if n == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "pipe EOF"));
            }
        }
    }
}

impl Drop for PipeConn {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle);
            let _ = CloseHandle(self.event);
        }
    }
}

fn pipe_full_path(pipe_name: &str) -> String {
    if pipe_name.starts_with(r"\\") {
        pipe_name.to_string()
    } else {
        format!(r"\\.\pipe\{pipe_name}")
    }
}

fn create_pipe_handle(name: PCWSTR) -> windows::core::Result<HANDLE> {
    unsafe {
        CreateFileW(
            name,
            GENERIC_READ.0 | GENERIC_WRITE.0,
            FILE_SHARE_NONE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OVERLAPPED,
            None,
        )
    }
}

fn open_pipe_once(full: &str) -> BoxResult<PipeConn> {
    let wide: Vec<u16> = full.encode_utf16().chain(std::iter::once(0)).collect();
    let name = PCWSTR(wide.as_ptr());
    let handle = match create_pipe_handle(name) {
        Ok(h) => h,
        Err(e) if win32_code(&e) == ERROR_PIPE_BUSY.0 => {
            unsafe {
                let _ = WaitNamedPipeW(name, PIPE_OPEN_TIMEOUT_MS);
            }
            create_pipe_handle(name)?
        }
        Err(e) => return Err(e.into()),
    };
    let conn = PipeConn::new(handle)?;
    if !DACL_PROBED.swap(true, std::sync::atomic::Ordering::SeqCst)
        && test_mode()
        && std::env::var("AWR_SHELL_PROBE_DACL")
            .map(|v| v == "1")
            .unwrap_or(false)
    {
        probe_pipe_dacl(handle);
    }
    Ok(conn)
}

fn pipe_send_line(conn: &mut PipeConn, request_line: &str) -> BoxResult<String> {
    let line = request_line.trim_end_matches(['\n', '\r']);
    if line.len() > PIPE_MAX_LINE {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "pipe request too large").into());
    }
    let mut msg = Vec::with_capacity(line.len() + 1);
    msg.extend_from_slice(line.as_bytes());
    msg.push(b'\n');
    unsafe {
        conn.write_all(&msg)?;
    }
    conn.read_line_bounded().map_err(Into::into)
}

fn daemon_request_retry(
    pipe_name: &str,
    request_line: &str,
    max_attempts: usize,
    delay_ms: u64,
) -> BoxResult<String> {
    let full = pipe_full_path(pipe_name);
    let mut last_err: Option<Box<dyn std::error::Error>> = None;
    for attempt in 0..max_attempts.max(1) {
        match open_pipe_once(&full).and_then(|mut c| pipe_send_line(&mut c, request_line)) {
            Ok(resp) => return Ok(resp),
            Err(e) => {
                last_err = Some(e);
                if attempt + 1 < max_attempts && delay_ms > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                }
            }
        }
    }
    Err(last_err
        .unwrap_or_else(|| io::Error::new(io::ErrorKind::NotFound, "pipe open failed").into()))
}

fn daemon_ping(pipe_name: &str, fast: bool) -> BoxResult<String> {
    let (attempts, delay) = if fast { (1, 0) } else { (25, 80) };
    daemon_request_retry(
        pipe_name,
        r#"{"id":"shell-ping-1","method":"ping"}"#,
        attempts,
        delay,
    )
}

fn drain_ipc_replies() {
    let Some(queue) = IPC_REPLIES.get() else {
        return;
    };
    let mut batch: Vec<IpcReply> = Vec::new();
    if let Ok(mut guard) = queue.lock() {
        while let Some(item) = guard.pop_front() {
            batch.push(item);
        }
    }
    if batch.is_empty() {
        return;
    }
    BRIDGE_WEBVIEW.with(|wv| {
        let Some(webview) = wv.borrow().as_ref().cloned() else {
            return;
        };
        for item in batch {
            logf!(
                "SHELL_BRIDGE_REPLY token={} status={}",
                redact_log_text(&item.token, 64),
                item.status
            );
            let reply = serde_json::json!({
                "kind": "awr-ipc-response",
                "token": item.token,
                "status": item.status,
                "body": item.body
            })
            .to_string();
            let pw = CoTaskMemPWSTR::from(reply.as_str());
            if let Err(e) = unsafe { webview.PostWebMessageAsJson(*pw.as_ref().as_pcwstr()) } {
                logf!("SHELL_BRIDGE_POST_FAILED error={e:?}");
            }
        }
    });
}

struct AutoDaemonState {
    child: Option<std::process::Child>,
    job_raw: Option<isize>,
    last_attempt: Option<Instant>,
    attempts: u32,
}

static AUTO_DAEMON: OnceLock<Mutex<AutoDaemonState>> = OnceLock::new();

fn installed_root() -> Option<std::path::PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|p| std::path::PathBuf::from(p).join("AgentWorkReceipt"))
}

fn locate_daemon_exe() -> Option<std::path::PathBuf> {
    if test_mode() {
        if let Ok(override_exe) = std::env::var("AWR_DAEMON_EXE") {
            let p = std::path::PathBuf::from(override_exe.trim());
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.to_path_buf();
    let sibling = dir.join("awr-daemon.exe");
    if sibling.is_file() {
        return Some(sibling);
    }
    if installed_root()
        .map(|r| {
            normalize_exe_path(&dir.to_string_lossy()) == normalize_exe_path(&r.to_string_lossy())
        })
        .unwrap_or(false)
    {
        return None;
    }
    let mut ancestor = dir.parent();
    for _ in 0..4 {
        let Some(root) = ancestor else { break };
        if root.join("daemon").join("Cargo.toml").is_file() {
            let target = root
                .join("daemon")
                .join("target")
                .join("release")
                .join("awr-daemon.exe");
            if target.is_file() {
                return Some(target);
            }
        }
        ancestor = root.parent();
    }
    None
}

fn bind_child_to_job(state: &mut AutoDaemonState, child: &std::process::Child) {
    unsafe {
        if state.job_raw.is_none() {
            if let Ok(job) = CreateJobObjectW(None, None) {
                let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let ok = SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const c_void,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if ok.is_ok() {
                    state.job_raw = Some(job.0 as isize);
                }
            }
        }
        if let Some(job_raw) = state.job_raw {
            let job = HANDLE(job_raw as *mut c_void);
            let proc = HANDLE(child.as_raw_handle());
            let _ = AssignProcessToJobObject(job, proc);
        }
    }
}

fn auto_daemon_enabled() -> bool {
    let no_auto = std::env::var("AWR_SHELL_NO_AUTO_DAEMON")
        .map(|v| v == "1")
        .unwrap_or(false);
    let no_nav = std::env::var("AWR_SHELL_NO_NAV")
        .map(|v| v == "1")
        .unwrap_or(false);
    !no_auto && !no_nav
}

fn try_ensure_auto_daemon(pipe_name: &str) -> bool {
    if !auto_daemon_enabled() {
        return false;
    }
    let state_mutex = AUTO_DAEMON.get_or_init(|| {
        Mutex::new(AutoDaemonState {
            child: None,
            job_raw: None,
            last_attempt: None,
            attempts: 0,
        })
    });
    let mut state = state_mutex.lock().unwrap();
    if let Some(child) = state.child.as_mut() {
        if let Ok(None) = child.try_wait() {
            return false;
        }
        state.child = None;
    }
    if let Some(prev) = state.last_attempt {
        if prev.elapsed() < Duration::from_secs(5) {
            return false;
        }
    }
    if state.attempts >= 8 {
        return false;
    }
    state.last_attempt = Some(Instant::now());
    state.attempts += 1;
    let Some(daemon_exe) = locate_daemon_exe() else {
        logf!("AUTO_DAEMON_NOT_FOUND");
        return false;
    };
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut cmd = std::process::Command::new(&daemon_exe);
    cmd.env("AWR_RUST_PIPE_NAME", pipe_name)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    match cmd.spawn() {
        Ok(child) => {
            let pid = child.id();
            bind_child_to_job(&mut state, &child);
            state.child = Some(child);
            logf!("AUTO_DAEMON_SPAWNED pid={pid} exe={}", daemon_exe.display());
            true
        }
        Err(e) => {
            logf!("AUTO_DAEMON_SPAWN_FAILED error={e}");
            false
        }
    }
}

fn reset_auto_daemon_attempts() {
    if let Some(m) = AUTO_DAEMON.get() {
        if let Ok(mut st) = m.lock() {
            st.attempts = 0;
            st.last_attempt = None;
        }
    }
}

fn open_pipe_with_recovery(pipe_name: &str, full: &str) -> BoxResult<PipeConn> {
    match open_pipe_once(full) {
        Ok(c) => {
            reset_auto_daemon_attempts();
            Ok(c)
        }
        Err(first_err) => {
            let is_busy = first_err
                .downcast_ref::<io::Error>()
                .and_then(|e| e.raw_os_error())
                == Some(231);
            if is_busy {
                for _ in 0..10 {
                    std::thread::sleep(Duration::from_millis(15));
                    if let Ok(c) = open_pipe_once(full) {
                        reset_auto_daemon_attempts();
                        return Ok(c);
                    }
                }
            }
            if try_ensure_auto_daemon(pipe_name) {
                for _ in 0..18 {
                    std::thread::sleep(Duration::from_millis(60));
                    if let Ok(c) = open_pipe_once(full) {
                        reset_auto_daemon_attempts();
                        return Ok(c);
                    }
                }
            }
            Err(first_err)
        }
    }
}

fn ensure_ipc_worker(pipe_name: &str, hwnd: HWND) -> &'static mpsc::SyncSender<IpcJob> {
    let _ = IPC_REPLIES.get_or_init(|| Mutex::new(VecDeque::new()));
    let hwnd_raw = hwnd.0 as isize;
    let pipe_owned = pipe_name.to_string();
    IPC_TX.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<IpcJob>(IPC_QUEUE_CAP);
        let full = pipe_full_path(&pipe_owned);
        std::thread::spawn(move || {
            let mut conn: Option<PipeConn> = None;
            while let Ok(job) = rx.recv() {
                let result = match conn.as_mut() {
                    Some(c) => match pipe_send_line(c, &job.line) {
                        Ok(r) => Ok(r),
                        Err(_) => {
                            conn = None;
                            open_pipe_with_recovery(&pipe_owned, &full).and_then(|mut fresh| {
                                let out = pipe_send_line(&mut fresh, &job.line)?;
                                conn = Some(fresh);
                                Ok(out)
                            })
                        }
                    },
                    None => open_pipe_with_recovery(&pipe_owned, &full).and_then(|mut fresh| {
                        let out = pipe_send_line(&mut fresh, &job.line)?;
                        conn = Some(fresh);
                        Ok(out)
                    }),
                };
                let (status, body) = match result {
                    Ok(resp) => (200u16, resp),
                    Err(e) => (
                        502u16,
                        serde_json::json!({
                            "ok": false,
                            "error": {
                                "code": "daemon_unavailable",
                                "message": format!("Daemon unreachable: {e}")
                            }
                        })
                        .to_string(),
                    ),
                };
                if let Some(q) = IPC_REPLIES.get() {
                    if let Ok(mut g) = q.lock() {
                        while g.len() >= IPC_REPLIES_CAP {
                            g.pop_front();
                        }
                        g.push_back(IpcReply {
                            token: job.token,
                            status,
                            body,
                        });
                    }
                }
                unsafe {
                    let target = HWND(hwnd_raw as *mut c_void);
                    let _ = PostMessageW(Some(target), WM_APP_IPC_REPLY, WPARAM(0), LPARAM(0));
                }
            }
        });
        tx
    })
}

fn eval_script(webview: &ICoreWebView2, js: &str) -> BoxResult<String> {
    let (tx, rx) = mpsc::channel::<std::result::Result<String, String>>();
    let webview2 = webview.clone();
    let js_owned = js.to_string();
    ExecuteScriptCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe {
            let js_pw = CoTaskMemPWSTR::from(js_owned.as_str());
            webview2
                .ExecuteScript(*js_pw.as_ref().as_pcwstr(), &handler)
                .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |error_code, result| {
            let out = match error_code {
                Ok(()) => Ok(result),
                Err(e) => Err(format!("ExecuteScript error_code={e:?}")),
            };
            let _ = tx.send(out);
            Ok(())
        }),
    )?;
    match rx.recv() {
        Ok(Ok(s)) => Ok(s),
        Ok(Err(e)) => Err(e.into()),
        Err(_) => Err("eval channel closed".into()),
    }
}

fn add_script_on_document_created(webview: &ICoreWebView2, js: &str) -> BoxResult<()> {
    let wv = webview.clone();
    let js_owned = js.to_string();
    AddScriptToExecuteOnDocumentCreatedCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe {
            let pw = CoTaskMemPWSTR::from(js_owned.as_str());
            wv.AddScriptToExecuteOnDocumentCreated(*pw.as_ref().as_pcwstr(), &handler)
                .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(|error_code, _id| error_code),
    )?;
    Ok(())
}

fn post_web_message_json(webview: &ICoreWebView2, json: &str) {
    let pw = CoTaskMemPWSTR::from(json);
    if let Err(e) = unsafe { webview.PostWebMessageAsJson(*pw.as_ref().as_pcwstr()) } {
        logf!("WEBVIEW_POST_FAILED error={e:?}");
    }
}

fn post_bridge_error(webview: &ICoreWebView2, token: &str, status: u16, code: &str, message: &str) {
    let body = serde_json::json!({
        "ok": false,
        "error": { "code": code, "message": message }
    })
    .to_string();
    let reply = serde_json::json!({
        "kind": "awr-ipc-response",
        "token": token,
        "status": status,
        "body": body
    })
    .to_string();
    post_web_message_json(webview, &reply);
}

fn reject_bridge_request(
    webview: &ICoreWebView2,
    token: &str,
    reason: &str,
    status: u16,
    code: &str,
    message: &str,
) {
    logf!(
        "SHELL_BRIDGE_REJECT reason={reason} token={}",
        if valid_bridge_token(token) {
            token.to_string()
        } else {
            redact_log_text(token, 64)
        }
    );
    if valid_bridge_token(token) {
        post_bridge_error(webview, token, status, code, message);
    }
}

fn handle_bridge_message(text: &str, pipe_name: &str, webview: &ICoreWebView2) {
    if text.len() > IPC_MAX_MESSAGE {
        logf!("SHELL_BRIDGE_REJECT reason=message_too_large");
        return;
    }
    let mut v: serde_json::Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(_) => return,
    };
    if let serde_json::Value::String(inner) = &v {
        if let Ok(inner_v) = serde_json::from_str::<serde_json::Value>(inner) {
            v = inner_v;
        }
    }
    match v.get("type").and_then(serde_json::Value::as_str) {
        Some("awr-notch-expand") => {
            NOTCH_PEEKING.with(|p| p.set(false));
            let w = v.get("width").and_then(serde_json::Value::as_f64);
            let h = v.get("height").and_then(serde_json::Value::as_f64);
            if let (Some(w), Some(h)) = (w, h) {
                if w.is_finite() && h.is_finite() {
                    set_notch_metrics(w, h);
                }
            }
            notch_request(true);
            return;
        }
        Some("awr-notch-peek") => {
            let active = v
                .get("active")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let immediate = v
                .get("immediate")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            if let Some(w) = v
                .get("width")
                .and_then(serde_json::Value::as_f64)
                .filter(|x| x.is_finite())
            {
                NOTCH_PEEK_W.with(|c| c.set(w.clamp(NOTCH_PEEK_W_MIN, NOTCH_PEEK_W_MAX)));
            }
            if let Some(h) = v
                .get("height")
                .and_then(serde_json::Value::as_f64)
                .filter(|x| x.is_finite())
            {
                NOTCH_PEEK_H.with(|c| c.set(h.clamp(NOTCH_PEEK_H_MIN, NOTCH_PEEK_H_MAX)));
            }
            if NOTCH_TARGET_EXPANDED.with(|e| e.get()) {
                NOTCH_PEEKING.with(|p| p.set(false));
                return;
            }
            NOTCH_PEEKING.with(|p| p.set(active));
            logf!(
                "NOTCH_PEEK active={active} w={} h={}",
                NOTCH_PEEK_W.with(|c| c.get()),
                NOTCH_PEEK_H.with(|c| c.get())
            );
            NOTCH_HWND.with(|h| {
                let Some(hwnd) = *h.borrow() else {
                    return;
                };
                if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
                    return;
                }
                unsafe {
                    let _ = KillTimer(Some(hwnd), NOTCH_SETTLE_TIMER_ID);
                }
                let reduced = REDUCED_MOTION.load(std::sync::atomic::Ordering::SeqCst);
                if active || reduced || immediate {
                    NOTCH_COLLAPSE_PENDING.store(false, std::sync::atomic::Ordering::SeqCst);
                    notch_snap_window(hwnd, false);
                } else {
                    NOTCH_COLLAPSE_PENDING.store(true, std::sync::atomic::Ordering::SeqCst);
                    unsafe {
                        SetTimer(
                            Some(hwnd),
                            NOTCH_SETTLE_TIMER_ID,
                            NOTCH_SETTLE_FALLBACK_MS,
                            None,
                        );
                    }
                }
            });
            return;
        }
        Some("awr-notch-collapse") => {
            if NATIVE_HOST_ACTIVE.load(std::sync::atomic::Ordering::SeqCst) {
                native_collapse();
                return;
            }
            NOTCH_PEEKING.with(|p| p.set(false));
            let immediate = v
                .get("immediate")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            notch_request_with(false, immediate);
            return;
        }
        Some("awr-notch-collapse-settled") | Some("awr-notch-settled") => {
            if let Some(cw) = v.get("collapsedWidth").and_then(serde_json::Value::as_f64) {
                if cw.is_finite() {
                    let old_ch = NOTCH_COLLAPSED_H.with(|c| c.get());
                    let ch = v
                        .get("collapsedHeight")
                        .and_then(serde_json::Value::as_f64)
                        .filter(|x| x.is_finite())
                        .unwrap_or(old_ch);
                    set_notch_collapsed_metrics(cw, ch);
                }
            }
            if NOTCH_COLLAPSE_PENDING.load(std::sync::atomic::Ordering::SeqCst) {
                notch_settle_collapse();
            } else {
                NOTCH_HWND.with(|h| {
                    if let Some(hwnd) = *h.borrow() {
                        let expanded = NOTCH_TARGET_EXPANDED.with(|e| e.get());
                        notch_snap_window(hwnd, expanded);
                    }
                });
            }
            return;
        }
        Some("awr-notch-motion") => {
            let reduced = v
                .get("reduced")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            REDUCED_MOTION.store(reduced, std::sync::atomic::Ordering::SeqCst);
            logf!("NOTCH_MOTION reduced={reduced}");
            return;
        }
        Some("awr-notch-metrics") => {
            let w = v.get("width").and_then(serde_json::Value::as_f64);
            let h = v.get("height").and_then(serde_json::Value::as_f64);
            let cw = v.get("collapsedWidth").and_then(serde_json::Value::as_f64);
            let ch = v.get("collapsedHeight").and_then(serde_json::Value::as_f64);
            let immediate = v
                .get("immediate")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            match (w, h) {
                (Some(w), Some(h)) if w.is_finite() && h.is_finite() => {
                    handle_metrics(w, h, cw, ch, immediate)
                }
                _ => logf!("NOTCH_METRICS_IGNORED reason=missing_or_nonfinite"),
            }
            return;
        }
        Some("awr-shell-cmd") => {
            let cmd = v
                .get("cmd")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            match cmd {
                "quit" => {
                    if let Some(hwnd) = NATIVE_HOST.with(|c| c.borrow().as_ref().map(|s| s.hwnd)) {
                        unsafe {
                            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                        }
                    }
                }
                "toggle_mute" => {
                    NATIVE_HOST.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            st.prefs.mute_peeks = !st.prefs.mute_peeks;
                            save_notch_prefs(&st.pipe_name, st.prefs);
                        }
                    });
                    push_shell_state_to_webview();
                }
                "toggle_tuck_idle" => {
                    let timer_op = NATIVE_HOST.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            st.prefs.tuck_when_idle = !st.prefs.tuck_when_idle;
                            save_notch_prefs(&st.pipe_name, st.prefs);
                            native_apply_collapsed_targets(st);
                            return native_plan_timer(st, 8);
                        }
                        None
                    });
                    if let Some((h, ms)) = timer_op {
                        native_apply_timer(h, ms);
                    }
                    native_render();
                    push_shell_state_to_webview();
                }
                "toggle_tuck_manual" => {
                    let timer_op = NATIVE_HOST.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            st.prefs.tucked_manual = !st.prefs.tucked_manual;
                            save_notch_prefs(&st.pipe_name, st.prefs);
                            native_apply_collapsed_targets(st);
                            return native_plan_timer(st, 8);
                        }
                        None
                    });
                    if let Some((h, ms)) = timer_op {
                        native_apply_timer(h, ms);
                    }
                    native_render();
                    push_shell_state_to_webview();
                }
                "toggle_startup" | "install_plugin" | "remove_plugin" => {
                    let info = NATIVE_HOST
                        .with(|c| c.borrow().as_ref().map(|s| (s.hwnd, s.pipe_name.clone())));
                    if let Some((hwnd, pn)) = info {
                        let act = match cmd {
                            "toggle_startup" => "toggle_startup",
                            "install_plugin" => "install_plugin",
                            _ => "remove_plugin",
                        };
                        spawn_shell_action(hwnd, pn, act);
                    }
                }
                "refresh_shell_state" => {
                    set_shell_last_error(None);
                    let info = NATIVE_HOST
                        .with(|c| c.borrow().as_ref().map(|s| (s.hwnd, s.pipe_name.clone())));
                    if let Some((hwnd, pn)) = info {
                        if can_manage_system_integrations(&pn) {
                            spawn_shell_action(hwnd, pn, "refresh_startup");
                        } else {
                            push_shell_state_to_webview();
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        _ => {}
    }
    match v.get("kind").and_then(serde_json::Value::as_str) {
        Some("awr-notch-line") => {
            let t = v
                .get("text")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            logf!("NOTCH_LINE {}", redact_log_text(t, 512));
        }
        Some("awr-notch-detail") => {
            let t = v
                .get("text")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            DETAIL_SEEN.store(true, std::sync::atomic::Ordering::SeqCst);
            logf!("NOTCH_DETAIL {}", redact_log_text(t, 512));
        }
        Some("awr-ipc-request") => {
            let token = v
                .get("token")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let line = v
                .get("line")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            if !valid_bridge_token(token) {
                reject_bridge_request(
                    webview,
                    token,
                    "bad_token",
                    400,
                    "bad_request",
                    "Bridge request token is invalid.",
                );
                return;
            }
            if line.is_empty()
                || line.len() > IPC_MAX_LINE
                || line.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0)
            {
                reject_bridge_request(
                    webview,
                    token,
                    "bad_line",
                    400,
                    "bad_request",
                    "Bridge request line is invalid.",
                );
                return;
            }
            let parsed = match serde_json::from_str::<serde_json::Value>(line) {
                Ok(lv) if lv.is_object() => lv,
                _ => {
                    reject_bridge_request(
                        webview,
                        token,
                        "bad_json",
                        400,
                        "bad_request",
                        "Bridge request line is not a JSON object.",
                    );
                    return;
                }
            };
            let method = parsed
                .get("method")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let id_ok = parsed
                .get("id")
                .and_then(serde_json::Value::as_str)
                .map(|s| !s.is_empty() && s.len() <= 128)
                .unwrap_or(false);
            if !id_ok || !ipc_method_allowed(method) {
                reject_bridge_request(
                    webview,
                    token,
                    "bad_method",
                    400,
                    "bad_request",
                    "Bridge method is not allowed.",
                );
                return;
            }
            logf!(
                "SHELL_BRIDGE_FORWARD token={} method={}",
                redact_log_text(token, 64),
                redact_log_text(method, 64)
            );
            let Some(hwnd) = BRIDGE_HWND.with(|h| h.get()) else {
                reject_bridge_request(
                    webview,
                    token,
                    "no_bridge_window",
                    502,
                    "daemon_unavailable",
                    "Bridge window unavailable.",
                );
                return;
            };
            let tx = ensure_ipc_worker(pipe_name, hwnd);
            match tx.try_send(IpcJob {
                token: token.to_string(),
                line: line.to_string(),
            }) {
                Ok(()) => {}
                Err(mpsc::TrySendError::Full(_)) => {
                    reject_bridge_request(
                        webview,
                        token,
                        "queue_full",
                        503,
                        "bridge_busy",
                        "Bridge request queue is full.",
                    );
                }
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    reject_bridge_request(
                        webview,
                        token,
                        "worker_down",
                        503,
                        "bridge_busy",
                        "Bridge worker is unavailable.",
                    );
                }
            }
        }
        _ => {}
    }
}

fn register_bridge(webview: &ICoreWebView2, pipe_name: &str, hwnd: HWND) -> BoxResult<()> {
    BRIDGE_HWND.with(|h| h.set(Some(hwnd)));
    BRIDGE_WEBVIEW.with(|w| *w.borrow_mut() = Some(webview.clone()));
    let _ = ensure_ipc_worker(pipe_name, hwnd);
    let pipe_owned = pipe_name.to_string();
    let webview_for_post = webview.clone();
    let handler = WebMessageReceivedEventHandler::create(Box::new(move |_sender, args| {
        if let Some(args) = args {
            unsafe {
                let mut src_pw = PWSTR(std::ptr::null_mut());
                if args.Source(&mut src_pw).is_err() {
                    logf!("SHELL_BRIDGE_REJECT reason=bad_source");
                    return Ok(());
                }
                let src = CoTaskMemPWSTR::from(src_pw).to_string();
                if !is_notch_uri(&src) {
                    logf!(
                        "SHELL_BRIDGE_REJECT reason=bad_source uri={}",
                        redact_log_text(&src, 256)
                    );
                    return Ok(());
                }
                let mut pw = PWSTR(std::ptr::null_mut());
                if args.WebMessageAsJson(&mut pw).is_ok() {
                    let text = CoTaskMemPWSTR::from(pw).to_string();
                    handle_bridge_message(&text, &pipe_owned, &webview_for_post);
                }
            }
        }
        Ok(())
    }));
    let mut token: i64 = 0;
    unsafe {
        webview.add_WebMessageReceived(&handler, &mut token)?;
    }
    BRIDGE_TOKEN.with(|t| t.set(token));
    logf!("BRIDGE_READY");
    Ok(())
}

fn configure_webview_settings(webview: &ICoreWebView2) -> BoxResult<()> {
    let devtools = devtools_enabled();
    let settings = unsafe { webview.Settings()? };
    let mut ok = true;
    unsafe {
        ok &= settings.SetAreDefaultContextMenusEnabled(false).is_ok();
        ok &= settings.SetAreDefaultScriptDialogsEnabled(false).is_ok();
        ok &= settings.SetAreDevToolsEnabled(devtools).is_ok();
        ok &= settings.SetIsZoomControlEnabled(false).is_ok();
        ok &= settings.SetIsStatusBarEnabled(false).is_ok();
        ok &= settings.SetAreHostObjectsAllowed(false).is_ok();
        ok &= settings.SetIsBuiltInErrorPageEnabled(false).is_ok();
    }
    if let Ok(s3) = settings.cast::<ICoreWebView2Settings3>() {
        ok &= unsafe { s3.SetAreBrowserAcceleratorKeysEnabled(false).is_ok() };
    }
    if let Ok(s4) = settings.cast::<ICoreWebView2Settings4>() {
        unsafe {
            ok &= s4.SetIsPasswordAutosaveEnabled(false).is_ok();
            ok &= s4.SetIsGeneralAutofillEnabled(false).is_ok();
        }
    }
    if let Ok(s5) = settings.cast::<ICoreWebView2Settings5>() {
        ok &= unsafe { s5.SetIsPinchZoomEnabled(false).is_ok() };
    }
    if let Ok(s6) = settings.cast::<ICoreWebView2Settings6>() {
        ok &= unsafe { s6.SetIsSwipeNavigationEnabled(false).is_ok() };
    }
    logf!(
        "WEBVIEW_SETTINGS context_menus=off script_dialogs=off devtools={} zoom_control=off status_bar=off ok={ok} host_objects=off error_pages=off accelerators=off autofill=off pinch_zoom=off swipe_nav=off",
        if devtools { "on" } else { "off" }
    );
    if !ok {
        return Err("webview settings hardening failed".into());
    }
    Ok(())
}

fn install_webview_guards(
    webview: &ICoreWebView2,
    environment: &ICoreWebView2Environment,
    in_memory_html: Option<&'static [u8]>,
) -> BoxResult<()> {
    let nav_handler = NavigationStartingEventHandler::create(Box::new(|_sender, args| {
        if let Some(args) = args {
            unsafe {
                let mut pw = PWSTR(std::ptr::null_mut());
                if args.Uri(&mut pw).is_ok() {
                    let uri = CoTaskMemPWSTR::from(pw).to_string();
                    if !is_notch_uri(&uri) {
                        let _ = args.SetCancel(true);
                        logf!("WEBVIEW_NAV_BLOCKED uri={}", redact_log_text(&uri, 256));
                    }
                } else {
                    let _ = args.SetCancel(true);
                    logf!("WEBVIEW_NAV_BLOCKED reason=uri_unavailable");
                }
            }
        }
        Ok(())
    }));
    let mut nav_token: i64 = 0;
    unsafe {
        webview.add_NavigationStarting(&nav_handler, &mut nav_token)?;
    }

    let new_window_handler = NewWindowRequestedEventHandler::create(Box::new(|_sender, args| {
        if let Some(args) = args {
            let _ = unsafe { args.SetHandled(true) };
        }
        logf!("WEBVIEW_NEW_WINDOW_BLOCKED");
        Ok(())
    }));
    let mut nw_token: i64 = 0;
    unsafe {
        webview.add_NewWindowRequested(&new_window_handler, &mut nw_token)?;
    }

    let perm_handler = PermissionRequestedEventHandler::create(Box::new(|_sender, args| {
        if let Some(args) = args {
            unsafe {
                let _ = args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY);
                let mut pw = PWSTR(std::ptr::null_mut());
                let uri = if args.Uri(&mut pw).is_ok() {
                    CoTaskMemPWSTR::from(pw).to_string()
                } else {
                    String::new()
                };
                logf!(
                    "WEBVIEW_PERMISSION_DENIED uri={}",
                    redact_log_text(&uri, 256)
                );
            }
        }
        Ok(())
    }));
    let mut perm_token: i64 = 0;
    unsafe {
        webview.add_PermissionRequested(&perm_handler, &mut perm_token)?;
    }

    if let Ok(wv4) = webview.cast::<ICoreWebView2_4>() {
        let dl_handler = DownloadStartingEventHandler::create(Box::new(|_sender, args| {
            if let Some(args) = args {
                let _ = unsafe { args.SetCancel(true) };
            }
            logf!("WEBVIEW_DOWNLOAD_BLOCKED");
            Ok(())
        }));
        let mut dl_token: i64 = 0;
        unsafe {
            wv4.add_DownloadStarting(&dl_handler, &mut dl_token)?;
        }
    }

    let devtools = devtools_enabled();
    let env_clone = environment.clone();
    let res_handler = WebResourceRequestedEventHandler::create(Box::new(move |_sender, args| {
        if let Some(args) = args {
            unsafe {
                let mut pw = PWSTR(std::ptr::null_mut());
                let request = args.Request().ok();
                let uri = request
                    .and_then(|r| {
                        if r.Uri(&mut pw).is_ok() {
                            Some(CoTaskMemPWSTR::from(pw).to_string())
                        } else {
                            None
                        }
                    })
                    .unwrap_or_default();
                let uri_path = uri.split(['?', '#']).next().unwrap_or("");
                if let Some(html_bytes) = in_memory_html {
                    if uri_path == "https://awr-notch.local/"
                        || uri_path == "https://awr-notch.local"
                        || uri_path == "https://awr-notch.local/notch.html"
                    {
                        if let Some(stream) = SHCreateMemStream(Some(html_bytes)) {
                            let reason = CoTaskMemPWSTR::from("OK");
                            let headers = CoTaskMemPWSTR::from(
                                "Content-Type: text/html; charset=utf-8\r\nCache-Control: no-store",
                            );
                            if let Ok(resp) = env_clone.CreateWebResourceResponse(
                                Some(&stream),
                                200,
                                *reason.as_ref().as_pcwstr(),
                                *headers.as_ref().as_pcwstr(),
                            ) {
                                let _ = args.SetResponse(&resp);
                            }
                            return Ok(());
                        }
                    } else if uri.starts_with(NOTCH_ORIGIN) {
                        let reason = CoTaskMemPWSTR::from("Not Found");
                        let headers = CoTaskMemPWSTR::from("Content-Type: text/plain");
                        if let Ok(resp) = env_clone.CreateWebResourceResponse(
                            None::<&windows::Win32::System::Com::IStream>,
                            404,
                            *reason.as_ref().as_pcwstr(),
                            *headers.as_ref().as_pcwstr(),
                        ) {
                            let _ = args.SetResponse(&resp);
                        }
                        return Ok(());
                    }
                }
                let allowed = is_notch_uri(&uri)
                    || uri.starts_with("data:")
                    || (devtools && uri.starts_with("devtools://"));
                if !allowed {
                    let reason = CoTaskMemPWSTR::from("Forbidden");
                    let headers = CoTaskMemPWSTR::from("Content-Type: text/plain");
                    if let Ok(resp) = env_clone.CreateWebResourceResponse(
                        None::<&windows::Win32::System::Com::IStream>,
                        403,
                        *reason.as_ref().as_pcwstr(),
                        *headers.as_ref().as_pcwstr(),
                    ) {
                        let _ = args.SetResponse(&resp);
                    }
                    logf!(
                        "WEBVIEW_RESOURCE_BLOCKED uri={}",
                        redact_log_text(&uri, 256)
                    );
                }
            }
        }
        Ok(())
    }));
    let mut res_token: i64 = 0;
    unsafe {
        webview.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
        webview.add_WebResourceRequested(&res_handler, &mut res_token)?;
    }
    Ok(())
}

fn notch_smoke_post(webview: &ICoreWebView2, js: &str, label: &str) {
    match eval_script(webview, js) {
        Ok(r) => logf!("NOTCH_SMOKE_{label}_DISPATCHED result={r}"),
        Err(e) => logf!("NOTCH_SMOKE_{label}_FAILED error={e}"),
    }
}

fn notch_smoke_rect(hwnd: HWND, label: &str) -> RECT {
    let r = current_rect(hwnd);
    logf!(
        "NOTCH_SMOKE_RECT_{label} x={} y={} w={} h={}",
        r.left,
        r.top,
        r.right - r.left,
        r.bottom - r.top
    );
    r
}

fn nav_completion_result(
    args: Option<ICoreWebView2NavigationCompletedEventArgs>,
) -> std::result::Result<(), String> {
    let Some(args) = args else {
        return Err("missing_args".to_string());
    };
    unsafe {
        let mut success = windows::core::BOOL::default();
        if args.IsSuccess(&mut success).is_err() {
            return Err("status_unavailable".to_string());
        }
        if success.as_bool() {
            return Ok(());
        }
        let mut status: COREWEBVIEW2_WEB_ERROR_STATUS = COREWEBVIEW2_WEB_ERROR_STATUS(0);
        let _ = args.WebErrorStatus(&mut status);
        Err(format!("web_error_status={}", status.0))
    }
}

fn wait_nav_bounded(
    rx: std::sync::mpsc::Receiver<std::result::Result<(), String>>,
    guard_hwnd: Option<HWND>,
) -> BoxResult<()> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if NATIVE_STOP.load(std::sync::atomic::Ordering::SeqCst) {
            return Err("navigation aborted on shutdown".into());
        }
        if let Some(h) = guard_hwnd {
            if !unsafe { IsWindow(Some(h)) }.as_bool() {
                return Err("navigation aborted: host window destroyed".into());
            }
        }
        match rx.try_recv() {
            Ok(Ok(())) => return Ok(()),
            Ok(Err(e)) => return Err(format!("navigation failed: {e}").into()),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                return Err("navigation channel closed".into())
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
        if Instant::now() >= deadline {
            return Err("navigation wait timeout".into());
        }
        let mut msg = windows::Win32::UI::WindowsAndMessaging::MSG::default();
        let got = unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) };
        if got.as_bool() {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        } else {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn native_wake_poller() {
    let ev_raw = NATIVE_WAKE_EVENT.load(std::sync::atomic::Ordering::SeqCst);
    if ev_raw != 0 {
        unsafe {
            let _ = SetEvent(HANDLE(ev_raw as *mut c_void));
        }
    }
    if let Some(pair) = NATIVE_POLL_WAKE.get() {
        let (lock, cv) = &**pair;
        if let Ok(mut g) = lock.lock() {
            *g = true;
            cv.notify_all();
        }
    }
}

fn native_work_limits_log(work: RECT, dpi: u32) -> (f64, f64) {
    let scale = (dpi.max(96) as f64) / 96.0;
    let work_w_log = ((work.right - work.left).max(0) as f64) / scale;
    let work_h_log = ((work.bottom - work.top).max(0) as f64) / scale;
    let max_w = (work_w_log - 16.0).max(144.0);
    let max_h = (work_h_log - 16.0).max(NATIVE_PEEK_H);
    (max_w, max_h)
}

fn clamp_viewport_dims(w: f64, h: f64, work: RECT, dpi: u32) -> (f64, f64) {
    let (max_w, max_h) = native_work_limits_log(work, dpi);
    let ew_max = NOTCH_W_MAX.min(max_w);
    let ew_min = NOTCH_W_MIN.min(ew_max);
    let eh_max = NOTCH_H_MAX.min(max_h);
    let eh_min = NOTCH_H_MIN.min(eh_max);
    (w.clamp(ew_min, ew_max), h.clamp(eh_min, eh_max))
}

fn native_collapsed_max_w(work: RECT) -> f64 {
    let dpi = NOTCH_DPI.load(std::sync::atomic::Ordering::SeqCst).max(96);
    let (max_w, _) = native_work_limits_log(work, dpi);
    max_w.clamp(144.0, NOTCH_COLLAPSED_W_MAX)
}

fn native_peek_size_clamped(work: RECT) -> (f64, f64) {
    let dpi = NOTCH_DPI.load(std::sync::atomic::Ordering::SeqCst).max(96);
    let (max_w, max_h) = native_work_limits_log(work, dpi);
    (NATIVE_PEEK_W.min(max_w), NATIVE_PEEK_H.min(max_h))
}

fn clean_inline(s: &str) -> String {
    let mut out = String::with_capacity(s.len().min(256));
    for word in s.split_whitespace() {
        if !out.is_empty() {
            if out.len() >= 256 {
                break;
            }
            out.push(' ');
        }
        let rem = 256usize.saturating_sub(out.len());
        if word.len() <= rem {
            out.push_str(word);
        } else {
            for ch in word.chars() {
                if out.len() + ch.len_utf8() > 256 {
                    break;
                }
                out.push(ch);
            }
            break;
        }
    }
    out
}

fn native_snap_size_px(work: RECT, w_log: f64, h_log: f64) -> (i32, i32, i32, i32) {
    let win_w = notch_phys_f(w_log).max(16);
    let win_h = notch_phys_f(h_log).max(8);
    let x = centered_x(work, win_w).clamp(work.left, (work.right - win_w).max(work.left));
    (x, work.top, win_w, win_h)
}

fn native_position_webview_child_raw(child: HWND, cw: i32, ch: i32) {
    if !unsafe { IsWindow(Some(child)) }.as_bool() {
        return;
    }
    unsafe {
        let _ = SetWindowPos(
            child,
            None,
            0,
            0,
            cw,
            ch,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOREDRAW,
        );
    }
    CONTROLLER.with(|c| {
        if let Some(ctrl) = c.borrow().as_ref() {
            let _ = unsafe {
                ctrl.SetBounds(RECT {
                    left: 0,
                    top: 0,
                    right: cw,
                    bottom: ch,
                })
            };
        }
    });
}

fn native_plan_timer(st: &mut NativeHostState, ms: u32) -> Option<(HWND, u32)> {
    if st.timer_ms == ms {
        return None;
    }
    st.timer_ms = ms;
    Some((st.hwnd, ms))
}

fn native_apply_timer(hwnd: HWND, ms: u32) {
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return;
    }
    unsafe {
        if ms == 0 {
            let _ = KillTimer(Some(hwnd), NATIVE_SPRING_TIMER_ID);
        } else {
            let _ = SetTimer(Some(hwnd), NATIVE_SPRING_TIMER_ID, ms, None);
        }
    }
}

fn native_render() {
    struct RenderPlan {
        hwnd: HWND,
        shadow_hwnd: Option<HWND>,
        x: i32,
        y: i32,
        win_w: i32,
        win_h: i32,
        rad_px: i32,
        cur_w: f64,
        cur_h: f64,
        cur_r: f64,
        dpi: u32,
        solid: bool,
        expanded: bool,
        hovered: bool,
        peeking: bool,
        settled: bool,
        reduced: bool,
        fullscreen_hidden: bool,
        move_hwnd: bool,
        shrinking: bool,
        need_topmost: bool,
        need_rgn: bool,
        shadow_redraw: bool,
        shadow_move: bool,
        child_update: Option<(HWND, i32, i32)>,
        check_child_vis: Option<HWND>,
        new_window_title: Option<String>,
        peek_prog: f32,
        t0: Instant,
    }

    let plan = NATIVE_HOST.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        let cur_w = st.spring_w.pos.max(60.0);
        let cur_h = st.spring_h.pos.max(NOTCH_H_TUCKED);
        let cur_r = st.spring_r.pos.max(4.0).min(cur_h * 0.5);
        let dpi = NOTCH_DPI.load(std::sync::atomic::Ordering::SeqCst).max(96);
        let (x, y, win_w, win_h) = native_snap_size_px(st.work, cur_w, cur_h);
        let rect_key = (x, y, win_w, win_h);
        let rad_px = notch_phys_f(cur_r).max(1).min(win_h / 2);
        let rgn_key = (win_w, win_h, rad_px);
        let prev_rect = st.last_rect;
        let shrinking = prev_rect
            .map(|(_, _, pw, ph)| win_w < pw || win_h < ph)
            .unwrap_or(false);
        let move_hwnd = prev_rect != Some(rect_key) || st.need_topmost;
        let need_topmost = st.need_topmost;
        let need_rgn = st.last_rgn != Some(rgn_key);
        st.last_rect = Some(rect_key);
        st.last_rgn = Some(rgn_key);
        st.need_topmost = false;

        // Exact padding-free hit bounds (no overshoot even when tucked to 108x9).
        st.card_bounds_px = RECT {
            left: 0,
            top: 0,
            right: win_w,
            bottom: win_h,
        };

        let skey = ShadowKey {
            card_w_px: win_w,
            card_h_px: win_h,
            card_r_half_px: (notch_phys_f(cur_r * 2.0)).max(2),
            hovered: st.hovered,
            expanded: st.expanded,
            dpi,
        };
        let shadow_redraw = st.shadow_hwnd.is_some() && st.last_shadow_key != Some(skey);
        let shadow_move =
            st.shadow_hwnd.is_some() && (st.last_shadow_pos != Some((x, y)) || need_topmost);
        if st.shadow_hwnd.is_some() {
            st.last_shadow_key = Some(skey);
            st.last_shadow_pos = Some((x, y));
        }

        // Size WebView2 child once to final expanded dimensions; parent SetWindowRgn clips during reveal.
        let child_update = if st.expanded {
            if let Some(child) = st.child_hwnd {
                let cw = notch_phys_f(st.expanded_w).max(1);
                let ch = notch_phys_f(st.expanded_h).max(1);
                if cw != st.child_w || ch != st.child_h {
                    st.child_w = cw;
                    st.child_h = ch;
                    Some((child, cw, ch))
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        let settled = (st.spring_w.pos - st.spring_w.target).abs() < 0.25
            && (st.spring_h.pos - st.spring_h.target).abs() < 0.25
            && st.spring_w.vel.abs() < 0.5
            && st.spring_h.vel.abs() < 0.5;
        let reduced = REDUCED_MOTION.load(std::sync::atomic::Ordering::SeqCst);

        let peek_ttl_ms = st
            .data
            .peek
            .as_ref()
            .map(|p| p.ttl_ms)
            .unwrap_or(NATIVE_PEEK_TTL_MS);
        let peek_prog = if st.peeking {
            if let Some(dl) = st.peek_deadline {
                let now = Instant::now();
                if dl > now {
                    (dl - now).as_secs_f32() / ((peek_ttl_ms as f32) / 1000.0)
                } else {
                    0.0
                }
            } else {
                ((st.peek_paused_rem_ms as f32) / (peek_ttl_ms as f32)).clamp(0.0, 1.0)
            }
        } else {
            0.0
        };
        let check_child_vis = if st.expanded && !st.webview_initializing {
            st.child_hwnd
        } else {
            None
        };
        let a11y_title = format_accessible_title(&st.data);
        let new_window_title = if a11y_title != st.last_window_title {
            st.last_window_title = a11y_title.clone();
            Some(a11y_title)
        } else {
            None
        };

        Some(RenderPlan {
            hwnd: st.hwnd,
            shadow_hwnd: st.shadow_hwnd,
            x,
            y,
            win_w,
            win_h,
            rad_px,
            cur_w,
            cur_h,
            cur_r,
            dpi,
            solid: st.solid,
            expanded: st.expanded,
            hovered: st.hovered,
            peeking: st.peeking,
            settled,
            reduced,
            fullscreen_hidden: st.fullscreen_hidden,
            move_hwnd,
            shrinking,
            need_topmost,
            need_rgn,
            shadow_redraw,
            shadow_move,
            child_update,
            check_child_vis,
            new_window_title,
            peek_prog,
            t0: st.t0,
        })
    });

    let Some(p) = plan else { return };
    if let Some(title) = &p.new_window_title {
        let wide_t: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let _ = SetWindowTextW(p.hwnd, PCWSTR(wide_t.as_ptr()));
        }
    }
    let apply_geometry = || {
        if p.move_hwnd {
            unsafe {
                if p.need_topmost {
                    let topmost = HWND(-1_isize as *mut c_void);
                    let _ = SetWindowPos(
                        p.hwnd,
                        Some(topmost),
                        p.x,
                        p.y,
                        p.win_w,
                        p.win_h,
                        SWP_NOACTIVATE | SWP_NOREDRAW,
                    );
                } else {
                    let _ = SetWindowPos(
                        p.hwnd,
                        None,
                        p.x,
                        p.y,
                        p.win_w,
                        p.win_h,
                        SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOREDRAW,
                    );
                }
            }
        }
        if p.need_rgn {
            let _ = apply_exact_round_rgn(p.hwnd, 0, 0, p.win_w, p.win_h, p.rad_px, false);
        }
        if let Some((child, cw, ch)) = p.child_update {
            native_position_webview_child_raw(child, cw, ch);
        }
        if let Some(sh) = p.shadow_hwnd {
            if !p.fullscreen_hidden && (p.shadow_redraw || p.shadow_move) {
                update_shadow_layered(
                    sh,
                    p.hwnd,
                    p.x,
                    p.y,
                    p.win_w,
                    p.win_h,
                    (p.cur_r * (p.dpi as f64) / 96.0) as f32,
                    p.hovered,
                    p.expanded,
                    p.dpi,
                    p.shadow_redraw,
                    p.need_topmost || p.move_hwnd,
                );
            }
        }
    };
    if p.fullscreen_hidden {
        apply_geometry();
        return;
    }
    let webview_ready = p
        .check_child_vis
        .map(|c| unsafe { IsWindow(Some(c)).as_bool() && IsWindowVisible(c).as_bool() })
        .unwrap_or(false);

    let draw_frame = || {
        NATIVE_HOST.with(|cell| {
            if let Some(st) = cell.borrow_mut().as_mut() {
                st.renderer.render(
                    p.win_w,
                    p.win_h,
                    p.cur_w as f32,
                    p.cur_h as f32,
                    p.cur_r as f32,
                    p.solid,
                    p.expanded,
                    webview_ready,
                    p.hovered,
                    p.peeking,
                    p.peek_prog,
                    p.settled,
                    p.reduced,
                    &st.data,
                    p.t0,
                );
            }
        });
    };

    // Skip redundant parent D2D clears once the expanded WebView2 child is settled and covers the window.
    let skip_parent_draw =
        p.expanded && webview_ready && p.settled && !p.move_hwnd && !p.need_rgn && !p.shrinking;

    // When shrinking, present the new smaller frame first while the old window/region is intact
    // so there is no 1-frame clip/blank flash; when growing, expand geometry then paint immediately.
    if p.shrinking {
        draw_frame();
        apply_geometry();
    } else {
        apply_geometry();
        if !skip_parent_draw {
            draw_frame();
        }
    }
}

fn native_snap_and_render() {
    let timer_op = NATIVE_HOST.with(|cell| {
        cell.borrow_mut()
            .as_mut()
            .and_then(|st| native_plan_timer(st, 8))
    });
    if let Some((h, ms)) = timer_op {
        native_apply_timer(h, ms);
    }
    native_render();
}

fn native_step_timer() {
    let mut dismiss_peek = false;
    let mut should_render = true;
    let timer_op = NATIVE_HOST.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        let now = Instant::now();
        let dt = (now - st.last_tick).as_secs_f64().clamp(0.001, 0.032);
        st.last_tick = now;

        let mut keep_running = false;
        let mut peek_rem_ms: Option<u32> = None;
        if st.peeking && !st.expanded {
            if let Some(dl) = st.peek_deadline {
                if now >= dl {
                    dismiss_peek = true;
                    st.peeking = false;
                    st.first_run_peek = false;
                    st.peek_deadline = None;
                    native_apply_collapsed_targets(st);
                } else {
                    keep_running = true;
                    peek_rem_ms = Some((dl - now).as_millis().clamp(16, 60_000) as u32);
                }
            }
        }

        let mut springs_moving = false;
        let reduced = REDUCED_MOTION.load(std::sync::atomic::Ordering::SeqCst);
        if reduced {
            let changed = (st.spring_w.pos - st.spring_w.target).abs() > 0.01
                || (st.spring_h.pos - st.spring_h.target).abs() > 0.01
                || (st.spring_r.pos - st.spring_r.target).abs() > 0.01;
            st.spring_w.snap(st.spring_w.target);
            st.spring_h.snap(st.spring_h.target);
            st.spring_r.snap(st.spring_r.target);
            should_render = changed || dismiss_peek;
        } else {
            let mw = st.spring_w.step(dt, 400.0, 34.0, 0.2);
            let mh = st.spring_h.step(dt, 420.0, 34.0, 0.2);
            let mr = st.spring_r.step(dt, 420.0, 34.0, 0.15);
            if mw || mh || mr {
                springs_moving = true;
                keep_running = true;
            }
        }

        // Under reduced motion, do not keep the 33ms lamp/progress timer running.
        let transitioning = !reduced && st.renderer.is_transitioning();
        if transitioning {
            keep_running = true;
        }
        let quiet_live =
            st.data.lamp == NativeLamp::Live && st.data.elapsed_text.starts_with("quiet");
        let animating_lamp = !reduced
            && !st.expanded
            && ((st.data.lamp == NativeLamp::Live && !quiet_live) || st.data.pulse || st.peeking);
        if animating_lamp {
            keep_running = true;
        }

        let next_ms = if !keep_running {
            0
        } else if springs_moving || transitioning {
            8
        } else if animating_lamp {
            33
        } else {
            peek_rem_ms.unwrap_or(0)
        };
        native_plan_timer(st, next_ms)
    });
    if let Some((h, ms)) = timer_op {
        native_apply_timer(h, ms);
    }
    if should_render {
        native_render();
    }
    if dismiss_peek {
        logf!("NOTCH_PEEK_DISMISSED reason=timeout");
    }
}

fn close_webview_state() -> bool {
    let mut closed = false;
    let bridge_token = BRIDGE_TOKEN.with(|t| t.replace(0));
    if bridge_token != 0 {
        BRIDGE_WEBVIEW.with(|w| {
            if let Some(wv) = w.borrow().as_ref() {
                let _ = unsafe { wv.remove_WebMessageReceived(bridge_token) };
            }
        });
    }
    CONTROLLER.with(|c| {
        if let Some(ctrl) = c.borrow_mut().take() {
            let _ = unsafe { ctrl.Close() };
            closed = true;
        }
    });
    BRIDGE_WEBVIEW.with(|w| {
        *w.borrow_mut() = None;
    });
    BRIDGE_HWND.with(|h| h.set(None));
    closed
}

fn destroy_lazy_webview() {
    let closed = close_webview_state();
    let cleanup = NATIVE_HOST.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        st.child_w = 0;
        st.child_h = 0;
        st.webview_initializing = false;
        Some((st.hwnd, st.child_hwnd.take(), st.notch_dir.take()))
    });
    if let Some((hwnd, child_opt, dir_opt)) = cleanup {
        unsafe {
            let _ = KillTimer(Some(hwnd), NATIVE_IDLE_DESTROY_TIMER_ID);
        }
        if let Some(child) = child_opt {
            if unsafe { IsWindow(Some(child)) }.as_bool() {
                let _ = unsafe { DestroyWindow(child) };
            }
        }
        if let Some(dir) = dir_opt {
            remove_dir_best_effort(&dir);
        }
    }
    if closed {
        logf!("NOTCH_WEBVIEW_IDLE_DESTROYED");
    }
}

fn show_native_notice_peek(headline: &str, detail: &str, ttl_ms: u64) {
    let timer_op = NATIVE_HOST.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        let (pw, ph) = native_peek_size_clamped(st.work);
        st.data.peek = Some(NativePeekInfo {
            session_id: String::new(),
            lamp: NativeLamp::Quiet,
            headline: headline.to_string(),
            source: String::new(),
            label: detail.to_string(),
            evidence: String::new(),
            tone: NativeCheckTone::None,
            asserted: false,
            ttl_ms,
        });
        st.expanded = false;
        st.peeking = true;
        st.first_run_peek = false;
        st.peek_paused_rem_ms = ttl_ms;
        st.peek_deadline = if st.hovered {
            None
        } else {
            Some(Instant::now() + Duration::from_millis(ttl_ms))
        };
        st.spring_w.target = pw;
        st.spring_h.target = ph;
        st.spring_r.target = 22.0;
        st.last_tick = Instant::now();
        native_plan_timer(st, 8)
    });
    if let Some((h, ms)) = timer_op {
        native_apply_timer(h, ms);
    }
    native_render();
}

fn ensure_lazy_webview_and_show() {
    let params = NATIVE_HOST.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        Some((
            st.hwnd,
            st.pipe_name.clone(),
            st.solid,
            st.child_hwnd,
            st.data.priority_session_id.clone(),
            st.webview_initializing,
            st.expanded_w,
            st.expanded_h,
            st.work,
        ))
    });
    let Some((
        parent_hwnd,
        pipe_name,
        solid,
        existing_child,
        sid_opt,
        in_flight,
        exp_w,
        exp_h,
        work,
    )) = params
    else {
        return;
    };
    unsafe {
        let _ = KillTimer(Some(parent_hwnd), NATIVE_IDLE_DESTROY_TIMER_ID);
    }

    let already_warm = CONTROLLER.with(|c| c.borrow().is_some());
    if already_warm {
        let cw = notch_phys_f(exp_w).max(1);
        let ch = notch_phys_f(exp_h).max(1);
        if let Some(child) = existing_child {
            let need_pos = NATIVE_HOST.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    if st.child_w != cw || st.child_h != ch {
                        st.child_w = cw;
                        st.child_h = ch;
                        return true;
                    }
                }
                false
            });
            if need_pos {
                native_position_webview_child_raw(child, cw, ch);
            }
            unsafe {
                let _ = ShowWindow(child, SW_SHOW);
                let _ = SetForegroundWindow(parent_hwnd);
            }
        }
        CONTROLLER.with(|c| {
            if let Some(ctrl) = c.borrow().as_ref() {
                let _ = unsafe { ctrl.SetIsVisible(true) };
                let _ = unsafe { ctrl.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
            }
        });
        native_render();
        BRIDGE_WEBVIEW.with(|w| {
            if let Some(wv) = w.borrow().as_ref() {
                let dpi = NOTCH_DPI.load(std::sync::atomic::Ordering::SeqCst).max(96);
                let (lim_w, lim_h) = native_work_limits_log(work, dpi);
                let max_w = (DEFAULT_NOTCH_W as f64).min(lim_w);
                let max_h = NOTCH_H_MAX.min(lim_h);
                let msg = serde_json::json!({
                    "type": "awr-native-select",
                    "sid": sid_opt,
                    "expanded": true,
                    "maxh": max_h,
                    "maxw": max_w
                })
                .to_string();
                post_web_message_json(wv, &msg);
            }
        });
        return;
    }

    if in_flight {
        return;
    }

    let need_com = NATIVE_HOST.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            st.webview_initializing = true;
            return !st.com_initialized;
        }
        false
    });
    if need_com && unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok() {
        NATIVE_HOST.with(|cell| {
            if let Some(st) = cell.borrow_mut().as_mut() {
                st.com_initialized = true;
            }
        });
    }

    let child_class = w!("AwrLazyWebViewHost");
    extern "system" fn lazy_child_proc(
        hwnd: HWND,
        msg: u32,
        w_param: WPARAM,
        l_param: LPARAM,
    ) -> LRESULT {
        if msg == WM_ERASEBKGND {
            return LRESULT(1);
        }
        unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) }
    }
    unsafe {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(lazy_child_proc),
            lpszClassName: child_class,
            ..Default::default()
        };
        RegisterClassW(&wc);
    }
    let child_w_px = notch_phys_f(exp_w).max(1);
    let child_h_px = notch_phys_f(exp_h).max(1);
    let child_hwnd = match unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            child_class,
            w!("AwrNotchCard"),
            WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
            0,
            0,
            child_w_px,
            child_h_px,
            Some(parent_hwnd),
            None,
            None,
            None,
        )
    } {
        Ok(h) => h,
        Err(e) => {
            logerr!("LAZY_WEBVIEW_CHILD_FAILED {e}");
            NATIVE_HOST.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    st.webview_initializing = false;
                }
            });
            show_native_notice_peek(
                "Expanded card unavailable",
                "WebView2 Runtime required",
                5500,
            );
            return;
        }
    };

    let init_t0 = Instant::now();
    NATIVE_HOST.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            st.child_hwnd = Some(child_hwnd);
            st.child_w = child_w_px;
            st.child_h = child_h_px;
        }
    });

    // Only write notch.html to a temp dir when a test override path is explicitly configured.
    let override_path = if test_mode() {
        std::env::var("AWR_SHELL_NOTCH_HTML")
            .ok()
            .filter(|p| !p.is_empty())
    } else {
        None
    };
    let mut disk_dir: Option<std::path::PathBuf> = None;
    let mut in_memory_html: Option<&'static [u8]> = Some(NOTCH_HTML.as_bytes());
    if let Some(p) = override_path.as_deref() {
        if let Ok(override_html) = std::fs::read_to_string(p) {
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let notch_dir = std::env::temp_dir()
                .join(format!("awr-notch-lazy-{}-{nonce:x}", std::process::id()));
            if std::fs::create_dir(&notch_dir).is_ok()
                && std::fs::write(notch_dir.join("notch.html"), override_html.as_bytes()).is_ok()
            {
                disk_dir = Some(notch_dir.clone());
                in_memory_html = None;
                NATIVE_HOST.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        st.notch_dir = Some(notch_dir);
                    }
                });
            } else {
                remove_dir_best_effort(&notch_dir);
            }
        }
    }

    let setup_res: BoxResult<()> = (|| {
        let env = create_environment()?;
        if NATIVE_STOP.load(std::sync::atomic::Ordering::SeqCst)
            || !unsafe { IsWindow(Some(child_hwnd)) }.as_bool()
        {
            return Err("window destroyed during webview setup".into());
        }
        let controller = create_controller(&env, child_hwnd)?;
        CONTROLLER.with(|c| *c.borrow_mut() = Some(controller.clone()));
        let (cx, cy) = client_size(child_hwnd);
        unsafe {
            controller.SetBounds(RECT {
                left: 0,
                top: 0,
                right: cx.max(1),
                bottom: cy.max(1),
            })?;
            controller.SetIsVisible(true)?;
        }
        let webview = unsafe { controller.CoreWebView2()? };
        configure_webview_settings(&webview)?;
        install_webview_guards(&webview, &env, in_memory_html)?;
        if let Ok(c2) = controller.cast::<ICoreWebView2Controller2>() {
            let col = if solid {
                COREWEBVIEW2_COLOR {
                    A: 255,
                    R: 10,
                    G: 10,
                    B: 13,
                }
            } else {
                COREWEBVIEW2_COLOR {
                    A: 0,
                    R: 0,
                    G: 0,
                    B: 0,
                }
            };
            let _ = unsafe { c2.SetDefaultBackgroundColor(col) };
        }
        if let Some(notch_dir) = &disk_dir {
            let dist_pw = CoTaskMemPWSTR::from(notch_dir.to_string_lossy().as_ref());
            let webview3: ICoreWebView2_3 = webview.cast()?;
            unsafe {
                webview3.SetVirtualHostNameToFolderMapping(
                    w!("awr-notch.local"),
                    *dist_pw.as_ref().as_pcwstr(),
                    COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_ALLOW,
                )?;
            }
        }
        register_bridge(&webview, &pipe_name, parent_hwnd)?;
        add_script_on_document_created(&webview, SHIM_JS)?;

        let (tx, rx) = mpsc::channel::<std::result::Result<(), String>>();
        let nav_handler =
            NavigationCompletedEventHandler::create(Box::new(move |_sender, args| {
                let _ = tx.send(nav_completion_result(args));
                Ok(())
            }));
        let mut nav_token: i64 = 0;
        let mut nav_url = String::from("https://awr-notch.local/notch.html?lazy=1");
        if let Some(sid) = sid_opt.as_deref() {
            if valid_session_id(sid) {
                nav_url.push_str("&sid=");
                nav_url.push_str(sid);
            } else if !sid.is_empty() {
                logf!("NOTCH_SID_IGNORED");
            }
        }
        if std::env::var("AWR_SHELL_NOTCH_SMOKE")
            .map(|v| v == "1")
            .unwrap_or(false)
        {
            nav_url.push_str("&smoke=1");
        }
        let dpi = NOTCH_DPI.load(std::sync::atomic::Ordering::SeqCst).max(96);
        let (lim_w, lim_h) = native_work_limits_log(work, dpi);
        let max_w = (DEFAULT_NOTCH_W as f64).min(lim_w);
        let max_h = NOTCH_H_MAX.min(lim_h);
        nav_url.push_str(&format!("&maxh={max_h:.0}&maxw={max_w:.0}"));
        unsafe {
            webview.add_NavigationCompleted(&nav_handler, &mut nav_token)?;
            let url_pw = CoTaskMemPWSTR::from(nav_url.as_str());
            webview.Navigate(*url_pw.as_ref().as_pcwstr())?;
        }
        if let Err(e) = wait_nav_bounded(rx, Some(child_hwnd)) {
            logf!("NAVIGATION_FAILED error={e}");
            return Err(e);
        }
        if NATIVE_STOP.load(std::sync::atomic::Ordering::SeqCst)
            || !unsafe { IsWindow(Some(child_hwnd)) }.as_bool()
        {
            return Err("window destroyed during navigation".into());
        }
        unsafe {
            let _ = webview.remove_NavigationCompleted(nav_token);
        }
        let vp_msg = serde_json::json!({
            "type": "awr-viewport",
            "maxh": max_h,
            "maxw": max_w
        })
        .to_string();
        post_web_message_json(&webview, &vp_msg);
        let rung = if solid { "page" } else { "transparent" };
        post_web_message_json(
            &webview,
            &format!(r#"{{"type":"awr-glass","rung":"{rung}"}}"#),
        );
        let shell_state_json = NATIVE_HOST.with(|cell| {
            cell.borrow()
                .as_ref()
                .map(|st| build_shell_state_json(&st.pipe_name, st.prefs))
        });
        if let Some(js) = shell_state_json {
            post_web_message_json(&webview, &js);
        }
        Ok(())
    })();

    let still_expanded = NATIVE_HOST.with(|cell| {
        let mut b = cell.borrow_mut();
        if let Some(st) = b.as_mut() {
            st.webview_initializing = false;
            st.expanded
        } else {
            false
        }
    });

    if let Err(e) = setup_res {
        logerr!("LAZY_WEBVIEW_INIT_FAILED {e}");
        let shutting_down = NATIVE_STOP.load(std::sync::atomic::Ordering::SeqCst)
            || !unsafe { IsWindow(Some(parent_hwnd)) }.as_bool();
        destroy_lazy_webview();
        if !shutting_down {
            show_native_notice_peek(
                "Expanded card unavailable",
                "WebView2 Runtime required",
                5500,
            );
        }
        return;
    }

    if NATIVE_STOP.load(std::sync::atomic::Ordering::SeqCst)
        || !unsafe { IsWindow(Some(child_hwnd)) }.as_bool()
    {
        destroy_lazy_webview();
        return;
    }

    logf!(
        "NOTCH_WEBVIEW_LAZY_INIT ms={}",
        init_t0.elapsed().as_millis()
    );
    if still_expanded {
        let cw = notch_phys_f(exp_w).max(1);
        let ch = notch_phys_f(exp_h).max(1);
        let need_pos = NATIVE_HOST.with(|cell| {
            if let Some(st) = cell.borrow_mut().as_mut() {
                if st.child_w != cw || st.child_h != ch {
                    st.child_w = cw;
                    st.child_h = ch;
                    return true;
                }
            }
            false
        });
        if need_pos {
            native_position_webview_child_raw(child_hwnd, cw, ch);
        }
        unsafe {
            let _ = ShowWindow(child_hwnd, SW_SHOW);
            let _ = SetForegroundWindow(parent_hwnd);
        }
        CONTROLLER.with(|c| {
            if let Some(ctrl) = c.borrow().as_ref() {
                let _ = unsafe { ctrl.SetIsVisible(true) };
                let _ = unsafe { ctrl.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
            }
        });
        native_render();
    } else {
        unsafe {
            let _ = ShowWindow(child_hwnd, SW_HIDE);
        }
    }
}

fn native_expand() {
    let plan = NATIVE_HOST.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        if st.expanded {
            return None;
        }
        let dpi = NOTCH_DPI.load(std::sync::atomic::Ordering::SeqCst).max(96);
        let (ew, eh) = clamp_viewport_dims(st.expanded_w, st.expanded_h, st.work, dpi);
        st.expanded_w = ew;
        st.expanded_h = eh;
        st.expanded = true;
        st.peeking = false;
        st.first_run_peek = false;
        st.peek_deadline = None;
        let was_fs_hidden = st.fullscreen_hidden;
        if was_fs_hidden {
            st.fullscreen_hidden = false;
            st.need_topmost = true;
        }
        st.spring_w.target = st.expanded_w;
        st.spring_h.target = st.expanded_h;
        st.spring_r.target = NOTCH_R_CARD;
        st.last_tick = Instant::now();
        let timer_op = native_plan_timer(st, 8);
        Some((st.hwnd, st.shadow_hwnd, was_fs_hidden, timer_op))
    });
    let Some((hwnd, shadow_hwnd, was_fs_hidden, timer_op)) = plan else {
        return;
    };
    unsafe {
        let _ = KillTimer(Some(hwnd), NATIVE_IDLE_DESTROY_TIMER_ID);
        if was_fs_hidden {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            if let Some(sh) = shadow_hwnd {
                let _ = ShowWindow(sh, SW_SHOWNOACTIVATE);
            }
        }
    }
    if let Some((h, ms)) = timer_op {
        native_apply_timer(h, ms);
    }
    native_render();
    logf!("NOTCH_EXPANDED mode=lazy");
    ensure_lazy_webview_and_show();
}

fn native_collapse() {
    let plan = NATIVE_HOST.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        if !st.expanded {
            return None;
        }
        st.expanded = false;
        let max_cw = native_collapsed_max_w(st.work);
        st.collapsed_w = st.renderer.measure_collapsed_width(&st.data, max_cw);
        native_apply_collapsed_targets(st);
        st.last_tick = Instant::now();
        let timer_op = native_plan_timer(st, 8);
        Some((st.hwnd, st.child_hwnd, st.idle_destroy_ms, timer_op))
    });
    let Some((hwnd, child_opt, idle_ms, timer_op)) = plan else {
        return;
    };
    if let Some(child) = child_opt {
        unsafe {
            let _ = ShowWindow(child, SW_HIDE);
        }
    }
    CONTROLLER.with(|c| {
        if let Some(ctrl) = c.borrow().as_ref() {
            let _ = unsafe { ctrl.SetIsVisible(false) };
        }
    });
    if let Some((h, ms)) = timer_op {
        native_apply_timer(h, ms);
    }
    unsafe {
        let _ = SetTimer(Some(hwnd), NATIVE_IDLE_DESTROY_TIMER_ID, idle_ms, None);
    }
    native_render();
    logf!("NOTCH_COLLAPSED");
    native_wake_poller();
}

fn dismiss_native_peek() {
    let timer_op = NATIVE_HOST.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        if !st.peeking {
            return None;
        }
        st.peeking = false;
        st.first_run_peek = false;
        st.peek_deadline = None;
        native_apply_collapsed_targets(st);
        st.last_tick = Instant::now();
        Some(native_plan_timer(st, 8))
    });
    let Some(op) = timer_op else { return };
    if let Some((h, ms)) = op {
        native_apply_timer(h, ms);
    }
    native_render();
    logf!("NOTCH_PEEK_DISMISSED reason=user");
}

fn handle_native_data_update() {
    let latest = NATIVE_SHARED_DATA
        .get()
        .and_then(|m| m.lock().ok().and_then(|mut g| g.take()));
    let Some(mut data) = latest else { return };
    let mut trigger_autoexpand = false;
    let mut notify_webview = false;
    let mut need_render = false;
    let mut timer_op: Option<(HWND, u32)> = None;
    let mut peek_logged = false;
    NATIVE_HOST.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else { return };
        let mut peek_opt = data.peek.take();
        if st.prefs.mute_peeks {
            peek_opt = None;
        }
        let incoming_offline = data.lamp == NativeLamp::Offline;
        let keep_first_run = incoming_offline && st.peeking && st.first_run_peek && !st.expanded;
        let body_changed = !data.same_body(&st.data);
        let clearing_peek = incoming_offline && !keep_first_run && st.peeking;

        if !body_changed && peek_opt.is_none() && !clearing_peek {
            return;
        }

        let prior_peek = if st.peeking && (!incoming_offline || keep_first_run) {
            st.data.peek.clone()
        } else {
            None
        };
        let new_collapsed_w = if body_changed {
            let max_cw = native_collapsed_max_w(st.work);
            st.renderer.measure_collapsed_width(&data, max_cw)
        } else {
            st.collapsed_w
        };
        st.data = data;
        st.data.peek = peek_opt.clone().or(prior_peek);
        if clearing_peek {
            st.peeking = false;
            st.first_run_peek = false;
            st.peek_deadline = None;
            st.data.peek = None;
        }
        st.collapsed_w = new_collapsed_w;
        if st.expanded {
            notify_webview = body_changed && st.child_hwnd.is_some() && !st.webview_initializing;
        } else {
            if let Some(pk) = peek_opt {
                let ttl_ms = pk.ttl_ms;
                let (pw, ph) = native_peek_size_clamped(st.work);
                st.data.peek = Some(pk);
                st.peeking = true;
                st.first_run_peek = false;
                st.peek_paused_rem_ms = ttl_ms;
                st.peek_deadline = if st.hovered {
                    None
                } else {
                    Some(Instant::now() + Duration::from_millis(ttl_ms))
                };
                st.spring_w.target = pw;
                st.spring_h.target = ph;
                st.spring_r.target = 22.0;
                peek_logged = true;
            } else if !st.peeking {
                native_apply_collapsed_targets(st);
            }
            st.last_tick = Instant::now();
            timer_op = native_plan_timer(st, 8);
            need_render = true;
        }
        if st.autoexpand_pending
            && !st.autoexpand_done
            && st.data.priority_session_id.is_some()
            && !st.data.quiet_archive_only
        {
            st.autoexpand_done = true;
            st.autoexpand_pending = false;
            trigger_autoexpand = true;
        }
    });
    if peek_logged {
        logf!("NOTCH_PEEK active=true source=native");
    }
    if let Some((h, ms)) = timer_op {
        native_apply_timer(h, ms);
    }
    if need_render {
        native_render();
    }
    if trigger_autoexpand {
        native_expand();
    }
    if notify_webview {
        BRIDGE_WEBVIEW.with(|w| {
            if let Some(wv) = w.borrow().as_ref() {
                post_web_message_json(wv, r#"{"type":"awr-daemon-updated"}"#);
            }
        });
    }
}

fn first_run_peek_copy(
    plugin_state: &str,
    opencode_found: bool,
    spool_found: bool,
) -> (&'static str, &'static str, u64) {
    if plugin_state == "connected" && !spool_found {
        (
            "OpenCode bridge connected",
            "Start a session · Click to open",
            6500,
        )
    } else if opencode_found && plugin_state != "connected" {
        ("Agent Work Receipt ready", "Click to install bridge", 6500)
    } else {
        ("Agent Work Receipt ready", "Click to open", 5500)
    }
}

fn show_first_run_peek() {
    let (plugin_state, opencode_found, spool_found, _) = cached_plugin_state();
    let (headline, detail, ttl_ms) = first_run_peek_copy(plugin_state, opencode_found, spool_found);
    let timer_op = NATIVE_HOST.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        if st.expanded || st.peeking || st.prefs.mute_peeks {
            return None;
        }
        let (pw, ph) = native_peek_size_clamped(st.work);
        st.data.peek = Some(NativePeekInfo {
            session_id: String::new(),
            lamp: NativeLamp::Quiet,
            headline: headline.to_string(),
            source: String::new(),
            label: detail.to_string(),
            evidence: String::new(),
            tone: NativeCheckTone::None,
            asserted: false,
            ttl_ms,
        });
        st.peeking = true;
        st.first_run_peek = true;
        st.peek_paused_rem_ms = ttl_ms;
        st.peek_deadline = if st.hovered {
            None
        } else {
            Some(Instant::now() + Duration::from_millis(ttl_ms))
        };
        st.spring_w.target = pw;
        st.spring_h.target = ph;
        st.spring_r.target = 22.0;
        st.last_tick = Instant::now();
        Some(native_plan_timer(st, 8))
    });
    let Some(op) = timer_op else { return };
    if let Some((h, ms)) = op {
        native_apply_timer(h, ms);
    }
    native_render();
    logf!("NOTCH_FIRST_RUN_PEEK active=true ttl_ms={ttl_ms}");
}

fn check_fullscreen_auto_hide() {
    if test_mode() {
        return;
    }
    let state = unsafe { SHQueryUserNotificationState() };
    let is_fs = matches!(
        state,
        Ok(QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE)
    );
    let action = NATIVE_HOST.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        if is_fs && !st.expanded && !st.fullscreen_hidden {
            st.fullscreen_hidden = true;
            Some((st.hwnd, st.shadow_hwnd, false))
        } else if (!is_fs || st.expanded) && st.fullscreen_hidden {
            st.fullscreen_hidden = false;
            st.need_topmost = true;
            Some((st.hwnd, st.shadow_hwnd, true))
        } else {
            None
        }
    });
    if let Some((hwnd, shadow_hwnd, show)) = action {
        unsafe {
            let cmd = if show { SW_SHOWNOACTIVATE } else { SW_HIDE };
            let _ = ShowWindow(hwnd, cmd);
            if let Some(sh) = shadow_hwnd {
                let _ = ShowWindow(sh, cmd);
            }
        }
        if show {
            native_render();
        }
    }
}

fn refresh_work_and_dims(hwnd: HWND, new_dpi: u32, log_tag: &str) {
    let clamped_dpi = new_dpi.max(96);
    NOTCH_DPI.store(clamped_dpi, std::sync::atomic::Ordering::SeqCst);
    let work = notch_work_rect(hwnd);
    let mut expanded_now = false;
    let timer_op = NATIVE_HOST.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        st.renderer.set_dpi(clamped_dpi);
        st.work = work;
        let (ew, eh) = clamp_viewport_dims(st.expanded_w, st.expanded_h, work, clamped_dpi);
        st.expanded_w = ew;
        st.expanded_h = eh;
        expanded_now = st.expanded;
        let max_cw = native_collapsed_max_w(work);
        st.collapsed_w = st.renderer.measure_collapsed_width(&st.data, max_cw);
        if st.expanded {
            st.spring_w.target = st.expanded_w;
            st.spring_h.target = st.expanded_h;
        } else if st.peeking {
            let (pw, ph) = native_peek_size_clamped(work);
            st.spring_w.target = pw;
            st.spring_h.target = ph;
        } else {
            native_apply_collapsed_targets(st);
        }
        st.need_topmost = true;
        st.last_tick = Instant::now();
        native_plan_timer(st, 8)
    });
    if expanded_now {
        BRIDGE_WEBVIEW.with(|w| {
            if let Some(wv) = w.borrow().as_ref() {
                let (lim_w, lim_h) = native_work_limits_log(work, clamped_dpi);
                let vp_msg = serde_json::json!({
                    "type": "awr-viewport",
                    "maxh": NOTCH_H_MAX.min(lim_h),
                    "maxw": (DEFAULT_NOTCH_W as f64).min(lim_w)
                })
                .to_string();
                post_web_message_json(wv, &vp_msg);
            }
        });
    }
    if let Some((h, ms)) = timer_op {
        native_apply_timer(h, ms);
    }
    native_render();
    logf!("{log_tag} dpi={clamped_dpi}");
}

extern "system" fn shadow_window_proc(
    hwnd: HWND,
    msg: u32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if msg == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) }
}

extern "system" fn native_window_proc(
    hwnd: HWND,
    msg: u32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    unsafe {
        if msg == notch_activate_msg() {
            let _ = PostMessageW(Some(hwnd), WM_APP_ACTIVATE_EXPAND, WPARAM(0), LPARAM(0));
            let _ = SetForegroundWindow(hwnd);
            return LRESULT(notch_build_version() as isize);
        }
        match msg {
            WM_APP_IPC_REPLY => {
                drain_ipc_replies();
                LRESULT(0)
            }
            WM_APP_NATIVE_DATA => {
                handle_native_data_update();
                LRESULT(0)
            }
            WM_APP_ACTIVATE_EXPAND => {
                native_expand();
                let _ = SetForegroundWindow(hwnd);
                LRESULT(0)
            }
            WM_APP_SHELL_STATE => {
                push_shell_state_to_webview();
                LRESULT(0)
            }
            WM_TIMER => match w_param.0 {
                NATIVE_SPRING_TIMER_ID => {
                    native_step_timer();
                    LRESULT(0)
                }
                NATIVE_IDLE_DESTROY_TIMER_ID => {
                    let _ = KillTimer(Some(hwnd), NATIVE_IDLE_DESTROY_TIMER_ID);
                    let is_collapsed = NATIVE_HOST
                        .with(|c| c.borrow().as_ref().map(|st| !st.expanded).unwrap_or(false));
                    if is_collapsed {
                        destroy_lazy_webview();
                    }
                    LRESULT(0)
                }
                NATIVE_AUTOEXPAND_TIMER_ID => {
                    let _ = KillTimer(Some(hwnd), NATIVE_AUTOEXPAND_TIMER_ID);
                    let do_exp = NATIVE_HOST.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            if !st.autoexpand_done {
                                st.autoexpand_done = true;
                                st.autoexpand_pending = false;
                                return true;
                            }
                        }
                        false
                    });
                    if do_exp {
                        native_expand();
                    }
                    LRESULT(0)
                }
                NATIVE_FIRST_RUN_TIMER_ID => {
                    let _ = KillTimer(Some(hwnd), NATIVE_FIRST_RUN_TIMER_ID);
                    show_first_run_peek();
                    LRESULT(0)
                }
                NATIVE_FULLSCREEN_TIMER_ID => {
                    check_fullscreen_auto_hide();
                    LRESULT(0)
                }
                _ => DefWindowProcW(hwnd, msg, w_param, l_param),
            },
            WM_MOUSEACTIVATE => {
                let expanded = NATIVE_HOST.with(|cell| {
                    cell.borrow()
                        .as_ref()
                        .map(|st| st.expanded)
                        .unwrap_or(false)
                });
                if expanded {
                    DefWindowProcW(hwnd, msg, w_param, l_param)
                } else {
                    LRESULT(MA_NOACTIVATE as isize)
                }
            }
            WM_NCHITTEST => LRESULT(HTCLIENT as isize),
            WM_SETCURSOR => {
                if (l_param.0 & 0xFFFF) as u16 == HTCLIENT as u16 {
                    let expanded = NATIVE_HOST.with(|cell| {
                        cell.borrow()
                            .as_ref()
                            .map(|st| st.expanded)
                            .unwrap_or(false)
                    });
                    if !expanded {
                        if let Ok(cur) = LoadCursorW(None, IDC_HAND) {
                            let _ = SetCursor(Some(cur));
                            return LRESULT(1);
                        }
                    }
                }
                DefWindowProcW(hwnd, msg, w_param, l_param)
            }
            WM_MOUSEMOVE => {
                let mut need_track = false;
                let mut timer_op = None;
                let mut changed = false;
                NATIVE_HOST.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        if !st.mouse_tracked {
                            st.mouse_tracked = true;
                            need_track = true;
                        }
                        if !st.hovered {
                            st.hovered = true;
                            changed = true;
                            if st.peeking {
                                if let Some(dl) = st.peek_deadline.take() {
                                    let now = Instant::now();
                                    st.peek_paused_rem_ms = if dl > now {
                                        (dl - now).as_millis().max(1400) as u64
                                    } else {
                                        1400
                                    };
                                }
                            }
                            native_apply_collapsed_targets(st);
                            st.last_tick = Instant::now();
                            timer_op = native_plan_timer(st, 8);
                        }
                    }
                });
                if need_track {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    if TrackMouseEvent(&mut tme).is_err() {
                        NATIVE_HOST.with(|cell| {
                            if let Some(st) = cell.borrow_mut().as_mut() {
                                st.mouse_tracked = false;
                            }
                        });
                    }
                }
                if let Some((h, ms)) = timer_op {
                    native_apply_timer(h, ms);
                }
                if changed {
                    native_render();
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                let mut changed = false;
                let mut timer_op = None;
                NATIVE_HOST.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        st.mouse_tracked = false;
                        if st.hovered {
                            st.hovered = false;
                            changed = true;
                            if st.peeking && st.peek_deadline.is_none() {
                                let rem = st.peek_paused_rem_ms.max(1400);
                                st.peek_deadline =
                                    Some(Instant::now() + Duration::from_millis(rem));
                            }
                            native_apply_collapsed_targets(st);
                            st.last_tick = Instant::now();
                            timer_op = native_plan_timer(st, 8);
                        }
                    }
                });
                if let Some((h, ms)) = timer_op {
                    native_apply_timer(h, ms);
                }
                if changed {
                    native_render();
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let x = (l_param.0 & 0xFFFF) as i16 as i32;
                let y = ((l_param.0 >> 16) & 0xFFFF) as i16 as i32;
                let capture = NATIVE_HOST.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        if !st.expanded && contains_pt(st.card_bounds_px, x, y) {
                            st.lbutton_down = true;
                            return true;
                        }
                    }
                    false
                });
                if capture {
                    let _ = SetCapture(hwnd);
                }
                LRESULT(0)
            }
            WM_RBUTTONDOWN => {
                let x = (l_param.0 & 0xFFFF) as i16 as i32;
                let y = ((l_param.0 >> 16) & 0xFFFF) as i16 as i32;
                let capture = NATIVE_HOST.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        if contains_pt(st.card_bounds_px, x, y) {
                            st.rbutton_down = true;
                            return true;
                        }
                    }
                    false
                });
                if capture {
                    let _ = SetCapture(hwnd);
                }
                LRESULT(0)
            }
            WM_CAPTURECHANGED => {
                NATIVE_HOST.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        st.lbutton_down = false;
                        st.rbutton_down = false;
                    }
                });
                LRESULT(0)
            }
            WM_RBUTTONUP => {
                let x = (l_param.0 & 0xFFFF) as i16 as i32;
                let y = ((l_param.0 >> 16) & 0xFFFF) as i16 as i32;
                let (was_down, inside, keep_capture) = NATIVE_HOST.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        let down = st.rbutton_down;
                        st.rbutton_down = false;
                        return (down, contains_pt(st.card_bounds_px, x, y), st.lbutton_down);
                    }
                    (false, false, false)
                });
                if was_down && !keep_capture {
                    let _ = ReleaseCapture();
                }
                if was_down && inside {
                    show_native_context_menu(hwnd);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let x = (l_param.0 & 0xFFFF) as i16 as i32;
                let y = ((l_param.0 >> 16) & 0xFFFF) as i16 as i32;
                let (was_down, keep_capture, action) = NATIVE_HOST.with(|cell| {
                    let mut b = cell.borrow_mut();
                    let Some(st) = b.as_mut() else {
                        return (false, false, 0u8);
                    };
                    let down = st.lbutton_down;
                    st.lbutton_down = false;
                    let inside = contains_pt(st.card_bounds_px, x, y);
                    let act = if down && inside {
                        if st.peeking {
                            let right = st.card_bounds_px.right;
                            let top = st.card_bounds_px.top;
                            if x >= right - notch_phys_f(34.0) && y <= top + notch_phys_f(34.0) {
                                1u8
                            } else if !st.expanded {
                                2u8
                            } else {
                                0u8
                            }
                        } else if !st.expanded {
                            2u8
                        } else {
                            0u8
                        }
                    } else {
                        0u8
                    };
                    (down, st.rbutton_down, act)
                });
                if was_down && !keep_capture {
                    let _ = ReleaseCapture();
                }
                if action == 1 {
                    dismiss_native_peek();
                } else if action == 2 {
                    native_expand();
                }
                LRESULT(0)
            }
            WM_ACTIVATE => {
                let state = (w_param.0 & 0xFFFF) as u32;
                if state == WA_INACTIVE {
                    let other_hwnd = HWND(l_param.0 as *mut c_void);
                    let keep = NATIVE_HOST.with(|cell| {
                        let b = cell.borrow();
                        let Some(st) = b.as_ref() else { return true };
                        if !st.expanded || st.webview_initializing {
                            return true;
                        }
                        if other_hwnd == st.hwnd
                            || st.child_hwnd == Some(other_hwnd)
                            || st.shadow_hwnd == Some(other_hwnd)
                        {
                            return true;
                        }
                        false
                    });
                    if !keep {
                        native_collapse();
                    }
                }
                DefWindowProcW(hwnd, msg, w_param, l_param)
            }
            WM_DPICHANGED => {
                // Single resize directly to centered rcWork bounds at the new DPI (no double SetWindowPos).
                let new_dpi = ((w_param.0 & 0xFFFF) as u32).max(96);
                refresh_work_and_dims(hwnd, new_dpi, "NOTCH_DPI_CHANGED");
                LRESULT(0)
            }
            WM_DISPLAYCHANGE => {
                let new_dpi = GetDpiForWindow(hwnd).max(96);
                refresh_work_and_dims(hwnd, new_dpi, "NOTCH_DISPLAY_CHANGED");
                LRESULT(0)
            }
            WM_SETTINGCHANGE => {
                let prev_reduced = REDUCED_MOTION.load(std::sync::atomic::Ordering::SeqCst);
                let new_reduced = query_reduced_motion();
                REDUCED_MOTION.store(new_reduced, std::sync::atomic::Ordering::SeqCst);
                let is_workarea = w_param.0 == SPI_SETWORKAREA.0 as usize;
                if is_workarea {
                    let new_dpi = GetDpiForWindow(hwnd).max(96);
                    refresh_work_and_dims(hwnd, new_dpi, "NOTCH_WORKAREA_CHANGED");
                } else if new_reduced != prev_reduced {
                    let timer_op = NATIVE_HOST.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            st.last_tick = Instant::now();
                            return native_plan_timer(st, if new_reduced { 0 } else { 33 });
                        }
                        None
                    });
                    if let Some((h, ms)) = timer_op {
                        native_apply_timer(h, ms);
                    }
                    native_render();
                }
                LRESULT(0)
            }
            WM_POWERBROADCAST => {
                if w_param.0 == PBT_APMRESUMEAUTOMATIC as usize
                    || w_param.0 == PBT_APMRESUMESUSPEND as usize
                {
                    REDUCED_MOTION
                        .store(query_reduced_motion(), std::sync::atomic::Ordering::SeqCst);
                    let new_dpi = GetDpiForWindow(hwnd).max(96);
                    refresh_work_and_dims(hwnd, new_dpi, "NOTCH_POWER_RESUME");
                    native_wake_poller();
                }
                DefWindowProcW(hwnd, msg, w_param, l_param)
            }
            WM_WTSSESSION_CHANGE => {
                if w_param.0 == WTS_SESSION_UNLOCK as usize {
                    let new_dpi = GetDpiForWindow(hwnd).max(96);
                    refresh_work_and_dims(hwnd, new_dpi, "NOTCH_SESSION_UNLOCK");
                    native_wake_poller();
                }
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_SIZE => LRESULT(0),
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                let _ = KillTimer(Some(hwnd), NATIVE_SPRING_TIMER_ID);
                let _ = KillTimer(Some(hwnd), NATIVE_IDLE_DESTROY_TIMER_ID);
                let _ = KillTimer(Some(hwnd), NATIVE_AUTOEXPAND_TIMER_ID);
                let _ = KillTimer(Some(hwnd), NATIVE_FIRST_RUN_TIMER_ID);
                let _ = KillTimer(Some(hwnd), NATIVE_FULLSCREEN_TIMER_ID);
                let _ = WTSUnRegisterSessionNotification(hwnd);
                let shadow_opt = NATIVE_HOST.with(|cell| {
                    cell.borrow_mut()
                        .as_mut()
                        .and_then(|st| st.shadow_hwnd.take())
                });
                if let Some(sh) = shadow_opt {
                    if IsWindow(Some(sh)).as_bool() {
                        let _ = DestroyWindow(sh);
                    }
                }
                NATIVE_STOP.store(true, std::sync::atomic::Ordering::SeqCst);
                native_wake_poller();
                destroy_lazy_webview();
                if !SUPPRESS_QUIT_ON_DESTROY.swap(false, std::sync::atomic::Ordering::SeqCst) {
                    PostQuitMessage(0);
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, w_param, l_param),
        }
    }
}

fn native_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn native_sort_sessions(sessions: &[serde_json::Value]) -> Vec<serde_json::Value> {
    let mut sorted = sessions.to_vec();
    sorted.sort_by(|a, b| {
        let wa = matches!(
            a.get("lifecycle").and_then(|v| v.as_str()),
            Some("waiting_reported") | Some("waiting")
        );
        let wb = matches!(
            b.get("lifecycle").and_then(|v| v.as_str()),
            Some("waiting_reported") | Some("waiting")
        );
        if wa != wb {
            return if wa {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Greater
            };
        }
        let ta = a
            .get("last_observed_at")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let tb = b
            .get("last_observed_at")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if wa {
            ta.cmp(tb)
        } else {
            tb.cmp(ta)
        }
    });
    sorted
}

#[allow(dead_code)]
struct NativeCheckEv {
    label: String,
    runner: String,
    counts: String,
    fresh: Option<String>,
    tone: NativeCheckTone,
    stale: bool,
    asserted: bool,
    is_fail: bool,
}

fn native_check_evidence(r: &serde_json::Value) -> Option<NativeCheckEv> {
    let c = r.get("checks")?.as_array()?.first()?;
    let status = c.get("status").and_then(|v| v.as_str()).unwrap_or("");
    let ekey = if status.contains("fail") {
        "fail"
    } else if status.contains("pass") {
        "pass"
    } else {
        "unclear"
    };
    let asserted = c.get("asserted").and_then(|v| v.as_bool()).unwrap_or(false);
    let label = if asserted {
        match ekey {
            "pass" => "Agent-claimed pass".to_string(),
            "fail" => "Agent-claimed failure".to_string(),
            _ => "Agent-claimed result".to_string(),
        }
    } else {
        c.get("status_label")
            .and_then(|v| v.as_str())
            .map(clean_inline)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if status.is_empty() {
                    "Unclear".to_string()
                } else {
                    clean_inline(status)
                }
            })
    };
    let runner_raw = c
        .get("runner")
        .and_then(|v| v.as_str())
        .map(clean_inline)
        .unwrap_or_default();
    let runner = if runner_raw.is_empty() || runner_raw == "agent-asserted" {
        String::new()
    } else {
        runner_raw
    };
    let mut bits: Vec<String> = Vec::new();
    if let Some(f) = c.get("failed").and_then(|v| v.as_i64()) {
        if f > 0 {
            bits.push(format!("{f} fail"));
        }
    }
    if let Some(p) = c.get("passed").and_then(|v| v.as_i64()) {
        if p > 0 {
            bits.push(format!("{p} pass"));
        }
    }
    if let Some(s) = c.get("skipped").and_then(|v| v.as_i64()) {
        if s > 0 {
            bits.push(format!("{s} skip"));
        }
    }
    let freshness = c.get("freshness").and_then(|v| v.as_str()).unwrap_or("");
    let stale = freshness == "stale";
    let fresh = if stale {
        Some("stale".to_string())
    } else if freshness == "unknown" {
        Some("unknown".to_string())
    } else {
        None
    };
    let tone = match ekey {
        "fail" => NativeCheckTone::Fail,
        "pass" => NativeCheckTone::Pass,
        _ => NativeCheckTone::Unclear,
    };
    Some(NativeCheckEv {
        label,
        runner,
        counts: bits.join(" · "),
        fresh,
        tone,
        stale,
        asserted,
        is_fail: ekey == "fail",
    })
}

#[allow(dead_code)]
fn native_evidence_text(ev: &NativeCheckEv) -> String {
    let mut t = ev.label.clone();
    if !ev.runner.is_empty() {
        t.push_str(&format!(" · {}", ev.runner));
    }
    if !ev.counts.is_empty() {
        t.push_str(&format!(" · {}", ev.counts));
    }
    if let Some(f) = &ev.fresh {
        t.push_str(&format!(" · {f}"));
    }
    t
}

fn native_peek_evidence(ev: &NativeCheckEv) -> String {
    let mut t = ev.label.clone();
    if !ev.counts.is_empty() {
        t.push_str(&format!(" · {}", ev.counts));
    }
    t
}

fn native_is_live(s: &serde_json::Value, now_ms: i64) -> bool {
    let obs = s.get("last_observed_at").and_then(|v| v.as_str());
    let Some(t) = obs.and_then(parse_iso_utc_ms) else {
        return true;
    };
    let age = now_ms - t;
    let lc = s.get("lifecycle").and_then(|v| v.as_str()).unwrap_or("");
    if matches!(
        lc,
        "waiting_reported" | "waiting" | "active" | "running" | "started" | "updating"
    ) {
        age <= 1_800_000
    } else {
        age <= 45_000
    }
}

fn offline_fallback_snapshot(prev: Option<&NativeNotchData>) -> NativeNotchData {
    if let Some(p) = prev {
        if p.lamp == NativeLamp::Waiting {
            let mut kept = p.clone();
            if !kept.status_word.contains("Offline") {
                kept.status_word.push_str(" · Offline");
            }
            kept.pulse = false;
            kept.peek = None;
            return kept;
        }
    }
    NativeNotchData {
        lamp: NativeLamp::Offline,
        pulse: false,
        status_word: "Daemon unreachable".to_string(),
        ..Default::default()
    }
}

fn build_native_snapshot(
    sessions: &[serde_json::Value],
    receipt: Option<&serde_json::Value>,
    prev_states: &mut HashMap<String, String>,
    booted: &mut bool,
) -> NativeNotchData {
    let now_ms = native_now_ms();
    let sorted = native_sort_sessions(sessions);

    let mut live_list: Vec<serde_json::Value> = Vec::new();
    let mut arch_count = 0usize;
    for s in &sorted {
        if native_is_live(s, now_ms) {
            live_list.push(s.clone());
        } else {
            arch_count += 1;
        }
    }

    let priority_id: Option<String> = live_list
        .first()
        .and_then(|s| s.get("session_id"))
        .and_then(|v| v.as_str())
        .map(|x| x.to_string());
    let applied_receipt: Option<&serde_json::Value> = receipt.filter(|r| {
        priority_id
            .as_ref()
            .map(|pid| r.get("session_id").and_then(|v| v.as_str()) == Some(pid.as_str()))
            .unwrap_or(false)
    });

    let mut peek_alert: Option<NativePeekInfo> = None;
    let mut current_states: HashMap<String, String> = HashMap::new();
    for s in &live_list {
        let sid = s
            .get("session_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if sid.is_empty() {
            continue;
        }
        let lc = s
            .get("lifecycle")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let is_priority = priority_id.as_deref() == Some(sid.as_str());
        let ev = if is_priority {
            applied_receipt.and_then(native_check_evidence)
        } else {
            None
        };
        let top_check = if is_priority {
            applied_receipt
                .and_then(|r| {
                    r.get("checks")
                        .and_then(|v| v.as_array())
                        .and_then(|a| a.first())
                })
                .map(|c| {
                    format!(
                        "{}:{}",
                        c.get("status").and_then(|v| v.as_str()).unwrap_or(""),
                        c.get("check_id").and_then(|v| v.as_str()).unwrap_or("")
                    )
                })
                .unwrap_or_default()
        } else {
            String::new()
        };
        let key = format!("{lc}|{top_check}");
        let prev = prev_states.get(&sid).cloned();
        current_states.insert(sid.clone(), key.clone());
        if *booted && peek_alert.is_none() {
            let prev_key = prev.as_deref().unwrap_or("");
            if prev_key != key {
                let is_wait = lc == "waiting_reported" || lc == "waiting";
                let is_done = lc == "finished_reported" || lc == "finished";
                let was_fail = prev_key.contains("fail");
                let is_fail_now = ev.as_ref().map(|e| e.is_fail).unwrap_or(false);
                let src = format_adapter_short(s.get("source_adapter_id").and_then(|v| v.as_str()));
                let title = s
                    .get("title")
                    .and_then(|v| v.as_str())
                    .map(clean_inline)
                    .unwrap_or_default();
                let label_s = if title.is_empty() {
                    sid.chars().take(8).collect()
                } else {
                    title
                };
                if is_wait {
                    let wait_kind = s.get("waiting_kind").and_then(|v| v.as_str()).unwrap_or("");
                    let headline = if wait_kind == "form" || wait_kind == "question" {
                        "Input required"
                    } else {
                        "Needs approval"
                    };
                    peek_alert = Some(NativePeekInfo {
                        session_id: sid.clone(),
                        lamp: NativeLamp::Waiting,
                        headline: headline.to_string(),
                        source: src,
                        label: label_s,
                        evidence: ev
                            .as_ref()
                            .map(native_peek_evidence)
                            .unwrap_or_else(|| "No check observed".to_string()),
                        tone: ev
                            .as_ref()
                            .map(|e| e.tone)
                            .unwrap_or(NativeCheckTone::Unclear),
                        asserted: ev.as_ref().map(|e| e.asserted).unwrap_or(false),
                        ttl_ms: 5400,
                    });
                } else if is_fail_now && !was_fail {
                    let e = ev.as_ref().unwrap();
                    let evidence = format!(
                        "{}{}",
                        if e.runner.is_empty() {
                            String::new()
                        } else {
                            format!("{} · ", e.runner)
                        },
                        if e.counts.is_empty() {
                            "Observed failure".to_string()
                        } else {
                            e.counts.clone()
                        }
                    );
                    peek_alert = Some(NativePeekInfo {
                        session_id: sid.clone(),
                        lamp: NativeLamp::Fail,
                        headline: "Observed failure".to_string(),
                        source: src,
                        label: label_s,
                        evidence,
                        tone: NativeCheckTone::Fail,
                        asserted: e.asserted,
                        ttl_ms: 5600,
                    });
                } else if is_done && prev.is_some() && !prev_key.contains("finished") {
                    peek_alert = Some(NativePeekInfo {
                        session_id: sid.clone(),
                        lamp: NativeLamp::Done,
                        headline: "Finished".to_string(),
                        source: src,
                        label: label_s,
                        evidence: ev
                            .as_ref()
                            .map(native_peek_evidence)
                            .unwrap_or_else(|| "Open receipt".to_string()),
                        tone: ev
                            .as_ref()
                            .map(|e| e.tone)
                            .unwrap_or(NativeCheckTone::Unclear),
                        asserted: ev.as_ref().map(|e| e.asserted).unwrap_or(false),
                        ttl_ms: 4200,
                    });
                }
            }
        }
    }
    *prev_states = current_states;
    *booted = true;

    if sorted.is_empty() {
        return NativeNotchData {
            lamp: NativeLamp::Quiet,
            pulse: false,
            status_word: "No sessions yet".to_string(),
            ..Default::default()
        };
    }

    if live_list.is_empty() && arch_count > 0 {
        return NativeNotchData {
            lamp: NativeLamp::Quiet,
            pulse: false,
            status_word: "Quiet".to_string(),
            archived_count: arch_count,
            quiet_archive_only: true,
            priority_session_id: sorted[0]
                .get("session_id")
                .and_then(|v| v.as_str())
                .map(|x| x.to_string()),
            ..Default::default()
        };
    }

    let p = &live_list[0];
    let sid = p
        .get("session_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let lc = p
        .get("lifecycle")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown")
        .to_string();
    let waiting_kind = p
        .get("waiting_kind")
        .and_then(|v| v.as_str())
        .or_else(|| applied_receipt.and_then(|r| r.get("waiting_kind").and_then(|v| v.as_str())))
        .unwrap_or("");
    let sub_state = p
        .get("sub_state")
        .and_then(|v| v.as_str())
        .or_else(|| applied_receipt.and_then(|r| r.get("sub_state").and_then(|v| v.as_str())))
        .unwrap_or("");
    let raw_model = p
        .get("model_label")
        .and_then(|v| v.as_str())
        .or_else(|| applied_receipt.and_then(|r| r.get("model_label").and_then(|v| v.as_str())))
        .unwrap_or("");
    let model_label = raw_model
        .rsplit('/')
        .next()
        .unwrap_or(raw_model)
        .trim()
        .to_string();
    let stalled_mins: u64 = p
        .get("last_observed_at")
        .and_then(|v| v.as_str())
        .and_then(parse_iso_utc_ms)
        .map(|obs_ms| {
            let age = (now_ms - obs_ms).max(0) as u64;
            if age >= 60_000 {
                age / 60_000
            } else {
                0
            }
        })
        .unwrap_or(0);

    let is_stalled_active = matches!(lc.as_str(), "active" | "running" | "started" | "updating")
        && sub_state.is_empty()
        && stalled_mins >= 2;
    let status_word = match lc.as_str() {
        "waiting_reported" | "waiting" => {
            if waiting_kind == "form" || waiting_kind == "question" {
                "Input required".to_string()
            } else {
                "Needs approval".to_string()
            }
        }
        "active" | "running" | "started" | "updating" => match sub_state {
            "retrying" => "Retrying".to_string(),
            "compacting" => "Compacting".to_string(),
            _ if is_stalled_active => "Quiet".to_string(),
            _ => p
                .get("current_action_label")
                .and_then(|v| v.as_str())
                .map(clean_inline)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Working".to_string()),
        },
        "finished_reported" | "finished" => match sub_state {
            "failed" => "Failed".to_string(),
            "interrupted" => "Stopped".to_string(),
            _ => "Finished".to_string(),
        },
        "quiet" | "idle" => "Ready".to_string(),
        _ => "Unknown".to_string(),
    };
    let (lamp, pulse) = match lc.as_str() {
        "waiting_reported" | "waiting" => (NativeLamp::Waiting, true),
        "active" | "running" | "started" | "updating" => match sub_state {
            "retrying" => (NativeLamp::Waiting, true),
            "compacting" => (NativeLamp::Loading, false),
            _ if is_stalled_active => (NativeLamp::Quiet, false),
            _ => (NativeLamp::Live, false),
        },
        "finished_reported" | "finished" => match sub_state {
            "failed" => (NativeLamp::Fail, false),
            "interrupted" => (NativeLamp::Quiet, false),
            _ => (NativeLamp::Done, false),
        },
        "quiet" | "idle" => (NativeLamp::Quiet, false),
        _ => (NativeLamp::Quiet, false),
    };
    let is_active_like = matches!(lc.as_str(), "active" | "running" | "started" | "updating");

    let repo_title = p
        .get("title")
        .and_then(|v| v.as_str())
        .map(clean_inline)
        .unwrap_or_default();
    let adapter_label = format_adapter_short(p.get("source_adapter_id").and_then(|v| v.as_str()));

    let mut git_branch = p
        .get("git_branch")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let mut diff_added = p.get("diff_added").and_then(|v| v.as_i64()).unwrap_or(0);
    let mut diff_deleted = p.get("diff_deleted").and_then(|v| v.as_i64()).unwrap_or(0);
    let mut has_diff = !is_active_like && (diff_added > 0 || diff_deleted > 0);
    let diff_files = p.get("diff_files").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let mut active_file = String::new();
    let mut check_text = String::new();
    let mut check_tone = NativeCheckTone::None;
    let mut check_stale = false;
    let mut check_asserted = false;
    let mut files_count = diff_files;

    if let Some(r) = applied_receipt {
        if let Some(b) = r.get("git_branch").and_then(|v| v.as_str()) {
            git_branch = b.to_string();
        }
        if let Some(ds) = r.get("diff_stat") {
            let da = ds.get("added").and_then(|v| v.as_i64()).unwrap_or(0);
            let dd = ds.get("deleted").and_then(|v| v.as_i64()).unwrap_or(0);
            let fc = ds
                .get("files_changed")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            if da > 0 || dd > 0 || fc > 0 {
                diff_added = da;
                diff_deleted = dd;
                has_diff = !is_active_like && (da > 0 || dd > 0);
                files_count = files_count.max(fc);
            }
        }
        if let Some(paths) = r.get("changed_paths").and_then(|v| v.as_array()) {
            if files_count == 0 {
                files_count = paths.len();
            }
            if let Some(last) = paths.last().and_then(|v| v.as_str()) {
                active_file = last.rsplit(['/', '\\']).next().unwrap_or(last).to_string();
            }
        }
        if let Some(ev) = native_check_evidence(r) {
            check_tone = ev.tone;
            check_stale = ev.stale;
            check_asserted = ev.asserted;
            let show_check = !is_active_like || ev.is_fail;
            if show_check {
                check_text = if ev.stale {
                    "Stale".to_string()
                } else {
                    ev.label.clone()
                };
            }
        } else if !is_active_like && lamp == NativeLamp::Done {
            check_text = "No check observed".to_string();
            check_tone = NativeCheckTone::None;
        }
    } else if !is_active_like && lamp == NativeLamp::Done {
        check_text = "No check observed".to_string();
        check_tone = NativeCheckTone::None;
    }

    let lifecycle_active_like = matches!(
        lc.as_str(),
        "active" | "running" | "started" | "updating" | "waiting_reported" | "waiting"
    );
    if !lifecycle_active_like {
        active_file = String::new();
    }

    let summary_detail = p
        .get("current_action_detail")
        .and_then(|v| v.as_str())
        .map(clean_inline)
        .filter(|s| !s.is_empty());
    let wait_detail = p
        .get("waiting_detail")
        .and_then(|v| v.as_str())
        .map(clean_inline)
        .filter(|s| !s.is_empty());
    let fail_detail = applied_receipt
        .and_then(|r| r.get("failure_summary"))
        .and_then(|v| v.as_str())
        .map(clean_inline)
        .filter(|s| !s.is_empty());

    let action_target = if lamp == NativeLamp::Waiting {
        wait_detail.or(summary_detail).unwrap_or_default()
    } else if is_active_like {
        if sub_state == "compacting" {
            "context".to_string()
        } else if is_stalled_active {
            String::new()
        } else {
            summary_detail.unwrap_or_default()
        }
    } else if lamp == NativeLamp::Fail {
        fail_detail.unwrap_or_else(|| {
            if files_count > 0 {
                format!("{files_count} files")
            } else {
                String::new()
            }
        })
    } else if files_count > 0 {
        if files_count == 1 {
            "1 file".to_string()
        } else {
            format!("{files_count} files")
        }
    } else {
        String::new()
    };

    let todo_progress = match (
        p.get("todo_done").and_then(|v| v.as_u64()),
        p.get("todo_total").and_then(|v| v.as_u64()),
    ) {
        (Some(d), Some(t)) if t > 0 => format!("{d}/{t}"),
        _ => String::new(),
    };

    let turn_start_ms = p
        .get("turn_started_at")
        .or_else(|| p.get("started_at"))
        .and_then(|v| v.as_str())
        .and_then(parse_iso_utc_ms);
    let finished_ms = p
        .get("finished_at")
        .or_else(|| p.get("last_observed_at"))
        .and_then(|v| v.as_str())
        .and_then(parse_iso_utc_ms);

    let elapsed_text = if is_active_like && sub_state.is_empty() && stalled_mins >= 1 {
        format!("quiet {}m", stalled_mins)
    } else if is_active_like || lamp == NativeLamp::Waiting {
        if let Some(st_ms) = turn_start_ms {
            let secs = ((now_ms - st_ms).max(0) / 1000) as u64;
            if secs >= 1 {
                if secs >= 3600 {
                    format!("{}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60)
                } else {
                    format!("{}:{:02}", secs / 60, secs % 60)
                }
            } else {
                String::new()
            }
        } else {
            String::new()
        }
    } else if let (Some(st_ms), Some(en_ms)) = (turn_start_ms, finished_ms) {
        let secs = ((en_ms - st_ms).max(0) / 1000) as u64;
        if secs >= 60 {
            format!("{}m {:02}s", secs / 60, secs % 60)
        } else if secs >= 1 {
            format!("{secs}s")
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    let other_waiting_count = live_list
        .iter()
        .skip(1)
        .filter(|s| {
            matches!(
                s.get("lifecycle").and_then(|v| v.as_str()).unwrap_or(""),
                "waiting" | "waiting_reported"
            )
        })
        .count();
    let extra_live = live_list.len().saturating_sub(1);
    let show_folder = extra_live > 0;
    let folder_name = if show_folder {
        repo_title.clone()
    } else {
        String::new()
    };

    NativeNotchData {
        lamp,
        pulse,
        status_word,
        repo_title: repo_title.clone(),
        adapter_label,
        git_branch,
        diff_added,
        diff_deleted,
        has_diff,
        check_text,
        check_tone,
        check_stale,
        check_asserted,
        active_file,
        extra_live,
        archived_count: arch_count,
        quiet_archive_only: false,
        priority_session_id: Some(sid),
        priority_title: repo_title,
        priority_lifecycle: lc,
        model_label,
        action_target,
        todo_progress,
        elapsed_text,
        show_folder,
        folder_name,
        other_waiting_count,
        peek: peek_alert,
    }
}

fn spawn_native_poll_thread(pipe_name: String, hwnd: HWND) {
    let wake = NATIVE_POLL_WAKE
        .get_or_init(|| Arc::new((Mutex::new(false), Condvar::new())))
        .clone();
    let shared = NATIVE_SHARED_DATA.get_or_init(|| Mutex::new(None));
    let hwnd_raw = hwnd.0 as isize;

    std::thread::spawn(move || {
        let full = pipe_full_path(&pipe_name);
        let bare_pipe = pipe_name.trim_start_matches(r"\\.\pipe\");
        let ev_name = format!(r"Local\AwrDaemonUpdate_{}", fnv1a32_hex(bare_pipe));
        let ev_wide: Vec<u16> = ev_name.encode_utf16().chain(std::iter::once(0)).collect();
        let daemon_ev = unsafe { CreateEventW(None, false, false, PCWSTR(ev_wide.as_ptr())) }.ok();
        let local_ev = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }.ok();
        if let Some(h) = local_ev {
            NATIVE_WAKE_EVENT.store(h.0 as isize, std::sync::atomic::Ordering::SeqCst);
        }
        let wait_handles: Vec<HANDLE> = [daemon_ev, local_ev].into_iter().flatten().collect();
        let wait_poll = |ms: u64| {
            if !wait_handles.is_empty() {
                unsafe {
                    let _ = WaitForMultipleObjects(
                        &wait_handles,
                        false,
                        ms.min(u32::MAX as u64) as u32,
                    );
                }
            } else {
                let (lock, cv) = &*wake;
                if let Ok(g) = lock.lock() {
                    let (mut g2, _) = cv.wait_timeout(g, Duration::from_millis(ms)).unwrap();
                    *g2 = false;
                }
            }
        };

        let mut conn: Option<PipeConn> = None;
        let mut seq: u64 = 0;
        let mut offline_streak: u64 = 0;
        let mut prev_states: HashMap<String, String> = HashMap::new();
        let mut booted = false;
        let mut last_snapshot: Option<NativeNotchData> = None;
        let mut last_receipt: Option<(String, serde_json::Value)> = None;

        while !NATIVE_STOP.load(std::sync::atomic::Ordering::SeqCst) {
            if conn.is_none() {
                match open_pipe_with_recovery(&pipe_name, &full) {
                    Ok(c) => {
                        conn = Some(c);
                        offline_streak = 0;
                    }
                    Err(_) => {
                        offline_streak = offline_streak.saturating_add(1);
                        let off = offline_fallback_snapshot(last_snapshot.as_ref());
                        if let Ok(mut g) = shared.lock() {
                            *g = Some(off);
                        }
                        unsafe {
                            let _ = PostMessageW(
                                Some(HWND(hwnd_raw as *mut c_void)),
                                WM_APP_NATIVE_DATA,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                        let wait_ms = (2000 + offline_streak * 1000).min(6000);
                        wait_poll(wait_ms);
                        continue;
                    }
                }
            }

            seq += 1;
            let list_req =
                format!(r#"{{"id":"n-{seq}","method":"list_sessions","params":{{"limit":50}}}}"#);
            let mut ok_list: Option<Vec<serde_json::Value>> = None;
            let mut list_failed = false;
            if let Some(c) = conn.as_mut() {
                match pipe_send_line(c, &list_req) {
                    Ok(resp_line) => {
                        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&resp_line) {
                            if let Some(arr) = v.get("result").and_then(|r| r.as_array()) {
                                ok_list = Some(arr.clone());
                            } else {
                                list_failed = true;
                            }
                        } else {
                            list_failed = true;
                        }
                    }
                    Err(_) => {
                        conn = None;
                        continue;
                    }
                }
            }
            if list_failed {
                let off = offline_fallback_snapshot(last_snapshot.as_ref());
                if let Ok(mut g) = shared.lock() {
                    *g = Some(off);
                }
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut c_void)),
                        WM_APP_NATIVE_DATA,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }

            let mut next_wait_ms = 15_000u64;
            if let Some(list) = ok_list {
                let mut priority_sid: Option<String> = None;
                let now_ms = native_now_ms();
                let sorted = native_sort_sessions(&list);
                if let Some(first_live) = sorted.iter().find(|s| native_is_live(s, now_ms)) {
                    priority_sid = first_live
                        .get("session_id")
                        .and_then(|v| v.as_str())
                        .map(|x| x.to_string());
                }

                let mut receipt_val: Option<serde_json::Value> = None;
                match &priority_sid {
                    None => {
                        last_receipt = None;
                    }
                    Some(sid) => {
                        if last_receipt
                            .as_ref()
                            .map(|(cached_sid, _)| cached_sid.as_str())
                            != Some(sid.as_str())
                        {
                            last_receipt = None;
                        }
                        seq += 1;
                        let get_req = serde_json::json!({
                            "id": format!("n-{seq}"),
                            "method": "get_receipt",
                            "params": {"session_id": sid}
                        })
                        .to_string();
                        if let Some(c) = conn.as_mut() {
                            match pipe_send_line(c, &get_req) {
                                Ok(resp) => {
                                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&resp)
                                    {
                                        if let Some(res) = v.get("result") {
                                            if !res.is_null() {
                                                receipt_val = Some(res.clone());
                                                last_receipt = Some((sid.clone(), res.clone()));
                                            }
                                        }
                                    }
                                }
                                Err(_) => {
                                    conn = None;
                                }
                            }
                        }
                        // Reuse cached receipt for the same session on transient get_receipt failure.
                        if receipt_val.is_none() {
                            receipt_val = last_receipt
                                .as_ref()
                                .filter(|(cached_sid, _)| cached_sid == sid)
                                .map(|(_, v)| v.clone());
                        }
                    }
                }

                let mut snap = build_native_snapshot(
                    &list,
                    receipt_val.as_ref(),
                    &mut prev_states,
                    &mut booted,
                );
                let mut stored = snap.clone();
                stored.peek = None;
                last_snapshot = Some(stored);
                if snap.peek.is_none() && snap.lamp != NativeLamp::Offline {
                    if let Ok(g) = shared.lock() {
                        if let Some(existing) = g.as_ref() {
                            snap.peek = existing.peek.clone();
                        }
                    }
                }
                if snap.lamp == NativeLamp::Live
                    || snap.lamp == NativeLamp::Waiting
                    || snap.lamp == NativeLamp::Done
                {
                    next_wait_ms = 1500;
                }
                if let Ok(mut g) = shared.lock() {
                    *g = Some(snap);
                }
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut c_void)),
                        WM_APP_NATIVE_DATA,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }

            wait_poll(next_wait_ms);
        }
    });
}

fn run_native_notch(pipe_name: &str) -> BoxResult<i32> {
    let start_t = Instant::now();
    set_dpi_awareness_v2();
    REDUCED_MOTION.store(query_reduced_motion(), std::sync::atomic::Ordering::SeqCst);
    refresh_plugin_state_async();

    let solid_forced = std::env::var("AWR_SHELL_NOTCH_SOLID")
        .map(|v| v == "1")
        .unwrap_or(false);
    NOTCH_TRANSPARENT_CANVAS.store(!solid_forced, std::sync::atomic::Ordering::SeqCst);

    let class_name = w!("AwrNativeNotch");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(native_window_proc),
        lpszClassName: class_name,
        ..Default::default()
    };
    let ex_style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
    let init_w = notch_phys_f(220.0);
    let init_h = notch_phys_f(NOTCH_H_COLLAPSED);
    let hwnd = unsafe {
        RegisterClassW(&wc);
        CreateWindowExW(
            ex_style,
            class_name,
            w!("Agent Work Receipt"),
            WS_POPUP | WS_CLIPCHILDREN,
            0,
            0,
            init_w,
            init_h,
            None,
            None,
            None,
            None,
        )?
    };
    if !solid_forced {
        let _ = transparent_dwm(hwnd);
    }
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    NOTCH_DPI.store(dpi, std::sync::atomic::Ordering::SeqCst);
    logf!("NOTCH_DPI dpi={dpi} scale={:.2}", dpi as f64 / 96.0);
    let work = notch_work_rect(hwnd);

    let shadow_hwnd = if solid_forced {
        None
    } else {
        let shadow_class = w!("AwrNativeNotchShadow");
        let swc = WNDCLASSW {
            lpfnWndProc: Some(shadow_window_proc),
            lpszClassName: shadow_class,
            ..Default::default()
        };
        unsafe {
            RegisterClassW(&swc);
            CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT,
                shadow_class,
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )
            .ok()
        }
    };

    let renderer = match NativeRenderer::new(hwnd, dpi) {
        Ok(r) => {
            logf!("NATIVE_RENDERER driver={}", r.driver);
            r
        }
        Err(e) => {
            logerr!("NATIVE_RENDERER_FALLBACK error={e}");
            if let Some(sh) = shadow_hwnd {
                let _ = unsafe { DestroyWindow(sh) };
            }
            SUPPRESS_QUIT_ON_DESTROY.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = unsafe { DestroyWindow(hwnd) };
            return run_notch_webview(pipe_name);
        }
    };

    let idle_destroy_ms: u32 = std::env::var("AWR_SHELL_WEBVIEW_IDLE_MS")
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|&v| v >= 200)
        .unwrap_or(NATIVE_DEFAULT_IDLE_DESTROY_MS);
    let autoexpand = std::env::var("AWR_SHELL_NOTCH_AUTOEXPAND")
        .map(|v| v == "1")
        .unwrap_or(false);

    NATIVE_HOST_ACTIVE.store(true, std::sync::atomic::Ordering::SeqCst);
    NATIVE_STOP.store(false, std::sync::atomic::Ordering::SeqCst);

    let loaded_prefs = load_notch_prefs(pipe_name);
    // Only a genuine per-user install (manageable pipe, not test/smoke mode)
    // records first-run state and schedules the one-time welcome peek.
    let first_run = can_manage_system_integrations(pipe_name) && !loaded_prefs.first_run_seen;
    let mut init_prefs = loaded_prefs;
    if first_run {
        init_prefs.first_run_seen = true;
    }
    let init_data = NativeNotchData::default();
    let init_cw = renderer.measure_collapsed_width(&init_data, native_collapsed_max_w(work));
    let (init_exp_w, init_exp_h) = clamp_viewport_dims(DEFAULT_NOTCH_W as f64, 360.0, work, dpi);
    let mut host = NativeHostState {
        renderer,
        hwnd,
        shadow_hwnd,
        child_hwnd: None,
        child_w: 0,
        child_h: 0,
        notch_dir: None,
        work,
        solid: solid_forced,
        pipe_name: pipe_name.to_string(),
        prefs: init_prefs,
        com_initialized: false,
        webview_initializing: false,
        expanded: false,
        peeking: false,
        first_run_peek: false,
        hovered: false,
        mouse_tracked: false,
        lbutton_down: false,
        rbutton_down: false,
        fullscreen_hidden: false,
        need_topmost: true,
        peek_deadline: None,
        peek_paused_rem_ms: NATIVE_PEEK_TTL_MS,
        spring_w: SpringVal::new(init_cw),
        spring_h: SpringVal::new(NOTCH_H_COLLAPSED),
        spring_r: SpringVal::new(NOTCH_H_COLLAPSED * 0.5),
        collapsed_w: init_cw,
        expanded_w: init_exp_w,
        expanded_h: init_exp_h,
        last_tick: Instant::now(),
        t0: Instant::now(),
        idle_destroy_ms,
        data: init_data,
        card_bounds_px: RECT::default(),
        last_rect: None,
        last_rgn: None,
        last_shadow_key: None,
        last_shadow_pos: None,
        last_window_title: String::new(),
        autoexpand_pending: autoexpand,
        autoexpand_done: false,
        timer_ms: 0,
    };
    native_apply_collapsed_targets(&mut host);
    host.spring_w.snap(host.spring_w.target);
    host.spring_h.snap(host.spring_h.target);
    host.spring_r.snap(host.spring_r.target);

    let (px, py, pw, ph) = native_snap_size_px(work, host.spring_w.pos, host.spring_h.pos);
    NATIVE_HOST.with(|cell| *cell.borrow_mut() = Some(host));
    native_render();
    if first_run {
        // Persist immediately so the welcome peek happens exactly once even if
        // the window closes before the timer fires. Write failures are ignored.
        save_notch_prefs(pipe_name, init_prefs);
    }
    if can_manage_system_integrations(pipe_name) {
        spawn_shell_action(hwnd, pipe_name.to_string(), "refresh_startup");
    }

    unsafe {
        let _ = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
        if let Some(sh) = shadow_hwnd {
            let _ = ShowWindow(sh, SW_SHOWNOACTIVATE);
        }
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        if let Some(sh) = shadow_hwnd {
            let _ = SetWindowPos(
                sh,
                Some(hwnd),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOREDRAW,
            );
        }
        if first_run {
            let _ = SetTimer(
                Some(hwnd),
                NATIVE_FIRST_RUN_TIMER_ID,
                NATIVE_FIRST_RUN_DELAY_MS,
                None,
            );
        }
        if autoexpand {
            let _ = SetTimer(Some(hwnd), NATIVE_AUTOEXPAND_TIMER_ID, 2500, None);
        }
        if !test_mode() {
            let _ = SetTimer(
                Some(hwnd),
                NATIVE_FULLSCREEN_TIMER_ID,
                NATIVE_FULLSCREEN_CHECK_MS,
                None,
            );
        }
    }
    logf!(
        "NOTCH_RECT expanded=false x={px} y={py} w={pw} h={ph} work={},{},{},{}",
        work.left,
        work.top,
        work.right,
        work.bottom
    );
    logf!("WINDOW_READY hwnd={}", hwnd.0 as isize);
    logf!("NOTCH_NATIVE_READY ms={}", start_t.elapsed().as_millis());

    spawn_native_poll_thread(pipe_name.to_string(), hwnd);

    let code = message_loop();

    NATIVE_STOP.store(true, std::sync::atomic::Ordering::SeqCst);
    native_wake_poller();
    destroy_lazy_webview();
    let did_com = NATIVE_HOST.with(|cell| {
        cell.borrow_mut()
            .take()
            .map(|st| st.com_initialized)
            .unwrap_or(false)
    });
    if did_com {
        unsafe {
            CoUninitialize();
        }
    }
    cleanup_temp_webview_profile();
    logf!("EXIT_CLEAN code={code}");
    Ok(code)
}

fn run_notch(pipe_name: &str) -> BoxResult<i32> {
    let notch_smoke = std::env::var("AWR_SHELL_NOTCH_SMOKE")
        .map(|v| v == "1")
        .unwrap_or(false);
    let no_nav = std::env::var("AWR_SHELL_NO_NAV")
        .map(|v| v == "1")
        .unwrap_or(false);
    if !notch_smoke && !no_nav {
        return run_native_notch(pipe_name);
    }
    run_notch_webview(pipe_name)
}

struct ComGuard;
impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

struct WebViewStateGuard;
impl Drop for WebViewStateGuard {
    fn drop(&mut self) {
        let _ = close_webview_state();
    }
}

fn remove_dir_best_effort(path: &std::path::Path) {
    for attempt in 0..20u32 {
        if std::fs::remove_dir_all(path).is_ok() || !path.exists() {
            return;
        }
        std::thread::sleep(Duration::from_millis(if attempt == 0 { 25 } else { 75 }));
    }
}

struct TempDirGuard(std::path::PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        remove_dir_best_effort(&self.0);
    }
}

fn run_notch_webview(pipe_name: &str) -> BoxResult<i32> {
    set_dpi_awareness_v2();
    REDUCED_MOTION.store(query_reduced_motion(), std::sync::atomic::Ordering::SeqCst);
    let glass_requested = std::env::var("AWR_SHELL_NOTCH_GLASS")
        .map(|v| v == "1")
        .unwrap_or(false);
    let solid_forced = std::env::var("AWR_SHELL_NOTCH_SOLID")
        .map(|v| v == "1")
        .unwrap_or(false);
    NOTCH_TRANSPARENT_CANVAS.store(!solid_forced, std::sync::atomic::Ordering::SeqCst);

    let hwnd = create_notch_window(!solid_forced)?;
    if !solid_forced && !glass_requested {
        let _ = transparent_dwm(hwnd);
    }
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    NOTCH_DPI.store(dpi, std::sync::atomic::Ordering::SeqCst);
    logf!("NOTCH_DPI dpi={dpi} scale={:.2}", dpi as f64 / 96.0);
    let work = notch_work_rect(hwnd);
    NOTCH_HWND.with(|h| *h.borrow_mut() = Some(hwnd));
    NOTCH_WORK.with(|w| *w.borrow_mut() = Some(work));
    notch_place(hwnd, work, false);
    if std::env::var("AWR_SHELL_NO_NAV")
        .map(|v| v == "1")
        .unwrap_or(false)
    {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        logf!("WINDOW_READY hwnd={}", hwnd.0 as isize);
        logf!("NAV_SKIPPED AWR_SHELL_NO_NAV=1 (notch window-only baseline)");
        let code = message_loop();
        cleanup_temp_webview_profile();
        logf!("EXIT_CLEAN code={code}");
        return Ok(code);
    }
    logf!("WINDOW_READY hwnd={}", hwnd.0 as isize);

    let com_guard = {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        }
        ComGuard
    };
    let environment = create_environment()?;
    let controller = create_controller(&environment, hwnd)?;
    let webview_guard = WebViewStateGuard;
    CONTROLLER.with(|c| *c.borrow_mut() = Some(controller.clone()));
    let (cx, cy) = client_size(hwnd);
    unsafe {
        controller.SetBounds(RECT {
            left: 0,
            top: 0,
            right: cx,
            bottom: cy,
        })?;
        controller.SetIsVisible(true)?;
    }
    let webview = unsafe { controller.CoreWebView2()? };
    let override_path = if test_mode() {
        std::env::var("AWR_SHELL_NOTCH_HTML")
            .ok()
            .filter(|p| !p.is_empty())
    } else {
        None
    };
    let (disk_html, html_source, html_path_note) = match override_path.as_deref() {
        Some(p) => match std::fs::read_to_string(p) {
            Ok(s) => (Some(s), "disk", p.to_string()),
            Err(e) => {
                logf!("NOTCH_HTML_OVERRIDE_FAILED path={p} error={e}");
                (None, "embedded", String::new())
            }
        },
        None => (None, "embedded", String::new()),
    };
    let html_bytes_len = disk_html
        .as_ref()
        .map(|s| s.len())
        .unwrap_or(NOTCH_HTML.len());
    logf!("NOTCH_HTML source={html_source} bytes={html_bytes_len} path={html_path_note}");

    let in_memory_html = if disk_html.is_none() {
        Some(NOTCH_HTML.as_bytes())
    } else {
        None
    };
    configure_webview_settings(&webview)?;
    install_webview_guards(&webview, &environment, in_memory_html)?;

    match controller.cast::<ICoreWebView2Controller2>() {
        Ok(c2) => {
            if solid_forced {
                let dark = COREWEBVIEW2_COLOR {
                    A: 255,
                    R: 10,
                    G: 10,
                    B: 13,
                };
                match unsafe { c2.SetDefaultBackgroundColor(dark) } {
                    Ok(()) => logf!("WEBVIEW_BG_SOLID_FORCED color=10,10,13"),
                    Err(e) => logf!("WEBVIEW_BG_FALLBACK solid_error={e:?}"),
                }
            } else {
                let transparent = COREWEBVIEW2_COLOR {
                    A: 0,
                    R: 0,
                    G: 0,
                    B: 0,
                };
                match unsafe { c2.SetDefaultBackgroundColor(transparent) } {
                    Ok(()) => logf!("WEBVIEW_BG_TRANSPARENT"),
                    Err(e) => {
                        logf!("WEBVIEW_BG_FALLBACK transparent_error={e:?}");
                        let dark = COREWEBVIEW2_COLOR {
                            A: 255,
                            R: 10,
                            G: 10,
                            B: 13,
                        };
                        let _ = unsafe { c2.SetDefaultBackgroundColor(dark) };
                    }
                }
            }
        }
        Err(e) => logf!("WEBVIEW_BG_FALLBACK cast_error={e:?}"),
    }

    let _dir_guard = if let Some(html) = disk_html {
        let dir_nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let notch_dir = std::env::temp_dir().join(format!(
            "awr-notch-shell-{}-{dir_nonce:x}",
            std::process::id()
        ));
        std::fs::create_dir(&notch_dir)?;
        let guard = TempDirGuard(notch_dir.clone());
        std::fs::write(notch_dir.join("notch.html"), html.as_bytes())?;
        let dist_pw = CoTaskMemPWSTR::from(notch_dir.to_string_lossy().as_ref());
        let webview3: ICoreWebView2_3 = webview.cast()?;
        unsafe {
            webview3.SetVirtualHostNameToFolderMapping(
                w!("awr-notch.local"),
                *dist_pw.as_ref().as_pcwstr(),
                COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_ALLOW,
            )?;
        }
        Some(guard)
    } else {
        None
    };

    register_bridge(&webview, pipe_name, hwnd)?;
    add_script_on_document_created(&webview, SHIM_JS)?;
    logf!("WEBVIEW_READY");

    let (tx, rx) = mpsc::channel::<std::result::Result<(), String>>();
    let nav_handler = NavigationCompletedEventHandler::create(Box::new(move |_sender, args| {
        let _ = tx.send(nav_completion_result(args));
        Ok(())
    }));
    let mut nav_token: i64 = 0;
    let notch_smoke = std::env::var("AWR_SHELL_NOTCH_SMOKE")
        .map(|v| v == "1")
        .unwrap_or(false);
    let nav_url = if notch_smoke {
        "https://awr-notch.local/notch.html?smoke=1"
    } else {
        "https://awr-notch.local/notch.html"
    };
    unsafe {
        webview.add_NavigationCompleted(&nav_handler, &mut nav_token)?;
        let url_pw = CoTaskMemPWSTR::from(nav_url);
        webview.Navigate(*url_pw.as_ref().as_pcwstr())?;
    }
    let nav_result = wait_nav_bounded(rx, Some(hwnd));
    unsafe {
        let _ = webview.remove_NavigationCompleted(nav_token);
    }
    match nav_result {
        Ok(()) => logf!("NAVIGATION_COMPLETED"),
        Err(e) => {
            logf!("NAVIGATION_WAIT_ENDED error={e}");
            logf!("NAVIGATION_FAILED error={e}");
            return Err(e);
        }
    }

    let (rung, glass_hr) = apply_glass(hwnd, glass_requested, solid_forced);
    logf!(
        "NOTCH_GLASS rung={rung} hresult=0x{glass_hr:08X} forced_solid={}",
        solid_forced as i32
    );
    post_web_message_json(
        &webview,
        &format!(r#"{{"type":"awr-glass","rung":"{rung}"}}"#),
    );
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
    }

    match eval_script(&webview, "document.title") {
        Ok(title) => logf!("WEBVIEW_TITLE {title}"),
        Err(e) => logf!("WEBVIEW_TITLE_FAILED error={e}"),
    }

    if std::env::var("AWR_SHELL_NOTCH_AUTOEXPAND")
        .map(|v| v == "1")
        .unwrap_or(false)
    {
        pump_for_duration(400);
        notch_smoke_post(
            &webview,
            "document.getElementById('strip')?.click(); 'autoexpand'",
            "AUTOEXPAND",
        );
    }

    if notch_smoke {
        pump_for_duration(1400);
        notch_smoke_rect(hwnd, "INITIAL");
        notch_smoke_post(
            &webview,
            "window.chrome.webview.postMessage({type:'awr-notch-expand'}); 'expand'",
            "EXPAND",
        );
        pump_until_idle(3000);
        notch_smoke_rect(hwnd, "EXPANDED");
        notch_smoke_post(
            &webview,
            "window.chrome.webview.postMessage({type:'awr-notch-metrics', width:9999, height:9999}); 'metrics-max'",
            "METRICS_MAX",
        );
        pump_until_idle(3000);
        notch_smoke_rect(hwnd, "METRICS_MAX");
        notch_smoke_post(
            &webview,
            "window.chrome.webview.postMessage({type:'awr-notch-metrics', width:100, height:10}); 'metrics-min'",
            "METRICS_MIN",
        );
        pump_until_idle(3000);
        notch_smoke_rect(hwnd, "METRICS_MIN");
        notch_smoke_post(
            &webview,
            "window.chrome.webview.postMessage({type:'awr-notch-collapse'}); 'collapse'",
            "COLLAPSE",
        );
        pump_until_idle(3000);
        notch_smoke_rect(hwnd, "COLLAPSED");
        notch_smoke_post(
            &webview,
            "window.awrNotchTest && window.awrNotchTest.triggerPeek && window.awrNotchTest.triggerPeek(); 'peek'",
            "PEEK",
        );
        pump_for_duration(250);
        notch_smoke_rect(hwnd, "PEEK");
        notch_smoke_post(
            &webview,
            "window.awrNotchTest && window.awrNotchTest.dismissPeek && window.awrNotchTest.dismissPeek(); 'peek-end'",
            "PEEK_END",
        );
        pump_until_idle(3000);
        notch_smoke_rect(hwnd, "PEEK_END");
        match eval_script(
            &webview,
            "(() => { try { const s = document.getElementById('strip') || document.body; const d = document.getElementById('detail'); return JSON.stringify({ dur: getComputedStyle(d || s).transitionDuration, dotClass: ((document.querySelector('.dot') || {}).className || ''), reduced: matchMedia('(prefers-reduced-motion: reduce)').matches }); } catch (e) { return JSON.stringify({ error: String(e) }); } })()",
        ) {
            Ok(r) => logf!("NOTCH_SMOKE_STYLE result={r}"),
            Err(e) => logf!("NOTCH_SMOKE_STYLE_FAILED error={e}"),
        }
        pump_for_duration(300);
    }

    let code = message_loop();
    drop(webview_guard);
    drop(_dir_guard);
    drop(com_guard);
    cleanup_temp_webview_profile();
    logf!("EXIT_CLEAN code={code}");
    Ok(code)
}

fn run() -> BoxResult<i32> {
    let no_nav = std::env::var("AWR_SHELL_NO_NAV")
        .map(|v| v == "1")
        .unwrap_or(false);
    let pipe_name = normalize_pipe_name(
        &std::env::var("AWR_RUST_PIPE_NAME").unwrap_or_else(|_| "agent-work-receipt".to_string()),
    );
    if let NotchGuard::Blocked = acquire_notch_guard(&pipe_name) {
        return Ok(0);
    }
    let notch_smoke = std::env::var("AWR_SHELL_NOTCH_SMOKE")
        .map(|v| v == "1")
        .unwrap_or(false);
    if notch_smoke || no_nav {
        match daemon_ping(&pipe_name, true) {
            Ok(resp) => logf!("DAEMON_PING ok result={resp}"),
            Err(e) => logf!("DAEMON_PING_FAILED error={e}"),
        }
    }
    run_notch(&pipe_name)
}

static TEMP_PROFILE_DIR: OnceLock<Mutex<Option<std::path::PathBuf>>> = OnceLock::new();

fn cleanup_temp_webview_profile() {
    if let Some(slot) = TEMP_PROFILE_DIR.get() {
        if let Ok(mut guard) = slot.lock() {
            if let Some(path) = guard.take() {
                if configured_webview_profile().as_deref() != Some(path.as_path()) {
                    remove_dir_best_effort(&path);
                }
            }
        }
    }
}

fn configured_webview_profile() -> Option<std::path::PathBuf> {
    if let Ok(p) = std::env::var("WEBVIEW2_USER_DATA_FOLDER") {
        let p = p.trim();
        if !p.is_empty() {
            return Some(std::path::PathBuf::from(p));
        }
    }
    None
}

fn webview_profile_dir() -> BoxResult<std::path::PathBuf> {
    if let Some(p) = configured_webview_profile() {
        return Ok(p);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let normalized_dir = normalize_exe_path(&dir.to_string_lossy());
            let is_default_install = installed_root()
                .map(|root| normalize_exe_path(&root.to_string_lossy()) == normalized_dir)
                .unwrap_or(false);
            let is_installed_copy = is_default_install
                || (dir.join("uninstall.exe").is_file() && dir.join("awr-daemon.exe").is_file());
            if is_installed_copy {
                return Ok(dir.join("webview2-profile"));
            }
        }
    }
    let slot = TEMP_PROFILE_DIR.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = slot.lock() {
        if let Some(path) = guard.as_ref() {
            return Ok(path.clone());
        }
    }
    let base = std::env::temp_dir();
    let mut last_err = None;
    for attempt in 0..8u32 {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = base.join(format!(
            "awr-notch-profile-{}-{nonce:x}-{attempt}",
            std::process::id()
        ));
        match std::fs::create_dir(&path) {
            Ok(()) => {
                if let Ok(mut guard) = slot.lock() {
                    *guard = Some(path.clone());
                }
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => last_err = Some(e),
            Err(e) => return Err(e.into()),
        }
    }
    Err(last_err
        .unwrap_or_else(|| {
            io::Error::new(io::ErrorKind::AlreadyExists, "profile directory collision")
        })
        .into())
}

fn create_environment() -> BoxResult<ICoreWebView2Environment> {
    std::env::remove_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS");
    std::env::remove_var("WEBVIEW2_DEFAULT_BACKGROUND_COLOR");
    std::env::remove_var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER");
    let profile = webview_profile_dir()?;
    let profile_pw = CoTaskMemPWSTR::from(profile.to_string_lossy().as_ref());
    let options = CoreWebView2EnvironmentOptions::default();
    unsafe {
        options.set_additional_browser_arguments(WEBVIEW_ADDITIONAL_ARGS.to_string());
    }
    let options: ICoreWebView2EnvironmentOptions = options.into();
    let (tx, rx) = mpsc::channel::<std::result::Result<ICoreWebView2Environment, String>>();
    CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                *profile_pw.as_ref().as_pcwstr(),
                &options,
                &handler,
            )
            .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |error_code, environment| {
            let out = match error_code {
                Ok(()) => match environment {
                    Some(env) => Ok(env),
                    None => Err("environment completed with None".to_string()),
                },
                Err(e) => Err(format!("CreateCoreWebView2Environment error_code={e:?}")),
            };
            let _ = tx.send(out);
            Ok(())
        }),
    )?;
    match rx.recv() {
        Ok(Ok(env)) => Ok(env),
        Ok(Err(e)) => Err(e.into()),
        Err(_) => Err("environment channel closed".into()),
    }
}

fn create_controller(
    environment: &ICoreWebView2Environment,
    hwnd: HWND,
) -> BoxResult<ICoreWebView2Controller> {
    let (tx, rx) = mpsc::channel::<std::result::Result<ICoreWebView2Controller, String>>();
    let env2 = environment.clone();
    CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe {
            env2.CreateCoreWebView2Controller(hwnd, &handler)
                .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |error_code, controller| {
            let out = match error_code {
                Ok(()) => match controller {
                    Some(c) => Ok(c),
                    None => Err("controller completed with None".to_string()),
                },
                Err(e) => Err(format!("CreateCoreWebView2Controller error_code={e:?}")),
            };
            let _ = tx.send(out);
            Ok(())
        }),
    )?;
    match rx.recv() {
        Ok(Ok(c)) => Ok(c),
        Ok(Err(e)) => Err(e.into()),
        Err(_) => Err("controller channel closed".into()),
    }
}

fn pump_until_idle(timeout_ms: u64) {
    let deadline = Instant::now() + std::time::Duration::from_millis(timeout_ms);
    loop {
        let idle = !NOTCH_COLLAPSE_PENDING.load(std::sync::atomic::Ordering::SeqCst);
        if idle {
            return;
        }
        if Instant::now() >= deadline {
            logf!("NOTCH_SMOKE_SETTLE_TIMEOUT after={timeout_ms}ms");
            return;
        }
        pump_for_duration(50);
    }
}

fn pump_for_duration(ms: u64) {
    let deadline = Instant::now() + std::time::Duration::from_millis(ms);
    let mut msg = WindowsMessage::default();
    while Instant::now() < deadline {
        let r = unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) };
        if r.0 != 0 {
            if msg.message == WM_QUIT {
                break;
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        } else {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

fn message_loop() -> i32 {
    let mut msg = WindowsMessage::default();
    loop {
        let result = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        match result.0 {
            -1 => return 1,
            0 => return msg.wParam.0 as i32,
            _ => unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            },
        }
    }
}

type WindowsMessage = windows::Win32::UI::WindowsAndMessaging::MSG;

fn main() {
    install_panic_hook();
    let console = unsafe { GetConsoleWindow() };
    logf!(
        "SHELL_START pid={} console_hwnd={} log={}",
        std::process::id(),
        console.0 as isize,
        configured_log_path()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "<default-stdout>".to_string())
    );
    match run() {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            cleanup_temp_webview_profile();
            logerr!("WEBVIEW_SHELL_FAILED {e}");
            logf!("WEBVIEW_UNAVAILABLE error={e}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notch_prefs_default_is_not_first_run_seen() {
        let prefs = NotchPrefs::default();
        assert!(!prefs.first_run_seen);
        assert!(!prefs.mute_peeks);
        assert!(!prefs.tuck_when_idle);
        assert!(!prefs.tucked_manual);
    }

    #[test]
    fn legacy_prefs_without_first_run_seen_load_as_false() {
        let raw = r#"{"mute_peeks":true,"tuck_when_idle":true,"tucked_manual":false}"#;
        let prefs = parse_notch_prefs(raw).expect("valid legacy prefs");
        assert!(prefs.mute_peeks);
        assert!(prefs.tuck_when_idle);
        assert!(!prefs.tucked_manual);
        assert!(!prefs.first_run_seen);
    }

    #[test]
    fn notch_prefs_roundtrip_preserves_first_run_seen() {
        let prefs = NotchPrefs {
            mute_peeks: true,
            tuck_when_idle: false,
            tucked_manual: true,
            first_run_seen: true,
        };
        let encoded = encode_notch_prefs(prefs);
        let decoded = parse_notch_prefs(&encoded).expect("roundtrip prefs");
        assert_eq!(decoded, prefs);
    }

    #[test]
    fn first_run_seen_defaults_false_for_missing_or_non_bool() {
        let missing = parse_notch_prefs("{}").expect("empty object");
        assert!(!missing.first_run_seen);
        let wrong_type = parse_notch_prefs(r#"{"first_run_seen":"yes"}"#).expect("wrong type");
        assert!(!wrong_type.first_run_seen);
        assert!(parse_notch_prefs("not json").is_none());
    }

    #[test]
    fn non_managed_pipe_never_resolves_prefs_path() {
        assert!(!can_manage_system_integrations("awr-first-run-unit"));
        assert!(!can_manage_system_integrations(
            r"\\.\pipe\awr-first-run-unit"
        ));
        assert!(notch_prefs_path("awr-first-run-unit").is_none());
        assert_eq!(
            load_notch_prefs("awr-first-run-unit"),
            NotchPrefs::default()
        );
    }

    #[test]
    fn normalize_pipe_name_handles_unicode_short_default_and_mixed_case_prefix() {
        assert_eq!(normalize_pipe_name("abcdefghé"), "abcdefghé");
        assert!(!can_manage_system_integrations("abcdefghé"));
        assert_eq!(normalize_pipe_name("abc"), "abc");
        assert!(!can_manage_system_integrations("abc"));
        assert_eq!(
            normalize_pipe_name("agent-work-receipt"),
            "agent-work-receipt"
        );
        assert_eq!(
            normalize_pipe_name("  agent-work-receipt  "),
            "agent-work-receipt"
        );
        assert_eq!(
            normalize_pipe_name(r"  \\.\PiPe\agent-work-receipt  "),
            "agent-work-receipt"
        );
        assert_eq!(normalize_pipe_name(r"\\.\PiPe\abcdefghé"), "abcdefghé");
        assert!(!can_manage_system_integrations(r"\\.\PiPe\abcdefghé"));
    }

    #[test]
    fn first_run_peek_copy_stays_honest() {
        let bridge_wait = first_run_peek_copy("connected", true, false);
        assert_eq!(bridge_wait.0, "OpenCode bridge connected");
        assert_eq!(bridge_wait.1, "Start a session · Click to open");
        assert_eq!(bridge_wait.2, 6500);

        let install = first_run_peek_copy("missing", true, false);
        assert_eq!(install.0, "Agent Work Receipt ready");
        assert_eq!(install.1, "Click to install bridge");
        assert_eq!(install.2, 6500);

        for (state, found, spool) in [
            ("connected", true, true),
            ("missing", false, false),
            ("outdated", false, false),
            ("unknown", false, false),
        ] {
            let (title, detail, ttl) = first_run_peek_copy(state, found, spool);
            assert_eq!(title, "Agent Work Receipt ready");
            assert_eq!(detail, "Click to open");
            assert_eq!(ttl, 5500);
        }

        for state in ["connected", "missing", "outdated", "unknown"] {
            for found in [true, false] {
                for spool in [true, false] {
                    let (title, detail, _) = first_run_peek_copy(state, found, spool);
                    for text in [title, detail] {
                        assert!(!text.contains("Verified"));
                        assert!(!text.contains("Task completed"));
                    }
                }
            }
        }
    }

    #[test]
    fn native_is_live_matches_1800s_active_and_waiting_and_45s_idle() {
        let now_ms = parse_iso_utc_ms("2026-06-15T12:00:00Z").unwrap();
        let active_20m = serde_json::json!({
            "lifecycle": "active",
            "last_observed_at": "2026-06-15T11:40:00Z"
        });
        let active_31m = serde_json::json!({
            "lifecycle": "active",
            "last_observed_at": "2026-06-15T11:29:00Z"
        });
        let waiting_29m = serde_json::json!({
            "lifecycle": "waiting_reported",
            "last_observed_at": "2026-06-15T11:31:00Z"
        });
        let finished_30s = serde_json::json!({
            "lifecycle": "finished_reported",
            "last_observed_at": "2026-06-15T11:59:30Z"
        });
        let finished_60s = serde_json::json!({
            "lifecycle": "finished_reported",
            "last_observed_at": "2026-06-15T11:59:00Z"
        });
        assert!(native_is_live(&active_20m, now_ms));
        assert!(!native_is_live(&active_31m, now_ms));
        assert!(native_is_live(&waiting_29m, now_ms));
        assert!(native_is_live(&finished_30s, now_ms));
        assert!(!native_is_live(&finished_60s, now_ms));
    }

    #[test]
    fn offline_fallback_snapshot_preserves_waiting_state_without_pulse() {
        let waiting = NativeNotchData {
            lamp: NativeLamp::Waiting,
            pulse: true,
            status_word: "Needs approval".to_string(),
            peek: Some(NativePeekInfo {
                session_id: "s1".to_string(),
                lamp: NativeLamp::Waiting,
                headline: "Needs approval".to_string(),
                source: "OpenCode".to_string(),
                label: "repo".to_string(),
                evidence: "No check observed".to_string(),
                tone: NativeCheckTone::None,
                asserted: false,
                ttl_ms: 4800,
            }),
            ..Default::default()
        };
        let kept = offline_fallback_snapshot(Some(&waiting));
        assert_eq!(kept.lamp, NativeLamp::Waiting);
        assert!(!kept.pulse);
        assert!(kept.status_word.contains("Needs approval"));
        assert!(kept.status_word.contains("Offline"));
        assert!(kept.peek.is_none());

        let kept_twice = offline_fallback_snapshot(Some(&kept));
        assert_eq!(
            kept_twice.status_word.matches("Offline").count(),
            1,
            "should not duplicate Offline suffix"
        );

        let active = NativeNotchData {
            lamp: NativeLamp::Live,
            pulse: false,
            status_word: "Working".to_string(),
            ..Default::default()
        };
        let off = offline_fallback_snapshot(Some(&active));
        assert_eq!(off.lamp, NativeLamp::Offline);
        assert_eq!(off.status_word, "Daemon unreachable");
        assert_eq!(offline_fallback_snapshot(None).lamp, NativeLamp::Offline);
    }

    #[test]
    fn clamp_viewport_dims_respects_small_high_dpi_work_area() {
        // 1920x1080 @ 200% DPI -> 960x540 logical, minus 16 -> 944x524.
        let work_200 = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let (w1, h1) = clamp_viewport_dims(680.0, 480.0, work_200, 192);
        assert!(w1 <= 680.0 && h1 <= 480.0);

        // Tiny logical viewport 600x400 @ 100% -> clamped to 584x384.
        let work_tiny = RECT {
            left: 0,
            top: 0,
            right: 600,
            bottom: 400,
        };
        let (w2, h2) = clamp_viewport_dims(680.0, 480.0, work_tiny, 96);
        assert_eq!(w2, 584.0);
        assert_eq!(h2, 384.0);
    }

    #[test]
    fn format_accessible_title_includes_live_summary() {
        let waiting = NativeNotchData {
            lamp: NativeLamp::Waiting,
            status_word: "Needs approval".to_string(),
            action_target: "edit src/auth.ts".to_string(),
            elapsed_text: "2:05".to_string(),
            ..Default::default()
        };
        assert_eq!(
            format_accessible_title(&waiting),
            "Agent Work Receipt — Needs approval · edit src/auth.ts · 2:05"
        );

        let empty = NativeNotchData {
            lamp: NativeLamp::Quiet,
            status_word: "No sessions yet".to_string(),
            ..Default::default()
        };
        assert_eq!(
            format_accessible_title(&empty),
            "Agent Work Receipt — No sessions yet"
        );

        let arch = NativeNotchData {
            lamp: NativeLamp::Quiet,
            status_word: "Quiet".to_string(),
            quiet_archive_only: true,
            archived_count: 3,
            ..Default::default()
        };
        assert_eq!(
            format_accessible_title(&arch),
            "Agent Work Receipt — Quiet · 3 archived"
        );
    }
}
