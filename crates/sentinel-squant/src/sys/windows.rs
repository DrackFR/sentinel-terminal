//! Windows Job Object of one sandboxed process tree (memory ceiling, CPU hard cap, process
//! count, kill-on-close). Every kernel handle is held by an owning type closed exactly once.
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

/// An owned kernel handle, closed exactly once on drop.
struct OwnedHandle(HANDLE);

impl OwnedHandle {
    fn new(handle: HANDLE) -> Option<Self> {
        (!handle.is_null() && handle != INVALID_HANDLE_VALUE).then_some(Self(handle))
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a valid handle owned by this value (checked in `new`) and is
        // closed here exactly once; nothing else holds a copy of it.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Host-owned job of one sandboxed process tree; dropping it kills every process in it.
pub(crate) struct JobObject(OwnedHandle);

// SAFETY: a Windows kernel handle is a process-wide value usable from any thread; the job
// functions called on it are thread-safe and the handle is closed exactly once.
unsafe impl Send for JobObject {}
// SAFETY: as above; `&JobObject` only allows `assign`/`terminate`, which the kernel serializes.
unsafe impl Sync for JobObject {}

impl std::fmt::Debug for JobObject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("JobObject")
    }
}

impl JobObject {
    /// Creates an anonymous job: job-wide memory ceiling (`0` = none), CPU hard cap in percent
    /// (`0` or `>= 100` = none), active-process limit, kill-on-close, no breakaway.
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
        // SAFETY: the job handle is live; `limits` is a fully initialised struct that outlives
        // the call and the length passed is exactly its size.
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

    /// Puts a live child into the job.
    pub(crate) fn assign(&self, child: &tokio::process::Child) -> Result<(), SQuantError> {
        let process: HANDLE = child
            .raw_handle()
            .map(|h| h.cast())
            .ok_or_else(|| SQuantError::Spawn("process exited before it was confined".into()))?;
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
