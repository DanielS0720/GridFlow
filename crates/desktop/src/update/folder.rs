//! What only this user can change. The package on disk is checked before the updater opens it, so
//! nobody else may be able to put another one in its place meanwhile.

use std::path::{Path, PathBuf};

use super::UpdateError;
use crate::paths::{PathsError, create_private_dirs};

/// Creates `dir` if it is missing (mode 0700 on Unix) and returns the folder that it really is,
/// without symbolic links, if only this user can change what is in it. The links may change later,
/// so use only the returned path.
///
/// Windows gives no way to ask who can write in a folder without `unsafe`. There the place decides:
/// `install_kind` only lets a copy inside the user's own folder update itself.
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
    let dir = dir.canonicalize()?;
    let me = user_in(&dir)?;
    let private_group = private_group_in(me, Path::new("/etc/passwd"), Path::new("/etc/group"));
    let folders = dir.ancestors().map(look).collect::<Result<Vec<_>, _>>()?;
    if is_private(me, private_group, &folders) {
        Ok(dir)
    } else {
        Err(UpdateError::Folder)
    }
}

/// Who can change what is in a folder.
#[cfg(unix)]
#[derive(Debug, Clone, Copy)]
pub(super) struct Folder {
    pub owner: u32,
    pub group: u32,
    pub mode: u32,
}

/// Looks at a folder whose path has no links. A link there was put in since, and is refused.
#[cfg(unix)]
pub(super) fn look(folder: &Path) -> std::io::Result<Folder> {
    use std::os::unix::fs::MetadataExt;
    let data = folder.symlink_metadata()?;
    if !data.is_dir() {
        return Err(std::io::ErrorKind::NotADirectory.into());
    }
    Ok(Folder {
        owner: data.uid(),
        group: data.gid(),
        mode: data.mode(),
    })
}

/// Whether only the user `me` can change what is in the first of `folders`, a folder and each one
/// above it.
///
/// Whoever can write in a folder above can move the whole branch away and put another in its
/// place, unless that folder is sticky, like `/tmp`: there only the owner of a thing can move it.
/// The administrator can do anything, so its folders are as good as the user's. So is a folder
/// above that `private_group` can write, the group that only this user is in: systems that give
/// each user a group often create `~/.cache` like that.
#[cfg(unix)]
pub(super) fn is_private(me: u32, private_group: Option<u32>, folders: &[Folder]) -> bool {
    const GROUP_WRITES: u32 = 0o020;
    const OTHERS_WRITE: u32 = 0o002;
    const STICKY: u32 = 0o1000;
    let Some((own, above)) = folders.split_first() else {
        return false;
    };
    let is_safe = |folder: &Folder| {
        let by_group = folder.mode & GROUP_WRITES != 0 && Some(folder.group) != private_group;
        let by_others = folder.mode & OTHERS_WRITE != 0;
        (folder.owner == me || folder.owner == 0)
            && (folder.mode & STICKY != 0 || !(by_group || by_others))
    };
    own.owner == me && own.mode & (GROUP_WRITES | OTHERS_WRITE) == 0 && above.iter().all(is_safe)
}

/// [`private_group`] with the account files of the system. `None` if one cannot be read.
#[cfg(unix)]
pub(super) fn private_group_in(me: u32, passwd: &Path, group: &Path) -> Option<u32> {
    let read = |path| std::fs::read_to_string(path).ok();
    private_group(me, &read(passwd)?, &read(group)?)
}

/// The primary group of the user `me`, if `passwd` and `group` (`/etc/passwd` and `/etc/group`)
/// prove that nobody else is in it: it has the user's name, no other member, and is no other
/// account's primary group.
///
/// `None` in any doubt, also when a line cannot be read or adds accounts from elsewhere (`+`).
#[cfg(unix)]
pub(super) fn private_group(me: u32, passwd: &str, group: &str) -> Option<u32> {
    fn lines<const N: usize>(text: &str) -> Option<Vec<[&str; N]>> {
        text.lines()
            .map(|line| line.split(':').collect::<Vec<_>>().try_into().ok())
            .collect()
    }
    let users = lines::<7>(passwd)?
        .into_iter()
        .map(|[name, _, id, group, ..]| Some((name, id.parse().ok()?, group.parse().ok()?)))
        .collect::<Option<Vec<(&str, u32, u32)>>>()?;
    let groups = lines::<4>(group)?
        .into_iter()
        .map(|[name, _, id, members]| Some((name, id.parse().ok()?, members)))
        .collect::<Option<Vec<(&str, u32, &str)>>>()?;

    let &(user, _, id) = users.iter().find(|(_, uid, _)| *uid == me)?;
    let mut same_user_or_group = users
        .iter()
        .filter(|(_, uid, gid)| *uid == me || *gid == id);
    let mut same_group = groups.iter().filter(|(_, gid, _)| *gid == id);
    let &(name, _, members) = same_group.next()?;
    let only_one = same_user_or_group.nth(1).is_none() && same_group.next().is_none();
    (only_one && name == user && (members.is_empty() || members == user)).then_some(id)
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
