//! One runner per work folder: an exclusive `flock` on `<work folder>/.lock`, held for the runner's whole life.
//!
//! Two runners sharing one work folder would race on `.pids`, `release_branch` and `worktree prune`. The lock is
//! taken at start and released by the kernel when the runner's process exits, however it exits, so a runner killed
//! with SIGKILL never blocks the next one. The file names the holder's pid for the error message. On non-Unix there
//! is no `flock` and the folder is simply not locked.

#[cfg(unix)]
use std::fs::{File, OpenOptions};
use std::path::Path;

/// The lock file's name inside the work folder.
#[cfg(unix)]
const FILE_NAME: &str = ".lock";

/// The held lock on the work folder; the kernel releases it when the runner exits.
#[derive(Debug)]
pub struct WorkDirLock {
    #[cfg(unix)]
    _lock: nix::fcntl::Flock<File>,
    #[cfg(not(unix))]
    _nothing: (),
}

/// Takes the work folder's lock, creating the folder and the lock file when needed. Fails when another runner holds
/// it, naming that runner's pid when the file says it.
#[cfg(unix)]
pub fn acquire(work_dir: &Path) -> Result<WorkDirLock, String> {
    std::fs::create_dir_all(work_dir)
        .map_err(|error| format!("cannot create the work folder {}: {error}", work_dir.display()))?;

    let path = work_dir.join(FILE_NAME);
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|error| format!("cannot open the lock file {}: {error}", path.display()))?;

    let locked = match nix::fcntl::Flock::lock(file, nix::fcntl::FlockArg::LockExclusiveNonblock) {
        Ok(locked) => locked,
        Err((file, nix::errno::Errno::EWOULDBLOCK)) => {
            use std::io::Read as _;

            let mut content = String::new();
            let _ = (&file).read_to_string(&mut content);

            return Err(match content.trim().parse::<u32>() {
                Ok(pid) => format!(
                    "the work folder {} is locked by another runner (pid {pid}); pass another --work-dir",
                    work_dir.display()
                ),
                Err(_) => format!(
                    "the work folder {} is locked by another runner; pass another --work-dir",
                    work_dir.display()
                ),
            });
        }
        Err((_, error)) => {
            return Err(format!("cannot lock the work folder {}: {error}", work_dir.display()));
        }
    };

    // Name the holder for the error above; the lock itself is the flock, not the file.
    use std::io::Write as _;

    let mut file = locked;
    file.set_len(0).ok();
    write!(file, "{}", std::process::id()).ok();
    file.sync_all().ok();

    Ok(WorkDirLock { _lock: file })
}

/// No `flock` off Unix: the folder is not locked.
#[cfg(not(unix))]
pub fn acquire(_work_dir: &Path) -> Result<WorkDirLock, String> {
    Ok(WorkDirLock { _nothing: () })
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_second_runner_on_the_same_work_folder_is_refused_and_the_first_one_releases_it() {
        let dir = tempfile::tempdir().unwrap();

        let first = acquire(dir.path()).unwrap();
        let again = acquire(dir.path());

        assert!(again.is_err(), "the folder is locked");
        assert!(
            again.unwrap_err().contains(&format!("pid {}", std::process::id())),
            "the error names the holder"
        );

        drop(first);
        acquire(dir.path()).unwrap();
    }
}
