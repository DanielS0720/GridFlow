//! The log file of release builds, which keeps itself small: past its limit it becomes
//! `gridflow.log.1`, replacing the one before, and a new file starts.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// The log of release builds, in the data folder. It never holds a password or a token.
pub const LOG_FILE: &str = "gridflow.log";

/// The size past which the log starts again: 5 MB, so both files take 10 MB at most.
pub const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;

/// A file that is only appended to and starts again before it passes `max_bytes`: the full file
/// is renamed to `<path>.1`, replacing the one before. Each `write` is one line and is never
/// split between the two files.
///
/// Logging never stops the app. When the rename fails (on Windows another program may hold the
/// file) the lines keep going to the same file, and the rename is tried again only after it grew
/// another tenth of the limit.
///
/// Two processes may share the log for a moment, when the app restarts itself with the software
/// renderer. Every size is read from the disk and not counted here, so the second one to reach
/// the limit sees that the first already rotated, and just moves on to the new file.
#[derive(Debug)]
pub struct RotatingFile {
    path: PathBuf,
    max_bytes: u64,
    /// The size past which the next line rotates: `max_bytes`, or more after a failed rename.
    rotate_past: u64,
    file: File,
}

impl RotatingFile {
    /// Opens `path` to append to it, creating it when missing.
    pub fn open(path: &Path, max_bytes: u64) -> io::Result<RotatingFile> {
        Ok(RotatingFile {
            path: path.to_path_buf(),
            max_bytes,
            rotate_past: max_bytes,
            file: open_append(path)?,
        })
    }

    /// Rotates when a line of `incoming` bytes does not fit. Whatever fails, `file` stays usable.
    fn make_room(&mut self, incoming: u64) {
        let Ok(size) = self.file.metadata().map(|file| file.len()) else {
            return;
        };
        let past = |limit: u64, size: u64| size > 0 && size.saturating_add(incoming) > limit;
        if !past(self.rotate_past, size) {
            return;
        }
        // The file under the name is another one when another process rotated it first.
        let full = match fs::metadata(&self.path) {
            Ok(named) => past(self.max_bytes, named.len()),
            Err(_) => false,
        };
        let renamed = if full {
            fs::rename(&self.path, previous(&self.path))
        } else {
            Ok(())
        };
        match renamed.and_then(|()| open_append(&self.path)) {
            Ok(file) => {
                self.file = file;
                self.rotate_past = self.max_bytes;
            }
            Err(_) => {
                self.rotate_past = size
                    .saturating_add(incoming)
                    .saturating_add(self.max_bytes / 10);
            }
        }
    }
}

impl Write for RotatingFile {
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        self.make_room(line.len() as u64);
        self.file.write_all(line)?;
        Ok(line.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

fn open_append(path: &Path) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

/// Where the full log goes: `<path>.1`.
fn previous(path: &Path) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(".1");
    name.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(dir: &tempfile::TempDir) -> PathBuf {
        dir.path().join(LOG_FILE)
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    fn names(dir: &tempfile::TempDir) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn rotates_at_the_limit_and_keeps_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = log(&dir);
        let mut file = RotatingFile::open(&path, 10).unwrap();
        file.write_all(b"one..\n").unwrap();
        file.write_all(b"2..\n").unwrap();
        assert_eq!(names(&dir), [LOG_FILE], "exactly at the limit");
        file.write_all(b"three\n").unwrap();
        assert_eq!(read(&previous(&path)), "one..\n2..\n");
        assert_eq!(read(&path), "three\n");
        file.write_all(b"four.\n").unwrap();
        assert_eq!(read(&previous(&path)), "three\n");
        assert_eq!(read(&path), "four.\n");
        assert_eq!(names(&dir), [LOG_FILE, "gridflow.log.1"]);
    }

    #[test]
    fn appends_to_an_existing_log() {
        let dir = tempfile::tempdir().unwrap();
        let path = log(&dir);
        fs::write(&path, "before\n").unwrap();
        let mut file = RotatingFile::open(&path, 100).unwrap();
        file.write_all(b"after\n").unwrap();
        assert_eq!(read(&path), "before\nafter\n");
        assert_eq!(names(&dir), [LOG_FILE]);
    }

    #[test]
    fn a_log_already_over_the_limit_rotates_on_the_first_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = log(&dir);
        fs::write(&path, "a log of an older version\n").unwrap();
        let mut file = RotatingFile::open(&path, 10).unwrap();
        file.write_all(b"new\n").unwrap();
        assert_eq!(read(&path), "new\n");
        assert_eq!(read(&previous(&path)), "a log of an older version\n");
    }

    #[test]
    fn a_line_longer_than_the_limit_is_kept_whole() {
        let dir = tempfile::tempdir().unwrap();
        let path = log(&dir);
        let mut file = RotatingFile::open(&path, 4).unwrap();
        file.write_all(b"a long line\n").unwrap();
        assert_eq!(read(&path), "a long line\n");
        assert_eq!(names(&dir), [LOG_FILE]);
    }

    #[test]
    fn a_failed_rename_loses_nothing_and_is_tried_again_later() {
        let dir = tempfile::tempdir().unwrap();
        let path = log(&dir);
        let blocker = previous(&path);
        fs::create_dir(&blocker).unwrap();
        fs::write(blocker.join("in the way"), "").unwrap();
        let mut file = RotatingFile::open(&path, 10).unwrap();
        for line in ["first\n", "second\n", "third\n"] {
            file.write_all(line.as_bytes()).unwrap();
        }
        assert_eq!(read(&path), "first\nsecond\nthird\n");

        fs::remove_dir_all(&blocker).unwrap();
        file.write_all(b"fourth\n").unwrap();
        assert_eq!(read(&blocker), "first\nsecond\nthird\n");
        assert_eq!(read(&path), "fourth\n");
    }

    #[test]
    fn two_writers_do_not_rotate_twice() {
        let dir = tempfile::tempdir().unwrap();
        let path = log(&dir);
        let mut parent = RotatingFile::open(&path, 12).unwrap();
        let mut child = RotatingFile::open(&path, 12).unwrap();
        parent.write_all(b"parent\n").unwrap();
        child.write_all(b"one\n").unwrap();
        child.write_all(b"two\n").unwrap();
        assert_eq!(read(&previous(&path)), "parent\none\n");
        parent.write_all(b"back\n").unwrap();
        assert_eq!(read(&previous(&path)), "parent\none\n");
        assert_eq!(read(&path), "two\nback\n");
    }
}
