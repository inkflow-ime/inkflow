//! The last job handle is owned by InkFlow, never inherited by the worker.
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::System::JobObjects::*;
pub(crate) fn attach(child: &tokio::process::Child) -> Result<OwnedHandle, &'static str> {
    let process = child.raw_handle().ok_or("worker_handle")?;
    // SAFETY: a non-null, newly created job handle is owned exactly once. The
    // process handle is borrowed only while the Child is alive.
    unsafe {
        let raw = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if raw.is_null() {
            return Err("worker_job");
        }
        let job = OwnedHandle::from_raw_handle(raw);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of_val(&limits) as u32,
        ) == 0
            || AssignProcessToJobObject(job.as_raw_handle(), process) == 0
        {
            return Err("worker_job");
        }
        Ok(job)
    }
}
