//! Windows primitives of the sandbox (SPEC-0009 §4.1, §4.14): the host-owned Job Object of a
//! sandboxed process tree, the restrictive process DACL, and resuming a child created suspended.
//!
//! Every function here takes owned or borrowed safe values (`&tokio::process::Child`, a PID,
//! limits) and every kernel handle it creates is held by an owning type whose `Drop` closes it
//! exactly once.
#![allow(unsafe_code)]
#![deny(
    clippy::undocumented_unsafe_blocks,
    clippy::multiple_unsafe_ops_per_block
)]

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectCpuRateControlInformation,
    JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
    JOBOBJECT_CPU_RATE_CONTROL_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_CPU_RATE_CONTROL_ENABLE, JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
    JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
    JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

use crate::SQuantError;

fn last_error(what: &str) -> SQuantError {
    SQuantError::Spawn(format!("{what}: {}", std::io::Error::last_os_error()))
}

fn size_of_u32<T>() -> u32 {
    u32::try_from(std::mem::size_of::<T>()).unwrap_or(u32::MAX)
}

/// An owned kernel handle, closed exactly once on drop. Neither `Copy` nor `Clone`.
struct OwnedHandle(HANDLE);

impl OwnedHandle {
    /// Takes ownership of a handle returned by a creating call; `None` for null/invalid.
    fn new(handle: HANDLE) -> Option<Self> {
        (!handle.is_null() && handle != INVALID_HANDLE_VALUE).then_some(Self(handle))
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a valid handle owned by this value (checked in `new`); it is
        // closed here exactly once, and nothing else holds a copy of it.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// The process handle of a live child, borrowed from its owning `tokio::process::Child`.
fn child_handle(child: &tokio::process::Child) -> Result<HANDLE, SQuantError> {
    child
        .raw_handle()
        .map(|h| h.cast())
        .ok_or_else(|| SQuantError::Spawn("worker exited before it was confined".into()))
}

/// Host-owned job of one sandboxed process tree; closing it kills every process still in it.
pub(crate) struct JobObject(OwnedHandle);

// SAFETY: a Windows kernel handle is a process-wide value usable from any thread; the job
// functions called on it are thread-safe and the handle is closed exactly once (`OwnedHandle`).
unsafe impl Send for JobObject {}
// SAFETY: as above; `&JobObject` only allows `assign`/`terminate`, which the kernel serializes.
unsafe impl Sync for JobObject {}

impl std::fmt::Debug for JobObject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("JobObject")
    }
}

impl JobObject {
    /// Creates an anonymous job: memory ceiling, CPU hard cap, active-process limit,
    /// `KILL_ON_JOB_CLOSE`, `DIE_ON_UNHANDLED_EXCEPTION`, no breakaway.
    pub(crate) fn new(
        memory_bytes: u64,
        cpu_percent: u8,
        active_processes: u32,
    ) -> Result<Self, SQuantError> {
        // SAFETY: null security attributes and a null name are documented as valid; the
        // returned handle is checked and owned below.
        let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        let job = Self(OwnedHandle::new(raw).ok_or_else(|| last_error("CreateJobObjectW"))?);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION
            | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
            | if memory_bytes > 0 {
                JOB_OBJECT_LIMIT_JOB_MEMORY
            } else {
                0
            };
        limits.BasicLimitInformation.ActiveProcessLimit = active_processes.max(1);
        limits.JobMemoryLimit = usize::try_from(memory_bytes).unwrap_or(usize::MAX);
        // SAFETY: `job.0.0` is a live job handle; `limits` is a fully initialised
        // JOBOBJECT_EXTENDED_LIMIT_INFORMATION that outlives the call, and the length passed is
        // exactly its size.
        let ok = unsafe {
            SetInformationJobObject(
                job.0 .0,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                size_of_u32::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>(),
            )
        };
        if ok == 0 {
            return Err(last_error("SetInformationJobObject(limits)"));
        }
        if (1..100).contains(&cpu_percent) {
            let mut rate = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION {
                ControlFlags: JOB_OBJECT_CPU_RATE_CONTROL_ENABLE
                    | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
                ..Default::default()
            };
            rate.Anonymous.CpuRate = u32::from(cpu_percent) * 100;
            // SAFETY: `rate` is initialised (CpuRate is the union member these flags select),
            // outlives the call, and the length is exactly its size; the job handle is live.
            let ok = unsafe {
                SetInformationJobObject(
                    job.0 .0,
                    JobObjectCpuRateControlInformation,
                    std::ptr::from_ref(&rate).cast(),
                    size_of_u32::<JOBOBJECT_CPU_RATE_CONTROL_INFORMATION>(),
                )
            };
            if ok == 0 {
                return Err(last_error("SetInformationJobObject(cpu)"));
            }
        }
        Ok(job)
    }

    /// Puts a (suspended) child into the job.
    pub(crate) fn assign(&self, child: &tokio::process::Child) -> Result<(), SQuantError> {
        let process = child_handle(child)?;
        // SAFETY: the job handle is live (owned by `self`); `process` is the live process handle
        // owned by `child`, which the caller borrows for the duration of this call.
        let ok = unsafe { AssignProcessToJobObject(self.0 .0, process) };
        if ok == 0 {
            return Err(last_error("AssignProcessToJobObject"));
        }
        Ok(())
    }

    /// Terminates every process in the job.
    pub(crate) fn terminate(&self) {
        // SAFETY: the job handle is live and owned by `self`.
        let _ = unsafe { TerminateJobObject(self.0 .0, 137) };
    }
}

/// Access the current user and OWNER RIGHTS keep on a sandboxed process (§4.1 A2-r3 MF-3):
/// `SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION`.
const SANDBOX_PROCESS_ACCESS: u32 = 0x0010_0000 | 0x0000_1000;

/// Replaces the DACL of a (still suspended) child with a protected DACL granting the current
/// user SID and the OWNER RIGHTS SID (`S-1-3-4`, which removes the owner's implicit
/// `READ_CONTROL`/`WRITE_DAC`) only `SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION`. The host
/// keeps the full-access handle the child was created with.
pub(crate) fn protect_process(child: &tokio::process::Child) -> Result<(), SQuantError> {
    use windows_sys::Win32::Security::Authorization::{SetSecurityInfo, SE_KERNEL_OBJECT};
    use windows_sys::Win32::Security::{
        AddAccessAllowedAce, CreateWellKnownSid, GetLengthSid, GetTokenInformation, InitializeAcl,
        TokenUser, WinCreatorOwnerRightsSid, ACL, ACL_REVISION, DACL_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION, TOKEN_QUERY, TOKEN_USER,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let process = child_handle(child)?;
    let mut raw_token: HANDLE = std::ptr::null_mut();
    // SAFETY: the pseudo handle of the current process needs no closing and is always valid.
    let me = unsafe { GetCurrentProcess() };
    // SAFETY: `me` is valid; `raw_token` is a valid out-pointer for the call's duration.
    let opened = unsafe { OpenProcessToken(me, TOKEN_QUERY, &raw mut raw_token) };
    if opened == 0 {
        return Err(last_error("OpenProcessToken"));
    }
    let token = OwnedHandle::new(raw_token).ok_or_else(|| last_error("OpenProcessToken"))?;
    // u64 storage keeps the TOKEN_USER and SID buffers suitably aligned.
    let mut user_buf = [0u64; 64];
    let mut needed = 0u32;
    // SAFETY: `token.0` is live; the buffer is writable for the length passed; `needed` is a
    // valid out-pointer.
    let ok = unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            user_buf.as_mut_ptr().cast(),
            size_of_u32::<[u64; 64]>(),
            &raw mut needed,
        )
    };
    drop(token);
    if ok == 0 {
        return Err(last_error("GetTokenInformation(TokenUser)"));
    }
    // SAFETY: on success the buffer starts with an initialised TOKEN_USER whose SID pointer
    // points into the same buffer, which lives until the end of this function.
    let user_sid = unsafe { (*user_buf.as_ptr().cast::<TOKEN_USER>()).User.Sid };

    let mut owner_rights = [0u64; 16];
    let mut owner_len = size_of_u32::<[u64; 16]>();
    // SAFETY: the output buffer is writable for `owner_len` bytes; no domain SID is needed for
    // this well-known SID; `owner_len` is a valid in/out pointer.
    let ok = unsafe {
        CreateWellKnownSid(
            WinCreatorOwnerRightsSid,
            std::ptr::null_mut(),
            owner_rights.as_mut_ptr().cast(),
            &raw mut owner_len,
        )
    };
    if ok == 0 {
        return Err(last_error("CreateWellKnownSid(OWNER RIGHTS)"));
    }
    let owner_sid = owner_rights.as_mut_ptr().cast();

    // SAFETY: `user_sid` is a valid SID (initialised by GetTokenInformation above).
    let user_len = unsafe { GetLengthSid(user_sid) };
    // SAFETY: `owner_sid` is a valid SID (initialised by CreateWellKnownSid above).
    let owner_sid_len = unsafe { GetLengthSid(owner_sid) };
    let acl_len = 8 + 2 * 8 + user_len + owner_sid_len;
    let mut acl_buf = [0u64; 64];
    if acl_len > size_of_u32::<[u64; 64]>() {
        return Err(SQuantError::Spawn("process DACL too large".into()));
    }
    let acl = acl_buf.as_mut_ptr().cast::<ACL>();
    // SAFETY: `acl` points at a zeroed, 8-byte aligned buffer of at least `acl_len` bytes that
    // lives until the end of this function.
    if unsafe { InitializeAcl(acl, acl_len, ACL_REVISION) } == 0 {
        return Err(last_error("InitializeAcl"));
    }
    // SAFETY: `acl` was initialised above and has room for this ACE; `user_sid` is valid.
    if unsafe { AddAccessAllowedAce(acl, ACL_REVISION, SANDBOX_PROCESS_ACCESS, user_sid) } == 0 {
        return Err(last_error("AddAccessAllowedAce(user)"));
    }
    // SAFETY: as above, for the OWNER RIGHTS SID.
    if unsafe { AddAccessAllowedAce(acl, ACL_REVISION, SANDBOX_PROCESS_ACCESS, owner_sid) } == 0 {
        return Err(last_error("AddAccessAllowedAce(owner rights)"));
    }
    // SAFETY: `process` is the live full-access handle owned by `child` (borrowed for this
    // call); the ACL is initialised and outlives the call; owner, group and SACL are unchanged.
    let status = unsafe {
        SetSecurityInfo(
            process,
            SE_KERNEL_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            acl,
            std::ptr::null(),
        )
    };
    if status != 0 {
        return Err(SQuantError::Spawn(format!(
            "SetSecurityInfo(process DACL): {}",
            std::io::Error::from_raw_os_error(i32::try_from(status).unwrap_or(i32::MAX))
        )));
    }
    Ok(())
}

/// Whether a child is inside some Job Object (`IsProcessInJob`), for tests and diagnostics.
pub(crate) fn is_in_job(child: &tokio::process::Child) -> Result<bool, SQuantError> {
    use windows_sys::Win32::System::JobObjects::IsProcessInJob;
    let process = child_handle(child)?;
    let mut result = 0;
    // SAFETY: `process` is live (borrowed from `child`); a null job asks "any job"; `result` is
    // a valid out-pointer.
    let ok = unsafe { IsProcessInJob(process, std::ptr::null_mut(), &raw mut result) };
    if ok == 0 {
        return Err(last_error("IsProcessInJob"));
    }
    Ok(result != 0)
}

/// Resumes the thread(s) of a child created with `CREATE_SUSPENDED`, after it got its DACL and
/// its Job Object (§4.1 fallback of `PROC_THREAD_ATTRIBUTE_JOB_LIST`).
pub(crate) fn resume_process(pid: u32) -> Result<(), SQuantError> {
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
    };
    use windows_sys::Win32::System::Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};

    // SAFETY: a plain snapshot request; the returned handle is checked and owned below.
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    let snapshot = OwnedHandle::new(raw).ok_or_else(|| last_error("CreateToolhelp32Snapshot"))?;
    let mut entry = THREADENTRY32 {
        dwSize: size_of_u32::<THREADENTRY32>(),
        ..Default::default()
    };
    let mut resumed = 0usize;
    let mut failure = None;
    // SAFETY: the snapshot handle is live; `entry` is initialised with its size as required.
    let mut more = unsafe { Thread32First(snapshot.0, &raw mut entry) } != 0;
    while more {
        if entry.th32OwnerProcessID == pid {
            // SAFETY: a plain open by thread id; the returned handle is checked and owned.
            let raw_thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
            match OwnedHandle::new(raw_thread) {
                None => failure = Some(last_error("OpenThread")),
                Some(thread) => {
                    // SAFETY: `thread.0` is a live handle with THREAD_SUSPEND_RESUME access.
                    if unsafe { ResumeThread(thread.0) } == u32::MAX {
                        failure = Some(last_error("ResumeThread"));
                    } else {
                        resumed += 1;
                    }
                }
            }
        }
        // SAFETY: as for Thread32First.
        more = unsafe { Thread32Next(snapshot.0, &raw mut entry) } != 0;
    }
    match (resumed, failure) {
        (0, Some(e)) => Err(e),
        (0, None) => Err(SQuantError::Spawn("suspended worker has no thread".into())),
        _ => Ok(()),
    }
}
