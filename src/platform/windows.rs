//! Windows: an open handle pins the process object. The PID may be recycled only after every
//! handle closes, so identity read through the handle is always about the same process.

use super::{NativeIdentity, PinnedProcess, PlatformError};
use std::ptr::{null_mut, slice_from_raw_parts};
use std::time::Duration;
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, FILETIME, GetLastError, HANDLE,
    INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, IsProcessCritical, OpenProcess, OpenProcessToken,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess,
    WaitForSingleObject,
};

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: we own this handle and close it exactly once.
        unsafe { CloseHandle(self.0) };
    }
}

pub struct Pinned {
    pid: u32,
    handle: Handle,
}

fn last_error() -> PlatformError {
    // SAFETY: no preconditions.
    match unsafe { GetLastError() } {
        ERROR_INVALID_PARAMETER => PlatformError::NotFound,
        ERROR_ACCESS_DENIED => PlatformError::AccessDenied,
        code => PlatformError::Other(std::io::Error::from_raw_os_error(code as i32).to_string()),
    }
}

fn check(ok: i32) -> Result<(), PlatformError> {
    if ok == 0 { Err(last_error()) } else { Ok(()) }
}

fn open_with(pid: u32, rights: u32) -> Result<Handle, PlatformError> {
    // SAFETY: plain call; a null result is handled.
    let h = unsafe { OpenProcess(rights, 0, pid) };
    if h.is_null() {
        Err(last_error())
    } else {
        Ok(Handle(h))
    }
}

fn identity_of(process: &Handle) -> Result<NativeIdentity, PlatformError> {
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: live handle, valid out-pointers.
    check(unsafe {
        GetProcessTimes(process.0, &mut created, &mut exited, &mut kernel, &mut user)
    })?;
    Ok(NativeIdentity {
        creation: u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime),
        owner: owner_sid(process)?,
    })
}

fn owner_sid(process: &Handle) -> Result<String, PlatformError> {
    let mut token = null_mut();
    // SAFETY: live handle, valid out-pointer.
    check(unsafe { OpenProcessToken(process.0, TOKEN_QUERY, &mut token) })?;
    let token = Handle(token);
    // TOKEN_USER plus the largest possible SID (68 bytes) fits; u64 gives pointer alignment.
    let mut buffer = [0u64; 32];
    let mut needed = 0;
    // SAFETY: the buffer is aligned for TOKEN_USER and its true size is passed.
    check(unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
            &mut needed,
        )
    })?;
    let mut wide = null_mut();
    // SAFETY: on success the buffer holds a TOKEN_USER whose SID pointer aims into it.
    check(unsafe {
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        ConvertSidToStringSidW(user.User.Sid, &mut wide)
    })?;
    // SAFETY: the API returned a NUL-terminated string that we must release with LocalFree.
    unsafe {
        let len = (0..).take_while(|&i| *wide.add(i) != 0).count();
        let sid = String::from_utf16_lossy(&*slice_from_raw_parts(wide, len));
        LocalFree(wide.cast());
        Ok(sid)
    }
}

pub fn probe(pid: u32) -> Option<NativeIdentity> {
    identity_of(&open_with(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok()?).ok()
}

pub fn current_name(_pid: u32) -> Option<String> {
    None
}

pub fn parent_pid(pid: u32) -> Option<u32> {
    // SAFETY: the snapshot handle is checked and owned; dwSize is set as documented.
    unsafe {
        let raw = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if raw == INVALID_HANDLE_VALUE {
            return None;
        }
        let snapshot = Handle(raw);
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot.0, &mut entry);
        while more != 0 {
            if entry.th32ProcessID == pid {
                return Some(entry.th32ParentProcessID);
            }
            more = Process32NextW(snapshot.0, &mut entry);
        }
        None
    }
}

impl Pinned {
    pub fn open(pid: u32) -> Result<Self, PlatformError> {
        let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE;
        let pinned = Self {
            pid,
            handle: open_with(pid, rights)?,
        };
        pinned.ensure_alive()?;
        Ok(pinned)
    }

    /// A handle can be opened to a process that has exited but is still referenced.
    fn ensure_alive(&self) -> Result<(), PlatformError> {
        if self.wait_exit(Duration::ZERO)? {
            Err(PlatformError::NotFound)
        } else {
            Ok(())
        }
    }
}

impl PinnedProcess for Pinned {
    fn identity(&self) -> Result<NativeIdentity, PlatformError> {
        let id = identity_of(&self.handle);
        self.ensure_alive()?;
        id
    }

    fn current_name(&self) -> Result<Option<String>, PlatformError> {
        Ok(None)
    }

    fn protection(&self) -> Result<Option<String>, PlatformError> {
        let (mut critical, mut session) = (0, 0);
        // SAFETY: live handle, valid out-pointers. The handle keeps the PID from recycling.
        check(unsafe { IsProcessCritical(self.handle.0, &mut critical) })?;
        check(unsafe { ProcessIdToSessionId(self.pid, &mut session) })?;
        Ok(if critical != 0 {
            Some("critical Windows process".into())
        } else if session == 0 {
            Some("Windows service session".into())
        } else {
            None
        })
    }

    fn terminate(&self) -> Result<(), PlatformError> {
        // SAFETY: live handle opened with PROCESS_TERMINATE.
        let result = check(unsafe { TerminateProcess(self.handle.0, 1) });
        // Windows answers "access denied" for a process that has just exited.
        if result == Err(PlatformError::AccessDenied) {
            self.ensure_alive()?;
        }
        result
    }

    fn wait_exit(&self, timeout: Duration) -> Result<bool, PlatformError> {
        let ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX - 1);
        // SAFETY: live handle opened with PROCESS_SYNCHRONIZE.
        match unsafe { WaitForSingleObject(self.handle.0, ms) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(last_error()),
        }
    }
}
