//! Signed updates (spec §12.1): which version to offer, and how its package gets on this computer.
//!
//! One minisign signature covers the list of packages, and the list has the SHA-256 of each
//! package. GridFlow checks both itself, because Velopack does not check enough. In velopack
//! 1.2.161:
//!
//! - `src/manager.rs:414-417`: a package that is already on disk is accepted without looking at it.
//! - `src/manager.rs:440-449`: a package rebuilt from deltas is not checked, and on Windows
//!   `Update.exe` is then replaced with the one inside it (463-476), before the caller can check
//!   anything.
//! - `src/manager.rs:544-559`: a package without a SHA-256 passes with only its SHA-1.
//! - `src/locator.rs:541`: on Linux the packages go to a folder of `/var/tmp` that any other user
//!   of the computer can create first.
//!
//! So here a package on disk is hashed before Velopack may see it, and on Linux the packages go to
//! a private folder. Deltas are not used: the updater compresses the rebuilt package again, so it
//! never has the bytes, nor the hash, of the signed one.

mod feed;
mod folder;
mod install;
pub mod notes;
mod source;
#[cfg(test)]
#[path = "../../tests/controllers/updates.rs"]
mod tests;

use std::cmp::Ordering;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;

use semver::Version;
use velopack::locator::{LocationContext, VelopackLocatorConfig, auto_locate_app_manifest};
use velopack::{UpdateInfo, UpdateManager, VelopackApp, VelopackAsset};

pub use feed::verify_feed;
use folder::{can_replace, existing_private_folder, private_folder};
pub use install::{InstallError, install};
pub use source::SignedSource;

// `PUBLIC_KEY` and, only in a test build, `EXTRA_ROOT`: written by `build.rs`.
include!(concat!(env!("OUT_DIR"), "/update_trust.rs"));

/// The id of the installed program. Never `GridFlow`: Velopack installs in `%LocalAppData%\<id>`
/// and the user's data is in `%LocalAppData%\GridFlow`.
pub const PACKAGE_ID: &str = "GridFlowApp";
/// Replaces the address of the releases. It cannot change the key.
pub const URL_ENV: &str = "GRIDFLOW_UPDATE_URL";
/// The file next to the program that the `.deb` and AUR packages install.
pub const PACKAGED_MARKER: &str = "gridflow.packaged";

/// Why there is no update. Neither the texts nor what is inside have a network address or a path,
/// which could name the user: they can be logged and shown.
#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("this build cannot look for updates")]
    Off,
    #[error("{URL_ENV} must be an https address")]
    Address,
    #[error("the server redirected to an address that is not https")]
    NotHttps,
    #[error("the update server did not give an answer: {0}")]
    Network(String),
    #[error("the package list has no valid signature")]
    Signature,
    #[error("the signed package list was refused: {0}")]
    Feed(&'static str),
    #[error("the folder for the packages is not private")]
    Folder,
    #[error("the package is not the signed one")]
    Package,
    #[error("the download was cancelled")]
    Cancelled,
    #[error("this copy of GridFlow does not update itself")]
    NotInstalled,
    #[error("a file could not be used: {0}")]
    File(std::io::ErrorKind),
    #[error("the updater failed: {0}")]
    Updater(String),
}

impl From<std::io::Error> for UpdateError {
    fn from(error: std::io::Error) -> UpdateError {
        UpdateError::File(error.kind())
    }
}

/// How this copy of GridFlow was installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallKind {
    /// By Velopack, in a place where the user can write: it replaces itself.
    SelfUpdating,
    /// By something else that updates it (`.deb`, AUR), or by Velopack in a place that this user
    /// cannot change or cannot keep from others: it only tells that there is a new version.
    Packaged,
    /// Anything else, such as a build of the source code: updates do not apply.
    Development,
}

/// A newer version, as the signed list describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Available {
    pub version: String,
    /// The text of the list, of limited length: [`notes::in_language`] gives what to show.
    pub notes: String,
}

/// What to tell the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateOffer {
    None,
    /// The update can be installed from the app.
    Install {
        version: String,
        notes: String,
    },
    /// There is a new version, to be installed the way this one was.
    Notice {
        version: String,
    },
    /// The new version does not work with the server in use.
    ServerFirst {
        version: String,
        server: String,
    },
}

/// What to offer to a copy of version `current` when `available` is the newest version.
///
/// `server_version` is the version of the remote server in use, `None` in local mode. A version
/// whose major and minor numbers are not the server's is never offered for installing: a newer one
/// has to wait for the server ([`UpdateOffer::ServerFirst`]), and an older one, or a server whose
/// version cannot be read, offers nothing.
pub fn decide(
    current: &str,
    available: Option<&Available>,
    kind: InstallKind,
    server_version: Option<&str>,
) -> UpdateOffer {
    let Some(available) = available.filter(|_| kind != InstallKind::Development) else {
        return UpdateOffer::None;
    };
    let version = available.version.clone();
    let (Ok(running), Some(new)) = (Version::parse(current), feed::parse_version(&version)) else {
        return UpdateOffer::None;
    };
    if new <= running {
        return UpdateOffer::None;
    }
    if let Some(server) = server_version {
        let Ok(parsed) = Version::parse(server) else {
            return UpdateOffer::None;
        };
        match (new.major, new.minor).cmp(&(parsed.major, parsed.minor)) {
            Ordering::Greater => {
                let server = server.to_owned();
                return UpdateOffer::ServerFirst { version, server };
            }
            Ordering::Less => return UpdateOffer::None,
            Ordering::Equal => {}
        }
    }
    if kind == InstallKind::SelfUpdating {
        let notes = available.notes.clone();
        UpdateOffer::Install { version, notes }
    } else {
        UpdateOffer::Notice { version }
    }
}

/// A newer version found in the signed list. Only [`Updater::check`] makes one.
#[derive(Debug, Clone)]
pub struct Release {
    available: Available,
    asset: VelopackAsset,
}

impl Release {
    /// What to show and to give to [`decide`].
    pub fn available(&self) -> &Available {
        &self.available
    }

    /// The size of the download in bytes, as the signed list gives it.
    pub fn size(&self) -> u64 {
        self.asset.Size
    }

    #[cfg(test)]
    pub(crate) fn fake(version: &str, notes: &str, size: u64) -> Release {
        Release {
            available: Available {
                version: version.into(),
                notes: notes.into(),
            },
            asset: VelopackAsset {
                Size: size,
                ..VelopackAsset::default()
            },
        }
    }
}

/// A package on disk that matched the signed list. Only [`Updater::download`] makes one.
#[derive(Debug)]
pub struct Downloaded {
    asset: VelopackAsset,
}

#[cfg(test)]
impl Downloaded {
    pub(crate) fn fake() -> Downloaded {
        Downloaded {
            asset: VelopackAsset::default(),
        }
    }
}

/// What the screens need from an [`Updater`], whose methods these are: their tests use another one,
/// without a network or an installation.
pub trait UpdateService: Send + Sync {
    fn kind(&self) -> InstallKind;
    fn check(&self) -> Result<Option<Release>, UpdateError>;
    fn offer(&self, release: Option<&Release>, server_version: Option<&str>) -> UpdateOffer;
    fn download(
        &self,
        release: &Release,
        progress: Sender<i16>,
        cancel: Arc<AtomicBool>,
    ) -> Result<Downloaded, UpdateError>;
    fn apply(&self, downloaded: &Downloaded) -> Result<(), UpdateError>;
}

impl UpdateService for Updater {
    fn kind(&self) -> InstallKind {
        Updater::kind(self)
    }

    fn check(&self) -> Result<Option<Release>, UpdateError> {
        Updater::check(self)
    }

    fn offer(&self, release: Option<&Release>, server_version: Option<&str>) -> UpdateOffer {
        Updater::offer(self, release, server_version)
    }

    fn download(
        &self,
        release: &Release,
        progress: Sender<i16>,
        cancel: Arc<AtomicBool>,
    ) -> Result<Downloaded, UpdateError> {
        Updater::download(self, release, progress, cancel)
    }

    fn apply(&self, downloaded: &Downloaded) -> Result<(), UpdateError> {
        Updater::apply(self, downloaded)
    }
}

/// Looks for updates, downloads them and starts their installation: three separate steps.
///
/// The methods wait for the network and the disk: call them from a thread that may block (for
/// example inside `spawn_blocking`), never from the UI thread or from async code.
#[derive(Clone)]
pub struct Updater {
    source: SignedSource,
    kind: InstallKind,
    install: Option<VelopackLocatorConfig>,
    current: Version,
}

impl Updater {
    /// The updater of this program. [`UpdateError::Off`] when it was built without a key or for a
    /// system that has no packages.
    pub fn new() -> Result<Updater, UpdateError> {
        let key = PUBLIC_KEY.ok_or(UpdateError::Off)?;
        let key = feed::parse_key(key)?;
        let channel = channel().ok_or(UpdateError::Off)?;
        let address = match std::env::var(URL_ENV) {
            Ok(address) => Some(address).filter(|address| !address.is_empty()),
            Err(std::env::VarError::NotPresent) => None,
            Err(std::env::VarError::NotUnicode(_)) => return Err(UpdateError::Address),
        };
        let source = SignedSource::new(address.as_deref(), key, channel)?;
        let marker = std::env::current_exe()?.with_file_name(PACKAGED_MARKER);
        let (kind, install) = install_kind(marker.exists(), installed(), own_folder().as_deref());
        let current = Version::parse(env!("CARGO_PKG_VERSION")).map_err(|_| UpdateError::Off)?;
        Ok(Updater {
            source,
            kind,
            install,
            current,
        })
    }

    /// How this copy was installed.
    pub fn kind(&self) -> InstallKind {
        self.kind
    }

    /// The newest release, if it is newer than this program. A development copy asks nobody.
    pub fn check(&self) -> Result<Option<Release>, UpdateError> {
        if self.kind == InstallKind::Development {
            return Ok(None);
        }
        Ok(feed::newest(&self.source.feed()?, &self.current))
    }

    /// Like [`Updater::check`], for the check that nobody asked for: a failure (no internet, an
    /// answer that is not a signed list) only goes to the log.
    pub fn check_quietly(&self) -> Option<Release> {
        self.check().unwrap_or_else(|error| {
            tracing::info!(%error, "could not look for updates");
            None
        })
    }

    /// What to tell the user about the result of a check: [`decide`] for this copy.
    pub fn offer(&self, release: Option<&Release>, server_version: Option<&str>) -> UpdateOffer {
        let available = release.map(Release::available);
        decide(
            &self.current.to_string(),
            available,
            self.kind,
            server_version,
        )
    }

    /// Downloads the package of `release` and checks it. Nothing is installed.
    ///
    /// `progress` gets percentages from 0 to 100. Setting `cancel` stops the download within a
    /// moment, with [`UpdateError::Cancelled`].
    pub fn download(
        &self,
        release: &Release,
        progress: Sender<i16>,
        cancel: Arc<AtomicBool>,
    ) -> Result<Downloaded, UpdateError> {
        let asset = release.asset.clone();
        let install = self.install_in_private_folder()?;
        let source = self.source.for_download(cancel);
        checked_package(&install.PackagesDir.join(&asset.FileName), &asset, || {
            // The full package, never deltas: see the module documentation.
            let update = UpdateInfo {
                TargetFullRelease: asset.clone(),
                ..UpdateInfo::default()
            };
            UpdateManager::new(source.clone(), None, Some(install))
                .and_then(|manager| manager.download_updates(&update, Some(progress)))
                .map_err(|error| {
                    source
                        .take_failure()
                        .unwrap_or_else(|| updater_error(error))
                })
        })?;
        Ok(Downloaded { asset })
    }

    /// Hashes the package again and starts Velopack's updater, which waits for this program to
    /// end, installs that file and opens GridFlow again.
    ///
    /// After `Ok`, close the app: the updater waits 60 seconds and then goes on. After an error
    /// nothing was started. A package that changed since the download is deleted.
    pub fn apply(&self, downloaded: &Downloaded) -> Result<(), UpdateError> {
        let install = self.install_in_private_folder()?;
        let path = install.PackagesDir.join(&downloaded.asset.FileName);
        let package = open_checked(&path, &downloaded.asset).inspect_err(|error| {
            if matches!(error, UpdateError::Package) {
                let _ = std::fs::remove_file(&path);
            }
        })?;
        let no_args: [&str; 0] = [];
        UpdateManager::new(self.source.clone(), None, Some(install))
            .and_then(|manager| {
                manager.wait_exit_then_apply_updates(&downloaded.asset, false, true, no_args)
            })
            .map_err(updater_error)?;
        // On Windows nobody can change or replace the file while it is open here, so it stays open
        // until this program ends and the updater takes over.
        std::mem::forget(package);
        Ok(())
    }

    /// The installation, with a packages folder that exists and only this user can change.
    fn install_in_private_folder(&self) -> Result<VelopackLocatorConfig, UpdateError> {
        let mut install = self.install.clone().ok_or(UpdateError::NotInstalled)?;
        install.PackagesDir = private_folder(&install.PackagesDir)?;
        Ok(install)
    }
}

/// The first statement of `main`: answers Velopack's installer and updater, which start this
/// program with an argument such as `--veloapp-updated` and expect it to end at once.
///
/// It never applies an update by itself. In a copy that Velopack did not install it only answers
/// those arguments.
pub fn run_velopack_app() {
    // Velopack reads the arguments as text and panics on any other; its own are always text.
    if std::env::args_os().any(|arg| arg.to_str().is_none()) {
        return;
    }
    answer_velopack(std::env::args().skip(1).collect());
}

/// Answers `args` if they are Velopack's, and then ends the program. Otherwise tidies the packages
/// of the installation that this program runs from, if there is one.
fn answer_velopack(args: Vec<String>) {
    let mut app = VelopackApp::build()
        .set_auto_apply_on_startup(false)
        .set_args(args);
    if let Some(mut install) = installed() {
        if install.PackagesDir.exists() {
            install = match existing_private_folder(&install.PackagesDir) {
                Ok(folder) => VelopackLocatorConfig {
                    PackagesDir: folder,
                    ..install
                },
                // Velopack must not read a folder in which others may write. Without paths it
                // answers the arguments, which comes first, and then finds no installation.
                Err(_) => VelopackLocatorConfig::default(),
            };
        }
        app = app.set_locator(install);
    }
    app.run();
}

/// The name of the packages for this system, as `vpk pack --channel` gets it.
fn channel() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("win-x64"),
        ("macos", "aarch64") => Some("osx-arm64"),
        ("macos", "x86_64") => Some("osx-x64"),
        ("linux", "x86_64") => Some("linux-x64"),
        _ => None,
    }
}

/// The Velopack installation that this program runs from, if it is GridFlow's for this channel.
fn installed() -> Option<VelopackLocatorConfig> {
    let found = auto_locate_app_manifest(LocationContext::FromCurrentExe).ok()?;
    if found.get_manifest_id() != PACKAGE_ID || Some(&*found.get_manifest_channel()) != channel() {
        return None;
    }
    let programs = found.get_current_bin_dir();
    let manifest = [
        programs.join("sq.version"),
        // Where Velopack also looks in a macOS bundle.
        programs.join("../Resources/sq.version"),
    ];
    #[cfg(target_os = "linux")]
    let (root, packages) = (
        found.get_appimage_path(),
        directories::ProjectDirs::from("", "", "GridFlow")?
            .cache_dir()
            .join("updates"),
    );
    #[cfg(not(target_os = "linux"))]
    let (root, packages) = (found.get_root_dir(), found.get_packages_dir());
    Some(VelopackLocatorConfig {
        RootAppDir: root,
        UpdateExePath: found.get_update_path(),
        PackagesDir: packages,
        ManifestPath: manifest.into_iter().find(|path| path.exists())?,
        CurrentBinaryDir: programs,
        IsPortable: found.get_is_portable(),
    })
}

/// The folder of this user (`C:\Users\<name>`), as the system gives it.
fn own_folder() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf())
}

/// Which kind of copy this is, and the installation if it updates itself. `packaged` tells whether
/// [`PACKAGED_MARKER`] is there. A copy that could not keep its packages from others, or not be
/// replaced, does not update itself.
///
/// On Windows only a copy inside `own_folder` updates itself, as the installer leaves it: nobody
/// else can write there, unless the user changed that. A portable copy or a chosen folder may be
/// anywhere, such as in a new folder of another drive, where Windows lets every account write.
fn install_kind(
    packaged: bool,
    install: Option<VelopackLocatorConfig>,
    own_folder: Option<&Path>,
) -> (InstallKind, Option<VelopackLocatorConfig>) {
    match install {
        _ if packaged => (InstallKind::Packaged, None),
        Some(install)
            if (cfg!(unix) || is_inside(&install.RootAppDir, own_folder))
                && can_replace(&install.RootAppDir)
                && private_folder(&install.PackagesDir).is_ok() =>
        {
            (InstallKind::SelfUpdating, Some(install))
        }
        Some(_) => (InstallKind::Packaged, None),
        None => (InstallKind::Development, None),
    }
}

/// Whether `path` is really inside `folder`, whatever links or short names there are.
fn is_inside(path: &Path, folder: Option<&Path>) -> bool {
    let real = |path: &Path| path.canonicalize().ok();
    real(path)
        .zip(folder.and_then(real))
        .is_some_and(|(path, folder)| path.starts_with(folder))
}

/// Opens the package at `path` if it is the signed one. On Windows nobody can change, replace or
/// delete it while the returned file is open.
fn open_checked(path: &Path, asset: &VelopackAsset) -> Result<File, UpdateError> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        const FILE_SHARE_READ: u32 = 1;
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, FILE_SHARE_READ);
    }
    let mut file = options.open(path)?;
    source::check_file(&mut file, asset)?;
    Ok(file)
}

/// Leaves the signed package at `path`: the one that is there or the one that `fetch` puts there.
/// Any other file is deleted, before `fetch` (Velopack takes a package that is already there
/// without looking at it) and after it.
fn checked_package(
    path: &Path,
    asset: &VelopackAsset,
    fetch: impl FnOnce() -> Result<(), UpdateError>,
) -> Result<(), UpdateError> {
    if path.exists() {
        if open_checked(path, asset).is_ok() {
            return Ok(());
        }
        std::fs::remove_file(path)?;
    }
    fetch()?;
    // `fetch` checked the bytes that it got, not the file that is there now.
    open_checked(path, asset).map(drop).inspect_err(|_| {
        let _ = std::fs::remove_file(path);
    })
}

/// What failed, in fixed words: the errors of Velopack have paths.
fn updater_error(error: velopack::Error) -> UpdateError {
    use velopack::Error;
    let what = match error {
        Error::ChecksumInvalid(..) | Error::SizeInvalid(..) => return UpdateError::Package,
        Error::Io(error) => return error.into(),
        Error::FileNotFound(_) => "a file is missing",
        Error::Zip(_) | Error::InvalidPackage(_) => "the package cannot be opened",
        Error::NotInstalled(_) => "the installation is not complete",
        #[cfg(windows)]
        Error::Win32(error) => {
            return UpdateError::Updater(format!("Windows error {:#010x}", error.code().0));
        }
        _ => "unexpected error",
    };
    UpdateError::Updater(what.into())
}
