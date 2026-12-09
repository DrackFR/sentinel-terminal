//! Host-owned Windows Job Object of one sandboxed process tree (review finding I1).
//!
//! The ONLY Windows FFI of this crate, and with `shm.rs` one of exactly two modules allowed to
//! use `unsafe`. The host creates the job with a process-tree memory limit, an active-process
//! limit, a CPU hard cap, `KILL_ON_JOB_CLOSE` and `DIE_ON_UNHANDLED_EXCEPTION`, assigns the worker
//! while it is still suspended (created with `CREATE_SUSPENDED`: no instruction of the child runs
//! outside the job), gives it a restrictive process DACL first, then resumes it, and keeps the
//! only job handle. Children of the worker inherit the job and
//! cannot break away. Timeout and cancellation terminate the whole job; dropping the handle (or a
//! host crash) kills every process still in it.
#![allow(unsafe_code)]

use std::os::windows::io::RawHandle;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectCpuRateControlInformation,
    JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
    JOBOBJECT_CPU_RATE_CONTROL_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_CPU_RATE_CONTROL_ENABLE, JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
    JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
    JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

use crate::SQuantError;

/// Owned job handle; closing it kills every process still in the job.
pub(crate) struct JobObject(HANDLE);

// SAFETY: a Windows kernel handle is a process-wide value usable from any thread; the
// functions called on it are thread-safe and the handle is closed exactly once (in `Drop`).
unsafe impl Send for JobObject {}
// SAFETY: as above; `&JobObject` only allows `assign`/`terminate`, which the kernel serializes.
unsafe impl Sync for JobObject {}

impl std::fmt::Debug for JobObject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("JobObject")
    }
}

fn last_error(what: &str) -> SQuantError {
    SQuantError::Spawn(format!("{what}: {}", std::io::Error::last_os_error()))
}

impl JobObject {
    /// Creates an anonymous job with the given ceilings.
    pub(crate) fn new(
        memory_bytes: u64,
        cpu_percent: u8,
        active_processes: u32,
    ) -> Result<Self, SQuantError> {
        // SAFETY: null security attributes and a null name are documented as valid; the
        // returned handle is checked before use and owned by `Self`.
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(last_error("CreateJobObjectW"));
        }
        let job = Self(handle);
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
        // SAFETY: `limits` is a fully initialised JOBOBJECT_EXTENDED_LIMIT_INFORMATION that
        // outlives the call, and the length passed is exactly its size.
        let ok = unsafe {
            SetInformationJobObject(
                job.0,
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
            // SAFETY: `rate` is initialised (CpuRate is the active union member for these
            // flags), outlives the call, and the length is exactly its size.
            let ok = unsafe {
                SetInformationJobObject(
                    job.0,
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

    /// Assigns a process (by its raw handle, borrowed from the owning `Child`).
    pub(crate) fn assign(&self, process: RawHandle) -> Result<(), SQuantError> {
        // SAFETY: `self.0` is a live job handle; `process` is a live process handle owned by
        // the caller's `Child`, which outlives this call.
        let ok = unsafe { AssignProcessToJobObject(self.0, process.cast()) };
        if ok == 0 {
            return Err(last_error("AssignProcessToJobObject"));
        }
        Ok(())
    }

    /// Terminates every process in the job.
    pub(crate) fn terminate(&self) {
        // SAFETY: `self.0` is a live job handle owned by `self`.
        let _ = unsafe { TerminateJobObject(self.0, 137) };
    }
}

impl Drop for JobObject {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by `self` and closed exactly once; KILL_ON_JOB_CLOSE then
        // terminates any process still in the job.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn size_of_u32<T>() -> u32 {
    u32::try_from(std::mem::size_of::<T>()).unwrap_or(u32::MAX)
}

/// Access the current user and OWNER RIGHTS keep on a sandboxed process (§4.1 A2-r3 MF-3):
/// `SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION`.
const SANDBOX_PROCESS_ACCESS: u32 = 0x0010_0000 | 0x0000_1000;

/// Replaces the DACL of a (still suspended) sandboxed process with a protected DACL granting
/// the current user SID and the OWNER RIGHTS SID (`S-1-3-4`, which removes the owner's
/// implicit `READ_CONTROL`/`WRITE_DAC`) only `SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION`.
/// Another process of the same user then cannot open it for `PROCESS_DUP_HANDLE`,
/// `PROCESS_VM_*`, `PROCESS_CREATE_THREAD`, `PROCESS_TERMINATE` or `WRITE_DAC`; the host keeps
/// the full-access handle `CreateProcessW` returned.
pub(crate) fn protect_process(process: RawHandle) -> Result<(), SQuantError> {
    use windows_sys::Win32::Security::Authorization::{SetSecurityInfo, SE_KERNEL_OBJECT};
    use windows_sys::Win32::Security::{
        AddAccessAllowedAce, CreateWellKnownSid, GetLengthSid, GetTokenInformation, InitializeAcl,
        TokenUser, WinCreatorOwnerRightsSid, ACL, ACL_REVISION, DACL_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION, TOKEN_QUERY, TOKEN_USER,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: the pseudo handle of the current process is always valid; `token` receives an
    // owned handle that is closed below.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) } == 0 {
        return Err(last_error("OpenProcessToken"));
    }
    // u64 storage keeps the TOKEN_USER/SID buffers suitably aligned.
    let mut user_buf = [0u64; 64];
    let mut needed = 0u32;
    // SAFETY: `token` is live; the buffer is writable for the length passed.
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            user_buf.as_mut_ptr().cast(),
            size_of_u32::<[u64; 64]>(),
            &raw mut needed,
        )
    };
    // SAFETY: `token` is owned here and closed exactly once.
    let _ = unsafe { CloseHandle(token) };
    if ok == 0 {
        return Err(last_error("GetTokenInformation(TokenUser)"));
    }
    // SAFETY: on success the buffer starts with an initialised TOKEN_USER whose SID pointer
    // points into the same buffer, which outlives every use below.
    let user_sid = unsafe { (*user_buf.as_ptr().cast::<TOKEN_USER>()).User.Sid };

    let mut owner_rights = [0u64; 16];
    let mut owner_len = size_of_u32::<[u64; 16]>();
    // SAFETY: the output buffer is writable for `owner_len` bytes; no domain SID is needed.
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

    let mut acl_buf = [0u64; 64];
    // SAFETY: both SIDs are valid (initialised above).
    let sid_bytes = unsafe { GetLengthSid(user_sid) + GetLengthSid(owner_sid) };
    let acl_len = 8 + 2 * (8 + sid_bytes);
    if acl_len > size_of_u32::<[u64; 64]>() {
        return Err(SQuantError::Spawn("process DACL too large".into()));
    }
    let acl = acl_buf.as_mut_ptr().cast::<ACL>();
    // SAFETY: `acl` points at a zeroed, 8-byte aligned buffer of at least `acl_len` bytes that
    // outlives the SetSecurityInfo call; the SIDs are valid.
    let ok = unsafe {
        InitializeAcl(acl, acl_len, ACL_REVISION) != 0
            && AddAccessAllowedAce(acl, ACL_REVISION, SANDBOX_PROCESS_ACCESS, user_sid) != 0
            && AddAccessAllowedAce(acl, ACL_REVISION, SANDBOX_PROCESS_ACCESS, owner_sid) != 0
    };
    if !ok {
        return Err(last_error("building the process DACL"));
    }
    // SAFETY: `process` is a live full-access handle owned by the caller's `Child`; the ACL is
    // initialised and outlives the call; owner, group and SACL are left unchanged (null).
    let status = unsafe {
        SetSecurityInfo(
            process.cast(),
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

/// Resumes the thread(s) of a process created with `CREATE_SUSPENDED`, after it got its DACL
/// and its Job Object (§4.1 fallback of `PROC_THREAD_ATTRIBUTE_JOB_LIST`).
pub(crate) fn resume_process(pid: u32) -> Result<(), SQuantError> {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
    };
    use windows_sys::Win32::System::Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};

    // SAFETY: plain snapshot request; the returned handle is checked and closed below.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(last_error("CreateToolhelp32Snapshot"));
    }
    let mut entry = THREADENTRY32 {
        dwSize: size_of_u32::<THREADENTRY32>(),
        ..Default::default()
    };
    let mut resumed = 0usize;
    let mut failure = None;
    // SAFETY: `snapshot` is live; `entry` is initialised with its size as the API requires.
    let mut more = unsafe { Thread32First(snapshot, &raw mut entry) } != 0;
    while more {
        if entry.th32OwnerProcessID == pid {
            // SAFETY: plain open by thread id; the handle is checked and closed.
            let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
            if thread.is_null() {
                failure = Some(last_error("OpenThread"));
            } else {
                // SAFETY: `thread` is a live handle with THREAD_SUSPEND_RESUME access.
                if unsafe { ResumeThread(thread) } == u32::MAX {
                    failure = Some(last_error("ResumeThread"));
                } else {
                    resumed += 1;
                }
                // SAFETY: owned handle, closed exactly once.
                let _ = unsafe { CloseHandle(thread) };
            }
        }
        // SAFETY: as for Thread32First.
        more = unsafe { Thread32Next(snapshot, &raw mut entry) } != 0;
    }
    // SAFETY: owned snapshot handle, closed exactly once.
    let _ = unsafe { CloseHandle(snapshot) };
    match (resumed, failure) {
        (0, Some(e)) => Err(e),
        (0, None) => Err(SQuantError::Spawn("suspended worker has no thread".into())),
        _ => Ok(()),
    }
}
