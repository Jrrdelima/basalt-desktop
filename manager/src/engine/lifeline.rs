//! An engine the Manager starts ends with the Manager, however the Manager ends (SIGKILL, a crash, the app quitting,
//! a logout), and an engine an earlier Manager of this install left running is stopped when the Manager starts.
//!
//! * Linux: the engine gets PR_SET_PDEATHSIG = SIGKILL. The kernel ties that signal to the thread that forked the
//!   child, so every engine is started by one anchor thread that lives as long as the Manager. The engine's server
//!   puts its own engine process and vision helper under the same kind of lifeline, so they follow it.
//! * macOS has no death signal: a small watcher (`basalt-manager engine-watch`) reads a pipe only the Manager holds
//!   and, once the pipe closes, stops the engine and everything under it.
//! * Windows: the engine starts suspended, joins a job that kills its members when the last handle closes (the only
//!   handle is the Manager's), and only then runs, so none of its children can start outside the job.
//! * Everywhere: the engine gets its own process group, so a terminal's Ctrl+C reaches the Manager, which stops the
//!   engine the clean way.
//!
//! The startup sweep recognises an engine by what it runs, not by a stored pid: a server process of this user, run
//! from this install's engines folder, with no live Manager above it. A recycled pid can't match that, and the sweep
//! also finds engines that Managers without the lifeline left behind.
use std::path::Path;
use std::time::{Duration, Instant};

use basalt_common::tree::{alive, find, snapshot, tree, Proc};

/// How long a stopped engine gets to end on its own before it is killed.
pub const GRACE: Duration = Duration::from_secs(10);

/// Its program, or one of its first two words (a venv's Python resolves outside the folder, so its command's first
/// word is what lies there), is in `engines`.
fn from_engines(p: &Proc, engines: &Path) -> bool {
    p.exe.as_deref().is_some_and(|e| e.starts_with(engines))
        || p.cmd.iter().take(2).any(|a| Path::new(a).starts_with(engines))
}

/// It runs as the engine's server: `basalt serve`, the Python server it becomes, or the engine process under that.
fn serves(p: &Proc) -> bool {
    p.cmd.iter().any(|a| a == "serve" || a == "serve.server" || a == "--serve")
}

fn is_manager(p: &Proc) -> bool {
    let stem = |s: &std::ffi::OsStr| Path::new(s).file_stem().is_some_and(|n| n == "basalt-manager");
    stem(&p.name) || p.exe.as_deref().and_then(Path::file_name).is_some_and(stem)
}

/// A live Manager is `p`'s parent or above it. A parent that started after its child is another process that took a
/// dead parent's pid, so the walk ends there.
fn under_manager(procs: &[Proc], p: &Proc) -> bool {
    let mut at = p;
    for _ in 0..64 {
        let Some(parent) = at.parent.and_then(|pp| find(procs, pp)) else { return false };
        if parent.pid == at.pid || parent.start > at.start {
            return false;
        }
        if is_manager(parent) {
            return true;
        }
        at = parent;
    }
    false
}

/// The engines of this install that no Manager looks after: the topmost engine-server processes of `user` run from
/// `engines`, with no live Manager above them. No user known, nothing matches.
pub fn stale_roots<'a>(procs: &'a [Proc], engines: &Path, user: Option<&str>) -> Vec<&'a Proc> {
    let Some(user) = user else { return Vec::new() };
    let ours = |p: &Proc| p.user.as_deref() == Some(user) && from_engines(p, engines) && serves(p);
    procs
        .iter()
        .filter(|p| ours(p))
        // the topmost one: a server under another of ours goes with it
        .filter(|p| !p.parent.and_then(|pp| find(procs, pp)).is_some_and(|pp| ours(pp) && pp.start <= p.start))
        .filter(|p| !under_manager(procs, p))
        .collect()
}

fn signal(pid: u32, force: bool) {
    #[cfg(unix)]
    // SAFETY: kill(2) on a pid checked against its start time just before.
    unsafe {
        libc::kill(pid as libc::pid_t, if force { libc::SIGKILL } else { libc::SIGTERM });
    }
    // Windows has no polite signal for a windowless console process: only the forced end
    #[cfg(windows)]
    if force {
        use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
        if let Ok(mut sys) = System::new() {
            let p = sysinfo::Pid::from_u32(pid);
            sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[p]), true, ProcessRefreshKind::nothing());
            if let Some(p) = sys.process(p) {
                p.kill();
            }
        }
    }
}

/// Stop the process `root` (started at `start`) and everything under it: SIGTERM to the root (the server then ends
/// its engine the clean way), then after `grace` SIGKILL to whatever of the tree is left. Waits until the tree is gone
/// (at most `grace` plus five seconds) and says whether it is.
pub fn stop_tree(root: u32, start: u64, grace: Duration) -> bool {
    let procs = snapshot();
    if !alive(&procs, (root, start)) {
        return true;
    }
    let mut members = tree(&procs, root);
    let wait = |members: &mut Vec<(u32, u64)>, until: Instant| loop {
        let now = snapshot();
        // the server may start more on its way out: they go too
        for m in members.clone() {
            if alive(&now, m) {
                for t in tree(&now, m.0) {
                    if !members.contains(&t) {
                        members.push(t);
                    }
                }
            }
        }
        let left: Vec<(u32, u64)> = members.iter().copied().filter(|m| alive(&now, *m)).collect();
        if left.is_empty() || Instant::now() >= until {
            return left;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    if !grace.is_zero() {
        signal(root, false);
        wait(&mut members, Instant::now() + grace);
    }
    let now = snapshot();
    for m in &members {
        if alive(&now, *m) {
            signal(m.0, true);
        }
    }
    wait(&mut members, Instant::now() + Duration::from_secs(5)).is_empty()
}

/// Stop every engine of this install that an earlier Manager left running. Returns a line for the log per engine.
pub fn reap_stale(engines: &Path) -> Vec<String> {
    let procs = snapshot();
    let me = find(&procs, std::process::id()).and_then(|p| p.user.clone());
    stale_roots(&procs, engines, me.as_deref())
        .into_iter()
        .map(|p| {
            let what = p.cmd.iter().map(|a| a.to_string_lossy()).collect::<Vec<_>>().join(" ");
            let gone = stop_tree(p.pid, p.start, GRACE);
            format!(
                "{} an engine an earlier Manager left running (pid {}): {what}",
                if gone { "stopped" } else { "could not stop" },
                p.pid
            )
        })
        .collect()
}

/// What the Manager holds while its engine runs. Dropping it lets the engine's leftovers go (Windows: the job's
/// remaining members end; macOS: the watcher, finding the engine gone, exits).
pub struct Guard {
    #[cfg(windows)]
    job: std::os::windows::io::OwnedHandle,
    #[cfg(target_os = "macos")]
    _watcher: Option<tokio::process::ChildStdin>,
    #[cfg(unix)]
    root: Option<(u32, u64)>,
}

impl Guard {
    /// End the engine and everything under it now.
    pub fn kill(&self) {
        #[cfg(windows)]
        // SAFETY: the job handle is ours and open for as long as self lives.
        unsafe {
            windows_sys::Win32::System::JobObjects::TerminateJobObject(
                std::os::windows::io::AsRawHandle::as_raw_handle(&self.job),
                1,
            );
        }
        #[cfg(unix)]
        if let Some((pid, start)) = self.root {
            stop_tree(pid, start, Duration::ZERO);
        }
    }
}

#[cfg(unix)]
fn root_of(child: &tokio::process::Child) -> Option<(u32, u64)> {
    let pid = child.id()?;
    find(&snapshot(), pid).map(|p| (pid, p.start))
}

/// Start the engine `cmd` so that it can't outlive the Manager (see the module's notes per system).
pub fn spawn(mut cmd: tokio::process::Command) -> std::io::Result<(tokio::process::Child, Guard)> {
    #[cfg(target_os = "linux")]
    {
        cmd.process_group(0);
        let manager = std::process::id() as libc::pid_t;
        // SAFETY: only async-signal-safe calls between fork and exec.
        unsafe {
            cmd.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong, 0, 0, 0) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                // the Manager died between fork and prctl: nothing would send the signal any more
                if libc::getppid() != manager {
                    return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
                }
                Ok(())
            });
        }
        let handle = tokio::runtime::Handle::current();
        let child = anchor::run(move || {
            let _rt = handle.enter();
            cmd.spawn()
        })?;
        let root = root_of(&child);
        Ok((child, Guard { root }))
    }
    #[cfg(target_os = "macos")]
    {
        cmd.process_group(0);
        let child = cmd.spawn()?;
        let root = root_of(&child);
        let watcher = match child.id() {
            Some(pid) => std::env::current_exe().and_then(|me| watcher(&me, &[], pid)).ok(),
            None => None,
        };
        Ok((child, Guard { _watcher: watcher, root }))
    }
    #[cfg(windows)]
    {
        cmd.creation_flags(basalt_common::tree::IN_A_JOB);
        let mut child = cmd.spawn()?;
        let job = basalt_common::tree::job(&child);
        match job {
            Ok(job) => Ok((child, Guard { job })),
            Err(e) => {
                let _ = child.start_kill();
                Err(e)
            }
        }
    }
}

/// Start the watcher for the engine `pid`: `program args… engine-watch PID` with a pipe on its stdin that only this
/// process holds. Returns the pipe's end; dropping it (or this process ending) closes the pipe.
#[cfg(unix)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn watcher(program: &Path, args: &[&str], pid: u32) -> std::io::Result<tokio::process::ChildStdin> {
    let mut w = tokio::process::Command::new(program);
    w.args(args)
        .args(["engine-watch", &pid.to_string()])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .kill_on_drop(false);
    let mut child = w.spawn()?;
    let pipe = child.stdin.take().ok_or_else(|| std::io::Error::other("the watcher has no stdin"))?;
    // the runtime reaps it once it exits
    drop(child);
    Ok(pipe)
}

/// The watcher's body (`basalt-manager engine-watch PID`): note the engine `pid`, which must be a child of the
/// process that started the watcher, wait until stdin closes, then stop the engine if it still runs.
#[cfg(unix)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn watch(pid: u32) {
    // SAFETY: getppid has no preconditions.
    let manager = unsafe { libc::getppid() } as u32;
    let Some(engine) = find(&snapshot(), pid).filter(|p| p.parent == Some(manager)).map(|p| (p.pid, p.start)) else {
        return;
    };
    let mut buf = [0u8; 64];
    loop {
        match std::io::Read::read(&mut std::io::stdin(), &mut buf) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    stop_tree(engine.0, engine.1, GRACE);
}

/// The one thread that starts engines, so the death signal they get is tied to a thread that never ends.
#[cfg(target_os = "linux")]
mod anchor {
    use std::sync::mpsc;
    use std::sync::{Mutex, OnceLock};

    type Job = Box<dyn FnOnce() + Send>;

    static ANCHOR: OnceLock<Mutex<mpsc::Sender<Job>>> = OnceLock::new();

    pub fn run<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        let tx = ANCHOR.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<Job>();
            std::thread::Builder::new()
                .name("engine-anchor".into())
                .spawn(move || {
                    for job in rx {
                        job();
                    }
                })
                .expect("engine anchor thread");
            Mutex::new(tx)
        });
        let (back, answer) = mpsc::sync_channel(1);
        tx.lock().unwrap().send(Box::new(move || drop(back.send(f())))).expect("engine anchor thread");
        answer.recv().expect("engine anchor thread")
    }
}

#[cfg(test)]
mod tests;
