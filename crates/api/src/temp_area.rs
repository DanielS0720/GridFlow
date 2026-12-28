//! The private temporary directories that backup downloads are written to, and the removal of the
//! ones that a server which stopped at once (killed, or without power) left behind: each holds a
//! copy of the whole database, password hashes included.

use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::{Duration, SystemTime};

use crate::error::ApiError;

/// The prefix of the name of each directory. Six random letters or digits follow.
pub const TEMP_DIR_PREFIX: &str = "gridflow-backup-";
const RANDOM_LETTERS: usize = 6;

/// The copy of the database inside the directory.
const COPY: &str = "backup.db";
/// What SQLite can leave beside a copy that it did not finish.
const COPY_JOURNAL: &str = "backup.db-journal";
/// The file that the server using the directory keeps locked. The operating system lets go of the
/// lock when the program ends, however it ends.
const LOCK: &str = "in-use.lock";

/// A directory younger than this is left alone: its server may be about to lock it.
const MIN_AGE: Duration = Duration::from_secs(60);
/// A directory without a lock file, which says nothing about its server, is left alone for longer.
const MIN_AGE_WITHOUT_LOCK: Duration = Duration::from_secs(24 * 60 * 60);

/// How often, and how many times, a temporary directory that could not be removed at once (a
/// file in it still open, as on Windows) is tried again in the background.
const RETRY_EVERY: Duration = Duration::from_millis(200);
const RETRIES: u32 = 300;

/// A private temporary directory (owner-only permissions where the platform has them, outside
/// any served path) that is deleted, with everything in it, when this is dropped: when the
/// download ends, when the client goes away, or when the request fails or is cancelled first.
#[derive(Debug)]
pub(crate) struct TempArea {
    path: PathBuf,
    lock: Option<File>,
}

impl TempArea {
    pub(crate) fn new() -> Result<TempArea, ApiError> {
        let failed = |error| ApiError::Backend(format!("backup temporary directory: {error}"));
        let dir = tempfile::Builder::new()
            .prefix(TEMP_DIR_PREFIX)
            .rand_bytes(RANDOM_LETTERS)
            .tempdir()
            .map_err(failed)?;
        let lock_path = dir.path().join(LOCK);
        let mut lock = Some(File::create_new(&lock_path).map_err(failed)?);
        if lock.as_ref().is_some_and(|file| file.lock().is_err()) {
            // Some file systems have no locks. Without the file, others wait longer.
            lock = None;
            std::fs::remove_file(&lock_path).map_err(failed)?;
        }
        Ok(TempArea {
            path: dir.keep(),
            lock,
        })
    }

    /// Where the copy of the database goes.
    pub(crate) fn copy(&self) -> PathBuf {
        self.path.join(COPY)
    }
}

impl Drop for TempArea {
    fn drop(&mut self) {
        // Windows does not remove a directory with an open file in it.
        self.lock = None;
        if remove(&self.path) {
            return;
        }
        // A file in it is still open: on Windows a copy that a cancelled request is still
        // writing, or a read in flight when the client went away. Try again in the background,
        // on a detached thread rather than Tokio's blocking pool: a runtime waits for its
        // blocking tasks when it shuts down, and this retry must not hold up the embedded API's
        // stop or the app's exit.
        let path = std::mem::take(&mut self.path);
        drop(std::thread::spawn(move || {
            for _ in 0..RETRIES {
                std::thread::sleep(RETRY_EVERY);
                if remove(&path) {
                    return;
                }
            }
            tracing::warn!("could not remove a backup temporary directory");
        }));
    }
}

/// Whether `path` is gone, removing it if it is there.
fn remove(path: &Path) -> bool {
    match std::fs::remove_dir_all(path) {
        Ok(()) => true,
        Err(error) => error.kind() == io::ErrorKind::NotFound,
    }
}

/// Removes, once per process and on a thread of its own, the directories that servers which are no
/// longer running left in the system's temporary directory.
pub(crate) fn remove_abandoned_once() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        drop(std::thread::spawn(|| {
            let removed = remove_abandoned(&std::env::temp_dir(), SystemTime::now());
            if removed > 0 {
                tracing::info!(
                    removed,
                    "removed temporary backup copies that a stopped server left behind"
                );
            }
        }));
    });
}

/// Removes the abandoned directories in `parent` and returns how many they were. What cannot be
/// read or removed is left as it is: it may belong to another user of the computer.
fn remove_abandoned(parent: &Path, now: SystemTime) -> usize {
    let Ok(entries) = std::fs::read_dir(parent) else {
        return 0;
    };
    let mut names = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_str().is_some_and(is_area_name))
        .peekable();
    if names.peek().is_none() {
        return 0;
    }
    let Ok(probe) = tempfile::tempdir_in(parent) else {
        return 0;
    };
    names
        .filter(|entry| {
            remove_if_abandoned(&entry.path(), probe.path(), now).is_ok_and(|done| done)
        })
        .count()
}

/// Whether `name` is one that [`TempArea::new`] gives.
fn is_area_name(name: &str) -> bool {
    name.strip_prefix(TEMP_DIR_PREFIX).is_some_and(|letters| {
        letters.len() == RANDOM_LETTERS && letters.bytes().all(|byte| byte.is_ascii_alphanumeric())
    })
}

/// Removes `path` if it is a directory of [`TempArea`] that no server uses. `probe` is a directory
/// that this process just made.
///
/// It must be a real directory, not a link to one, that only this user can open, and must hold
/// nothing but the files of a [`TempArea`], none of them a link. Those files are removed by name
/// and then the empty directory, so nothing else can ever be removed.
fn remove_if_abandoned(path: &Path, probe: &Path, now: SystemTime) -> io::Result<bool> {
    let found = std::fs::symlink_metadata(path)?;
    if !found.is_dir() || !only_ours(&found, &std::fs::symlink_metadata(probe)?) {
        return Ok(false);
    }
    let mut files = Vec::new();
    let mut locked = false;
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        let name = entry.file_name();
        let known = [COPY, COPY_JOURNAL, LOCK].iter().any(|file| name == *file);
        if !known || !std::fs::symlink_metadata(entry.path())?.is_file() {
            return Ok(false);
        }
        locked |= name == LOCK;
        files.push(entry.path());
    }
    let age = now
        .duration_since(found.modified()?)
        .unwrap_or(Duration::ZERO);
    let min_age = if locked {
        MIN_AGE
    } else {
        MIN_AGE_WITHOUT_LOCK
    };
    if age < min_age {
        return Ok(false);
    }
    if locked {
        match File::open(path.join(LOCK))?.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(false),
            Err(TryLockError::Error(error)) => return Err(error),
        }
    }
    for file in files {
        std::fs::remove_file(file)?;
    }
    std::fs::remove_dir(path)?;
    Ok(true)
}

/// Whether the directory `found` belongs to the user of `probe` and nobody else can open it, so
/// that nobody can change what is in it while it is being removed.
#[cfg(unix)]
fn only_ours(found: &std::fs::Metadata, probe: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    found.uid() == probe.uid() && found.mode() & 0o077 == 0
}

/// On Windows the temporary directory itself is private to the user.
#[cfg(not(unix))]
fn only_ours(_: &std::fs::Metadata, _: &std::fs::Metadata) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: Duration = Duration::from_secs(60 * 60);
    const DAY: Duration = Duration::from_secs(24 * 60 * 60 + 60);

    /// A directory called `name` in `parent` with `files`.
    fn area(parent: &Path, name: &str, files: &[&str]) -> PathBuf {
        let path = parent.join(name);
        std::fs::create_dir(&path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        for file in files {
            std::fs::write(path.join(file), b"copy").unwrap();
        }
        path
    }

    #[test]
    fn an_area_is_removed_on_drop() {
        let area = TempArea::new().unwrap();
        let path = area.path.clone();
        std::fs::write(area.copy(), b"copy").unwrap();
        assert!(is_area_name(path.file_name().unwrap().to_str().unwrap()));
        drop(area);
        assert!(!path.exists());
    }

    #[test]
    fn only_abandoned_areas_are_removed() {
        let parent = tempfile::tempdir().unwrap();
        let parent = parent.path();
        let left = area(
            parent,
            "gridflow-backup-aB3dE6",
            &[COPY, COPY_JOURNAL, LOCK],
        );
        let empty = area(parent, "gridflow-backup-000001", &[]);
        let old = area(parent, "gridflow-backup-000002", &[COPY]);
        let kept = [
            area(parent, "gridflow-backup-000003", &[COPY, LOCK, "notes.txt"]),
            area(parent, "gridflow-backup-0000004", &[COPY, LOCK]),
            area(parent, "gridflow-backup-00005", &[COPY, LOCK]),
            area(parent, "gridflow-backup-2027-1", &[COPY, LOCK]),
            area(parent, "my-gridflow-backup-000006", &[COPY, LOCK]),
            area(parent, "gridflow-backup-000007", &[LOCK]),
        ];
        std::fs::create_dir(kept[5].join(COPY)).unwrap();
        let file = parent.join("gridflow-backup-000008");
        std::fs::write(&file, b"a file").unwrap();
        let used = area(parent, "gridflow-backup-000009", &[COPY, LOCK]);
        let lock = File::open(used.join(LOCK)).unwrap();
        lock.lock().unwrap();

        let now = SystemTime::now();
        assert_eq!(remove_abandoned(parent, now), 0, "all of them are new");
        assert_eq!(remove_abandoned(parent, now + HOUR), 1);
        assert!(!left.exists());
        assert!(empty.exists() && old.exists(), "they have no lock file");
        assert_eq!(remove_abandoned(parent, now + DAY), 2);
        assert!(!empty.exists() && !old.exists());
        for path in kept.iter().chain([&file, &used]) {
            assert!(path.exists(), "{}", path.display());
        }
        assert!(used.join(COPY).exists());
        drop(lock);
        assert_eq!(remove_abandoned(parent, now + HOUR), 1);
        assert!(!used.exists());
    }

    #[cfg(unix)]
    #[test]
    fn links_and_open_directories_are_left_alone() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        let (parent, outside) = (dir.path().join("tmp"), dir.path().join("books"));
        std::fs::create_dir(&parent).unwrap();
        let real = area(dir.path(), "books", &[COPY, LOCK]);
        symlink(&outside, parent.join("gridflow-backup-000001")).unwrap();
        let inside = area(&parent, "gridflow-backup-000002", &[LOCK]);
        symlink(real.join(COPY), inside.join(COPY)).unwrap();
        let shared = area(&parent, "gridflow-backup-000003", &[COPY, LOCK]);
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(remove_abandoned(&parent, SystemTime::now() + DAY), 0);
        assert!(real.join(COPY).exists() && inside.exists() && shared.exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("tmp");
        std::fs::create_dir(&parent).unwrap();
        let real = area(dir.path(), "books", &[COPY, LOCK]);
        let link = parent.join("gridflow-backup-000001");
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([&link, &real])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        assert_eq!(remove_abandoned(&parent, SystemTime::now() + DAY), 0);
        assert!(real.join(COPY).exists());
    }
}
