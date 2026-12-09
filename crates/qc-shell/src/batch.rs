//! Single-instance Named Pipe batch coordinator and bounded worker pool.
//!
//! Rapid Windows Explorer context-menu invocations for the same target format are
//! aggregated by an elected Coordinator process/thread over an overlapped Win32
//! Named Pipe (`\\.\pipe\<prefix>-<ext>`), then executed in bounded parallelism.

use qc_core::converter::{ConversionError, EngineId};
use std::cell::UnsafeCell;
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND,
    ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_OPERATION_ABORTED, ERROR_PIPE_BUSY,
    ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED, ERROR_SEM_TIMEOUT, FALSE, GENERIC_WRITE,
    HANDLE, INVALID_HANDLE_VALUE, TRUE, WAIT_ABANDONED, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE,
    FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_INBOUND,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, WaitNamedPipeW, PIPE_READMODE_BYTE,
    PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateMutexW, ReleaseMutex, ResetEvent, WaitForSingleObject,
};

const ELECTION_MUTEX_TIMEOUT_MS: u32 = 5_000;
const PIPE_BUFFER_SIZE_BYTES: u32 = 65_536;
const MAX_PATH_PAYLOAD_BYTES: usize = 256 * 1024;
const CLIENT_READ_TIMEOUT_MS: u64 = 500;
const CLIENT_EOF_DRAIN_TIMEOUT_MS: u64 = 500;
const MAX_ELECTION_ROUNDS: usize = 8;

/// Role assigned to an invocation after Named Pipe coordinator election.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchRole {
    /// This process/thread won coordinator election and collected all aggregated file paths.
    Coordinator(Vec<PathBuf>),
    /// This process/thread delivered its path to an active coordinator and should exit cleanly.
    DelegatedToCoordinator,
}

/// Configuration for the Named Pipe single-instance batch aggregation window.
#[derive(Debug, Clone)]
pub struct BatchConfig {
    pub pipe_prefix: String,
    pub debounce_ms: u64,
    pub max_wait_ms: u64,
}

impl Default for BatchConfig {
    fn default() -> Self {
        Self {
            pipe_prefix: "QuickConvert-batch".to_string(),
            debounce_ms: 150,
            max_wait_ms: 500,
        }
    }
}

/// RAII wrapper around a Win32 `HANDLE`.
struct OwnedHandle(HANDLE);

impl OwnedHandle {
    fn from_nullable(handle: HANDLE) -> io::Result<Self> {
        if handle.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(handle))
        }
    }

    fn from_file_handle(handle: HANDLE) -> io::Result<Self> {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(handle))
        }
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            // SAFETY: `self.0` is an owned valid Win32 handle not yet closed.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

/// RAII lock guard for a Win32 mutex acquired via `WaitForSingleObject`.
struct OwnedMutexLock<'a>(&'a OwnedHandle);

impl<'a> OwnedMutexLock<'a> {
    fn acquire(mutex: &'a OwnedHandle, timeout_ms: u32) -> io::Result<Self> {
        // SAFETY: `mutex.0` is a valid mutex handle owned for the lifetime of `mutex`.
        let status = unsafe { WaitForSingleObject(mutex.0, timeout_ms) };
        match status {
            // WAIT_ABANDONED still grants ownership to the caller and requires ReleaseMutex.
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Self(mutex)),
            WAIT_TIMEOUT => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "timed out waiting for batch election mutex",
            )),
            WAIT_FAILED => Err(io::Error::last_os_error()),
            other => Err(io::Error::other(format!(
                "unexpected WaitForSingleObject status: {other}"
            ))),
        }
    }
}

impl Drop for OwnedMutexLock<'_> {
    fn drop(&mut self) {
        // SAFETY: `self.0.0` is currently owned by this thread via WAIT_OBJECT_0 or WAIT_ABANDONED.
        unsafe {
            ReleaseMutex(self.0 .0);
        }
    }
}

/// Heap-pinned `OVERLAPPED` allocation accessed only via raw pointers while
/// kernel overlapped I/O may be in flight.
struct RawOverlapped {
    cell: *mut UnsafeCell<OVERLAPPED>,
}

impl RawOverlapped {
    fn new(event: HANDLE) -> Self {
        // SAFETY: `OVERLAPPED` is a POD Win32 struct where all-zero is valid initialization.
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = event;
        Self {
            cell: Box::into_raw(Box::new(UnsafeCell::new(ov))),
        }
    }

    fn as_mut_ptr(&self) -> *mut OVERLAPPED {
        UnsafeCell::raw_get(self.cell)
    }
}

impl Drop for RawOverlapped {
    fn drop(&mut self) {
        // SAFETY: `self.cell` was created via `Box::into_raw(Box::new(UnsafeCell::new(...)))`
        // and is only dropped after synchronous completion or `GetOverlappedResult(..., TRUE)`.
        unsafe {
            drop(Box::from_raw(self.cell));
        }
    }
}

/// RAII guard for a pending overlapped Win32 I/O operation.
///
/// Ties the operation lifetime to `pipe: &'a OwnedHandle` and guarantees that if dropped
/// before completion (early return or unwind), `CancelIoEx` + `GetOverlappedResult(..., TRUE)`
/// finish kernel detachment before `RawOverlapped` or caller-owned buffers are freed.
struct ArmedOverlapped<'a> {
    pipe: &'a OwnedHandle,
    ov: RawOverlapped,
    active: bool,
}

impl ArmedOverlapped<'_> {
    fn finish(mut self) -> io::Result<u32> {
        let mut transferred = 0u32;
        // SAFETY: `self.pipe.0` is an open overlapped handle bound to `'a`; waiting with `TRUE`
        // ensures kernel detachment completes before `self.ov` is dropped.
        let ok = unsafe {
            GetOverlappedResult(self.pipe.0, self.ov.as_mut_ptr(), &mut transferred, TRUE)
        };
        self.active = false;
        if ok != 0 {
            Ok(transferred)
        } else {
            Err(io::Error::last_os_error())
        }
    }

    fn cancel_and_collect(mut self) -> io::Result<Option<u32>> {
        let ov_ptr = self.ov.as_mut_ptr();
        // SAFETY: `self.pipe.0` is an open overlapped pipe handle and `ov_ptr` is heap-pinned.
        unsafe {
            CancelIoEx(self.pipe.0, ov_ptr);
        }
        let mut transferred = 0u32;
        // SAFETY: Wait synchronously (`TRUE`) so the kernel finishes touching `ov_ptr` and any
        // associated I/O buffer before `self.ov` is dropped.
        let ok = unsafe { GetOverlappedResult(self.pipe.0, ov_ptr, &mut transferred, TRUE) };
        self.active = false;
        if ok != 0 {
            return Ok(Some(transferred));
        }
        let err = unsafe { GetLastError() };
        match err {
            ERROR_OPERATION_ABORTED => Ok(None),
            _ => Err(io::Error::from_raw_os_error(err as i32)),
        }
    }
}

impl Drop for ArmedOverlapped<'_> {
    fn drop(&mut self) {
        if self.active {
            let ov_ptr = self.ov.as_mut_ptr();
            // SAFETY: Ensure kernel cancels and detaches from `ov_ptr` before `RawOverlapped` drops.
            unsafe {
                CancelIoEx(self.pipe.0, ov_ptr);
                let mut transferred = 0u32;
                GetOverlappedResult(self.pipe.0, ov_ptr, &mut transferred, TRUE);
            }
            self.active = false;
        }
    }
}

enum ConnectState<'a> {
    ConnectedNow,
    Pending(ArmedOverlapped<'a>),
}

enum ClientSendOutcome {
    Delivered,
    PipeClosedRetryElection,
}

/// Coordinates concurrent single-file Explorer invocations into one batch for `target_ext`.
///
/// Uses an election mutex plus `FILE_FLAG_FIRST_PIPE_INSTANCE` overlapped Named Pipe server.
/// Zero paths are dropped even when 8-15 threads/processes race simultaneously at startup.
pub fn aggregate_invocation(
    target_ext: &str,
    file_path: PathBuf,
    cfg: &BatchConfig,
) -> io::Result<BatchRole> {
    let payload = encode_path_payload(&file_path)?;
    let prefix = sanitize_prefix(&cfg.pipe_prefix);
    let ext = sanitize_ext(target_ext);

    let pipe_name_w = to_wide_nul(&format!(r"\\.\pipe\{prefix}-{ext}"));
    let mutex_name_w = to_wide_nul(&format!(r"Local\{prefix}-election-{ext}"));

    for _round in 0..MAX_ELECTION_ROUNDS {
        // SAFETY: `mutex_name_w` is NUL-terminated UTF-16.
        let mutex = OwnedHandle::from_nullable(unsafe {
            CreateMutexW(std::ptr::null(), FALSE, mutex_name_w.as_ptr())
        })?;
        let election_lock = OwnedMutexLock::acquire(&mutex, ELECTION_MUTEX_TIMEOUT_MS)?;

        // SAFETY: `pipe_name_w` is NUL-terminated UTF-16 and security attrs are default (null).
        let pipe_raw = unsafe {
            CreateNamedPipeW(
                pipe_name_w.as_ptr(),
                PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                1,
                0,
                PIPE_BUFFER_SIZE_BYTES,
                0,
                std::ptr::null(),
            )
        };

        if pipe_raw != INVALID_HANDLE_VALUE && !pipe_raw.is_null() {
            let pipe = OwnedHandle::from_file_handle(pipe_raw)?;
            return run_coordinator(pipe, election_lock, file_path, cfg);
        }

        let create_err = unsafe { GetLastError() };
        drop(election_lock);

        if create_err != ERROR_ACCESS_DENIED && create_err != ERROR_PIPE_BUSY {
            return Err(io::Error::from_raw_os_error(create_err as i32));
        }

        match try_send_as_client(&pipe_name_w, &payload, cfg)? {
            ClientSendOutcome::Delivered => return Ok(BatchRole::DelegatedToCoordinator),
            ClientSendOutcome::PipeClosedRetryElection => continue,
        }
    }

    // Defensive fallback if rapid pipe churn persisted across all election rounds:
    // run standalone rather than dropping the caller's file.
    Ok(BatchRole::Coordinator(vec![file_path]))
}

/// Returns the bounded worker pool concurrency for the given conversion engine tier.
pub fn max_parallelism_for(engine: EngineId) -> usize {
    match engine {
        EngineId::Builtin => std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .clamp(1, 4),
        EngineId::MsOffice => 1,
        EngineId::Ffmpeg | EngineId::LibreOffice | EngineId::PdfRenderer | EngineId::ImageMagick => {
            2
        }
    }
}

/// Executes `worker` across `items` using at most `max_workers.max(1)` threads.
///
/// Checks `cancel` before popping each item, records `Err(ConversionError::Cancelled)` for
/// unstarted items once cancelled, and preserves the original input order.
pub fn run_batch<F, T>(
    items: Vec<PathBuf>,
    max_workers: usize,
    cancel: &AtomicBool,
    worker: F,
) -> Vec<(PathBuf, Result<T, ConversionError>)>
where
    F: Fn(&Path) -> Result<T, ConversionError> + Send + Sync,
    T: Send,
{
    if items.is_empty() {
        return Vec::new();
    }

    let num_workers = max_workers.max(1).min(items.len());
    let next_idx = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<Result<T, ConversionError>>>> =
        (0..items.len()).map(|_| Mutex::new(None)).collect();

    std::thread::scope(|scope| {
        for _ in 0..num_workers {
            scope.spawn(|| loop {
                let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                if idx >= items.len() {
                    break;
                }
                let result = if cancel.load(Ordering::Relaxed) {
                    Err(ConversionError::Cancelled)
                } else {
                    worker(&items[idx])
                };
                *slots[idx].lock().expect("batch result slot poisoned") = Some(result);
            });
        }
    });

    items
        .into_iter()
        .zip(slots)
        .map(|(path, slot)| {
            let res = slot
                .into_inner()
                .expect("batch result slot poisoned")
                .unwrap_or(Err(ConversionError::Cancelled));
            (path, res)
        })
        .collect()
}

fn run_coordinator(
    pipe: OwnedHandle,
    election_lock: OwnedMutexLock<'_>,
    file_path: PathBuf,
    cfg: &BatchConfig,
) -> io::Result<BatchRole> {
    // SAFETY: Default unnamed manual-reset event (`TRUE`, initially non-signaled `FALSE`).
    let event = OwnedHandle::from_nullable(unsafe {
        CreateEventW(std::ptr::null(), TRUE, FALSE, std::ptr::null())
    })?;

    // Arm the first ConnectNamedPipe while still holding the election mutex so waiting
    // siblings find the pipe instance already listening when they inspect it.
    let mut next_conn = start_connect(&pipe, &event)?;
    drop(election_lock);

    let start = Instant::now();
    let max_deadline = start + Duration::from_millis(cfg.max_wait_ms);
    let mut last_activity = start;

    let mut seen = HashSet::new();
    seen.insert(file_path.clone());
    let mut collected = vec![file_path];

    loop {
        let got_client = match next_conn {
            ConnectState::ConnectedNow => true,
            ConnectState::Pending(armed) => {
                let effective_deadline =
                    (last_activity + Duration::from_millis(cfg.debounce_ms)).min(max_deadline);
                let now = Instant::now();
                if now >= effective_deadline {
                    match armed.cancel_and_collect() {
                        Ok(opt) => opt.is_some(),
                        Err(_) => break,
                    }
                } else {
                    let wait_ms =
                        duration_to_wait_ms(effective_deadline.saturating_duration_since(now));
                    // SAFETY: `event.0` is an owned manual-reset event handle.
                    match unsafe { WaitForSingleObject(event.0, wait_ms) } {
                        WAIT_OBJECT_0 => match armed.finish() {
                            Ok(_) => true,
                            Err(_) => break,
                        },
                        WAIT_TIMEOUT => match armed.cancel_and_collect() {
                            Ok(opt) => opt.is_some(),
                            Err(_) => break,
                        },
                        _ => break,
                    }
                }
            }
        };

        if !got_client {
            break;
        }

        if let Ok(Some(path)) = read_client_message(&pipe, &event) {
            if seen.insert(path.clone()) {
                collected.push(path);
            }
            last_activity = Instant::now();
        }

        // Wait briefly for client EOF so its FlushFileBuffers finishes before disconnecting.
        drain_client_eof(&pipe, &event);

        // SAFETY: `pipe.0` is an owned server named pipe handle.
        unsafe {
            DisconnectNamedPipe(pipe.0);
        }

        let effective_deadline =
            (last_activity + Duration::from_millis(cfg.debounce_ms)).min(max_deadline);
        if Instant::now() >= effective_deadline {
            break;
        }

        // Once `election_lock` has dropped, earlier clients may already have delegated and exited;
        // never abort `run_coordinator` with `Err` and drop `collected`.
        next_conn = match start_connect(&pipe, &event) {
            Ok(conn) => conn,
            Err(_) => break,
        };
    }

    Ok(BatchRole::Coordinator(collected))
}

fn start_connect<'a>(pipe: &'a OwnedHandle, event: &OwnedHandle) -> io::Result<ConnectState<'a>> {
    for attempt in 0..2 {
        // SAFETY: `event.0` is a valid manual-reset event handle.
        unsafe {
            ResetEvent(event.0);
        }
        let ov = RawOverlapped::new(event.0);
        let ov_ptr = ov.as_mut_ptr();

        // SAFETY: `pipe.0` is an overlapped server pipe handle and `ov_ptr` points to a
        // heap-pinned `UnsafeCell<OVERLAPPED>` that is never moved while armed.
        let ok = unsafe { ConnectNamedPipe(pipe.0, ov_ptr) };
        if ok != 0 {
            return Ok(ConnectState::ConnectedNow);
        }

        let err = unsafe { GetLastError() };
        match err {
            ERROR_PIPE_CONNECTED => return Ok(ConnectState::ConnectedNow),
            ERROR_IO_PENDING => {
                return Ok(ConnectState::Pending(ArmedOverlapped {
                    pipe,
                    ov,
                    active: true,
                }));
            }
            ERROR_NO_DATA if attempt == 0 => {
                // Client closed immediately between DisconnectNamedPipe and ConnectNamedPipe;
                // reset the pipe instance and re-arm once.
                // SAFETY: `pipe.0` is an owned server pipe handle.
                unsafe {
                    DisconnectNamedPipe(pipe.0);
                }
                continue;
            }
            _ => return Err(io::Error::from_raw_os_error(err as i32)),
        }
    }

    Err(io::Error::from_raw_os_error(ERROR_NO_DATA as i32))
}

fn read_client_message(pipe: &OwnedHandle, event: &OwnedHandle) -> io::Result<Option<PathBuf>> {
    let mut len_buf = [0u8; 4];
    if !read_exact_overlapped(pipe, event, &mut len_buf, CLIENT_READ_TIMEOUT_MS)? {
        return Ok(None);
    }
    let payload_len = u32::from_le_bytes(len_buf) as usize;
    if payload_len == 0 || payload_len > MAX_PATH_PAYLOAD_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid batch path payload length: {payload_len}"),
        ));
    }

    let mut path_buf = vec![0u8; payload_len];
    if !read_exact_overlapped(pipe, event, &mut path_buf, CLIENT_READ_TIMEOUT_MS)? {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "named pipe closed before full path payload arrived",
        ));
    }

    let path_str = String::from_utf8(path_buf)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(Some(PathBuf::from(path_str)))
}

fn drain_client_eof(pipe: &OwnedHandle, event: &OwnedHandle) {
    let mut byte = [0u8; 1];
    let _ = read_exact_overlapped(pipe, event, &mut byte, CLIENT_EOF_DRAIN_TIMEOUT_MS);
}

fn read_exact_overlapped(
    pipe: &OwnedHandle,
    event: &OwnedHandle,
    buf: &mut [u8],
    timeout_ms: u64,
) -> io::Result<bool> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut offset = 0usize;

    while offset < buf.len() {
        // SAFETY: `event.0` is an owned manual-reset event handle.
        unsafe {
            ResetEvent(event.0);
        }
        let ov = RawOverlapped::new(event.0);
        let ov_ptr = ov.as_mut_ptr();

        let chunk = &mut buf[offset..];
        // SAFETY: `pipe.0` is an overlapped pipe handle; `chunk` and `ov_ptr` stay alive until
        // either synchronous `GetOverlappedResult(..., TRUE)` or `ArmedOverlapped` completes.
        let ok = unsafe {
            ReadFile(
                pipe.0,
                chunk.as_mut_ptr(),
                chunk.len() as u32,
                std::ptr::null_mut(),
                ov_ptr,
            )
        };

        if ok != 0 {
            let mut transferred = 0u32;
            // SAFETY: Synchronous completion happened; `TRUE` completes kernel detachment.
            let got = unsafe { GetOverlappedResult(pipe.0, ov_ptr, &mut transferred, TRUE) };
            if got == 0 {
                let err = io::Error::last_os_error();
                if is_pipe_eof_error(&err) {
                    return eof_or_unexpected(offset, Some(err));
                }
                return Err(err);
            }
            if transferred == 0 {
                return eof_or_unexpected(offset, None);
            }
            offset += transferred as usize;
            continue;
        }

        let err = unsafe { GetLastError() };
        match err {
            ERROR_IO_PENDING => {
                let armed = ArmedOverlapped {
                    pipe,
                    ov,
                    active: true,
                };
                let now = Instant::now();
                if now >= deadline {
                    let _ = armed.cancel_and_collect();
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "timed out waiting for client pipe data",
                    ));
                }
                let wait_ms = duration_to_wait_ms(deadline.saturating_duration_since(now));
                // SAFETY: `event.0` is an owned manual-reset event handle.
                match unsafe { WaitForSingleObject(event.0, wait_ms) } {
                    WAIT_OBJECT_0 => match armed.finish() {
                        Ok(0) => return eof_or_unexpected(offset, None),
                        Ok(n) => offset += n as usize,
                        Err(e) if is_pipe_eof_error(&e) => return eof_or_unexpected(offset, Some(e)),
                        Err(e) => return Err(e),
                    },
                    WAIT_TIMEOUT => match armed.cancel_and_collect()? {
                        Some(n) if n > 0 => offset += n as usize,
                        _ => {
                            return Err(io::Error::new(
                                io::ErrorKind::TimedOut,
                                "timed out waiting for client pipe data",
                            ))
                        }
                    },
                    WAIT_FAILED => return Err(io::Error::last_os_error()),
                    other => {
                        return Err(io::Error::other(format!(
                            "unexpected WaitForSingleObject status: {other}"
                        )))
                    }
                }
            }
            ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED => {
                return eof_or_unexpected(
                    offset,
                    Some(io::Error::from_raw_os_error(err as i32)),
                );
            }
            _ => return Err(io::Error::from_raw_os_error(err as i32)),
        }
    }

    Ok(true)
}

fn try_send_as_client(
    pipe_name_w: &[u16],
    payload: &[u8],
    cfg: &BatchConfig,
) -> io::Result<ClientSendOutcome> {
    let deadline = Instant::now() + Duration::from_millis(cfg.max_wait_ms.saturating_add(300));

    loop {
        // SAFETY: `pipe_name_w` is NUL-terminated UTF-16.
        let handle = unsafe {
            CreateFileW(
                pipe_name_w.as_ptr(),
                GENERIC_WRITE,
                FILE_SHARE_NONE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };

        if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
            let client_pipe = OwnedHandle::from_file_handle(handle)?;
            return write_and_flush_client(&client_pipe, payload);
        }

        let err = unsafe { GetLastError() };
        match err {
            ERROR_FILE_NOT_FOUND | ERROR_NO_DATA => {
                return Ok(ClientSendOutcome::PipeClosedRetryElection);
            }
            ERROR_PIPE_BUSY => {
                let now = Instant::now();
                if now >= deadline {
                    return Ok(ClientSendOutcome::PipeClosedRetryElection);
                }
                let wait_ms = duration_to_wait_ms(deadline.saturating_duration_since(now)).clamp(1, 50);
                // SAFETY: `pipe_name_w` is NUL-terminated UTF-16.
                let wait_ok = unsafe { WaitNamedPipeW(pipe_name_w.as_ptr(), wait_ms) };
                if wait_ok == 0 {
                    let wait_err = unsafe { GetLastError() };
                    match wait_err {
                        ERROR_FILE_NOT_FOUND | ERROR_NO_DATA => {
                            return Ok(ClientSendOutcome::PipeClosedRetryElection);
                        }
                        ERROR_SEM_TIMEOUT => {}
                        _ => std::thread::sleep(Duration::from_millis(5)),
                    }
                }
            }
            _ => return Err(io::Error::from_raw_os_error(err as i32)),
        }
    }
}

fn write_and_flush_client(client_pipe: &OwnedHandle, payload: &[u8]) -> io::Result<ClientSendOutcome> {
    let mut written_total = 0usize;
    while written_total < payload.len() {
        let mut written = 0u32;
        let chunk = &payload[written_total..];
        // SAFETY: `client_pipe.0` is an open synchronous client pipe handle and `chunk` is valid.
        let ok = unsafe {
            WriteFile(
                client_pipe.0,
                chunk.as_ptr(),
                chunk.len() as u32,
                &mut written,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            if matches!(
                err,
                ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED
            ) {
                return Ok(ClientSendOutcome::PipeClosedRetryElection);
            }
            return Err(io::Error::from_raw_os_error(err as i32));
        }
        if written == 0 {
            return Ok(ClientSendOutcome::PipeClosedRetryElection);
        }
        written_total += written as usize;
    }

    // SAFETY: `client_pipe.0` is an open client pipe handle; blocks until coordinator reads payload.
    // Once the full payload was written by `WriteFile`, pipe-closed errors on flush mean the
    // coordinator already read/disconnected (e.g., client preempted past drain timeout), so do not
    // re-elect and duplicate conversion.
    let flush_ok = unsafe { FlushFileBuffers(client_pipe.0) };
    if flush_ok == 0 {
        let err = unsafe { GetLastError() };
        if matches!(
            err,
            ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED
        ) {
            return Ok(ClientSendOutcome::Delivered);
        }
        return Err(io::Error::from_raw_os_error(err as i32));
    }

    Ok(ClientSendOutcome::Delivered)
}

fn encode_path_payload(file_path: &Path) -> io::Result<Vec<u8>> {
    let path_str = file_path.to_str().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "file path contains non-UTF-8 characters",
        )
    })?;
    let path_bytes = path_str.as_bytes();
    if path_bytes.is_empty() || path_bytes.len() > MAX_PATH_PAYLOAD_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "file path length out of supported range",
        ));
    }
    let len_u32 = path_bytes.len() as u32;
    let mut payload = Vec::with_capacity(4 + path_bytes.len());
    payload.extend_from_slice(&len_u32.to_le_bytes());
    payload.extend_from_slice(path_bytes);
    Ok(payload)
}

fn sanitize_prefix(prefix: &str) -> String {
    let sanitized: String = prefix
        .trim()
        .chars()
        .map(|c| match c {
            '\\' | '/' | '\0' => '_',
            _ => c,
        })
        .collect();
    if sanitized.is_empty() {
        "QuickConvert-batch".to_string()
    } else {
        sanitized
    }
}

fn sanitize_ext(target_ext: &str) -> String {
    let sanitized: String = target_ext
        .trim()
        .trim_start_matches('.')
        .chars()
        .map(|c| match c {
            '.' | '\\' | '/' | '\0' => '_',
            _ => c.to_ascii_lowercase(),
        })
        .collect();
    if sanitized.is_empty() {
        "default".to_string()
    } else {
        sanitized
    }
}

fn to_wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn duration_to_wait_ms(d: Duration) -> u32 {
    if d.is_zero() {
        0
    } else {
        d.as_nanos().div_ceil(1_000_000).min(u32::MAX as u128) as u32
    }
}

fn is_pipe_eof_error(err: &io::Error) -> bool {
    matches!(
        err.raw_os_error().map(|c| c as u32),
        Some(ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED)
    )
}

fn eof_or_unexpected(offset: usize, err: Option<io::Error>) -> io::Result<bool> {
    if offset == 0 {
        Ok(false)
    } else {
        Err(err.unwrap_or_else(|| {
            io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "named pipe closed mid-message",
            )
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_helpers_normalize_extensions_and_prefixes() {
        assert_eq!(sanitize_ext("png"), "png");
        assert_eq!(sanitize_ext(".PNG"), "png");
        assert_eq!(sanitize_ext(" .tar.gz "), "tar_gz");
        assert_eq!(sanitize_ext(".."), "default");
        assert_eq!(sanitize_prefix(r"QuickConvert\test"), "QuickConvert_test");
        assert_eq!(sanitize_prefix("   "), "QuickConvert-batch");
    }

    #[test]
    fn owned_mutex_lock_recovers_from_wait_abandoned() {
        let name = to_wide_nul(&format!(
            r"Local\QuickConvert-abandoned-test-{}",
            std::process::id()
        ));
        let name_clone = name.clone();

        // Keep one handle open in this thread so the kernel object persists across thread exit.
        let keeper = OwnedHandle::from_nullable(unsafe {
            CreateMutexW(std::ptr::null(), FALSE, name.as_ptr())
        })
        .expect("create keeper mutex");

        // Spawn a thread that acquires the mutex and exits without calling ReleaseMutex.
        std::thread::spawn(move || {
            let m = OwnedHandle::from_nullable(unsafe {
                CreateMutexW(std::ptr::null(), FALSE, name_clone.as_ptr())
            })
            .expect("open mutex in abandoning thread");
            let status = unsafe { WaitForSingleObject(m.0, 2000) };
            assert_eq!(status, WAIT_OBJECT_0);
            // Intentionally drop `m` (CloseHandle) WITHOUT ReleaseMutex -> abandons mutex.
        })
        .join()
        .expect("abandoning thread panicked");

        // Acquiring via OwnedMutexLock must treat WAIT_ABANDONED as acquired and ReleaseMutex on drop.
        {
            let lock = OwnedMutexLock::acquire(&keeper, 2000).expect("acquire abandoned mutex");
            drop(lock);
        }
        // Subsequent acquisition must succeed cleanly with WAIT_OBJECT_0 (not stuck).
        let lock2 = OwnedMutexLock::acquire(&keeper, 2000).expect("reacquire after release");
        drop(lock2);
    }

    #[test]
    fn run_batch_handles_empty_and_zero_worker_bound() {
        let cancel = AtomicBool::new(false);
        let empty = run_batch::<_, ()>(Vec::new(), 4, &cancel, |_| Ok(()));
        assert!(empty.is_empty());

        let items = vec![PathBuf::from("a.png"), PathBuf::from("b.png")];
        let res = run_batch(items.clone(), 0, &cancel, |p| Ok(p.to_path_buf()));
        assert_eq!(res.len(), 2);
        assert_eq!(res[0].1.as_ref().unwrap(), &items[0]);
        assert_eq!(res[1].1.as_ref().unwrap(), &items[1]);
    }

    #[test]
    fn write_and_flush_client_treats_post_write_disconnect_as_delivered() {
        let pipe_name = format!(
            r"\\.\pipe\QuickConvert-post-write-disconnect-{}",
            std::process::id()
        );
        let pipe_name_w = to_wide_nul(&pipe_name);
        let server_pipe = OwnedHandle::from_file_handle(unsafe {
            CreateNamedPipeW(
                pipe_name_w.as_ptr(),
                PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                1,
                0,
                PIPE_BUFFER_SIZE_BYTES,
                0,
                std::ptr::null(),
            )
        })
        .expect("create server pipe");
        let event = OwnedHandle::from_nullable(unsafe {
            CreateEventW(std::ptr::null(), TRUE, FALSE, std::ptr::null())
        })
        .expect("create event");

        let client_handle = {
            let conn = start_connect(&server_pipe, &event).expect("arm connect");
            let client_name_w = pipe_name_w.clone();
            let handle = std::thread::spawn(move || {
                let h = OwnedHandle::from_file_handle(unsafe {
                    CreateFileW(
                        client_name_w.as_ptr(),
                        GENERIC_WRITE,
                        FILE_SHARE_NONE,
                        std::ptr::null(),
                        OPEN_EXISTING,
                        0,
                        std::ptr::null_mut(),
                    )
                })
                .expect("client open pipe");
                let payload = encode_path_payload(Path::new(r"C:\test\photo.jpg")).unwrap();
                write_and_flush_client(&h, &payload).expect("write_and_flush_client")
            });

            match conn {
                ConnectState::ConnectedNow => {}
                ConnectState::Pending(armed) => {
                    assert_eq!(unsafe { WaitForSingleObject(event.0, 2000) }, WAIT_OBJECT_0);
                    armed.finish().expect("finish connect");
                }
            }
            handle
        };

        // Read payload and immediately disconnect WITHOUT waiting for EOF, simulating a client
        // preempted between WriteFile and FlushFileBuffers past CLIENT_EOF_DRAIN_TIMEOUT_MS.
        let path = read_client_message(&server_pipe, &event)
            .expect("read message")
            .expect("some path");
        assert_eq!(path, PathBuf::from(r"C:\test\photo.jpg"));
        unsafe {
            DisconnectNamedPipe(server_pipe.0);
        }
        drop(server_pipe);

        let outcome = client_handle.join().expect("client thread panicked");
        assert!(
            matches!(outcome, ClientSendOutcome::Delivered),
            "post-write disconnect during FlushFileBuffers must be treated as Delivered"
        );
    }
}
