use std::cell::Cell;
use std::env;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::cache::{is_offline, remove_read_only_tree};
use crate::dir::Dir;
use crate::error::{HachiError, Result};
use crate::pin::{self, ResolutionMode, ResolvedStack};
use crate::proc::{
    self, BoundedOutput, DEFAULT_TIMEOUT_SECS, ENV_GATE_TIMEOUT_SECS, ENV_GIT_TIMEOUT_SECS,
    MAX_OUTPUT_BYTES, clear_git_repo_env, hold_termination, run_command_bounded, timeout_from_env,
};
use crate::python::discover_python_cancellable;

/// Environment variable passed to repo scripts so they read stack files from the resolved stack.
pub const ENV_STACK_ROOT: &str = "HACHI_STACK_ROOT";

/// Largest gate script (2 MiB) that is read, checked and run.
const MAX_SCRIPT_BYTES: u64 = 2 * 1024 * 1024;

/// Live sealed gate script copies registered for async-signal-safe removal on termination.
///
/// Every sealed script owns one pair of slots, which `register` claims and returns and only its
/// owner withdraws, so registrations made and withdrawn on other threads at the same time never
/// touch it. Registering and withdrawing happen with the termination signals held off (see
/// `hold_termination`), and the termination handler waits for those before it calls
/// `unlink_all`, so it never meets a pair half registered or half withdrawn.
#[cfg(unix)]
mod sealed_script_registry {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr;
    use std::sync::atomic::{AtomicPtr, Ordering};

    /// How many sealed scripts can be registered at once: as many as the children the termination
    /// handling supervises at once (`SLOTS` in `proc`), since every gate run seals one script and
    /// runs one child.
    const MAX_SEALED_SCRIPTS: usize = 64;

    static REGISTRY: Registry = Registry::new();

    /// Paired slots: index `i` of `dirs` and of `scripts` hold one sealed script's private
    /// directory and its copy, as pointers from [`CString::into_raw`]; a null pointer marks a
    /// free slot. A pair is claimed by taking its directory slot, and withdrawn by freeing its
    /// copy slot first, so a free directory slot always has a free copy slot beside it. A path
    /// leaves its slot only by an atomic swap, and only the one that swapped it out uses or frees
    /// it.
    struct Registry {
        dirs: [AtomicPtr<libc::c_char>; MAX_SEALED_SCRIPTS],
        scripts: [AtomicPtr<libc::c_char>; MAX_SEALED_SCRIPTS],
    }

    impl Registry {
        const fn new() -> Self {
            Self {
                dirs: [const { AtomicPtr::new(ptr::null_mut()) }; MAX_SEALED_SCRIPTS],
                scripts: [const { AtomicPtr::new(ptr::null_mut()) }; MAX_SEALED_SCRIPTS],
            }
        }

        /// Claim a free pair for the directory `dir` and the copy `script` in it, and return its
        /// index; `None`, with nothing registered, when every pair is taken (or a path holds a
        /// NUL byte).
        fn register(&self, dir: &Path, script: &Path) -> Option<usize> {
            let dir = CString::new(dir.as_os_str().as_bytes()).ok()?;
            let script = CString::new(script.as_os_str().as_bytes()).ok()?;
            let dir = dir.into_raw();
            let slot = self.dirs.iter().position(|slot| {
                slot.compare_exchange(ptr::null_mut(), dir, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
            });
            match slot {
                // Free, since the directory slot was (see `Registry`), and now this pair's alone.
                Some(slot) => self.scripts[slot].store(script.into_raw(), Ordering::SeqCst),
                // SAFETY: `dir` came from `into_raw` above and was stored in no slot.
                None => drop(unsafe { CString::from_raw(dir) }),
            }
            slot
        }

        /// Withdraw the pair `slot` that [`Registry::register`] returned, touching no other pair:
        /// the copy's slot is freed first, then the directory's, which frees the pair.
        fn unregister(&self, slot: usize) {
            for half in [&self.scripts[slot], &self.dirs[slot]] {
                let path = half.swap(ptr::null_mut(), Ordering::SeqCst);
                if !path.is_null() {
                    // SAFETY: `path` came from `CString::into_raw`, and the swap took it out of
                    // its slot, so nothing else uses or frees it.
                    drop(unsafe { CString::from_raw(path) });
                }
            }
        }

        /// Unlink every registered copy, then remove its directory, emptied by that. See
        /// [`unlink_all`].
        fn unlink_all(&self) {
            for (script, dir) in self.scripts.iter().zip(&self.dirs) {
                let script = script.swap(ptr::null_mut(), Ordering::SeqCst);
                if !script.is_null() {
                    // SAFETY: `script` is a NUL-terminated path the swap took out of its slot;
                    // it is never freed here, since allocator calls are not async-signal-safe.
                    let _ = unsafe { libc::unlink(script) };
                }
                let dir = dir.swap(ptr::null_mut(), Ordering::SeqCst);
                if !dir.is_null() {
                    // SAFETY: as for `script`.
                    let _ = unsafe { libc::rmdir(dir) };
                }
            }
        }
    }

    /// Register the sealed directory `dir` and the script copy `script` inside it for removal by
    /// [`unlink_all`], and return the pair that holds them for [`unregister`]. Neither path
    /// needs to exist yet. `None` when every pair is taken: that copy is then not removed on
    /// termination, as a child past the supervised ones is not covered.
    pub(super) fn register(dir: &Path, script: &Path) -> Option<usize> {
        REGISTRY.register(dir, script)
    }

    /// Withdraw the pair `slot` that [`register`] returned, and no other.
    pub(super) fn unregister(slot: Option<usize>) {
        if let Some(slot) = slot {
            REGISTRY.unregister(slot);
        }
    }

    /// Unlink every registered script copy, then remove its directory, emptied by that, as this
    /// process ends on a termination signal. Async-signal-safe: atomic swaps, `unlink` and
    /// `rmdir` only, without allocating or freeing memory (the paths are left allocated). A path
    /// that does not exist (not created yet, or already removed) only makes its call fail with
    /// `ENOENT`, which is ignored like every other failure.
    pub(crate) unsafe fn unlink_all() {
        REGISTRY.unlink_all();
    }

    #[cfg(test)]
    mod tests {
        use std::collections::BTreeSet;
        use std::ffi::{CStr, OsStr};
        use std::fs;
        use std::path::PathBuf;
        use std::sync::Barrier;

        use super::*;

        /// The directory and the copy the pair `slot` holds.
        fn held(registry: &Registry, slot: usize) -> (Option<PathBuf>, Option<PathBuf>) {
            let read = |half: &AtomicPtr<libc::c_char>| {
                let path = half.load(Ordering::SeqCst);
                // SAFETY: a stored path is a valid C string that only the pair's owner (the
                // caller) frees.
                let bytes = (!path.is_null()).then(|| unsafe { CStr::from_ptr(path) }.to_bytes());
                bytes.map(|bytes| PathBuf::from(OsStr::from_bytes(bytes)))
            };
            (read(&registry.dirs[slot]), read(&registry.scripts[slot]))
        }

        fn all_free(registry: &Registry) -> bool {
            registry
                .dirs
                .iter()
                .chain(&registry.scripts)
                .all(|half| half.load(Ordering::SeqCst).is_null())
        }

        #[test]
        fn concurrent_registrations_never_touch_each_others_pairs() {
            const ROUNDS: usize = 300;
            let registry = Registry::new();
            // As many threads as pairs, each holding at most one, all contending for the first
            // free pair: a pair disturbed, lost or leaked makes an assertion below fail, or
            // leaves a thread with no free pair.
            let start = Barrier::new(MAX_SEALED_SCRIPTS);
            std::thread::scope(|scope| {
                for thread in 0..MAX_SEALED_SCRIPTS {
                    let (registry, start) = (&registry, &start);
                    scope.spawn(move || {
                        start.wait();
                        for round in 0..ROUNDS {
                            let dir = PathBuf::from(format!("/hachi-gate-{thread}-{round}"));
                            let script = dir.join("check_config.py");
                            let slot = registry.register(&dir, &script).expect("a free pair");
                            std::thread::yield_now();
                            assert_eq!(
                                held(registry, slot),
                                (Some(dir), Some(script)),
                                "pair {slot} changed while its owner held it"
                            );
                            registry.unregister(slot);
                        }
                    });
                }
            });
            assert!(all_free(&registry), "a withdrawn pair is still registered");
        }

        #[test]
        fn every_pair_registered_at_once_is_removed_on_termination() {
            let base =
                std::env::temp_dir().join(format!("hachi-gate-registry-{}", std::process::id()));
            fs::create_dir_all(&base).expect("mkdir");
            let registry = Registry::new();
            let pairs: Vec<(usize, PathBuf, PathBuf)> = std::thread::scope(|scope| {
                let threads: Vec<_> = (0..MAX_SEALED_SCRIPTS)
                    .map(|n| {
                        let (registry, base) = (&registry, &base);
                        scope.spawn(move || {
                            let dir = base.join(format!("hachi-gate-{n}"));
                            let script = dir.join("check_config.py");
                            let slot = registry.register(&dir, &script).expect("a free pair");
                            fs::create_dir(&dir).expect("mkdir");
                            fs::write(&script, "print()\n").expect("write");
                            (slot, dir, script)
                        })
                    })
                    .collect();
                threads
                    .into_iter()
                    .map(|thread| thread.join().expect("thread"))
                    .collect()
            });
            let slots: BTreeSet<usize> = pairs.iter().map(|(slot, ..)| *slot).collect();
            assert_eq!(slots.len(), MAX_SEALED_SCRIPTS, "two scripts share a pair");
            for (slot, dir, script) in &pairs {
                assert_eq!(
                    held(&registry, *slot),
                    (Some(dir.clone()), Some(script.clone()))
                );
            }
            let extra = base.join("hachi-gate-extra");
            assert_eq!(registry.register(&extra, &extra.join("x.py")), None);

            // The paths it takes out are left allocated, as in the termination handler.
            registry.unlink_all();
            assert!(all_free(&registry));
            for (_, dir, _) in &pairs {
                assert!(
                    fs::symlink_metadata(dir).is_err(),
                    "{} outlived termination",
                    dir.display()
                );
            }
            fs::remove_dir(&base).expect("every sealed directory is gone");
        }
    }
}

#[cfg(unix)]
pub(crate) use sealed_script_registry::unlink_all as unlink_sealed_gate_scripts_for_termination;

/// A gate script's checked bytes, sealed for one run in a private temporary directory.
///
/// The script is opened once, as a regular file reached through the resolved stack's directory
/// handle (see [`Dir`]; a symlink is refused), and read in full. Exactly those bytes are written
/// into a directory of this process's user alone (see [`pin::make_private`]) and run from
/// there: the stack's script is never opened again, so replacing it after the check (in a
/// writable local checkout, say) changes neither the bytes that run nor the arguments chosen
/// from them. The copy keeps the script's file name; its directory is removed on drop.
struct SealedScript {
    /// The script in the stack, as diagnostics and the reported command name it.
    shown: PathBuf,
    /// The private directory holding the copy.
    dir: PathBuf,
    /// The copy that runs.
    path: PathBuf,
    /// The registry pair that has the termination handler remove `dir` and `path`; `None` when
    /// every pair was taken.
    #[cfg(unix)]
    slot: Option<usize>,
}

impl SealedScript {
    /// Seal the script `name` of the stack directory `folder`, returning it with its bytes.
    fn seal(resolved: &ResolvedStack, folder: &str, name: &str) -> Result<(Self, Vec<u8>)> {
        check_cancelled()?;
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let shown = resolved.stack_root.join(folder).join(name);
        let missing = || HachiError::NotFound(format!("missing {name} at {}", shown.display()));
        let parent = resolved.stack_dir.open_dir(folder)?.ok_or_else(missing)?;
        let (file, len) = parent.open_file(name)?.ok_or_else(missing)?;
        let too_large = || {
            HachiError::InvalidManifest(format!(
                "{name} at {} exceeds {MAX_SCRIPT_BYTES} byte safety cap",
                shown.display()
            ))
        };
        if len > MAX_SCRIPT_BYTES {
            return Err(too_large());
        }
        let mut bytes = Vec::new();
        file.take(MAX_SCRIPT_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| HachiError::io(&shown, e))?;
        if bytes.len() as u64 > MAX_SCRIPT_BYTES {
            return Err(too_large());
        }

        check_cancelled()?;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir_name = format!(
            "hachi-gate-{}-{}-{nanos}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let temp = temp_root()?;
        let dir = temp.path().join(&dir_name);
        let path = dir.join(name);
        // Both paths are registered for the termination handler before either exists, and every
        // entry is created with the termination signals held off. A signal therefore never finds
        // the directory or the copy on disk without its registration, nor a registered path
        // that belongs to anyone else: an entry already at the name makes the creation fail, and
        // both registrations are withdrawn before the signal is handled. Writing the bytes
        // afterwards creates no entry, so it needs no holding off.
        let (sealed, mut copy) = hold_termination(|| -> Result<(Self, File)> {
            #[cfg(unix)]
            let slot = sealed_script_registry::register(&dir, &path);
            let private = match temp.create_dir(&dir_name, true) {
                Ok(private) => private,
                Err(err) => {
                    #[cfg(unix)]
                    sealed_script_registry::unregister(slot);
                    return Err(err);
                }
            };
            // From here on, dropping `sealed` removes the directory and then withdraws both
            // registrations.
            let sealed = Self {
                shown,
                dir,
                path,
                #[cfg(unix)]
                slot,
            };
            pin::make_private(&private)?;
            let copy = private.create_file(name, true)?;
            Ok((sealed, copy))
        })
        .map_err(|e| HachiError::io(temp.path(), e))??;
        copy.write_all(&bytes)
            .and_then(|()| copy.flush())
            .and_then(|()| {
                let mut permissions = copy.metadata()?.permissions();
                permissions.set_readonly(true);
                copy.set_permissions(permissions)
            })
            .map_err(|e| HachiError::io(&sealed.path, e))?;
        check_cancelled()?;
        Ok((sealed, bytes))
    }
}

impl Drop for SealedScript {
    fn drop(&mut self) {
        // Removed first and unregistered after, with the termination signals held off, so a
        // signal never finds the directory on disk unregistered, nor a registered path that
        // someone else may have created after the removal. If the handler has already begun
        // ending this process, it removes both registered paths itself.
        let _ = hold_termination(|| {
            let _ = remove_read_only_tree(&self.dir);
            #[cfg(unix)]
            sealed_script_registry::unregister(self.slot);
        });
    }
}

/// The system's temporary directory, opened. On Unix it is resolved first, so a temporary
/// directory reached through a symlink (`/tmp` on macOS) is opened where it really is.
fn temp_root() -> Result<Dir> {
    let temp = env::temp_dir();
    #[cfg(unix)]
    let temp = fs::canonicalize(&temp).map_err(|e| HachiError::io(&temp, e))?;
    Dir::open(&temp)
}

/// Apply the environment every gate subprocess runs under.
///
/// The gate inspects `resolved.repo_root`, so the caller's git repository context (`GIT_DIR`,
/// `GIT_WORK_TREE`, `GIT_INDEX_FILE`, ... as exported by a hook of another repository) is
/// removed and git discovers the repository from the gate's working directory. Bytecode writing
/// is disabled for every Python process a gate starts, including nested ones.
fn isolate_gate_env(cmd: &mut Command) {
    clear_git_repo_env(cmd);
    cmd.env("PYTHONDONTWRITEBYTECODE", "1");
}

thread_local! {
    /// Cancellation flag for the gate running on this thread, if the caller asked for one.
    static GATE_CANCEL: Cell<Option<Arc<AtomicBool>>> = const { Cell::new(None) };
}

/// Install `flag` as the cancellation flag for gates started on this thread.
///
/// Dropping the guard restores the previous flag. Gate subprocesses poll it from the same wait
/// as the gate timeout: when it becomes set, the child and (on Unix) its process group are
/// killed and the gate returns `HachiError::Cancelled`.
pub(crate) struct CancelScope {
    prev: Option<Arc<AtomicBool>>,
}

impl CancelScope {
    pub(crate) fn enter(flag: Arc<AtomicBool>) -> Self {
        let prev = GATE_CANCEL.with(|slot| slot.replace(Some(flag)));
        Self { prev }
    }
}

impl Drop for CancelScope {
    fn drop(&mut self) {
        let prev = self.prev.take();
        GATE_CANCEL.with(|slot| slot.set(prev));
    }
}

fn active_gate_cancel() -> Option<Arc<AtomicBool>> {
    GATE_CANCEL.with(|slot| {
        let current = slot.take();
        let cloned = current.clone();
        slot.set(current);
        cloned
    })
}

pub(crate) fn check_cancelled() -> Result<()> {
    if active_gate_cancel().is_some_and(|flag| flag.load(Ordering::SeqCst)) {
        Err(HachiError::Cancelled)
    } else {
        Ok(())
    }
}

/// Outcome of one gate subprocess, distinct from a timeout so a cancelled run is not reported
/// as a timed-out gate.
enum GateCommand {
    Output(BoundedOutput),
    Cancelled,
}

/// Run `cmd` with the gate timeout, polling this thread's cancellation flag alongside it.
fn run_gate_subprocess(cmd: &mut Command, timeout: std::time::Duration) -> io::Result<GateCommand> {
    let cancel = active_gate_cancel();
    if cancel
        .as_ref()
        .is_some_and(|flag| flag.load(Ordering::SeqCst))
    {
        return Ok(GateCommand::Cancelled);
    }
    let output = if let Some(flag) = cancel.as_ref() {
        proc::run_command_bounded_cancellable(cmd, timeout, MAX_OUTPUT_BYTES, flag)?
    } else {
        run_command_bounded(cmd, timeout, MAX_OUTPUT_BYTES)?
    };
    if output.cancelled {
        Ok(GateCommand::Cancelled)
    } else {
        Ok(GateCommand::Output(output))
    }
}

/// Structured result of executing a mechanical stack gate.
#[derive(Debug, Clone, Serialize)]
pub struct GateOutput {
    pub gate: String,
    pub passed: bool,
    pub exit_code: i32,
    pub stack_version: String,
    pub stack_root: String,
    pub command: String,
    pub stdout: String,
    pub stderr: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stdout_truncated: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stderr_truncated: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub timed_out: bool,
}

/// Execute `scripts/check_config.py` against `resolved`.
///
/// The script runs from a sealed copy of the bytes it was checked as (see [`SealedScript`]),
/// and its arguments are chosen from those same bytes.
pub fn run_check_config(
    resolved: &ResolvedStack,
    todo: bool,
    all: bool,
    binds: Option<&str>,
    offline_flag: bool,
) -> Result<GateOutput> {
    let (script, bytes) = SealedScript::seal(resolved, "scripts", "check_config.py")?;
    let supports_stack_root = contains(&bytes, b"--stack-root");
    let offline = is_offline(offline_flag);

    let runner = discover_python_cancellable(active_gate_cancel().as_deref())?;
    check_cancelled()?;
    let mut cmd = runner.command_for_script(&script.path, offline);
    cmd.current_dir(&resolved.repo_root);
    isolate_gate_env(&mut cmd);

    let mut args_display = vec![
        runner.display_label(offline),
        script.shown.display().to_string(),
    ];
    if supports_stack_root {
        // Explicitly anchor --config-root to app_root so check_config.py never infers a parent
        // directory outside the repository or cache.
        cmd.arg("--config-root")
            .arg(&resolved.app_root)
            .arg("--stack-root")
            .arg(&resolved.stack_root)
            .arg("--app-root")
            .arg(&resolved.app_root);
        args_display.extend([
            "--config-root".to_string(),
            resolved.app_root.display().to_string(),
            "--stack-root".to_string(),
            resolved.stack_root.display().to_string(),
            "--app-root".to_string(),
            resolved.app_root.display().to_string(),
        ]);
    } else if let Some(cache_ver_dir) = &resolved.cache_version_dir {
        // Backward compatibility for stack releases prior to `--stack-root` (e.g. v0.8.0):
        // the shared cache stores only `stack/` inside `<cache_ver_dir>/`.
        cmd.arg("--config-root")
            .arg(cache_ver_dir)
            .arg("--app-root")
            .arg(&resolved.app_root);
        args_display.extend([
            "--config-root".to_string(),
            cache_ver_dir.display().to_string(),
            "--app-root".to_string(),
            resolved.app_root.display().to_string(),
        ]);
    } else if resolved.mode == ResolutionMode::LegacySubtree {
        cmd.arg("--config-root").arg(&resolved.app_root);
        args_display.extend([
            "--config-root".to_string(),
            resolved.app_root.display().to_string(),
        ]);
    } else if resolved.stack_root.file_name().and_then(|n| n.to_str()) == Some("stack") {
        let parent = resolved.stack_root.parent().ok_or_else(|| {
            HachiError::NotFound("stack root has no parent directory".to_string())
        })?;
        cmd.arg("--config-root")
            .arg(parent)
            .arg("--app-root")
            .arg(&resolved.app_root);
        args_display.extend([
            "--config-root".to_string(),
            parent.display().to_string(),
            "--app-root".to_string(),
            resolved.app_root.display().to_string(),
        ]);
    } else {
        return Err(HachiError::InvalidManifest(format!(
            "stack at {} predates --stack-root and is not inside a 'stack/' parent directory",
            resolved.stack_root.display()
        )));
    }

    if todo {
        cmd.arg("--todo");
        args_display.push("--todo".to_string());
    }
    if all {
        cmd.arg("--all");
        args_display.push("--all".to_string());
    }
    if let Some(target_id) = binds {
        cmd.arg("--binds").arg(target_id);
        args_display.push("--binds".to_string());
        args_display.push(target_id.to_string());
    }

    let timeout = timeout_from_env(ENV_GATE_TIMEOUT_SECS, DEFAULT_TIMEOUT_SECS);
    let output = match run_gate_subprocess(&mut cmd, timeout)
        .map_err(|e| HachiError::io(&script.shown, e))?
    {
        GateCommand::Cancelled => return Err(HachiError::Cancelled),
        GateCommand::Output(output) => output,
    };
    let gate_name = if todo { "todo" } else { "check" };
    Ok(build_gate_output(
        gate_name,
        resolved,
        args_display.join(" "),
        output,
        timeout.as_secs(),
    ))
}

/// Execute one of the stack's `repo-scripts/*.sh` scripts with `HACHI_STACK_ROOT` set.
///
/// The script runs from a sealed copy of the bytes it was checked as (see [`SealedScript`]).
pub fn run_repo_script(
    resolved: &ResolvedStack,
    gate_name: &str,
    script_name: &str,
    extra_args: &[&str],
) -> Result<GateOutput> {
    let (script, _) = SealedScript::seal(resolved, "repo-scripts", script_name)?;

    let top_level = ensure_work_tree_is_the_project(resolved, gate_name)?;

    check_cancelled()?;
    let mut cmd = Command::new("bash");
    cmd.arg(&script.path)
        .args(extra_args)
        .current_dir(&resolved.repo_root)
        .env(ENV_STACK_ROOT, &resolved.stack_root);
    isolate_gate_env(&mut cmd);
    confine_git_discovery(&mut cmd, &top_level, gate_name)?;

    let timeout = timeout_from_env(ENV_GATE_TIMEOUT_SECS, DEFAULT_TIMEOUT_SECS);
    let output = match run_gate_subprocess(&mut cmd, timeout)
        .map_err(|e| HachiError::io(&script.shown, e))?
    {
        GateCommand::Cancelled => return Err(HachiError::Cancelled),
        GateCommand::Output(output) => output,
    };
    let mut cmd_parts = vec![
        format!("{ENV_STACK_ROOT}={}", resolved.stack_root.display()),
        "bash".to_string(),
        script.shown.display().to_string(),
    ];
    cmd_parts.extend(extra_args.iter().map(|s| (*s).to_string()));

    Ok(build_gate_output(
        gate_name,
        resolved,
        cmd_parts.join(" "),
        output,
        timeout.as_secs(),
    ))
}

/// Refuse a shell gate unless git identifies the project root as its work tree's top level, and
/// return that top level as git printed it.
///
/// The `repo-scripts/*.sh` gates change to `git rev-parse --show-toplevel` and inspect every
/// tracked file there. A project configured in a subdirectory of a larger repository would thus be
/// checked (or, for `rename`, rewritten) together with its sibling projects, and a project outside
/// any work tree has no tracked files to check at all, so the gate runs only when
/// `git rev-parse --show-toplevel` succeeds and names the project root itself. The gate's own
/// discovery is then kept below the directory holding it (see [`confine_git_discovery`]).
fn ensure_work_tree_is_the_project(resolved: &ResolvedStack, gate_name: &str) -> Result<PathBuf> {
    let mut cmd = Command::new("git");
    cmd.args(["rev-parse", "--show-toplevel"])
        .current_dir(&resolved.repo_root);
    isolate_gate_env(&mut cmd);
    let timeout = timeout_from_env(ENV_GIT_TIMEOUT_SECS, DEFAULT_TIMEOUT_SECS);
    let out = match run_gate_subprocess(&mut cmd, timeout).map_err(|e| {
        HachiError::Git(format!(
            "failed to run git to check the scope of gate '{gate_name}': {e}"
        ))
    })? {
        GateCommand::Cancelled => return Err(HachiError::Cancelled),
        GateCommand::Output(out) => out,
    };
    if out.timed_out {
        return Err(HachiError::Git(format!(
            "git rev-parse timed out after {}s while checking the scope of gate '{gate_name}'",
            timeout.as_secs()
        )));
    }
    let project = fs::canonicalize(&resolved.repo_root)
        .map_err(|e| HachiError::io(&resolved.repo_root, e))?;
    if !out.status.success() {
        return Err(HachiError::GateScope(format!(
            "gate '{gate_name}' inspects the files git tracks, but git does not identify the project at '{}' as a work tree ({}: {}); run the gate in a git repository whose top level is the project, for example after `git init` there",
            project.display(),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    let printed = parse_top_level(&out.stdout).ok_or_else(|| {
        HachiError::Git(format!(
            "git reported an unreadable work-tree top level for gate '{gate_name}'"
        ))
    })?;
    let top_level = fs::canonicalize(&printed).map_err(|e| HachiError::io(&printed, e))?;
    if top_level == project {
        return Ok(printed);
    }
    Err(HachiError::GateScope(format!(
        "gate '{gate_name}' inspects every tracked file of the git work tree at '{}', which is larger than the project at '{}'; refusing to run it over other projects (run the gate in a repository whose top level is the project, for example after `git init` there)",
        top_level.display(),
        project.display()
    )))
}

/// Keep git's repository discovery in the gate `cmd` at or below the project whose work-tree top
/// level git printed as `top_level` (see [`ensure_work_tree_is_the_project`]).
///
/// The gate finds its repository again by itself (`git rev-parse --show-toplevel`), after that
/// check. `GIT_CEILING_DIRECTORIES` names the directory holding the project, which git never
/// enters while it looks for a repository, so should the project's git metadata be moved or
/// removed in between, the gate's git fails instead of finding an enclosing repository and
/// inspecting (or rewriting) its other projects. Git still discovers the repository itself, with
/// its ownership checks (`safe.directory`), which pinning `GIT_DIR` would skip. The variable is a
/// list split at the platform's path separator, which no entry can escape, so a project whose
/// parent directory's path holds that separator is refused.
fn confine_git_discovery(cmd: &mut Command, top_level: &Path, gate_name: &str) -> Result<()> {
    let Some(parent) = top_level
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    else {
        // The project is a file system root: git has nowhere above it to look.
        return Ok(());
    };
    let separator = if cfg!(windows) { b';' } else { b':' };
    if parent.as_os_str().as_encoded_bytes().contains(&separator) {
        return Err(HachiError::GateScope(format!(
            "gate '{gate_name}' cannot keep git from searching above the project at '{}': the path of the directory holding it contains '{}', which GIT_CEILING_DIRECTORIES cannot express; move the project to a directory whose path does not",
            top_level.display(),
            char::from(separator)
        )));
    }
    cmd.env("GIT_CEILING_DIRECTORIES", parent);
    Ok(())
}

/// Whether `needle` occurs in `haystack`.
fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// The path `git rev-parse --show-toplevel` printed: its output without exactly one line
/// terminator.
///
/// Only that terminator is removed, so a directory whose name itself ends in a newline or
/// carriage return keeps it; on Unix the path is taken from the raw bytes, which need not be
/// UTF-8. Git ends the line with `\n` (on Windows possibly `\r\n`, where no file name can hold a
/// carriage return). Output without a terminator, or naming nothing, is unreadable.
fn parse_top_level(stdout: &[u8]) -> Option<PathBuf> {
    let line = stdout.strip_suffix(b"\n")?;
    #[cfg(not(unix))]
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    if line.is_empty() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Some(PathBuf::from(std::ffi::OsStr::from_bytes(line)))
    }
    #[cfg(not(unix))]
    {
        std::str::from_utf8(line).ok().map(PathBuf::from)
    }
}

fn build_gate_output(
    gate_name: &str,
    resolved: &ResolvedStack,
    command: String,
    output: crate::proc::BoundedOutput,
    timeout_secs: u64,
) -> GateOutput {
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let mut stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let exit_code = if output.timed_out {
        if !stderr.is_empty() && !stderr.ends_with('\n') {
            stderr.push('\n');
        }
        if output.stdout_pipe_timed_out || output.stderr_pipe_timed_out {
            stderr.push_str(&format!(
                "hachi: gate '{gate_name}' timed out after {timeout_secs}s (a detached process still holds its output open; output may be incomplete)\n"
            ));
        } else {
            stderr.push_str(&format!(
                "hachi: gate '{gate_name}' timed out after {timeout_secs}s\n"
            ));
        }
        124
    } else {
        output.status.code().unwrap_or(2)
    };
    let truncated = output.stdout_truncated || output.stderr_truncated;

    GateOutput {
        gate: gate_name.to_string(),
        passed: !output.timed_out && exit_code == 0,
        exit_code,
        stack_version: resolved.version.clone(),
        stack_root: resolved.stack_root.display().to_string(),
        command,
        stdout,
        stderr,
        stdout_truncated: output.stdout_truncated,
        stderr_truncated: output.stderr_truncated,
        truncated,
        timed_out: output.timed_out,
    }
}

/// Dispatch one of the five named MCP gates (`check`, `todo`, `boundaries`, `module-files`, `rename-check`).
pub fn run_named_gate(resolved: &ResolvedStack, gate: &str, offline: bool) -> Result<GateOutput> {
    match gate {
        "check" => run_check_config(resolved, false, false, None, offline),
        "todo" => run_check_config(resolved, true, false, None, offline),
        "boundaries" => run_repo_script(resolved, "boundaries", "check_boundaries.sh", &[]),
        "module-files" => run_repo_script(resolved, "module-files", "check_module_files.sh", &[]),
        "rename-check" => run_repo_script(resolved, "rename-check", "rename.sh", &["--check"]),
        other => Err(HachiError::InvalidArgument(format!(
            "unknown gate '{other}'; expected one of: check, todo, boundaries, module-files, rename-check"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exactly_one_line_terminator_is_removed_from_the_top_level() {
        assert_eq!(
            parse_top_level(b"/repo/app\n"),
            Some(PathBuf::from("/repo/app"))
        );
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            // A directory whose name ends in a newline or carriage return keeps it.
            assert_eq!(
                parse_top_level(b"/repo/app\n\n"),
                Some(PathBuf::from("/repo/app\n"))
            );
            assert_eq!(
                parse_top_level(b"/repo/app\r\n"),
                Some(PathBuf::from("/repo/app\r"))
            );
            // A name that is not UTF-8 is kept byte for byte.
            assert_eq!(
                parse_top_level(b"/repo/caf\xe9\n"),
                Some(PathBuf::from(std::ffi::OsStr::from_bytes(b"/repo/caf\xe9")))
            );
        }
        for unreadable in [&b"/repo/app"[..], b"\n", b""] {
            assert_eq!(parse_top_level(unreadable), None, "{unreadable:?}");
        }
    }

    #[test]
    fn git_discovery_is_kept_below_the_directory_holding_the_project() {
        let ceiling = |top_level: &str| {
            let mut cmd = Command::new("git");
            confine_git_discovery(&mut cmd, Path::new(top_level), "module-files").map(|()| {
                cmd.get_envs()
                    .find(|(key, _)| key.to_str() == Some("GIT_CEILING_DIRECTORIES"))
                    .and_then(|(_, value)| value.map(PathBuf::from))
            })
        };
        assert_eq!(
            ceiling("/work/project").expect("confined"),
            Some(PathBuf::from("/work"))
        );
        // A file system root has nothing above it.
        assert_eq!(ceiling("/").expect("nothing above"), None);
        #[cfg(unix)]
        {
            // The variable is split at ':', so a parent holding one cannot be named.
            let err = ceiling("/work:shared/project").expect_err("an inexpressible ceiling");
            assert!(matches!(err, HachiError::GateScope(_)), "{err}");
            // Only the directory above the project is named.
            assert_eq!(
                ceiling("/work/pro:ject").expect("confined"),
                Some(PathBuf::from("/work"))
            );
        }
    }

    #[test]
    fn a_needle_is_found_anywhere_in_the_bytes() {
        assert!(contains(b"usage: --stack-root DIR", b"--stack-root"));
        assert!(!contains(b"--stack", b"--stack-root"));
        assert!(!contains(b"", b"--stack-root"));
    }

    #[cfg(unix)]
    #[test]
    fn a_gate_runs_the_bytes_it_checked_from_a_private_sealed_copy() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        use std::path::Path;
        use std::sync::Arc;

        let root = env::temp_dir().join(format!("hachi-gate-seal-{}", std::process::id()));
        let stack = root.join("stack");
        let script = stack.join("scripts/check_config.py");
        fs::create_dir_all(script.parent().expect("parent")).expect("mkdir");
        let checked = b"print('checked')  # accepts --stack-root\n";
        fs::write(&script, checked).expect("write");
        let resolved = ResolvedStack {
            repo_root: root.clone(),
            app_root: root.join(".code-generation-config"),
            stack_root: stack.clone(),
            mode: ResolutionMode::LocalOverride,
            version: "local".to_string(),
            repo_url: None,
            sha256: None,
            cache_version_dir: None,
            cache_lease: None,
            app_dir: None,
            stack_dir: Arc::new(Dir::open(&stack).expect("open the stack")),
        };
        {
            let _scope = CancelScope::enter(Arc::new(AtomicBool::new(true)));
            assert!(matches!(
                run_check_config(&resolved, false, false, None, true),
                Err(HachiError::Cancelled)
            ));
            assert!(matches!(
                run_repo_script(&resolved, "boundaries", "missing.sh", &[]),
                Err(HachiError::Cancelled)
            ));
        }
        let (sealed, bytes) =
            SealedScript::seal(&resolved, "scripts", "check_config.py").expect("seal");
        assert_eq!(bytes, checked);
        assert_eq!(sealed.shown, script);
        assert_eq!(sealed.path.file_name(), script.file_name());
        // Replacing the stack's script after the check changes nothing that runs.
        fs::write(&script, b"print('swapped')\n").expect("swap");
        assert_eq!(fs::read(&sealed.path).expect("read the copy"), checked);
        let mode = |path: &Path| fs::metadata(path).expect("stat").permissions().mode() & 0o777;
        assert_eq!(mode(&sealed.dir), 0o700, "the copy's directory is private");
        assert_eq!(mode(&sealed.path) & 0o222, 0, "the copy is read-only");
        let dir = sealed.dir.clone();
        drop(sealed);
        assert!(
            fs::symlink_metadata(&dir).is_err(),
            "the copy outlived its run"
        );

        // A symlinked, missing or oversized script is refused before anything is sealed.
        fs::remove_file(&script).expect("remove");
        let refused =
            |expected: &str| match SealedScript::seal(&resolved, "scripts", "check_config.py") {
                Err(err) => assert!(err.to_string().contains(expected), "{err}"),
                Ok(_) => panic!("sealed despite: {expected}"),
            };
        refused("missing check_config.py");
        symlink(root.join("elsewhere.py"), &script).expect("symlink");
        refused("symlink");
        fs::remove_file(&script).expect("remove");
        let oversized = fs::File::create(&script).expect("create");
        oversized.set_len(MAX_SCRIPT_BYTES + 1).expect("grow");
        refused("safety cap");
        fs::remove_dir_all(&root).expect("cleanup");
    }
}
