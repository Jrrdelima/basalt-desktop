//! Process trees: which processes there are, which of them belong together, and on Windows the job object that holds a
//! tree. The Manager ends an engine with these, the Agent the commands it runs.
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

/// One process of this machine.
#[derive(Debug, Clone, Default)]
pub struct Proc {
    pub pid: u32,
    pub parent: Option<u32>,
    /// Seconds since the epoch: with the pid it names one process, whatever reuses the pid later.
    pub start: u64,
    /// The user it runs as, as the system names users.
    pub user: Option<String>,
    pub name: OsString,
    pub exe: Option<PathBuf>,
    pub cmd: Vec<OsString>,
}

/// Every process of this machine (threads left out).
pub fn snapshot() -> Vec<Proc> {
    let Ok(mut sys) = System::new() else { return Vec::new() };
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .with_cmd(UpdateKind::Always)
            .with_exe(UpdateKind::Always)
            .with_user(UpdateKind::Always),
    );
    sys.processes()
        .values()
        .filter(|p| p.thread_kind().is_none())
        .map(|p| Proc {
            pid: p.pid().as_u32(),
            parent: p.parent().map(|pp| pp.as_u32()),
            start: p.start_time(),
            user: p.user_id().map(|u| format!("{u:?}")),
            name: p.name().to_os_string(),
            exe: p.exe().map(Path::to_path_buf),
            cmd: p.cmd().to_vec(),
        })
        .collect()
}

pub fn find(procs: &[Proc], pid: u32) -> Option<&Proc> {
    procs.iter().find(|p| p.pid == pid)
}

/// `root` and everything under it, as (pid, start time), whatever process group each one is in.
pub fn tree(procs: &[Proc], root: u32) -> Vec<(u32, u64)> {
    let Some(r) = find(procs, root) else { return Vec::new() };
    let mut out = vec![(r.pid, r.start)];
    let mut i = 0;
    while i < out.len() {
        let (pid, start) = out[i];
        for c in procs {
            if c.parent == Some(pid) && c.start >= start && !out.iter().any(|(p, _)| *p == c.pid) {
                out.push((c.pid, c.start));
            }
        }
        i += 1;
    }
    out
}

/// `root` (a pid and its start time, if that process still runs) and every process whose environment holds `mark`
/// ("NAME=value"), each with everything under it. A child inherits the environment, so the mark finds a process after
/// everything between it and the root has ended and whatever group or session it went to. macOS shows no environment
/// for its own programs: there the root and what is under it count.
pub fn marked(root: (u32, u64), mark: &str) -> Vec<(u32, u64)> {
    let Ok(mut sys) = System::new() else { return Vec::new() };
    let what = ProcessRefreshKind::nothing().with_environ(UpdateKind::Always);
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, what);
    let (mut procs, mut roots) = (Vec::new(), Vec::new());
    for p in sys.processes().values().filter(|p| p.thread_kind().is_none()) {
        let (pid, start) = (p.pid().as_u32(), p.start_time());
        if (pid, start) == root || p.environ().iter().any(|e| e == mark) {
            roots.push(pid);
        }
        procs.push(Proc { pid, parent: p.parent().map(|p| p.as_u32()), start, ..Proc::default() });
    }
    let mut out = Vec::new();
    for t in roots.into_iter().flat_map(|r| tree(&procs, r)) {
        if !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// When process `pid` started, in the seconds `Proc::start` counts.
pub fn started(pid: u32) -> Option<u64> {
    let mut sys = System::new().ok()?;
    let pid = sysinfo::Pid::from_u32(pid);
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing());
    sys.process(pid).map(sysinfo::Process::start_time)
}

/// Whether the process with this pid and start time still runs.
pub fn alive(procs: &[Proc], (pid, start): (u32, u64)) -> bool {
    find(procs, pid).is_some_and(|p| p.start == start)
}

/// How a process is started that is to be put in a job: CREATE_NO_WINDOW | CREATE_SUSPENDED.
#[cfg(windows)]
pub const IN_A_JOB: u32 = 0x0800_0000 | 0x0000_0004;

/// Put `child`, started with `IN_A_JOB`, in a private job and let it run: nothing it starts escapes the job, which ends
/// its members when its last handle (the one answered) closes.
#[cfg(windows)]
pub fn job(child: &tokio::process::Child) -> std::io::Result<std::os::windows::io::OwnedHandle> {
    let job = kill_on_close(child)?;
    resume(child.id().unwrap_or(0))?;
    Ok(job)
}

#[cfg(windows)]
fn kill_on_close(child: &tokio::process::Child) -> std::io::Result<std::os::windows::io::OwnedHandle> {
    use std::io::Error;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::JobObjects::*;

    let process = child.raw_handle().ok_or_else(|| Error::other("it ended before it could run"))?;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    // no BREAKAWAY_OK: nothing under the process can leave the job
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: the job is unnamed and non-inheritable. Transfer its only handle to OwnedHandle.
    // The child owns the borrowed process handle and limits lives through SetInformationJobObject.
    unsafe {
        let raw = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if raw.is_null() {
            return Err(Error::last_os_error());
        }
        let job = OwnedHandle::from_raw_handle(raw);
        if SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&limits).cast(),
            std::mem::size_of_val(&limits) as u32,
        ) == 0
            || AssignProcessToJobObject(job.as_raw_handle(), process) == 0
        {
            return Err(Error::last_os_error());
        }
        Ok(job)
    }
}

/// Resume the threads of the suspended process `pid` (a new process has one).
#[cfg(windows)]
fn resume(pid: u32) -> std::io::Result<()> {
    use std::io::Error;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    use windows_sys::Win32::System::Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};

    // SAFETY: every handle is checked and owned; the entry's size is set before the first call.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snap == INVALID_HANDLE_VALUE {
            return Err(Error::last_os_error());
        }
        let snap = OwnedHandle::from_raw_handle(snap);
        let mut e = THREADENTRY32 { dwSize: std::mem::size_of::<THREADENTRY32>() as u32, ..Default::default() };
        let mut resumed = 0;
        let mut more = Thread32First(snap.as_raw_handle(), &mut e) != 0;
        while more {
            if e.th32OwnerProcessID == pid {
                let t = OpenThread(THREAD_SUSPEND_RESUME, 0, e.th32ThreadID);
                if t.is_null() {
                    return Err(Error::last_os_error());
                }
                let t = OwnedHandle::from_raw_handle(t);
                if ResumeThread(t.as_raw_handle()) == u32::MAX {
                    return Err(Error::last_os_error());
                }
                resumed += 1;
            }
            more = Thread32Next(snap.as_raw_handle(), &mut e) != 0;
        }
        if resumed == 0 {
            return Err(Error::other("the process has no thread to resume"));
        }
        Ok(())
    }
}
