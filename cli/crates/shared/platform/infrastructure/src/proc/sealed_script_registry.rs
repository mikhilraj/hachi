//! Live sealed gate script copies registered for async-signal-safe removal on termination.
//!
//! Every sealed script owns one pair of slots, which `register` claims and returns and only its
//! owner withdraws, so registrations made and withdrawn on other threads at the same time never
//! touch it. Registering and withdrawing happen with the termination signals held off (see
//! `hold_termination`), and the termination handler waits for those before it calls
//! `unlink_all`, so it never meets a pair half registered or half withdrawn.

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

/// While the directory is being created, a failure or unwind must withdraw the paths
/// without removing a directory we never acquired. Only the new owner takes over the slot.
pub(super) struct PendingRegistration(Option<usize>);

impl PendingRegistration {
    pub(super) fn commit(mut self) -> Option<usize> {
        self.0.take()
    }
}

impl Drop for PendingRegistration {
    fn drop(&mut self) {
        unregister(self.0);
    }
}

/// Reserve the paths before either exists. If all pairs are taken the copy, like a child
/// past the supervised ones, has no termination coverage.
pub(super) fn register(dir: &Path, script: &Path) -> PendingRegistration {
    PendingRegistration(REGISTRY.register(dir, script))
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
pub(super) unsafe fn unlink_all() {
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
        let base = std::env::temp_dir().join(format!("hachi-gate-registry-{}", std::process::id()));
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
