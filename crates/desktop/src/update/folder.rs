//! What only this user can change. The package on disk is checked before the updater opens it, so
//! nobody else may be able to put another one in its place meanwhile.

use std::path::{Path, PathBuf};

use super::UpdateError;
use crate::paths::{PathsError, create_private_dirs};

/// Creates `dir` if it is missing (mode 0700 on Unix) and returns the folder that it really is,
/// without symbolic links, if only this user can change what is in it. The links may change later,
/// so use only the returned path.
///
/// On Windows the folder is inside the user's own `AppData`, where the system keeps others out.
pub(super) fn private_folder(dir: &Path) -> Result<PathBuf, UpdateError> {
    create_private_dirs(dir).map_err(folder_error)?;
    existing_private_folder(dir)
}

/// Like [`private_folder`], for a folder that must be there already.
#[cfg(not(unix))]
pub(super) fn existing_private_folder(dir: &Path) -> Result<PathBuf, UpdateError> {
    tempfile::tempfile_in(dir)?;
    Ok(dir.to_path_buf())
}

/// Like [`private_folder`], for a folder that must be there already.
#[cfg(unix)]
pub(super) fn existing_private_folder(dir: &Path) -> Result<PathBuf, UpdateError> {
    use std::os::unix::fs::MetadataExt;
    let dir = dir.canonicalize()?;
    let me = user_in(&dir)?;
    let folders = dir
        .ancestors()
        .map(|folder| folder.metadata().map(|data| (data.uid(), data.mode())))
        .collect::<Result<Vec<_>, _>>()?;
    if is_private(me, &folders) {
        Ok(dir)
    } else {
        Err(UpdateError::Folder)
    }
}

/// Whether only the user `me` can change what is in the first of `folders`, the owner and the mode
/// of a folder and of each one above it.
///
/// Whoever can write in a folder above can move the whole branch away and put another in its
/// place, unless that folder is sticky, like `/tmp`: there only the owner of a thing can move it.
/// The administrator can do anything, so its folders are as good as the user's.
#[cfg(unix)]
pub(super) fn is_private(me: u32, folders: &[(u32, u32)]) -> bool {
    const OTHERS_WRITE: u32 = 0o022;
    const STICKY: u32 = 0o1000;
    let Some(((owner, mode), above)) = folders.split_first() else {
        return false;
    };
    *owner == me
        && mode & OTHERS_WRITE == 0
        && above.iter().all(|(owner, mode)| {
            (*owner == me || *owner == 0) && (mode & OTHERS_WRITE == 0 || mode & STICKY != 0)
        })
}

/// Whether the updater can replace the program at `root` with the rights of this user. Where it
/// cannot, it would ask for an administrator's password.
#[cfg(not(unix))]
pub(super) fn can_replace(root: &Path) -> bool {
    // It changes what is inside that folder.
    tempfile::tempfile_in(root).is_ok()
}

/// Whether the updater can replace the program at `root` with the rights of this user. Where it
/// cannot, it would ask for an administrator's password.
#[cfg(unix)]
pub(super) fn can_replace(root: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    // It moves a new file (Linux) or bundle (macOS) over it.
    let me = root.parent().and_then(|folder| user_in(folder).ok());
    let program = root.metadata().ok();
    me.zip(program)
        .is_some_and(|(me, program)| can_move(me, program.uid(), program.mode()))
}

/// Whether the user `me` can move a program with that owner and mode out of a folder in which that
/// user can write. Moving a folder also changes the folder itself: it has to be the user's.
#[cfg(unix)]
pub(super) fn can_move(me: u32, owner: u32, mode: u32) -> bool {
    const OWNER_WRITES: u32 = 0o200;
    owner == me && mode & OWNER_WRITES != 0
}

/// The id of the user that this program runs as: the owner of a file that it makes in `folder`.
/// The standard library has no other way to ask.
#[cfg(unix)]
fn user_in(folder: &Path) -> std::io::Result<u32> {
    use std::os::unix::fs::MetadataExt;
    Ok(tempfile::tempfile_in(folder)?.metadata()?.uid())
}

/// The same error without the path, which has the user's name.
pub(super) fn folder_error(error: PathsError) -> UpdateError {
    match error {
        PathsError::Io { source, .. } => source.into(),
        _ => UpdateError::Folder,
    }
}
