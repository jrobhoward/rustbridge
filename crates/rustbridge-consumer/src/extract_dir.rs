//! The private temporary directory that a bundle's library is extracted to.

use std::collections::hash_map::RandomState;
use std::fs::DirBuilder;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// How many names to try, in case another program made a directory of the same name
const ATTEMPTS: u32 = 100;

/// The directories to delete when the process exits, and the processes that created them
static OPEN: Mutex<Vec<(u32, PathBuf)>> = Mutex::new(Vec::new());

/// A new directory that only this user can open.
///
/// The loader checks a library's signature, writes the library here, and gives its path to the
/// operating system to load. Nobody else may be able to replace the file in between, so the
/// directory is always a new one, in the system's directory for temporary files: there, other
/// users cannot rename it either.
///
/// It is deleted when this is dropped or, except on Windows, when the process exits. A process
/// that is killed leaves it behind. A forked child does not delete its parent's directories.
#[derive(Debug)]
pub(crate) struct ExtractDir {
    path: PathBuf,
    process: u32,
}

impl ExtractDir {
    pub(crate) fn new() -> io::Result<Self> {
        Self::new_in(&std::env::temp_dir())
    }

    fn new_in(parent: &Path) -> io::Result<Self> {
        let failed = |e: io::Error| {
            io::Error::new(
                e.kind(),
                format!("cannot create a directory in {}: {e}", parent.display()),
            )
        };
        let process = std::process::id();
        let mut attempts = 0;
        loop {
            // Each `RandomState` has other keys, which makes this a random number
            let random = RandomState::new().build_hasher().finish();
            let name = format!("rustbridge-{process}-{random:016x}");
            // Absolute, in case the process changes its current directory
            let path = std::path::absolute(parent.join(name)).map_err(failed)?;
            match create_private_dir(&path) {
                Ok(()) => {
                    exit::delete_at_exit(process, &path);
                    return Ok(Self { path, process });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && attempts < ATTEMPTS => {
                    attempts += 1;
                }
                Err(e) => return Err(failed(e)),
            }
        }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for ExtractDir {
    fn drop(&mut self) {
        if self.process != std::process::id() {
            return;
        }
        OPEN.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(_, path)| *path != self.path);
        // Fails on Windows if the library is still loaded, because the plugin did not stop
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Create a directory that only this user can open. Fails if there already is anything at `path`.
fn create_private_dir(path: &Path) -> io::Result<()> {
    #[allow(unused_mut)] // Windows: temporary files are in the user's own directory
    let mut builder = DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

/// Deletes the directories of plugins that are never dropped, such as one in a `static`
#[cfg(unix)]
mod exit {
    use super::{OPEN, Path, PoisonError};
    use std::ffi::c_int;
    use std::sync::{Once, TryLockError};

    static REGISTER: Once = Once::new();

    unsafe extern "C" {
        fn atexit(callback: extern "C" fn()) -> c_int;
    }

    pub(super) fn delete_at_exit(process: u32, path: &Path) {
        OPEN.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((process, path.to_path_buf()));
        REGISTER.call_once(|| {
            // SAFETY: the callback takes no arguments and does not panic. If it cannot be
            // registered, the directories are left behind.
            unsafe { atexit(delete_open_dirs) };
        });
    }

    extern "C" fn delete_open_dirs() {
        // Must not wait: in a forked child, the thread that held the lock may not exist
        let dirs = match OPEN.try_lock() {
            Ok(mut dirs) => std::mem::take(&mut *dirs),
            Err(TryLockError::Poisoned(e)) => std::mem::take(&mut *e.into_inner()),
            Err(TryLockError::WouldBlock) => return,
        };
        for (process, path) in dirs {
            if process == std::process::id() {
                let _ = std::fs::remove_dir_all(path);
            }
        }
    }
}

/// Windows cannot delete a library that is still loaded, as those of open plugins are at exit
#[cfg(not(unix))]
mod exit {
    pub(super) fn delete_at_exit(_process: u32, _path: &super::Path) {}
}

#[cfg(test)]
#[path = "extract_dir_tests.rs"]
mod extract_dir_tests;
