//! Native file dialogs (agent decision 7) and writing downloaded files.
//!
//! A dialog waits for the user, so it never runs on the UI thread: the controllers call a
//! [`FilePicker`] from the Tokio blocking pool (`spawn_blocking`). [`RfdPicker`] shows the native
//! dialogs of `rfd`: Windows and macOS dialogs, and on Linux the desktop portal over D-Bus (no
//! GTK). [`FakePicker`] answers with preset paths in tests.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};

/// Asks the user where to save a file or which file to open. `None` means they cancelled.
pub trait FilePicker: Send + Sync {
    /// Where to save a file, starting from `suggested_name`.
    fn save(&self, suggested_name: &str) -> Option<PathBuf>;
    /// A logo image to upload (PNG, JPEG or SVG).
    fn open_image(&self) -> Option<PathBuf>;
    /// A GridFlow database file to open in local mode.
    fn open_database(&self) -> Option<PathBuf>;
}

/// The operating system's own dialogs, through `rfd`.
#[derive(Debug, Default, Clone, Copy)]
pub struct RfdPicker;

impl FilePicker for RfdPicker {
    fn save(&self, suggested_name: &str) -> Option<PathBuf> {
        let mut dialog = rfd::FileDialog::new().set_file_name(suggested_name);
        if let Some(extension) = Path::new(suggested_name)
            .extension()
            .and_then(|extension| extension.to_str())
        {
            dialog = dialog.add_filter(extension.to_ascii_uppercase(), &[extension]);
        }
        dialog.save_file()
    }

    fn open_image(&self) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .add_filter("PNG, JPEG, SVG", &["png", "jpg", "jpeg", "svg"])
            .pick_file()
    }

    fn open_database(&self) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .add_filter("GridFlow", &["db", "sqlite", "sqlite3"])
            .add_filter("*", &["*"])
            .pick_file()
    }
}

/// A picker for tests: it answers every question with its preset path (or a cancel) and
/// remembers the names it was offered.
#[derive(Debug, Default)]
pub struct FakePicker {
    save: Option<PathBuf>,
    open: Option<PathBuf>,
    offered: Mutex<Vec<String>>,
}

impl FakePicker {
    /// A picker that saves to `save` and opens `open`; `None` cancels.
    pub fn new(save: Option<PathBuf>, open: Option<PathBuf>) -> FakePicker {
        FakePicker {
            save,
            open,
            offered: Mutex::new(Vec::new()),
        }
    }

    /// The names [`FilePicker::save`] was offered, in order.
    pub fn offered(&self) -> Vec<String> {
        self.offered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl FilePicker for FakePicker {
    fn save(&self, suggested_name: &str) -> Option<PathBuf> {
        self.offered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(suggested_name.to_owned());
        self.save.clone()
    }

    fn open_image(&self) -> Option<PathBuf> {
        self.open.clone()
    }

    fn open_database(&self) -> Option<PathBuf> {
        self.open.clone()
    }
}

/// The licences of what GridFlow is made with (`scripts/notices.sh`), under the same name in every
/// package.
pub const NOTICES_FILE: &str = "THIRD_PARTY_NOTICES.html";

/// The licences that came with the program at `program`. `None` when there are none, as in a
/// development build.
pub fn notices_beside(program: &Path) -> Option<PathBuf> {
    let folder = program.parent()?;
    [
        // Windows and the AppImage: beside the program.
        folder.join(NOTICES_FILE),
        // The bundle of macOS.
        folder.join("../Resources").join(NOTICES_FILE),
        // The Linux packages: `/usr/bin/gridflow`.
        folder.join("../share/doc/gridflow").join(NOTICES_FILE),
    ]
    .into_iter()
    .find(|file| file.is_file())
}

/// Opens `path` with the program that the system has for it: a folder in the file manager, a page
/// in the browser, also one given by its address. It does not wait for it, so an error only says that it could not start.
pub fn open_path(path: &Path) -> std::io::Result<()> {
    let mut command = open_command(path);
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // Collects the exit status, or on Unix the process would stay listed until the app closes.
    // The status itself says nothing: Explorer ends with 1 when all went well.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// The system's own opener with the path as its only argument, without a shell in between.
fn open_command(path: &Path) -> Command {
    let opener = if cfg!(windows) {
        std::env::var_os("SystemRoot").map_or_else(
            || PathBuf::from("explorer.exe"),
            |root| Path::new(&root).join("explorer.exe"),
        )
    } else if cfg!(target_os = "macos") {
        PathBuf::from("/usr/bin/open")
    } else {
        PathBuf::from("xdg-open")
    };
    let mut command = Command::new(opener);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Always in quotes (a path never holds one): Explorer splits its line at the commas too.
        let mut quoted = std::ffi::OsString::from("\"");
        quoted.push(path);
        quoted.push("\"");
        command.raw_arg(quoted);
    }
    #[cfg(not(windows))]
    command.arg(path);
    command
}

/// Writes `bytes` to `path` whole: first to a new temporary file with a unique name beside it,
/// then moved over it, so a failed write never leaves half a file under the chosen name nor
/// touches any other file. The temporary file is removed when the write fails.
pub fn write_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if path.file_name().is_none() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the path has no file name",
        ));
    }
    let folder = match path.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    };
    let mut partial = tempfile::NamedTempFile::new_in(folder)?;
    partial.write_all(bytes)?;
    partial.as_file().sync_all()?;
    partial.persist(path).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_file_replaces_whole_and_leaves_no_part_file() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("reporte.pdf");
        std::fs::write(&path, b"old").unwrap();
        write_file(&path, b"%PDF-1.7").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"%PDF-1.7");
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("reporte.pdf")]);
    }

    #[test]
    fn write_file_leaves_other_files_beside_it_alone() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("reporte.pdf");
        let neighbour = dir.path().join("reporte.pdf.part");
        std::fs::write(&neighbour, b"mine").unwrap();
        write_file(&path, b"%PDF-1.7").unwrap();
        assert_eq!(std::fs::read(&neighbour).unwrap(), b"mine");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn write_file_into_a_missing_folder_fails_cleanly() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("missing").join("reporte.pdf");
        assert!(write_file(&path, b"%PDF").is_err());
        assert!(!path.exists());
    }

    #[test]
    fn the_licences_are_found_where_each_package_puts_them() {
        for place in ["bin", "Resources", "share/doc/gridflow"] {
            let dir = tempfile::TempDir::new().unwrap();
            let program = dir.path().join("bin").join("gridflow");
            std::fs::create_dir(dir.path().join("bin")).unwrap();
            assert_eq!(notices_beside(&program), None);
            let folder = dir.path().join(place);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(NOTICES_FILE), place).unwrap();
            let found = notices_beside(&program).expect(place);
            assert_eq!(std::fs::read_to_string(found).unwrap(), place);
        }
    }

    #[test]
    fn fake_picker_remembers_offered_names() {
        let picker = FakePicker::new(None, None);
        assert_eq!(picker.save("a.pdf"), None);
        assert_eq!(picker.offered(), vec!["a.pdf".to_owned()]);
    }
}
