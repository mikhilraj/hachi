//! Bounded child processes, cancellation and signal-safe termination.

use std::cell::RefCell;
use std::env;
use std::fs::File;
use std::io;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use shared_kernel_domain::error::HachiError;

mod sealed_script;
#[cfg(unix)]
mod sealed_script_registry;

pub use sealed_script::SealedScriptCopy;

thread_local! {
    // Android's thread_local expansion triggers this lint even with a const initializer.
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    static CANCEL: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
}

/// Install a request's flag for stack resolution and gate execution on this thread.
pub struct CancelScope {
    prev: Option<Arc<AtomicBool>>,
}

impl CancelScope {
    pub fn enter(flag: Arc<AtomicBool>) -> Self {
        Self {
            prev: CANCEL.replace(Some(flag)),
        }
    }

    pub fn current() -> Option<Arc<AtomicBool>> {
        CANCEL.with_borrow(Clone::clone)
    }
}

impl Drop for CancelScope {
    fn drop(&mut self) {
        CANCEL.set(self.prev.take());
    }
}

pub fn check_cancelled() -> shared_kernel_domain::error::Result<()> {
    if CANCEL.with_borrow(|flag| cancel_requested(flag.as_deref())) {
        Err(HachiError::Cancelled)
    } else {
        Ok(())
    }
}

/// Maximum bytes captured per subprocess output stream (stdout and stderr independently).
pub const MAX_OUTPUT_BYTES: usize = 256 * 1024;

/// Default timeout in seconds for gate and git subprocesses.
pub const DEFAULT_TIMEOUT_SECS: u64 = 120;

/// Upper bound (24 hours) on configurable timeouts to prevent overflow/panic.
pub const MAX_TIMEOUT_SECS: u64 = 86_400;

/// Environment variable overriding gate subprocess timeout (seconds).
pub const ENV_GATE_TIMEOUT_SECS: &str = "HACHI_GATE_TIMEOUT_SECS";

/// Environment variable overriding git subprocess timeout (seconds).
pub const ENV_GIT_TIMEOUT_SECS: &str = "HACHI_GIT_TIMEOUT_SECS";

/// Grace window to collect drained pipe buffers after killing a timed-out process group.
const TIMEOUT_DRAIN_GRACE: Duration = Duration::from_millis(200);

/// How often a cancellable wait rechecks its flag while a child produces no output.
#[cfg(unix)]
const CANCEL_POLL: Duration = Duration::from_millis(50);

/// Git repository-context environment variables a caller's git hook or worktree can export.
///
/// A subprocess that must act on one specific repository (the cache checkout, or the consumer
/// repository a gate inspects) has every one of them removed, so git discovers the repository
/// from the subprocess working directory instead of the caller's checkout or index.
const GIT_REPO_ENV_VARS: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_SHALLOW_FILE",
    "GIT_PREFIX",
    "GIT_IMPLICIT_WORK_TREE",
    "GIT_GRAFT_FILE",
    "GIT_REPLACE_REF_BASE",
    "GIT_NO_REPLACE_OBJECTS",
    "GIT_QUARANTINE_PATH",
];

/// Remove every caller git repository-context variable from `cmd`'s environment.
pub fn clear_git_repo_env(cmd: &mut Command) {
    for var in GIT_REPO_ENV_VARS {
        cmd.env_remove(var);
    }
}

/// Captured subprocess result with explicit timeout and truncation indicators.
#[derive(Debug)]
pub struct BoundedOutput {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    /// The stream never reached end-of-file: a process outside the killed group still holds it.
    pub stdout_pipe_timed_out: bool,
    pub stderr_pipe_timed_out: bool,
    pub timed_out: bool,
    /// The caller set the cancellation flag. The child (and, on Unix, its process group) was
    /// killed and this returns without waiting for the timeout. Never combined with `timed_out`.
    pub cancelled: bool,
}

/// Resolve a positive timeout duration in seconds from `env_var`, clamped to `MAX_TIMEOUT_SECS`.
pub fn timeout_from_env(env_var: &str, default_secs: u64) -> Duration {
    if let Ok(raw) = env::var(env_var)
        && let Ok(secs) = raw.trim().parse::<u64>()
        && secs > 0
    {
        return Duration::from_secs(secs.min(MAX_TIMEOUT_SECS));
    }
    Duration::from_secs(default_secs.min(MAX_TIMEOUT_SECS))
}

/// Spawn `cmd` with `stdin = null`, bounded stdout/stderr capture, and an upper execution deadline.
///
/// The run succeeds only when both output streams reach end-of-file and the direct child exits
/// before the deadline. Otherwise `timed_out` is set and the output captured so far is returned.
///
/// On Unix the child leads its own process group and is not reaped while its output streams are
/// open, so at the deadline the whole group (including descendants that outlived an early-exiting
/// child) is killed. Once the executable has called [`install_termination_handling`], the same
/// happens when this process receives `SIGHUP`, `SIGINT` or `SIGTERM` while the child runs: the
/// group is killed and the child reaped before this process ends with that signal. A signal that
/// arrives while this call is already collecting the child (after its exit or at the deadline)
/// takes effect once the child has been reaped. Both streams are read on the calling thread, so
/// nothing keeps running or reading after this function returns.
///
/// Other platforms have no process groups: only the direct child is killed at the deadline, and
/// descendants it started keep running (see the `portable` fallback).
pub fn run_command_bounded(
    cmd: &mut Command,
    timeout: Duration,
    max_bytes: usize,
) -> io::Result<BoundedOutput> {
    pipe_command(cmd);
    imp::run(
        cmd,
        deadline_after(timeout),
        Capture::pair(max_bytes, None),
        None,
    )
}

/// Like [`run_command_bounded`], but `cancel` is polled alongside the timeout.
///
/// When `cancel` becomes set, the child is killed the same way as at the deadline (on Unix the
/// whole process group, so descendants die with it) and the result has `cancelled` set.
pub fn run_command_bounded_cancellable(
    cmd: &mut Command,
    timeout: Duration,
    max_bytes: usize,
    cancel: &AtomicBool,
) -> io::Result<BoundedOutput> {
    pipe_command(cmd);
    imp::run(
        cmd,
        deadline_after(timeout),
        Capture::pair(max_bytes, None),
        Some(cancel),
    )
}

/// Keep cancellation distinct from a command failure, including before spawning a child.
pub fn run_scoped_command(
    cmd: &mut Command,
    timeout: Duration,
    max_bytes: usize,
    on_error: impl FnOnce(io::Error) -> HachiError,
) -> shared_kernel_domain::error::Result<BoundedOutput> {
    run_scoped_command_with_stdout(cmd, timeout, max_bytes, None, on_error)
}

pub type StdoutSink<'a> = &'a mut dyn FnMut(&[u8]) -> io::Result<()>;

/// A sink consumes stdout on the supervising thread in place of capture. It must
/// not block. Stderr still drains concurrently with bounded capture.
pub fn run_scoped_command_with_stdout(
    cmd: &mut Command,
    timeout: Duration,
    max_bytes: usize,
    sink: Option<StdoutSink<'_>>,
    on_error: impl FnOnce(io::Error) -> HachiError,
) -> shared_kernel_domain::error::Result<BoundedOutput> {
    run_scoped(cmd, timeout, max_bytes, Stdio::null(), sink, on_error)
}

/// Pass an already opened input to a worker. A worker never inherits the
/// supervising process's own standard input, which may carry an MCP session.
pub fn run_scoped_command_with_input(
    cmd: &mut Command,
    timeout: Duration,
    max_bytes: usize,
    input: Option<File>,
    on_error: impl FnOnce(io::Error) -> HachiError,
) -> shared_kernel_domain::error::Result<BoundedOutput> {
    run_scoped(
        cmd,
        timeout,
        max_bytes,
        input.map_or_else(Stdio::null, Stdio::from),
        None,
        on_error,
    )
}

fn run_scoped(
    cmd: &mut Command,
    timeout: Duration,
    max_bytes: usize,
    input: Stdio,
    sink: Option<StdoutSink<'_>>,
    on_error: impl FnOnce(io::Error) -> HachiError,
) -> shared_kernel_domain::error::Result<BoundedOutput> {
    check_cancelled()?;
    cmd.stdin(input)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = imp::run(
        cmd,
        deadline_after(timeout),
        Capture::pair(max_bytes, sink),
        CancelScope::current().as_deref(),
    )
    .map_err(on_error)?;
    if out.cancelled {
        return Err(HachiError::Cancelled);
    }
    Ok(out)
}

fn pipe_command(cmd: &mut Command) {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
}

fn cancel_requested(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::SeqCst))
}

/// Like [`run_command_bounded`], but the child reads its standard input from `input` and writes
/// its standard output into `output`; only standard error is captured (up to `max_stderr_bytes`).
///
/// For output too large to hold in memory, such as `git cat-file --batch` streaming a whole tree.
pub fn run_command_with_files(
    cmd: &mut Command,
    input: File,
    output: File,
    timeout: Duration,
    max_stderr_bytes: usize,
    cancel: Option<&AtomicBool>,
) -> io::Result<BoundedOutput> {
    cmd.stdin(Stdio::from(input))
        .stdout(Stdio::from(output))
        .stderr(Stdio::piped());
    imp::run(
        cmd,
        deadline_after(timeout),
        Capture::pair(max_stderr_bytes, None),
        cancel,
    )
}

/// Make `SIGHUP`, `SIGINT` and `SIGTERM` kill and reap every child process group this process
/// supervises (see [`run_command_bounded`]) before the process ends with that signal, exactly as
/// the default action would end it.
///
/// This changes process-wide signal dispositions, so only an executable calls it, once, at
/// start-up (`hachi`'s `main` does); library calls never install or replace a handler, so an
/// application embedding this crate keeps its own. A signal the process inherited as ignored
/// (`nohup`, a background job) stays ignored. Without process groups (off Unix) it does nothing.
pub fn install_termination_handling() {
    #[cfg(unix)]
    imp::termination::install();
}

/// Run `step` with the termination signals held off: blocked on this thread, while a handler
/// already running on another thread waits for `step` to return, as it does for a spawn (see
/// [`install_termination_handling`]). A signal that arrives meanwhile is handled right after.
///
/// For short steps that change what the handler cleans up, so that it never sees one half done
/// (such as a path created but not yet registered for its cleanup). Once the handler has begun
/// ending this process, `step` is not run and an `Interrupted` error is returned instead. Off
/// Unix there is no such handling, and `step` just runs.
fn hold_termination<R>(step: impl FnOnce() -> R) -> io::Result<R> {
    #[cfg(unix)]
    {
        imp::termination::hold(step)
    }
    #[cfg(not(unix))]
    {
        Ok(step())
    }
}

fn deadline_after(timeout: Duration) -> Instant {
    let clamped = timeout.min(Duration::from_secs(MAX_TIMEOUT_SECS));
    let now = Instant::now();
    now.checked_add(clamped)
        .unwrap_or_else(|| now + Duration::from_secs(DEFAULT_TIMEOUT_SECS))
}

/// Bounded capture buffer for one output stream.
#[derive(Default)]
struct Capture<'a> {
    sink: Option<StdoutSink<'a>>,
    max_bytes: usize,
    bytes: Vec<u8>,
    truncated: bool,
    eof: bool,
}

impl<'a> Capture<'a> {
    fn pair(max_bytes: usize, sink: Option<StdoutSink<'a>>) -> [Self; 2] {
        [
            Self {
                max_bytes,
                sink,
                ..Self::default()
            },
            Self {
                max_bytes,
                ..Self::default()
            },
        ]
    }

    fn push(&mut self, chunk: &[u8]) -> io::Result<()> {
        if let Some(sink) = &mut self.sink {
            return sink(chunk);
        }
        let room = self.max_bytes.saturating_sub(self.bytes.len());
        let take = chunk.len().min(room);
        self.bytes.extend_from_slice(&chunk[..take]);
        if take < chunk.len() {
            self.truncated = true;
        }
        Ok(())
    }
}

#[cfg(unix)]
mod imp {
    use std::fs::File;
    use std::io::{self, Read};
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::os::unix::process::CommandExt;
    use std::process::{Command, ExitStatus};
    use std::sync::atomic::AtomicBool;
    use std::thread;
    use std::time::{Duration, Instant};

    use super::{BoundedOutput, CANCEL_POLL, Capture, TIMEOUT_DRAIN_GRACE, cancel_requested};

    /// Why supervision of a child stopped before it had been reaped.
    enum RunEnd {
        /// Both pipes closed and the direct child has exited.
        Exited,
        /// The deadline passed while the child or a pipe was still open.
        Deadline,
        /// The cancellation flag was set while the child or a pipe was still open.
        Cancelled,
    }

    pub(super) fn run(
        cmd: &mut Command,
        deadline: Instant,
        mut captures: [Capture<'_>; 2],
        cancel: Option<&AtomicBool>,
    ) -> io::Result<BoundedOutput> {
        cmd.process_group(0);
        // Until the registration is released (just before the child is reaped), a termination
        // signal kills the group and reaps the child before this process ends.
        let (mut child, registration) = termination::spawn_supervised(cmd)?;
        let pid = child.id();
        let mut pipes = [
            child.stdout.take().map(|p| File::from(OwnedFd::from(p))),
            child.stderr.take().map(|p| File::from(OwnedFd::from(p))),
        ];
        for (capture, pipe) in captures.iter_mut().zip(&pipes) {
            capture.eof = pipe.is_none();
        }

        // The direct child is not reaped while its output streams are open. An unreaped process
        // group leader keeps its PID, and therefore the group ID, reserved, so the group can
        // still be signalled safely at the deadline when the leader exited early and left
        // descendants holding the streams.
        let supervised =
            drain_pipes(&mut pipes, &mut captures, deadline, cancel).and_then(|stop| match stop {
                RunEnd::Cancelled | RunEnd::Deadline => Ok(stop),
                RunEnd::Exited => {
                    if pipes.iter().all(Option::is_none) {
                        wait_for_exit(pid, deadline, cancel)
                    } else {
                        Ok(RunEnd::Deadline)
                    }
                }
            });

        let (supervision_error, cancelled) = match supervised {
            Ok(RunEnd::Exited) => {
                // The child has exited but is not reaped, so its group ID is still reserved. It is
                // reaped by the registration's one cleanup owner (see `Registration::finish`).
                let status = registration.finish(|| child.wait())?;
                return Ok(build_output(status, captures, false, false));
            }
            Ok(RunEnd::Cancelled) => (None, true),
            Ok(RunEnd::Deadline) => (None, false),
            Err(err) => (Some(err), false),
        };

        // `ECHILD` from `waitid` (during supervision, or asked once more now) means the child is
        // no longer this process's to reap: something else in this process (a host that ignores
        // `SIGCHLD`, or waits for any child) has reaped it, so its PID, and the process group ID
        // it named, may already belong to unrelated processes. Then nothing is signalled or
        // reaped: the registration is only withdrawn, and the call fails.
        let lost = |err: &io::Error| err.raw_os_error() == Some(libc::ECHILD);
        if supervision_error.as_ref().is_some_and(lost) || has_exited(pid).is_err_and(|e| lost(&e))
        {
            registration.finish(|| ());
            return Err(io::Error::other(
                "the child process was reaped by something else in this process (waitid: ECHILD), so its process ID may name another process by now; it was not signalled",
            ));
        }

        // Deadline reached or supervision failed: the child has not been reaped, so `-pid` still
        // names exactly its process group. Only the cleanup owner signals and reaps it.
        let status = registration.finish(|| {
            kill_process_group(pid);
            let _ = child.kill();
            child.wait()
        });
        if let Some(err) = supervision_error {
            return Err(err);
        }
        let status = status?;

        // Every group member is dead, so the streams close at once. A descendant that left the
        // group can keep one open: stop after the grace window and close our ends on return. The
        // reaped group is no longer registered, so a termination signal now signals nothing.
        let _ = drain_pipes(
            &mut pipes,
            &mut captures,
            Instant::now() + TIMEOUT_DRAIN_GRACE,
            None,
        );
        Ok(build_output(status, captures, !cancelled, cancelled))
    }

    fn build_output(
        status: ExitStatus,
        captures: [Capture<'_>; 2],
        timed_out: bool,
        cancelled: bool,
    ) -> BoundedOutput {
        let [stdout, stderr] = captures;
        BoundedOutput {
            status,
            stdout: stdout.bytes,
            stderr: stderr.bytes,
            stdout_truncated: stdout.truncated,
            stderr_truncated: stderr.truncated,
            stdout_pipe_timed_out: !stdout.eof,
            stderr_pipe_timed_out: !stderr.eof,
            timed_out,
            cancelled,
        }
    }

    /// Read both streams on the calling thread until each reaches end-of-file, `deadline`
    /// passes, or `cancel` is set. A stream that reached end-of-file is closed and its slot set
    /// to `None`. [`RunEnd::Exited`] here means the pipes are closed, not that the child has
    /// been reaped; the caller then waits for the exit.
    fn drain_pipes(
        pipes: &mut [Option<File>; 2],
        captures: &mut [Capture<'_>; 2],
        deadline: Instant,
        cancel: Option<&AtomicBool>,
    ) -> io::Result<RunEnd> {
        let mut buf = [0u8; 8192];
        loop {
            let mut fds = [libc::pollfd {
                fd: -1,
                events: 0,
                revents: 0,
            }; 2];
            let mut slots = [0usize; 2];
            let mut open = 0usize;
            for (idx, pipe) in pipes.iter().enumerate() {
                if let Some(file) = pipe {
                    fds[open].fd = file.as_raw_fd();
                    fds[open].events = libc::POLLIN;
                    slots[open] = idx;
                    open += 1;
                }
            }
            if open == 0 {
                return Ok(RunEnd::Exited);
            }
            if cancel_requested(cancel) {
                return Ok(RunEnd::Cancelled);
            }

            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(RunEnd::Deadline);
            }
            let mut timeout_ms = remaining.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32;
            if cancel.is_some() {
                timeout_ms = timeout_ms.min(i32::try_from(CANCEL_POLL.as_millis()).unwrap_or(50));
            }
            // SAFETY: `fds[..open]` holds initialized `pollfd` entries whose descriptors are
            // owned by `pipes` and stay open for the duration of the call.
            let ready = unsafe { libc::poll(fds.as_mut_ptr(), open as libc::nfds_t, timeout_ms) };
            if ready < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err);
            }

            for (fd, &idx) in fds[..open].iter().zip(&slots[..open]) {
                if fd.revents == 0 {
                    continue;
                }
                let Some(file) = pipes[idx].as_mut() else {
                    continue;
                };
                match file.read(&mut buf) {
                    Ok(n) if n > 0 => captures[idx].push(&buf[..n])?,
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                    Err(err) if captures[idx].sink.is_some() => return Err(err),
                    // End-of-file, or a failed stream that can deliver nothing further.
                    Ok(_) | Err(_) => {
                        captures[idx].eof = true;
                        pipes[idx] = None;
                    }
                }
            }
        }
    }

    /// Poll until the direct child `pid` has exited, without reaping it, or until `deadline` or
    /// `cancel`. [`RunEnd::Exited`] means it has exited.
    fn wait_for_exit(
        pid: u32,
        deadline: Instant,
        cancel: Option<&AtomicBool>,
    ) -> io::Result<RunEnd> {
        let mut poll_ms = 1u64;
        loop {
            if cancel_requested(cancel) {
                return Ok(RunEnd::Cancelled);
            }
            if has_exited(pid)? {
                return Ok(RunEnd::Exited);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(RunEnd::Deadline);
            }
            let slice = remaining.min(Duration::from_millis(poll_ms));
            let slice = if cancel.is_some() {
                slice.min(CANCEL_POLL)
            } else {
                slice
            };
            thread::sleep(slice);
            poll_ms = (poll_ms * 2).min(25);
        }
    }

    /// Whether this process's child `pid` has exited. It is left unreaped (`WNOWAIT`), so its
    /// process ID, and with it its process group ID, stays reserved.
    fn has_exited(pid: u32) -> io::Result<bool> {
        loop {
            // SAFETY: `siginfo_t` is plain data that `waitid` fills in.
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            // SAFETY: `info` is a valid out-pointer and `pid` is this process's own child.
            let waited = unsafe {
                libc::waitid(
                    libc::P_PID,
                    libc::id_t::from(pid),
                    &mut info,
                    libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                )
            };
            if waited == 0 {
                // With `WNOHANG`, a child that has not exited leaves `info` zeroed.
                return Ok(info.si_signo != 0);
            }
            let err = io::Error::last_os_error();
            if err.kind() != io::ErrorKind::Interrupted {
                return Err(err);
            }
        }
    }

    fn kill_process_group(pid: u32) {
        if let Ok(pgid) = libc::pid_t::try_from(pid)
            && pgid > 0
        {
            // SAFETY: `pid` was spawned by this process with `process_group(0)` and has not been
            // reaped, so `-pgid` addresses exclusively that child's process group.
            unsafe {
                let _ = libc::kill(-pgid, libc::SIGKILL);
            }
        }
    }

    pub(super) mod termination {
        //! Ending this process while it supervises children.
        //!
        //! A supervised child leads its own process group, so a terminal's interrupt never reaches it
        //! and nothing would stop it if this process died first. Once the executable has called
        //! [`install`] (library calls never do), `SIGHUP`, `SIGINT` and `SIGTERM` kill every
        //! supervised group, reap each direct child and then end this process with the same signal,
        //! exactly as the default action would. A signal this process inherited as ignored (`nohup`,
        //! a background job) stays ignored.
        //!
        //! Spawning, registration, cleanup and reaping are coordinated with the handler. A child is
        //! registered before any termination signal can be handled ([`spawn_supervised`]), and the
        //! forked child resets this process's handlers to their default action before it unblocks
        //! the signals, so a signal pending during the spawn never runs the handler in the child.
        //! Exactly one owner then signals and reaps each child: the handler, or the supervising call
        //! through [`Registration::finish`], which unregisters the child, signals its group and reaps
        //! it with the termination signals blocked on its thread while the handler waits, so the
        //! handler never misses a running group, never signals a reaped, reusable process group ID,
        //! and never ends this process while a child it no longer covers awaits reaping.

        use std::io;
        use std::os::unix::process::CommandExt;
        use std::process::{Child, Command};
        use std::ptr;
        use std::sync::Once;
        use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};

        const SIGNALS: [libc::c_int; 3] = [libc::SIGHUP, libc::SIGINT, libc::SIGTERM];

        /// How many children can be supervised at once.
        const SLOTS: usize = 64;

        /// Process-group leaders being supervised: 0 marks a free slot, a negative value a group
        /// the handler has claimed. A fixed array of atomics, so the handler reads it without
        /// locking or allocating.
        static SUPERVISED: [AtomicI32; SLOTS] = [const { AtomicI32::new(0) }; SLOTS];
        /// Spawns not yet registered and cleanups not yet finished; the handler waits for them.
        static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);
        /// Set by the handler: no child is spawned any more.
        static TERMINATING: AtomicBool = AtomicBool::new(false);
        static INSTALL: Once = Once::new();

        pub(crate) fn install() {
            INSTALL.call_once(|| {
                for signal in SIGNALS {
                    // SAFETY: `sigaction` is given valid pointers to initialized structs, and the
                    // installed handler only makes async-signal-safe calls.
                    unsafe { install_handler(signal) };
                }
            });
        }

        unsafe fn install_handler(signal: libc::c_int) {
            // SAFETY (whole body): plain-old-data structs, valid pointers.
            unsafe {
                let mut previous: libc::sigaction = std::mem::zeroed();
                if libc::sigaction(signal, ptr::null(), &mut previous) != 0
                    || previous.sa_sigaction == libc::SIG_IGN
                {
                    return;
                }
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = handler_address();
                action.sa_flags = libc::SA_RESTART;
                libc::sigemptyset(&mut action.sa_mask);
                for other in SIGNALS {
                    libc::sigaddset(&mut action.sa_mask, other);
                }
                libc::sigaction(signal, &action, ptr::null_mut());
            }
        }

        /// Kill and reap every supervised group, then re-raise `signal` with its default action.
        ///
        /// Exactly one handler does this: the first to set `TERMINATING`. A handler only blocks
        /// the termination signals on its own thread, so in a multithreaded process another one
        /// can arrive on another thread meanwhile; that handler never restores a default action
        /// or re-raises (which would end this process while the first still kills, reaps or
        /// removes what it claimed) but waits for the first to end the process.
        ///
        /// On the first handler's own thread, a different termination signal that arrives
        /// meanwhile stays pending, and once the handler returns the kernel delivers the
        /// lowest-numbered pending signal first, which may be that one rather than the re-raised
        /// `signal`. So once its cleanup is done the first handler gives every termination
        /// signal it handles its default action back (one inherited as ignored stays ignored),
        /// unblocks `signal` on its own thread and only then re-raises it: the process ends with
        /// `signal` before `raise` returns, and no pending termination signal can run this
        /// handler again, where it would wait forever for an owner that is gone.
        ///
        /// Only async-signal-safe calls (`kill`, `waitpid`, `unlink`, `rmdir`, `sigaction`,
        /// `sigemptyset`, `sigaddset`, `pthread_sigmask`, `raise`, `pause`) and lock-free
        /// atomics.
        extern "C" fn on_termination(signal: libc::c_int) {
            if TERMINATING.swap(true, Ordering::SeqCst) {
                loop {
                    // SAFETY: `pause` only waits for a signal. The termination signals stay
                    // blocked on this thread while its handler runs, and the owning handler ends
                    // the process.
                    unsafe { libc::pause() };
                }
            }
            // A spawn in progress on another thread registers its child, and a cleanup in progress
            // there reaps its child, before this goes on. (On their own thread these signals are
            // blocked until they are done.)
            while IN_FLIGHT.load(Ordering::SeqCst) != 0 {
                std::hint::spin_loop();
            }
            // Only the groups claimed here are waited for, and a claimed group's owner never
            // reaps it, so every group signalled here is one this process has not reaped.
            let mut claimed = [0 as libc::pid_t; SLOTS];
            for (slot, claimed) in SUPERVISED.iter().zip(claimed.iter_mut()) {
                let pid = slot.load(Ordering::SeqCst);
                if pid > 0
                    && slot
                        .compare_exchange(pid, -pid, Ordering::SeqCst, Ordering::SeqCst)
                        .is_ok()
                {
                    // SAFETY: `pid` leads a group this process spawned and has not reaped.
                    unsafe { libc::kill(-pid, libc::SIGKILL) };
                    *claimed = pid;
                }
            }
            for pid in claimed.into_iter().filter(|&pid| pid > 0) {
                let mut status = 0;
                // SAFETY: waits for this process's own child, which was just killed.
                while unsafe { libc::waitpid(pid, &mut status, 0) } == -1
                    && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR)
                {
                }
            }
            // SAFETY: every path was registered for this process and is a valid C string.
            unsafe {
                super::super::sealed_script_registry::unlink_all();
            }
            // SAFETY: plain-old-data structs and valid pointers; restores the default actions,
            // then unblocks `signal` on this thread alone and re-raises it, which ends the
            // process with that default action before `raise` returns.
            unsafe {
                let mut default: libc::sigaction = std::mem::zeroed();
                default.sa_sigaction = libc::SIG_DFL;
                libc::sigemptyset(&mut default.sa_mask);
                for other in SIGNALS {
                    let mut current: libc::sigaction = std::mem::zeroed();
                    if other == signal
                        || (libc::sigaction(other, ptr::null(), &mut current) == 0
                            && current.sa_sigaction == handler_address())
                    {
                        libc::sigaction(other, &default, ptr::null_mut());
                    }
                }
                let mut raised: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&mut raised);
                libc::sigaddset(&mut raised, signal);
                libc::pthread_sigmask(libc::SIG_UNBLOCK, &raised, ptr::null_mut());
                libc::raise(signal);
            }
        }

        /// Keeps one child's process group covered by [`on_termination`] until its cleanup.
        pub(in super::super) struct Registration {
            slot: Option<usize>,
            pid: i32,
        }

        impl Registration {
            /// Become the one owner of the child's cleanup and run `reap`, which signals the
            /// child's group as needed and reaps the child; return what `reap` returned.
            ///
            /// The termination signals stay blocked on this thread until `reap` has returned, and
            /// a handler running on another thread meanwhile waits for it (as for a spawn), so no
            /// termination signal ends this process while the child is unregistered but not yet
            /// reaped, and the handler never signals a group this owner is reaping. A signal that
            /// arrives meanwhile is handled right after, with the child reaped. If the handler has
            /// already claimed the group, it kills and reaps the child and then ends this
            /// process: this call waits for that instead of returning, so the child is never
            /// signalled after being reaped, nor reaped twice.
            pub(in super::super) fn finish<R>(mut self, reap: impl FnOnce() -> R) -> R {
                // Best effort: if the mask cannot be changed, the handler still waits for `reap`.
                let _blocked = BlockedSignals::block().ok();
                let owning = InFlight::enter();
                let claimed = TERMINATING.load(Ordering::SeqCst)
                    || self.slot.take().is_some_and(|idx| {
                        SUPERVISED[idx]
                            .compare_exchange(self.pid, 0, Ordering::SeqCst, Ordering::SeqCst)
                            .is_err()
                    });
                if claimed {
                    drop(owning);
                    park_forever();
                }
                let reaped = reap();
                drop(owning);
                reaped
            }

            /// Stop covering the child's group without reaping it (a supervising call that ended
            /// early): if the handler has already claimed the group, wait for it to end this
            /// process instead.
            fn release(&mut self) {
                let Some(idx) = self.slot.take() else {
                    return;
                };
                if SUPERVISED[idx]
                    .compare_exchange(self.pid, 0, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    park_forever();
                }
            }
        }

        impl Drop for Registration {
            fn drop(&mut self) {
                self.release();
            }
        }

        /// Wait for the termination handler, which runs on another thread, to end this process.
        fn park_forever() -> ! {
            loop {
                std::thread::park();
            }
        }

        /// The address `sigaction` reports for [`on_termination`].
        fn handler_address() -> libc::sighandler_t {
            on_termination as extern "C" fn(libc::c_int) as libc::sighandler_t
        }

        /// In the forked child, before `exec`: give every termination signal this process handles
        /// with [`on_termination`] back its default action, then restore the signal mask
        /// `previous` the spawning thread had.
        ///
        /// The handlers go first: a signal still pending from the spawn is delivered as soon as
        /// the mask is restored, and the handler must never run in the child, where it would wait
        /// forever on the parent's spawn (its copy of `IN_FLIGHT` never drops). A signal this
        /// process ignores (inherited as ignored, so never handled here) stays ignored, as `exec`
        /// keeps it. Only async-signal-safe calls: `sigaction`, `sigemptyset`, `pthread_sigmask`.
        fn prepare_child(previous: &libc::sigset_t) {
            for signal in SIGNALS {
                // SAFETY: plain-old-data structs and valid pointers; `sigaction` and `sigemptyset`
                // are async-signal-safe.
                unsafe {
                    let mut current: libc::sigaction = std::mem::zeroed();
                    if libc::sigaction(signal, ptr::null(), &mut current) == 0
                        && current.sa_sigaction == handler_address()
                    {
                        let mut default: libc::sigaction = std::mem::zeroed();
                        default.sa_sigaction = libc::SIG_DFL;
                        libc::sigemptyset(&mut default.sa_mask);
                        libc::sigaction(signal, &default, ptr::null_mut());
                    }
                }
            }
            set_mask(previous);
        }

        /// Spawn `cmd` and register its child before any termination signal can be handled.
        ///
        /// The termination signals are blocked on this thread from before the spawn until the
        /// child is registered, and a handler running on another thread meanwhile waits for the
        /// registration. A signal that arrives in between is handled right after, with the child
        /// covered. The child resets the handlers to their default action and then restores this
        /// thread's previous signal mask before it runs its program (see [`prepare_child`]). Past
        /// `SLOTS` concurrently supervised children a child is not covered.
        pub(in super::super) fn spawn_supervised(
            cmd: &mut Command,
        ) -> io::Result<(Child, Registration)> {
            let blocked = BlockedSignals::block()?;
            let previous = blocked.previous;
            // SAFETY: the closure runs in the forked child before `exec` and makes only
            // async-signal-safe calls (see `prepare_child`).
            unsafe {
                cmd.pre_exec(move || {
                    prepare_child(&previous);
                    Ok(())
                });
            }
            let _in_flight = InFlight::enter();
            if TERMINATING.load(Ordering::SeqCst) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "this process is ending on a termination signal",
                ));
            }
            // On macOS, pipe creation and setting CLOEXEC are separate operations. Keep
            // another supervised fork from inheriting a pipe during that window.
            static SPAWN: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let child = {
                let _lock = SPAWN.lock().unwrap_or_else(|err| err.into_inner());
                cmd.spawn()?
            };
            let registration = register(child.id());
            // `_in_flight` is left first, then `blocked` restores this thread's signal mask.
            Ok((child, registration))
        }

        /// Run `step` with the termination signals held off (see
        /// [`super::super::hold_termination`]).
        pub(in super::super) fn hold<R>(step: impl FnOnce() -> R) -> io::Result<R> {
            // Best effort, as in `Registration::finish`: if the mask cannot be changed, a handler
            // on another thread still waits for `step`.
            let _blocked = BlockedSignals::block().ok();
            let _in_flight = InFlight::enter();
            if TERMINATING.load(Ordering::SeqCst) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "this process is ending on a termination signal",
                ));
            }
            // `_in_flight` is left first, then `_blocked` restores this thread's signal mask.
            Ok(step())
        }

        fn register(pid: u32) -> Registration {
            let Ok(pid) = i32::try_from(pid) else {
                return Registration { slot: None, pid: 0 };
            };
            let slot = SUPERVISED.iter().position(|slot| {
                slot.compare_exchange(0, pid, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
            });
            Registration { slot, pid }
        }

        /// The termination signals blocked on this thread until dropped.
        struct BlockedSignals {
            previous: libc::sigset_t,
        }

        impl BlockedSignals {
            fn block() -> io::Result<Self> {
                // SAFETY (whole body): plain-old-data signal sets and valid pointers.
                unsafe {
                    let mut set: libc::sigset_t = std::mem::zeroed();
                    libc::sigemptyset(&mut set);
                    for signal in SIGNALS {
                        libc::sigaddset(&mut set, signal);
                    }
                    let mut previous: libc::sigset_t = std::mem::zeroed();
                    match libc::pthread_sigmask(libc::SIG_BLOCK, &set, &mut previous) {
                        0 => Ok(Self { previous }),
                        code => Err(io::Error::from_raw_os_error(code)),
                    }
                }
            }
        }

        impl Drop for BlockedSignals {
            fn drop(&mut self) {
                set_mask(&self.previous);
            }
        }

        fn set_mask(mask: &libc::sigset_t) {
            // SAFETY: `mask` is a valid signal set.
            unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, mask, ptr::null_mut()) };
        }

        /// One spawn between its start and its registration.
        struct InFlight;

        impl InFlight {
            fn enter() -> Self {
                IN_FLIGHT.fetch_add(1, Ordering::SeqCst);
                Self
            }
        }

        impl Drop for InFlight {
            fn drop(&mut self) {
                IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
            }
        }

        #[cfg(test)]
        mod tests {
            use super::*;

            #[test]
            fn a_released_group_is_no_longer_covered() {
                let pid = i32::MAX - 7;
                let mut registration = register(u32::try_from(pid).expect("positive"));
                let idx = registration.slot.expect("a free slot");
                assert_eq!(SUPERVISED[idx].load(Ordering::SeqCst), pid);
                registration.release();
                assert_eq!(SUPERVISED[idx].load(Ordering::SeqCst), 0);
                // Releasing twice (as `Drop` does after an explicit release) is harmless.
                registration.release();
            }

            /// Whether this thread blocks each termination signal.
            fn blocked_now() -> [bool; 3] {
                // SAFETY: reads this thread's signal mask only.
                unsafe {
                    let mut current: libc::sigset_t = std::mem::zeroed();
                    libc::pthread_sigmask(libc::SIG_SETMASK, ptr::null(), &mut current);
                    SIGNALS.map(|signal| libc::sigismember(&current, signal) == 1)
                }
            }

            #[test]
            fn the_final_reap_runs_as_the_one_owner_with_the_signals_blocked() {
                let before = blocked_now();
                let mut cmd = Command::new("sh");
                cmd.args(["-c", "exit 7"]);
                let (mut child, registration) = spawn_supervised(&mut cmd).expect("spawn");
                let idx = registration.slot.expect("a free slot");
                let status = registration.finish(|| {
                    assert_eq!(blocked_now(), [true; 3], "a signal could end the reap");
                    assert_eq!(
                        SUPERVISED[idx].load(Ordering::SeqCst),
                        0,
                        "the handler still covers a group being reaped"
                    );
                    assert!(
                        IN_FLIGHT.load(Ordering::SeqCst) > 0,
                        "the handler would not wait"
                    );
                    child.wait().expect("wait")
                });
                assert_eq!(status.code(), Some(7));
                assert_eq!(blocked_now(), before, "the signal mask was not restored");
            }

            #[test]
            fn a_second_handler_waits_for_the_first_to_end_the_process() {
                // SAFETY: the forked child makes only async-signal-safe calls (signal masks and
                // dispositions, atomics, `raise`, `pause`, `_exit`); the parent waits for it and
                // kills it.
                let pid = unsafe { libc::fork() };
                assert!(pid >= 0, "fork: {}", io::Error::last_os_error());
                if pid == 0 {
                    // SAFETY: as above.
                    unsafe {
                        let mut default: libc::sigaction = std::mem::zeroed();
                        default.sa_sigaction = libc::SIG_DFL;
                        libc::sigaction(libc::SIGTERM, &default, ptr::null_mut());
                        // Another thread's handler owns the cleanup and is still at it.
                        TERMINATING.store(true, Ordering::SeqCst);
                        install_handler(libc::SIGTERM);
                        let mut set: libc::sigset_t = std::mem::zeroed();
                        libc::sigemptyset(&mut set);
                        libc::sigaddset(&mut set, libc::SIGTERM);
                        libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, ptr::null_mut());
                        libc::raise(libc::SIGTERM);
                        // Reached only if the handler returned instead of waiting.
                        libc::_exit(3);
                    }
                }
                // Long enough for a handler that ends the process itself to have done so.
                std::thread::sleep(std::time::Duration::from_millis(300));
                let mut status = 0;
                // SAFETY: polls this test's own child.
                let running = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) } == 0;
                if running {
                    // SAFETY: the unreaped child `pid` is this test's own; it is then reaped.
                    unsafe {
                        libc::kill(pid, libc::SIGKILL);
                        libc::waitpid(pid, &mut status, 0);
                    }
                }
                assert!(
                    running,
                    "the second handler did not wait for the owner of the cleanup: {status:#x}"
                );
                assert!(libc::WIFSIGNALED(status) && libc::WTERMSIG(status) == libc::SIGKILL);
            }

            #[test]
            fn a_signal_pending_during_the_spawn_never_runs_the_handler_in_the_child() {
                // SAFETY: the forked child makes only async-signal-safe calls (signal masks and
                // dispositions, atomics, `raise`, `_exit`); the parent waits for it.
                let pid = unsafe { libc::fork() };
                assert!(pid >= 0, "fork: {}", io::Error::last_os_error());
                if pid == 0 {
                    // The child, as a forked child of a spawn finds itself: the handler installed,
                    // the signal blocked and pending, and its copy of `IN_FLIGHT` above zero.
                    // SAFETY: as above.
                    unsafe {
                        // Whatever the test run inherited, SIGTERM starts with its default action.
                        let mut default: libc::sigaction = std::mem::zeroed();
                        default.sa_sigaction = libc::SIG_DFL;
                        libc::sigaction(libc::SIGTERM, &default, ptr::null_mut());
                        IN_FLIGHT.fetch_add(1, Ordering::SeqCst);
                        install_handler(libc::SIGTERM);
                        let mut set: libc::sigset_t = std::mem::zeroed();
                        libc::sigemptyset(&mut set);
                        libc::sigaddset(&mut set, libc::SIGTERM);
                        let mut unblocked: libc::sigset_t = std::mem::zeroed();
                        libc::pthread_sigmask(libc::SIG_BLOCK, &set, &mut unblocked);
                        libc::sigdelset(&mut unblocked, libc::SIGTERM);
                        libc::raise(libc::SIGTERM);
                        prepare_child(&unblocked);
                        // Reached only if the pending signal did not end the child.
                        libc::_exit(0);
                    }
                }
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
                let mut status = 0;
                loop {
                    // SAFETY: `pid` is this test's own child.
                    let waited = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
                    if waited == pid {
                        break;
                    }
                    if std::time::Instant::now() >= deadline {
                        // SAFETY: the unreaped child `pid` is this test's own.
                        unsafe { libc::kill(pid, libc::SIGKILL) };
                        // SAFETY: reaps the child just killed.
                        unsafe { libc::waitpid(pid, &mut status, 0) };
                        panic!("the pending signal ran the handler in the child, which hung");
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                assert!(
                    libc::WIFSIGNALED(status) && libc::WTERMSIG(status) == libc::SIGTERM,
                    "the child did not end with the default action of SIGTERM: {status:#x}"
                );
            }
        }
    }
}

#[cfg(not(unix))]
use portable as imp;

/// Supervision without process groups: the non-Unix implementation (also compiled for Unix tests).
///
/// Only the direct child can be killed at the deadline; descendants it started keep running.
/// Each stream is read on its own thread, which hands every chunk over as soon as it is read, so
/// all output read before the deadline is returned. After the deadline the direct child is
/// killed and reaped, and output still arriving within the following grace window
/// (`TIMEOUT_DRAIN_GRACE`, 200 ms), from the dying child or from a surviving descendant that
/// shares its pipes, is collected too; anything later is not. A reader thread still blocked on a
/// pipe that a surviving descendant holds open then stays blocked until that pipe closes or the
/// descendant writes again: that next chunk finds this call gone, is dropped, and the reader
/// closes its end and stops. A quiet descendant can thus keep a reader (and its pipe) alive for as
/// long as it runs.
#[cfg(any(not(unix), test))]
mod portable {
    use std::io::{self, Read};
    use std::process::{Child, Command, ExitStatus};
    use std::sync::atomic::AtomicBool;
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
    use std::thread;
    use std::time::{Duration, Instant};

    use super::{BoundedOutput, Capture, TIMEOUT_DRAIN_GRACE, cancel_requested};

    /// One read from output stream `.0`. An empty chunk signals end-of-file.
    type Chunk = (usize, io::Result<Vec<u8>>);

    /// Most chunks one `receive` takes after the first, so output that never pauses cannot keep
    /// the caller past its deadline.
    const MAX_CHUNKS_PER_RECEIVE: usize = 64;

    pub(super) fn run(
        cmd: &mut Command,
        deadline: Instant,
        mut captures: [Capture<'_>; 2],
        cancel: Option<&AtomicBool>,
    ) -> io::Result<BoundedOutput> {
        let mut child = cmd.spawn()?;
        let (tx, rx) = mpsc::sync_channel::<Chunk>(16);
        let started = [
            start_reader(0, child.stdout.take(), &tx, &mut captures[0]),
            start_reader(1, child.stderr.take(), &tx, &mut captures[1]),
        ];
        drop(tx);
        for result in started {
            if let Err(err) = result {
                let _ = kill_and_wait(&mut child);
                return Err(err);
            }
        }

        let mut status = None;
        let mut poll = Duration::from_millis(1);
        let (timed_out, cancelled) = loop {
            if cancel_requested(cancel) {
                break (false, true);
            }
            if status.is_none() {
                status = match child.try_wait() {
                    Ok(status) => status,
                    Err(err) => {
                        let _ = kill_and_wait(&mut child);
                        return Err(err);
                    }
                };
            }
            if status.is_some() && captures.iter().all(|c| c.eof) {
                break (false, false);
            }
            let now = Instant::now();
            if now >= deadline {
                break (true, false);
            }
            let wait = (deadline - now).min(poll);
            if captures.iter().all(|c| c.eof) {
                // Both streams are closed and only the child's exit is awaited: sleep between
                // checks instead of spinning on a channel that can deliver nothing more.
                thread::sleep(wait);
            } else if let Err(err) = receive(&rx, &mut captures, wait, deadline) {
                let _ = kill_and_wait(&mut child);
                return Err(err);
            }
            poll = (poll * 2).min(Duration::from_millis(25));
        };

        let status = match status {
            Some(status) if !cancelled => status,
            _ => kill_and_wait(&mut child)?,
        };
        if timed_out || cancelled {
            // Collect what the readers still deliver from the killed child.
            let grace_end = Instant::now() + TIMEOUT_DRAIN_GRACE;
            while !captures.iter().all(|c| c.eof) {
                let now = Instant::now();
                if now >= grace_end {
                    break;
                }
                let _ = receive(&rx, &mut captures, grace_end - now, grace_end);
            }
        }
        let [stdout, stderr] = captures;
        Ok(BoundedOutput {
            status,
            stdout: stdout.bytes,
            stderr: stderr.bytes,
            stdout_truncated: stdout.truncated,
            stderr_truncated: stderr.truncated,
            stdout_pipe_timed_out: !stdout.eof,
            stderr_pipe_timed_out: !stderr.eof,
            timed_out,
            cancelled,
        })
    }

    fn kill_and_wait(child: &mut Child) -> io::Result<ExitStatus> {
        let _ = child.kill();
        child.wait()
    }

    /// Wait up to `wait` for the next chunk, then take the chunks already queued: at most
    /// `MAX_CHUNKS_PER_RECEIVE` of them, and none once `deadline` has passed.
    fn receive(
        rx: &Receiver<Chunk>,
        captures: &mut [Capture<'_>; 2],
        wait: Duration,
        deadline: Instant,
    ) -> io::Result<()> {
        let mut apply = |(stream, chunk): Chunk| {
            let capture = &mut captures[stream];
            match chunk {
                Ok(bytes) if !bytes.is_empty() => return capture.push(&bytes),
                Err(err) if capture.sink.is_some() => return Err(err),
                _ => capture.eof = true,
            }
            Ok(())
        };
        match rx.recv_timeout(wait) {
            Ok(chunk) => apply(chunk)?,
            Err(RecvTimeoutError::Timeout) => return Ok(()),
            // Every reader has finished: no stream can deliver anything more.
            Err(RecvTimeoutError::Disconnected) => {
                for capture in captures.iter_mut() {
                    capture.eof = true;
                }
                return Ok(());
            }
        }
        for _ in 0..MAX_CHUNKS_PER_RECEIVE {
            if Instant::now() >= deadline {
                break;
            }
            match rx.try_recv() {
                Ok(chunk) => apply(chunk)?,
                Err(_) => break,
            }
        }
        Ok(())
    }

    /// Start reading `pipe` on its own thread; a missing pipe is already at end-of-file.
    fn start_reader<R: Read + Send + 'static>(
        stream: usize,
        pipe: Option<R>,
        tx: &SyncSender<Chunk>,
        capture: &mut Capture<'_>,
    ) -> io::Result<()> {
        let Some(mut pipe) = pipe else {
            capture.eof = true;
            return Ok(());
        };
        let tx = tx.clone();
        thread::Builder::new()
            .name("hachi-output-reader".to_string())
            .spawn(move || {
                let mut buf = vec![0u8; 8192];
                loop {
                    match pipe.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            // The caller has returned: stop reading and close the pipe.
                            if tx.send((stream, Ok(buf[..n].to_vec()))).is_err() {
                                return;
                            }
                        }
                        Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                        Err(err) => {
                            let _ = tx.send((stream, Err(err)));
                            return;
                        }
                    }
                }
                let _ = tx.send((stream, Ok(Vec::new())));
            })
            .map(|_| ())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::ffi::CString;
    use std::fs::{self, OpenOptions};
    use std::io::Read;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    /// What a [`Witness`] observed about the process holding it.
    #[derive(Debug, PartialEq, Eq)]
    enum Liveness {
        Running,
        Terminated,
    }

    /// A test-owned liveness witness for a process the test cannot wait on (an orphaned
    /// descendant), observed without running `ps`, and stopped without signalling a process ID.
    ///
    /// The process holds the write end of a FIFO that only this test reads, and announces its PID
    /// on it. Every descriptor is released when a process ends, even while it lingers as an
    /// unreaped zombie, so end-of-file on the FIFO confirms termination; `kill(pid, 0)` then
    /// cross-checks the announced PID. Anything else is an observation error, never a pass.
    ///
    /// The holder runs only until a second, test-owned FIFO (its standard input) reaches
    /// end-of-file: closing the test's write end of it is the only way the test ever stops the
    /// holder, so no numeric PID, which could have been reused since, is ever signalled.
    struct Witness {
        dir: PathBuf,
        fifo: PathBuf,
        reader: fs::File,
        announced: Vec<u8>,
        /// The FIFO the holder reads until end-of-file.
        shutdown_fifo: PathBuf,
        /// The only write end of `shutdown_fifo`; dropping it stops the holder.
        shutdown: Option<fs::File>,
    }

    impl Witness {
        fn new(label: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let dir = std::env::temp_dir().join(format!(
                "hachi-proc-witness-{label}-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).expect("witness dir");
            let fifo = dir.join("witness");
            let shutdown_fifo = dir.join("shutdown");
            for path in [&fifo, &shutdown_fifo] {
                let c_path = CString::new(path.as_os_str().as_bytes()).expect("fifo path");
                // SAFETY: a valid NUL-terminated path.
                let made = unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) };
                assert_eq!(made, 0, "mkfifo: {}", io::Error::last_os_error());
            }
            // Non-blocking, so opening needs no writer and reads report "no data yet".
            let reader = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&fifo)
                .expect("open witness");
            // A FIFO's write end opens without blocking only while a reader exists: a reader is
            // held just long enough. The holder's own open for reading then finds this writer.
            let parked_reader = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&shutdown_fifo)
                .expect("open shutdown for reading");
            let shutdown = OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&shutdown_fifo)
                .expect("open shutdown for writing");
            drop(parked_reader);
            Self {
                dir,
                fifo,
                reader,
                announced: Vec::new(),
                shutdown_fifo,
                shutdown: Some(shutdown),
            }
        }

        /// A shell command that runs `program` (no single quotes) holding the witness, with the
        /// shutdown FIFO as its standard input. `program` must end at end-of-file on it (`cat`
        /// does, writing nothing, as nothing is ever written there).
        fn hold(&self, program: &str) -> String {
            format!(
                "sh -c 'printf \"%s\\n\" \"$$\" >&9; exec {program}' 9>'{}' <'{}'",
                self.fifo.display(),
                self.shutdown_fifo.display()
            )
        }

        /// Read what is available: `Ok(true)` once every writer has closed the FIFO.
        fn drain(&mut self) -> io::Result<bool> {
            let mut buf = [0u8; 64];
            loop {
                match self.reader.read(&mut buf) {
                    Ok(0) => return Ok(true),
                    Ok(n) => self.announced.extend_from_slice(&buf[..n]),
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => return Ok(false),
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                    Err(err) => return Err(err),
                }
            }
        }

        /// The PID the holder announced, once its line is complete.
        fn pid(&self) -> Option<i32> {
            let text = std::str::from_utf8(&self.announced).ok()?;
            text.split_once('\n')?.0.trim().parse().ok()
        }

        /// Wait until the holder has announced itself and return its PID.
        ///
        /// End-of-file means nothing before a writer has connected, so only the announcement
        /// counts here.
        fn wait_announced(&mut self, limit: Duration) -> i32 {
            let end = Instant::now() + limit;
            loop {
                self.drain().expect("read witness");
                if let Some(pid) = self.pid() {
                    return pid;
                }
                assert!(
                    Instant::now() < end,
                    "witness holder never announced itself"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        fn observe(&mut self) -> io::Result<Liveness> {
            let closed = self.drain()?;
            let Some(pid) = self.pid() else {
                return Err(io::Error::other(
                    "the witness holder never announced itself",
                ));
            };
            if closed {
                return Ok(Liveness::Terminated);
            }
            // SAFETY: signal 0 only checks that `pid` exists.
            if unsafe { libc::kill(pid, 0) } == 0 {
                return Ok(Liveness::Running);
            }
            let err = io::Error::last_os_error();
            Err(io::Error::other(format!(
                "PID {pid} cannot be observed ({err}) although its witness is still held"
            )))
        }

        /// `Ok(true)` once termination is confirmed, `Ok(false)` if the holder still runs at the
        /// limit, `Err` when liveness cannot be observed.
        fn wait_terminated(&mut self, limit: Duration) -> io::Result<bool> {
            let end = Instant::now() + limit;
            loop {
                if self.observe()? == Liveness::Terminated {
                    return Ok(true);
                }
                if Instant::now() >= end {
                    return Ok(false);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        /// Stop the holder by closing the shutdown FIFO: it reads end-of-file and exits, however
        /// long ago it was started and whatever its PID names by now.
        fn stop_holder(&mut self) {
            drop(self.shutdown.take());
        }
    }

    impl Drop for Witness {
        fn drop(&mut self) {
            self.stop_holder();
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn concurrent_quick_commands_finish_while_a_long_command_is_running() {
        let start = std::sync::Barrier::new(7);
        let cancel = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let long = scope.spawn(|| {
                start.wait();
                run_command_bounded_cancellable(
                    Command::new("sh").args(["-c", "sleep 15"]),
                    Duration::from_secs(10),
                    1024,
                    &cancel,
                )
                .expect("long command")
            });
            let quick: Vec<_> = (0..6)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        run_command_bounded(
                            Command::new("sh").args(["-c", "printf ok"]),
                            Duration::from_secs(3),
                            1024,
                        )
                    })
                })
                .collect();
            let results: Vec<_> = quick
                .into_iter()
                .map(|child| child.join().unwrap())
                .collect();
            cancel.store(true, Ordering::SeqCst);
            assert!(long.join().unwrap().cancelled);
            for result in results {
                let out = result.expect("quick command");
                assert!(out.status.success() && !out.timed_out);
                assert_eq!(out.stdout, b"ok");
            }
        });
    }

    #[test]
    fn completed_command_reports_exit_status_and_both_streams() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "printf out; printf err >&2; exit 3"]);
        let out = run_command_bounded(&mut cmd, Duration::from_secs(10), 1024).expect("run");
        assert!(!out.timed_out);
        assert_eq!(out.status.code(), Some(3));
        assert_eq!(out.stdout, b"out");
        assert_eq!(out.stderr, b"err");
        assert!(!out.stdout_truncated && !out.stderr_truncated);
        assert!(!out.stdout_pipe_timed_out && !out.stderr_pipe_timed_out);
        assert!(!out.cancelled);
    }

    #[test]
    fn a_cancel_flag_kills_the_child_and_its_process_group() {
        use std::sync::Arc;
        use std::sync::atomic::AtomicBool;

        let dir = std::env::temp_dir().join(format!(
            "hachi-cancel-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        let script = dir.join("sleep.sh");
        fs::write(
            &script,
            "#!/bin/sh\necho $$ > \"$1/child\"\nsleep 30 &\necho $! > \"$1/grand\"\nsleep 30\n",
        )
        .expect("write script");
        let flag = Arc::new(AtomicBool::new(false));
        let watcher = {
            let (flag, dir) = (Arc::clone(&flag), dir.clone());
            std::thread::spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(10);
                while Instant::now() < deadline {
                    if dir.join("child").is_file() && dir.join("grand").is_file() {
                        flag.store(true, Ordering::SeqCst);
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            })
        };
        let started = Instant::now();
        let mut cmd = Command::new("sh");
        cmd.arg(&script).arg(&dir);
        let out =
            super::run_command_bounded_cancellable(&mut cmd, Duration::from_secs(60), 1024, &flag)
                .expect("run");
        watcher.join().expect("watcher");
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "cancel took {:?}",
            started.elapsed()
        );
        assert!(out.cancelled, "the run was not reported cancelled");
        assert!(!out.timed_out, "a cancel was reported as a timeout");
        let pid_of = |name: &str| {
            fs::read_to_string(dir.join(name))
                .unwrap_or_default()
                .trim()
                .parse::<i32>()
                .expect(name)
        };
        let alive = |pid: i32| unsafe { libc::kill(pid, 0) } == 0;
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && (alive(pid_of("child")) || alive(pid_of("grand"))) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!alive(pid_of("child")), "the child survived cancellation");
        assert!(
            !alive(pid_of("grand")),
            "a grandchild survived cancellation"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn output_beyond_the_cap_is_truncated_without_blocking_the_child() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "head -c 300000 /dev/zero; exit 0"]);
        let out = run_command_bounded(&mut cmd, Duration::from_secs(10), 1000).expect("run");
        assert!(!out.timed_out);
        assert!(out.status.success());
        assert_eq!(out.stdout.len(), 1000);
        assert!(out.stdout_truncated);
    }

    #[test]
    fn streamed_stdout_bypasses_capture_while_stderr_drains() {
        for portable in [false, true] {
            let mut cmd = Command::new("sh");
            cmd.args([
                "-c",
                "printf start; head -c 300000 /dev/zero >&2; printf finish",
            ]);
            pipe_command(&mut cmd);
            let mut bytes = Vec::new();
            let mut sink = |chunk: &[u8]| {
                bytes.extend_from_slice(chunk);
                Ok(())
            };
            let captures = Capture::pair(4, Some(&mut sink));
            let deadline = deadline_after(Duration::from_secs(10));
            let out = if portable {
                portable::run(&mut cmd, deadline, captures, None)
            } else {
                imp::run(&mut cmd, deadline, captures, None)
            }
            .unwrap();
            assert!(out.status.success() && !out.timed_out);
            assert!(out.stdout.is_empty() && !out.stdout_truncated);
            assert_eq!(bytes, b"startfinish");
            assert!(out.stderr_truncated);
            assert_eq!(out.stderr.len(), 4);
        }
    }

    #[test]
    fn file_redirected_streams_bypass_capture_and_stderr_is_still_captured() {
        let witness = Witness::new("files");
        let input_path = witness.dir.join("in");
        let output_path = witness.dir.join("out");
        fs::write(&input_path, "line one\nline two\n").expect("write input");
        let input = fs::File::open(&input_path).expect("open input");
        let output = fs::File::create(&output_path).expect("create output");
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "cat; printf warn >&2"]);
        let out =
            run_command_with_files(&mut cmd, input, output, Duration::from_secs(10), 64, None)
                .expect("run");
        assert!(out.status.success() && !out.timed_out);
        assert_eq!(out.stderr, b"warn");
        assert!(out.stdout.is_empty());
        assert_eq!(
            fs::read_to_string(&output_path).expect("read output"),
            "line one\nline two\n"
        );
    }

    #[test]
    fn deadline_kills_descendants_of_an_early_exiting_child() {
        // The direct child exits at once; its background descendant keeps both streams open.
        let mut witness = Witness::new("early-exit");
        let mut cmd = Command::new("sh");
        cmd.args(["-c", &format!("{} & exit 0", witness.hold("cat"))]);
        let start = Instant::now();
        let out = run_command_bounded(&mut cmd, Duration::from_millis(300), 1024).expect("run");
        let elapsed = start.elapsed();

        assert!(out.timed_out, "an open stream at the deadline is a timeout");
        assert!(
            elapsed < Duration::from_secs(5),
            "returned after {elapsed:?}"
        );
        // The whole group was killed, so both streams reached end-of-file before returning.
        assert!(!out.stdout_pipe_timed_out && !out.stderr_pipe_timed_out);
        let descendant = witness.wait_announced(Duration::from_secs(5));
        assert!(
            witness
                .wait_terminated(Duration::from_secs(5))
                .expect("observe the descendant"),
            "descendant {descendant} survived the timed-out process group"
        );
    }

    #[test]
    fn deadline_kills_a_running_child_and_its_descendants() {
        let mut witness = Witness::new("running");
        let mut cmd = Command::new("sh");
        cmd.args(["-c", &format!("{} & wait", witness.hold("cat"))]);
        let out = run_command_bounded(&mut cmd, Duration::from_millis(300), 1024).expect("run");
        assert!(out.timed_out);
        assert!(!out.status.success());
        let descendant = witness.wait_announced(Duration::from_secs(5));
        assert!(
            witness
                .wait_terminated(Duration::from_secs(5))
                .expect("observe the descendant"),
            "descendant {descendant} survived the timed-out process group"
        );
    }

    #[test]
    fn a_child_reaped_elsewhere_is_never_signalled() {
        // SIGCHLD is process-wide. Use a fresh test process so it cannot inherit a
        // locked spawn mutex from another test thread across a bare fork.
        const CHILD: &str = "HACHI_TEST_IGNORE_SIGCHLD";
        if env::var_os(CHILD).is_none() {
            let mut cmd = Command::new(env::current_exe().expect("test executable"));
            cmd.args([
                "--exact",
                "proc::tests::a_child_reaped_elsewhere_is_never_signalled",
                "--nocapture",
            ])
            .env(CHILD, "1");
            let out = run_command_bounded(&mut cmd, Duration::from_secs(60), MAX_OUTPUT_BYTES)
                .expect("isolated test");
            assert!(
                out.status.success() && !out.timed_out,
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(String::from_utf8_lossy(&out.stdout).contains("1 passed"));
            return;
        }

        // With SIGCHLD ignored the kernel reaps the shell. Neither its reusable PID
        // nor the group containing its still-running descendant may be signalled.
        let mut witness = Witness::new("reaped-elsewhere");
        let script = format!("{} >/dev/null 2>&1 & exit 0", witness.hold("cat"));
        // SAFETY: only the isolated process changes its own SIGCHLD disposition.
        unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
        let mut cmd = Command::new("sh");
        cmd.args(["-c", &script]);
        assert!(matches!(
            run_command_bounded(&mut cmd, Duration::from_secs(20), 1024),
            Err(err) if err.to_string().contains("ECHILD")
        ));
        let descendant = witness.wait_announced(Duration::from_secs(20));
        assert_eq!(
            witness.observe().expect("observe the descendant"),
            Liveness::Running,
            "descendant {descendant} was signalled after its leader was reaped elsewhere"
        );
        witness.stop_holder();
        assert!(
            witness
                .wait_terminated(Duration::from_secs(10))
                .expect("observe the stopped descendant"),
            "descendant {descendant} outlived the end of its shutdown channel"
        );
    }

    #[test]
    fn descendant_outside_the_group_cannot_block_the_return() {
        // `setsid` moves the descendant out of the killed process group while it keeps the
        // inherited streams open; the call must still return and report the open streams.
        let mut witness = Witness::new("setsid");
        let held = witness.hold("perl -MPOSIX -e \"POSIX::setsid(); exec q(cat)\"");
        let mut cmd = Command::new("sh");
        cmd.args(["-c", &format!("{held} & exit 0")]);
        let start = Instant::now();
        let out = run_command_bounded(&mut cmd, Duration::from_millis(300), 1024).expect("run");
        let elapsed = start.elapsed();

        witness.wait_announced(Duration::from_secs(5));
        let escaped = witness.observe().expect("observe the descendant") == Liveness::Running;
        witness.stop_holder();
        if !escaped {
            // No usable `perl` on this machine: the descendant never detached.
            return;
        }
        assert!(out.timed_out);
        assert!(
            elapsed < Duration::from_secs(5),
            "returned after {elapsed:?}"
        );
        assert!(out.stdout_pipe_timed_out && out.stderr_pipe_timed_out);
        assert!(
            witness
                .wait_terminated(Duration::from_secs(5))
                .expect("observe the stopped descendant"),
            "the detached descendant outlived the end of its shutdown channel"
        );
    }

    #[test]
    fn witness_reports_a_running_holder_and_its_termination() {
        let mut witness = Witness::new("self-check");
        // `exec`, so the holder is this test's direct child and no shell reports its death.
        let mut holder = Command::new("sh")
            .args(["-c", &format!("exec {}", witness.hold("cat"))])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn holder");
        let pid = witness.wait_announced(Duration::from_secs(5));
        assert_eq!(u32::try_from(pid).ok(), Some(holder.id()));
        assert_eq!(witness.observe().expect("observe"), Liveness::Running);
        // An unreaped zombie no longer holds the witness: termination is still confirmed.
        // SAFETY: `pid` is this test's own child.
        unsafe { libc::kill(pid, libc::SIGKILL) };
        assert!(
            witness
                .wait_terminated(Duration::from_secs(5))
                .expect("observe")
        );
        let _ = holder.wait();

        // A second holder is stopped through its shutdown channel alone, never by its PID.
        let mut witness = Witness::new("self-check-stop");
        let mut holder = Command::new("sh")
            .args(["-c", &format!("exec {}", witness.hold("cat"))])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn holder");
        witness.wait_announced(Duration::from_secs(5));
        assert_eq!(witness.observe().expect("observe"), Liveness::Running);
        witness.stop_holder();
        assert!(
            witness
                .wait_terminated(Duration::from_secs(5))
                .expect("observe")
        );
        let status = holder.wait().expect("wait holder");
        assert!(
            status.success(),
            "the holder was killed, not stopped: {status}"
        );
    }

    #[test]
    fn portable_fallback_returns_the_output_read_before_the_deadline() {
        // The fallback kills only the direct child, so the descendant keeps both pipes open past
        // the deadline. The output written before then must still be returned.
        let mut witness = Witness::new("portable");
        let mut cmd = Command::new("sh");
        cmd.args([
            "-c",
            &format!(
                "{} & printf 'before the deadline\\n'; exit 0",
                witness.hold("cat")
            ),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
        let start = Instant::now();
        let out = portable::run(
            &mut cmd,
            Instant::now() + Duration::from_millis(300),
            Capture::pair(1024, None),
            None,
        )
        .expect("run");
        let elapsed = start.elapsed();

        assert!(
            elapsed < Duration::from_secs(5),
            "returned after {elapsed:?}"
        );
        assert!(out.timed_out, "an open stream at the deadline is a timeout");
        assert!(out.stdout_pipe_timed_out && out.stderr_pipe_timed_out);
        assert_eq!(out.stdout, b"before the deadline\n");
        witness.wait_announced(Duration::from_secs(5));
        witness.stop_holder();
        assert!(
            witness
                .wait_terminated(Duration::from_secs(5))
                .expect("observe")
        );
    }

    #[test]
    fn portable_fallback_reports_a_completed_command() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "printf out; printf err >&2; exit 4"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let out = portable::run(
            &mut cmd,
            Instant::now() + Duration::from_secs(10),
            Capture::pair(1024, None),
            None,
        )
        .expect("run");
        assert!(!out.timed_out);
        assert_eq!(out.status.code(), Some(4));
        assert_eq!(out.stdout, b"out");
        assert_eq!(out.stderr, b"err");
    }

    /// CPU time the calling thread has used so far.
    fn thread_cpu_time() -> Duration {
        // SAFETY: `timespec` is plain data that `clock_gettime` fills in.
        let mut now: libc::timespec = unsafe { std::mem::zeroed() };
        // SAFETY: a valid clock ID and out-pointer.
        assert_eq!(
            unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut now) },
            0
        );
        Duration::new(
            u64::try_from(now.tv_sec).expect("seconds"),
            u32::try_from(now.tv_nsec).expect("nanoseconds"),
        )
    }

    #[test]
    fn portable_fallback_sleeps_while_a_child_with_closed_streams_runs() {
        // Both streams close at once; the child itself keeps running for half a second.
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "exec >&- 2>&-; sleep 0.5; exit 3"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let cpu_before = thread_cpu_time();
        let start = Instant::now();
        let out = portable::run(
            &mut cmd,
            Instant::now() + Duration::from_secs(10),
            Capture::pair(1024, None),
            None,
        )
        .expect("run");
        let (elapsed, cpu) = (start.elapsed(), thread_cpu_time() - cpu_before);
        assert!(!out.timed_out);
        assert_eq!(out.status.code(), Some(3));
        assert!(elapsed >= Duration::from_millis(400), "{elapsed:?}");
        assert!(
            cpu < Duration::from_millis(250),
            "the supervisor spun for {cpu:?} of {elapsed:?} waiting for the child"
        );
    }

    #[test]
    fn portable_fallback_meets_its_deadline_under_unbroken_output() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "exec yes hachi-flood"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let start = Instant::now();
        let out = portable::run(
            &mut cmd,
            Instant::now() + Duration::from_millis(300),
            Capture::pair(4096, None),
            None,
        )
        .expect("run");
        let elapsed = start.elapsed();
        assert!(out.timed_out);
        assert!(out.stdout_truncated);
        assert!(
            elapsed < Duration::from_secs(5),
            "an unbroken stream held the call for {elapsed:?}"
        );
    }

    #[test]
    fn a_supervised_child_starts_with_the_termination_signals_unblocked() {
        // SAFETY: reads this thread's signal mask only.
        let mask = || unsafe {
            let mut current: libc::sigset_t = std::mem::zeroed();
            libc::pthread_sigmask(libc::SIG_SETMASK, std::ptr::null(), &mut current);
            [libc::SIGHUP, libc::SIGINT, libc::SIGTERM]
                .map(|signal| libc::sigismember(&current, signal) == 1)
        };
        let before = mask();
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "kill -TERM $$; echo survived"]);
        let out = run_command_bounded(&mut cmd, Duration::from_secs(10), 1024).expect("run");
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(
            out.status.signal(),
            Some(libc::SIGTERM),
            "the child ran with SIGTERM blocked: {:?}",
            String::from_utf8_lossy(&out.stdout)
        );
        assert_eq!(mask(), before, "the caller's signal mask was not restored");
    }

    #[test]
    fn library_calls_leave_the_hosts_signal_handlers_alone() {
        // SAFETY: reads the current disposition only.
        let disposition = |signal| unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            libc::sigaction(signal, std::ptr::null(), &mut action);
            action.sa_sigaction
        };
        let signals = [libc::SIGHUP, libc::SIGINT, libc::SIGTERM];
        let before = signals.map(disposition);
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "exit 0"]);
        run_command_bounded(&mut cmd, Duration::from_secs(10), 1024).expect("run");
        assert_eq!(signals.map(disposition), before);
    }
}
