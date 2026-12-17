use std::collections::HashSet;
use std::ffi::c_void;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED,
    FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
    FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForMultipleObjects};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

const WATCH_FILTER: u32 = FILE_NOTIFY_CHANGE_FILE_NAME
    | FILE_NOTIFY_CHANGE_DIR_NAME
    | FILE_NOTIFY_CHANGE_SIZE
    | FILE_NOTIFY_CHANGE_LAST_WRITE;
const MAX_WATCH_HANDLES: usize = 60;
const ERROR_IO_PENDING: u32 = 997;

struct DirWatch {
    path: String,
    dir_handle: HANDLE,
    event_handle: HANDLE,
    overlapped: Box<OVERLAPPED>,
    buffer: Box<[u32; 4096]>,
    armed: bool,
}

impl DirWatch {
    fn open(path: &str) -> Option<Self> {
        let mut wide: Vec<u16> = path.encode_utf16().collect();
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
            path: path.to_string(),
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
        let ok = unsafe {
            ReadDirectoryChangesW(
                self.dir_handle,
                self.buffer.as_mut_ptr() as *mut c_void,
                (self.buffer.len() * 4) as u32,
                1,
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

    /// Drain a completed overlapped operation and re-arm the watch.
    fn complete_and_rearm(&mut self) -> bool {
        if !self.armed {
            return self.arm();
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
            return false;
        }
        self.arm()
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
}

impl MultiDirWatcher {
    pub(crate) fn new() -> Self {
        Self {
            watches: Vec::new(),
        }
    }

    pub(crate) fn sync_dirs(&mut self, dirs: &[String]) {
        let mut want: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for d in dirs {
            if want.len() >= MAX_WATCH_HANDLES {
                break;
            }
            if !std::path::Path::new(d).is_dir() {
                continue;
            }
            let key = d.to_ascii_lowercase();
            if seen.insert(key) {
                want.push(d.clone());
            }
        }
        self.watches
            .retain(|w| want.iter().any(|x| x.eq_ignore_ascii_case(&w.path)));
        for d in want {
            if !self.watches.iter().any(|w| w.path.eq_ignore_ascii_case(&d)) {
                if let Some(w) = DirWatch::open(&d) {
                    self.watches.push(w);
                }
            }
        }
    }

    pub(crate) fn wait_for_change(&mut self, timeout_ms: u32) -> bool {
        if self.watches.is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(timeout_ms as u64));
            return false;
        }
        let mut handles: Vec<(usize, HANDLE)> = Vec::with_capacity(self.watches.len());
        for (idx, w) in self.watches.iter_mut().enumerate() {
            if !w.armed && !w.arm() {
                continue;
            }
            if w.armed {
                handles.push((idx, w.event_handle));
            }
        }
        if handles.is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(timeout_ms as u64));
            return false;
        }
        let handle_vec: Vec<HANDLE> = handles.iter().map(|(_, h)| *h).collect();
        let res = unsafe {
            WaitForMultipleObjects(handle_vec.len() as u32, handle_vec.as_ptr(), 0, timeout_ms)
        };
        let triggered = res < WAIT_OBJECT_0 + handle_vec.len() as u32;
        if triggered {
            let signaled = (res - WAIT_OBJECT_0) as usize;
            // Only the signaled watch has a completed I/O request. Re-arming other
            // pending watches would reuse an in-flight OVERLAPPED/buffer.
            if let Some(&(watch_idx, _)) = handles.get(signaled) {
                self.watches[watch_idx].complete_and_rearm();
            }
        }
        triggered
    }
}
