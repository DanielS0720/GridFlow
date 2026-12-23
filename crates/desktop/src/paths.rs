//! Where GridFlow keeps its files, and the lock that lets one app at a time use a data folder.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;

/// The environment variable that replaces both standard folders (tests, USB sticks).
pub const DATA_DIR_ENV: &str = "GRIDFLOW_DATA_DIR";

const DATABASE_FILE: &str = "gridflow.db";
const PREFS_FILE: &str = "prefs.json";
const LOCK_FILE: &str = "gridflow.lock";

/// Why the folders could not be found, created or locked.
#[derive(Debug, thiserror::Error)]
pub enum PathsError {
    /// The system has no home folder for this user, so there is no standard place for the files.
    #[error("no home folder was found for this user; set {DATA_DIR_ENV} to choose the data folder")]
    NoHome,
    /// The folder exists, or could be created, but this user may not write in it.
    #[error("the folder {} is not writable", .0.display())]
    NotWritable(PathBuf),
    /// Another GridFlow already holds the lock of this data folder.
    #[error("GridFlow is already running with this data folder")]
    AlreadyRunning,
    /// Any other file system failure.
    #[error("could not access {}: {source}", .path.display())]
    Io {
        /// The file or folder involved.
        path: PathBuf,
        /// The error from the operating system.
        source: io::Error,
    },
}

impl PathsError {
    /// The error for the log: its own text names the folder, and with it the user.
    pub fn without_path(&self) -> String {
        match self {
            PathsError::NoHome | PathsError::AlreadyRunning => self.to_string(),
            PathsError::NotWritable(_) => "a folder is not writable".to_owned(),
            PathsError::Io { source, .. } => {
                format!("a file or folder could not be used: {}", source.kind())
            }
        }
    }
}

/// Maps an error from the operating system to [`PathsError`]: a refused write is `NotWritable`,
/// anything else is `Io`.
pub(crate) fn path_error(path: &Path, source: io::Error) -> PathsError {
    match source.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
            PathsError::NotWritable(path.to_path_buf())
        }
        _ => PathsError::Io {
            path: path.to_path_buf(),
            source,
        },
    }
}

/// The folders GridFlow uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    /// Holds `prefs.json`.
    pub config_dir: PathBuf,
    /// Holds the local database and `gridflow.lock`.
    pub data_dir: PathBuf,
}

impl AppPaths {
    /// The folders of this PC: `GRIDFLOW_DATA_DIR` (for both, made absolute) when it is set and
    /// not empty, the standard folders of the system otherwise.
    ///
    /// The standard folders are the per-computer ones (`AppData\Local` on Windows), not the
    /// roaming ones: the database, its lock and the preferences (a database path, the GPU
    /// acceleration switch) belong to one PC and must not travel with a roaming profile.
    pub fn from_os() -> Result<AppPaths, PathsError> {
        AppPaths::resolve(std::env::var_os(DATA_DIR_ENV))
    }

    fn resolve(override_dir: Option<OsString>) -> Result<AppPaths, PathsError> {
        if let Some(dir) = override_dir.filter(|dir| !dir.is_empty()) {
            let dir = Path::new(&dir);
            let dir = std::path::absolute(dir).map_err(|source| PathsError::Io {
                path: dir.to_path_buf(),
                source,
            })?;
            return Ok(AppPaths::at(&dir));
        }
        let project = ProjectDirs::from("", "", "GridFlow").ok_or(PathsError::NoHome)?;
        Ok(AppPaths {
            config_dir: project.config_local_dir().to_path_buf(),
            data_dir: project.data_local_dir().to_path_buf(),
        })
    }

    /// One folder for everything: what the tests and `GRIDFLOW_DATA_DIR` use.
    pub fn at(dir: &Path) -> AppPaths {
        AppPaths {
            config_dir: dir.to_path_buf(),
            data_dir: dir.to_path_buf(),
        }
    }

    /// The database of the local mode: `<data_dir>/gridflow.db`.
    pub fn default_database(&self) -> PathBuf {
        self.data_dir.join(DATABASE_FILE)
    }

    /// The preferences file: `<config_dir>/prefs.json`.
    pub fn prefs_file(&self) -> PathBuf {
        self.config_dir.join(PREFS_FILE)
    }

    /// The lock file: `<data_dir>/gridflow.lock`.
    pub fn lock_file(&self) -> PathBuf {
        self.data_dir.join(LOCK_FILE)
    }

    /// Creates both folders when they are missing (private to the user on Unix) and checks that
    /// each one can be written. A folder this user may not write in gives
    /// [`PathsError::NotWritable`].
    pub fn ensure(&self) -> Result<(), PathsError> {
        ensure_writable_dir(&self.config_dir)?;
        if self.data_dir != self.config_dir {
            ensure_writable_dir(&self.data_dir)?;
        }
        Ok(())
    }

    /// Takes the lock of the data folder: only one GridFlow may work on it at a time. The data
    /// folder must exist ([`AppPaths::ensure`]).
    ///
    /// Take it once per run of the app, in the process that opens the window. The process that
    /// restarts the app with another renderer and waits for it must not take it before: the
    /// restarted process would find the folder in use. The lock belongs to the file handle that
    /// [`InstanceLock`] owns and is not inherited by child processes; it is released when that
    /// value is dropped, and by the system when the process ends for any reason.
    pub fn lock(&self) -> Result<InstanceLock, PathsError> {
        let path = self.lock_file();
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(|source| path_error(&path, source))?;
        match file.try_lock() {
            Ok(()) => Ok(InstanceLock(file)),
            Err(TryLockError::WouldBlock) => Err(PathsError::AlreadyRunning),
            Err(TryLockError::Error(source)) => Err(path_error(&path, source)),
        }
    }
}

/// Creates a folder and its missing parents. On Unix the new folders are private to the user
/// (mode 0o700): they hold the books of a business. A folder that exists keeps its mode. On
/// Windows a new folder inherits the permissions of its parent, which for the per-user
/// `AppData` folders means the user alone.
pub(crate) fn create_private_dirs(dir: &Path) -> Result<(), PathsError> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(dir)
        .map_err(|source| path_error(dir, source))
}

fn ensure_writable_dir(dir: &Path) -> Result<(), PathsError> {
    create_private_dirs(dir)?;
    let probe = dir.join(format!(".gridflow-write-check-{}", std::process::id()));
    OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(&probe)
        .map_err(|source| path_error(dir, source))?;
    let _ = fs::remove_file(&probe);
    Ok(())
}

/// The lock of a data folder, held for as long as this value lives.
#[derive(Debug)]
#[must_use = "the data folder is unlocked as soon as this value is dropped"]
pub struct InstanceLock(File);

impl Drop for InstanceLock {
    fn drop(&mut self) {
        // Closing the handle releases the lock anyway; this makes the release explicit.
        let _ = self.0.unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::fs;

    #[test]
    fn log_texts_have_no_paths() {
        let folder = Path::new("C:/Users/daniel/GridFlow");
        for kind in [io::ErrorKind::PermissionDenied, io::ErrorKind::NotFound] {
            let text = path_error(folder, io::Error::new(kind, "daniel")).without_path();
            assert!(!text.is_empty() && !text.contains("daniel"), "{text}");
        }
        assert_eq!(
            PathsError::AlreadyRunning.without_path(),
            PathsError::AlreadyRunning.to_string()
        );
    }

    #[test]
    fn a_second_lock_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::at(tmp.path());
        paths.ensure().unwrap();
        let first = paths.lock().unwrap();
        assert!(matches!(paths.lock(), Err(PathsError::AlreadyRunning)));
        drop(first);
        assert!(paths.lock().is_ok());
    }

    #[test]
    fn locks_on_different_folders_do_not_clash() {
        let tmp = tempfile::tempdir().unwrap();
        let one = AppPaths::at(&tmp.path().join("one"));
        let two = AppPaths::at(&tmp.path().join("two"));
        one.ensure().unwrap();
        two.ensure().unwrap();
        let _first = one.lock().unwrap();
        assert!(two.lock().is_ok());
    }

    #[test]
    fn lock_without_the_folder_is_an_io_error() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::at(&tmp.path().join("missing"));
        assert!(matches!(paths.lock(), Err(PathsError::Io { .. })));
    }

    #[test]
    fn ensure_creates_both_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths {
            config_dir: tmp.path().join("a/config"),
            data_dir: tmp.path().join("b/data"),
        };
        paths.ensure().unwrap();
        assert!(paths.config_dir.is_dir());
        assert!(paths.data_dir.is_dir());
        paths.ensure().unwrap();
    }

    #[test]
    fn ensure_leaves_no_probe_file_behind() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::at(tmp.path());
        paths.ensure().unwrap();
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
    }

    #[test]
    fn ensure_refuses_a_file_where_a_folder_should_be() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("occupied");
        fs::write(&file, b"x").unwrap();
        assert!(matches!(
            AppPaths::at(&file).ensure(),
            Err(PathsError::Io { .. })
        ));
    }

    #[test]
    fn default_database_lives_in_the_data_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths {
            config_dir: tmp.path().join("config"),
            data_dir: tmp.path().join("data"),
        };
        assert_eq!(
            paths.default_database(),
            tmp.path().join("data").join("gridflow.db")
        );
        assert_eq!(
            paths.prefs_file(),
            tmp.path().join("config").join("prefs.json")
        );
    }

    #[test]
    fn at_uses_one_folder_for_both() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::at(tmp.path());
        assert_eq!(paths.config_dir, tmp.path());
        assert_eq!(paths.data_dir, tmp.path());
    }

    #[test]
    fn the_override_replaces_both_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::resolve(Some(OsString::from(tmp.path()))).unwrap();
        assert_eq!(paths.config_dir, tmp.path());
        assert_eq!(paths.data_dir, tmp.path());
    }

    #[test]
    fn a_relative_override_becomes_absolute() {
        let paths = AppPaths::resolve(Some(OsString::from("relative/dir"))).unwrap();
        assert!(paths.data_dir.is_absolute());
        assert!(paths.data_dir.ends_with("relative/dir"));
        assert_eq!(paths.config_dir, paths.data_dir);
    }

    #[test]
    fn an_empty_override_is_ignored() {
        let paths = AppPaths::resolve(Some(OsString::new())).unwrap();
        let standard = AppPaths::resolve(None).unwrap();
        assert_eq!(paths, standard);
    }

    #[test]
    fn standard_folders_are_absolute_and_named_after_the_app() {
        let paths = AppPaths::resolve(None).unwrap();
        for dir in [&paths.config_dir, &paths.data_dir] {
            assert!(dir.is_absolute(), "{dir:?}");
            assert!(
                dir.to_string_lossy().to_lowercase().contains("gridflow"),
                "{dir:?}"
            );
        }
    }

    #[test]
    fn data_dir_with_spaces_and_accents() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::at(&tmp.path().join("José Pérez/datos"));
        paths.ensure().unwrap();
        let _lock = paths.lock().unwrap();
        let prefs = crate::prefs::Prefs {
            language: Some("es".to_owned()),
            last_username: Some("josé".to_owned()),
            mode: Some(crate::prefs::Mode::Local {
                database: paths.default_database(),
            }),
            ..crate::prefs::Prefs::default()
        };
        prefs.save(&paths).unwrap();
        assert_eq!(crate::prefs::Prefs::load(&paths), prefs);
        assert!(paths.default_database().starts_with(&paths.data_dir));
    }

    #[cfg(unix)]
    #[test]
    fn read_only_dir_is_reported() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("locked");
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).unwrap();
        struct RestoreMode<'a>(&'a Path);
        impl Drop for RestoreMode<'_> {
            fn drop(&mut self) {
                let _ = fs::set_permissions(self.0, fs::Permissions::from_mode(0o700));
            }
        }
        let _restore = RestoreMode(&dir);
        if fs::write(dir.join("probe"), b"x").is_ok() {
            println!(
                "skipped read_only_dir_is_reported: this user can write into a 0o500 directory (running as root)"
            );
            return;
        }
        let err = AppPaths::at(&dir).ensure().unwrap_err();
        assert!(matches!(err, PathsError::NotWritable(ref path) if path == &dir));
        let nested = AppPaths::at(&dir.join("child")).ensure().unwrap_err();
        assert!(matches!(nested, PathsError::NotWritable(ref path) if path == &dir.join("child")));
    }

    #[cfg(unix)]
    #[test]
    fn created_folders_are_private() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths {
            config_dir: tmp.path().join("a/b/config"),
            data_dir: tmp.path().join("c/data"),
        };
        paths.ensure().unwrap();
        for dir in [
            &paths.config_dir,
            &paths.config_dir.parent().unwrap().to_path_buf(),
            &paths.data_dir,
        ] {
            let mode = fs::metadata(dir).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700, "{dir:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn existing_folders_keep_their_mode() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o755)).unwrap();
        AppPaths::at(tmp.path()).ensure().unwrap();
        let mode = fs::metadata(tmp.path()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
    }

    #[cfg(windows)]
    #[test]
    fn an_override_that_cannot_be_made_absolute_is_an_error() {
        let result = AppPaths::resolve(Some(OsString::from("bad\0name")));
        assert!(matches!(result, Err(PathsError::Io { .. })), "{result:?}");
    }
}
