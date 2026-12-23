//! The preferences file: what the app remembers between runs. It never holds a secret; session
//! tokens live in the secret store.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize};

use crate::paths::{AppPaths, PathsError, create_private_dirs, path_error};

/// The version written into new preferences files.
pub const PREFS_VERSION: u32 = 1;

const BAD_SUFFIX: &str = ".bad";
const TMP_SUFFIX: &str = ".tmp";

/// How the app reaches its data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Mode {
    /// A database file on this PC, served by the API embedded in the app.
    Local {
        /// The SQLite file.
        database: PathBuf,
    },
    /// A GridFlow API server.
    Remote {
        /// The server address, as the user entered it.
        url: String,
    },
}

impl Mode {
    /// The name under which the session token of this mode is kept in the secret store:
    /// `session:local:<canonical database path>` or `session:remote:<origin>`. Two modes never
    /// share a key, and the same database or server gives the same key however it was spelled.
    pub fn secret_key(&self) -> String {
        match self {
            Mode::Local { database } => {
                let real = canonical_path(database);
                format!(
                    "session:local:{}",
                    strip_verbatim_prefix(&real.to_string_lossy())
                )
            }
            Mode::Remote { url } => format!("session:remote:{}", origin(url)),
        }
    }
}

/// The scheme, host and port of an address in lower case (the default port left out); text that is
/// not an address is compared as it is, trimmed and in lower case.
fn origin(url: &str) -> String {
    match url::Url::parse(url.trim()) {
        Ok(parsed) if parsed.origin().is_tuple() => parsed.origin().ascii_serialization(),
        _ => url.trim().to_lowercase(),
    }
}

/// The path with symbolic links, `.`, `..` and short names resolved. A file that does not exist
/// yet gets the real path of its folder, so the key does not change once the file is created.
fn canonical_path(path: &Path) -> PathBuf {
    if let Ok(real) = fs::canonicalize(path) {
        return real;
    }
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        let parent = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        if let Ok(real) = fs::canonicalize(parent) {
            return real.join(name);
        }
    }
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Windows canonical paths come with a `\\?\` prefix (`\\?\C:\x` and `\\?\UNC\server\share`);
/// this gives the usual spelling, so the key is the same whichever way the path was obtained.
/// A prefix that is not followed by a drive letter or `UNC` is left alone.
fn strip_verbatim_prefix(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    if let Some(rest) = path.strip_prefix(r"\\?\") {
        let bytes = rest.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            return rest.to_owned();
        }
    }
    path.to_owned()
}

/// What the app remembers between runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// The version of the file format.
    pub version: u32,
    /// The chosen mode; `None` until the user picks one. A mode this version cannot read (a
    /// kind added by a newer GridFlow, or a damaged entry) also reads as `None`: the user picks
    /// again and the other preferences are kept.
    #[serde(deserialize_with = "lenient_mode")]
    pub mode: Option<Mode>,
    /// `"es"` or `"en"`; `None` until the user picks one (see [`initial_language`]).
    pub language: Option<String>,
    /// "GPU acceleration": draw with FemtoVG over OpenGL instead of the software renderer, which
    /// is the default (owner decision D9-A, 2026-12-19). A `software_renderer` key written by
    /// earlier builds is ignored like any unknown key, so those files start with the default.
    pub gpu_renderer: bool,
    /// The user name typed at the last sign-in, to pre-fill the login form. Not a secret.
    pub last_username: Option<String>,
    /// Look for a new version of GridFlow once, when it opens. On unless the user turned it off,
    /// also in the files of versions that did not have it.
    pub check_updates: bool,
}

fn lenient_mode<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Mode>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs {
            version: PREFS_VERSION,
            mode: None,
            language: None,
            gpu_renderer: false,
            last_username: None,
            check_updates: true,
        }
    }
}

impl Prefs {
    /// Reads `prefs.json`. A missing file gives the defaults. A file that cannot be read or is
    /// not valid preferences is renamed to `prefs.json.bad` (replacing an older one) and the
    /// defaults are returned, so a damaged file never keeps the app from starting.
    pub fn load(paths: &AppPaths) -> Prefs {
        let file = paths.prefs_file();
        let text = match fs::read_to_string(&file) {
            Ok(text) => text,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Prefs::default(),
            Err(_) => return set_aside(&file),
        };
        serde_json::from_str(&text).unwrap_or_else(|_| set_aside(&file))
    }

    /// Writes `prefs.json` atomically: the text goes to `prefs.json.tmp`, is flushed to disk, and
    /// then replaces the old file, so a crash never leaves half a file. When a step fails the
    /// temporary file is removed and the old `prefs.json` stays as it was. Creates the preferences
    /// folder when it is missing.
    pub fn save(&self, paths: &AppPaths) -> Result<(), PathsError> {
        let file = paths.prefs_file();
        create_private_dirs(&paths.config_dir)?;
        let mut json = serde_json::to_vec_pretty(self)
            .map_err(|source| path_error(&file, io::Error::from(source)))?;
        json.push(b'\n');
        replace_atomically(&file, &json, write_synced)
    }
}

fn replace_atomically(
    file: &Path,
    bytes: &[u8],
    write: impl FnOnce(&Path, &[u8]) -> io::Result<()>,
) -> Result<(), PathsError> {
    let tmp = sibling(file, TMP_SUFFIX);
    write(&tmp, bytes).map_err(|source| {
        let _ = fs::remove_file(&tmp);
        path_error(&tmp, source)
    })?;
    fs::rename(&tmp, file).map_err(|source| {
        let _ = fs::remove_file(&tmp);
        path_error(file, source)
    })
}

fn sibling(file: &Path, suffix: &str) -> PathBuf {
    let mut name = file.file_name().map(ToOwned::to_owned).unwrap_or_default();
    name.push(suffix);
    file.with_file_name(name)
}

fn set_aside(file: &Path) -> Prefs {
    // Best effort: if the rename fails the next save replaces the damaged file anyway.
    let _ = fs::rename(file, sibling(file, BAD_SUFFIX));
    Prefs::default()
}

fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// The language of the operating system as the first of `LC_ALL`, `LC_MESSAGES` and `LANG` that
/// is set and not empty. On Windows none of them is normally set, so this is `None` there.
pub fn os_locale() -> Option<String> {
    locale_from(|name| std::env::var(name).ok())
}

fn locale_from(get: impl Fn(&str) -> Option<String>) -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|name| get(name).filter(|value| !value.trim().is_empty()))
}

/// The language of the first start, before the user picks one (agent decision 10): `"es"` when
/// the OS language is Spanish (`es`, `es_MX.UTF-8`, `es-419`) or unknown, `"en"` otherwise.
pub fn initial_language(os_locale: Option<&str>) -> &'static str {
    let Some(locale) = os_locale.map(str::trim).filter(|locale| !locale.is_empty()) else {
        return "es";
    };
    let language = locale
        .split(['_', '-', '.', '@'])
        .next()
        .unwrap_or_default();
    if language.eq_ignore_ascii_case("es") {
        "es"
    } else {
        "en"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::AppPaths;
    use std::fs;
    use std::path::Path;

    fn sample() -> Prefs {
        Prefs {
            version: PREFS_VERSION,
            mode: Some(Mode::Remote {
                url: "https://books.example.com".to_owned(),
            }),
            language: Some("es".to_owned()),
            gpu_renderer: true,
            last_username: Some("ana".to_owned()),
            check_updates: false,
        }
    }

    fn fresh() -> (tempfile::TempDir, AppPaths) {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::at(tmp.path());
        (tmp, paths)
    }

    #[test]
    fn prefs_round_trip() {
        let (_tmp, paths) = fresh();
        let prefs = sample();
        prefs.save(&paths).unwrap();
        assert_eq!(Prefs::load(&paths), prefs);

        let local = Prefs {
            mode: Some(Mode::Local {
                database: paths.default_database(),
            }),
            ..Prefs::default()
        };
        local.save(&paths).unwrap();
        assert_eq!(Prefs::load(&paths), local);
    }

    #[test]
    fn missing_prefs_are_the_defaults() {
        let (_tmp, paths) = fresh();
        assert_eq!(Prefs::load(&paths), Prefs::default());
        assert!(!paths.config_dir.join("prefs.json.bad").exists());
        let defaults = Prefs::default();
        assert_eq!(defaults.version, PREFS_VERSION);
        assert_eq!(defaults.mode, None);
        assert_eq!(defaults.language, None);
        assert!(!defaults.gpu_renderer);
        assert_eq!(defaults.last_username, None);
        assert!(defaults.check_updates);
        fs::write(paths.prefs_file(), r#"{"version": 1, "language": "es"}"#).unwrap();
        let older = Prefs::load(&paths);
        assert!(older.check_updates && older.language.as_deref() == Some("es"));
    }

    #[test]
    fn corrupt_prefs_are_set_aside() {
        let (_tmp, paths) = fresh();
        fs::write(paths.prefs_file(), "{not json").unwrap();
        assert_eq!(Prefs::load(&paths), Prefs::default());
        assert!(!paths.prefs_file().exists());
        let bad = paths.config_dir.join("prefs.json.bad");
        assert_eq!(fs::read_to_string(bad).unwrap(), "{not json");
    }

    #[test]
    fn a_second_corrupt_file_replaces_the_first_bad_copy() {
        let (_tmp, paths) = fresh();
        fs::write(paths.prefs_file(), "{first").unwrap();
        Prefs::load(&paths);
        fs::write(paths.prefs_file(), "{second").unwrap();
        Prefs::load(&paths);
        let bad = paths.config_dir.join("prefs.json.bad");
        assert_eq!(fs::read_to_string(bad).unwrap(), "{second");
    }

    #[test]
    fn prefs_that_are_not_text_are_set_aside() {
        let (_tmp, paths) = fresh();
        fs::write(paths.prefs_file(), [0xff, 0xfe, 0x00]).unwrap();
        assert_eq!(Prefs::load(&paths), Prefs::default());
        assert!(paths.config_dir.join("prefs.json.bad").exists());
    }

    #[test]
    fn prefs_of_the_wrong_shape_are_set_aside() {
        let (_tmp, paths) = fresh();
        fs::write(paths.prefs_file(), r#"{"gpu_renderer": "yes"}"#).unwrap();
        assert_eq!(Prefs::load(&paths), Prefs::default());
        assert!(paths.config_dir.join("prefs.json.bad").exists());
    }

    #[test]
    fn a_folder_named_prefs_json_is_set_aside() {
        let (_tmp, paths) = fresh();
        fs::create_dir(paths.prefs_file()).unwrap();
        assert_eq!(Prefs::load(&paths), Prefs::default());
        assert!(paths.config_dir.join("prefs.json.bad").exists());
    }

    #[test]
    fn a_mode_this_version_does_not_know_keeps_the_other_prefs() {
        let (_tmp, paths) = fresh();
        for mode in [
            r#"{"type": "quantum", "host": "x"}"#,
            r#"{"type": "local"}"#,
            r#"{"url": "https://a.example.com"}"#,
            "5",
            "null",
        ] {
            fs::write(
                paths.prefs_file(),
                format!(
                    r#"{{"version": 3, "language": "en", "gpu_renderer": true, "mode": {mode}}}"#
                ),
            )
            .unwrap();
            let loaded = Prefs::load(&paths);
            assert_eq!(loaded.mode, None, "{mode}");
            assert_eq!(loaded.language.as_deref(), Some("en"), "{mode}");
            assert!(loaded.gpu_renderer, "{mode}");
            assert_eq!(loaded.version, 3, "{mode}");
            assert!(!paths.config_dir.join("prefs.json.bad").exists(), "{mode}");
        }
    }

    #[test]
    fn a_known_mode_still_loads() {
        let (_tmp, paths) = fresh();
        fs::write(
            paths.prefs_file(),
            r#"{"mode": {"type": "remote", "url": "https://a.example.com", "later": 1}}"#,
        )
        .unwrap();
        assert_eq!(
            Prefs::load(&paths).mode,
            Some(Mode::Remote {
                url: "https://a.example.com".to_owned()
            })
        );
    }

    #[test]
    fn a_failed_write_leaves_no_temporary_and_keeps_the_old_file() {
        let (_tmp, paths) = fresh();
        sample().save(&paths).unwrap();
        let before = fs::read_to_string(paths.prefs_file()).unwrap();
        let tmp_file = paths.config_dir.join("prefs.json.tmp");
        let result = replace_atomically(&paths.prefs_file(), b"new", |tmp, _| {
            fs::write(tmp, b"half")?;
            Err(io::Error::other("disk full"))
        });
        assert!(matches!(result, Err(PathsError::Io { .. })));
        assert!(!tmp_file.exists());
        assert_eq!(fs::read_to_string(paths.prefs_file()).unwrap(), before);
    }

    #[test]
    fn a_failed_rename_leaves_no_temporary() {
        let (_tmp, paths) = fresh();
        let blocker = paths.prefs_file();
        fs::create_dir(&blocker).unwrap();
        fs::write(blocker.join("inside"), b"x").unwrap();
        assert!(sample().save(&paths).is_err());
        assert!(!paths.config_dir.join("prefs.json.tmp").exists());
        assert!(blocker.join("inside").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_config_folder_made_by_save_is_private() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::at(&tmp.path().join("fresh/config"));
        sample().save(&paths).unwrap();
        let mode = fs::metadata(&paths.config_dir)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700);
    }

    #[test]
    fn the_old_software_renderer_key_is_ignored() {
        let (_tmp, paths) = fresh();
        fs::write(
            paths.prefs_file(),
            r#"{"version": 1, "language": "es", "software_renderer": false}"#,
        )
        .unwrap();
        let loaded = Prefs::load(&paths);
        assert!(!loaded.gpu_renderer);
        assert_eq!(loaded.language.as_deref(), Some("es"));
        assert!(!paths.config_dir.join("prefs.json.bad").exists());
    }

    #[test]
    fn missing_and_unknown_fields_are_tolerated() {
        let (_tmp, paths) = fresh();
        fs::write(
            paths.prefs_file(),
            r#"{"version": 1, "language": "en", "from_the_future": [1, 2]}"#,
        )
        .unwrap();
        let loaded = Prefs::load(&paths);
        assert_eq!(loaded.language.as_deref(), Some("en"));
        assert_eq!(loaded.mode, None);
        assert!(!loaded.gpu_renderer);
        assert!(!paths.config_dir.join("prefs.json.bad").exists());
    }

    #[test]
    fn the_file_format_is_stable() {
        let (_tmp, paths) = fresh();
        let prefs = Prefs {
            mode: Some(Mode::Local {
                database: Path::new("data").join("gridflow.db"),
            }),
            ..sample()
        };
        prefs.save(&paths).unwrap();
        let value: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(paths.prefs_file()).unwrap()).unwrap();
        assert_eq!(value["version"], 1);
        assert_eq!(value["mode"]["type"], "local");
        assert_eq!(value["language"], "es");
        assert_eq!(value["gpu_renderer"], true);
        assert_eq!(value["last_username"], "ana");
        let remote = serde_json::to_value(sample().mode).unwrap();
        assert_eq!(remote["type"], "remote");
        assert_eq!(remote["url"], "https://books.example.com");
    }

    #[test]
    fn save_replaces_the_file_and_leaves_no_temporary() {
        let (_tmp, paths) = fresh();
        sample().save(&paths).unwrap();
        let second = Prefs {
            language: Some("en".to_owned()),
            ..sample()
        };
        second.save(&paths).unwrap();
        assert_eq!(Prefs::load(&paths), second);
        assert!(!paths.config_dir.join("prefs.json.tmp").exists());
    }

    #[test]
    fn save_creates_a_missing_config_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::at(&tmp.path().join("fresh"));
        sample().save(&paths).unwrap();
        assert_eq!(Prefs::load(&paths), sample());
    }

    #[test]
    fn saved_prefs_hold_no_session_secrets() {
        let (_tmp, paths) = fresh();
        sample().save(&paths).unwrap();
        let text = fs::read_to_string(paths.prefs_file())
            .unwrap()
            .to_lowercase();
        for forbidden in ["token", "password", "secret"] {
            assert!(!text.contains(forbidden), "{forbidden}");
        }
    }

    #[test]
    fn secret_keys_differ_by_mode() {
        let tmp = tempfile::tempdir().unwrap();
        let one = tmp.path().join("one.db");
        let two = tmp.path().join("two.db");
        fs::write(&one, b"").unwrap();
        fs::write(&two, b"").unwrap();
        let local_one = Mode::Local { database: one }.secret_key();
        let local_two = Mode::Local { database: two }.secret_key();
        let remote_a = Mode::Remote {
            url: "https://a.example.com".to_owned(),
        }
        .secret_key();
        let remote_b = Mode::Remote {
            url: "https://b.example.com".to_owned(),
        }
        .secret_key();
        assert!(local_one.starts_with("session:local:"));
        assert!(remote_a.starts_with("session:remote:"));
        let keys = [&local_one, &local_two, &remote_a, &remote_b];
        for (i, left) in keys.iter().enumerate() {
            for right in &keys[i + 1..] {
                assert_ne!(left, right);
            }
        }
    }

    #[test]
    fn remote_secret_key_uses_the_origin_only() {
        let key = |url: &str| {
            Mode::Remote {
                url: url.to_owned(),
            }
            .secret_key()
        };
        assert_eq!(
            key("https://Books.Example.com/some/path?x=1#top"),
            "session:remote:https://books.example.com"
        );
        assert_eq!(
            key("https://books.example.com:443/"),
            key("https://books.example.com")
        );
        assert_eq!(
            key("http://localhost:8080/api"),
            "session:remote:http://localhost:8080"
        );
        assert_ne!(key("http://localhost:8080"), key("http://localhost:8081"));
        assert_ne!(
            key("https://books.example.com"),
            key("http://books.example.com")
        );
        assert_eq!(key("  not a url  "), "session:remote:not a url");
    }

    #[test]
    fn local_secret_key_follows_the_real_path() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("José Pérez");
        fs::create_dir_all(dir.join("sub")).unwrap();
        let db = dir.join("gridflow.db");
        fs::write(&db, b"").unwrap();
        let key = |path: &Path| {
            Mode::Local {
                database: path.to_path_buf(),
            }
            .secret_key()
        };
        let direct = key(&db);
        assert_eq!(direct, key(&dir.join("sub").join("..").join("gridflow.db")));
        assert_eq!(direct, key(&dir.join(".").join("gridflow.db")));
        assert!(!direct.contains(r"\\?\"), "{direct}");
        assert!(direct.contains("José Pérez"));
    }

    #[test]
    fn local_secret_key_is_stable_before_and_after_the_file_exists() {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("later.db");
        let key = || {
            Mode::Local {
                database: db.clone(),
            }
            .secret_key()
        };
        let before = key();
        fs::write(&db, b"").unwrap();
        assert_eq!(before, key());
    }

    #[test]
    fn verbatim_prefixes_are_removed() {
        assert_eq!(
            strip_verbatim_prefix(r"\\?\C:\Users\ana\a.db"),
            r"C:\Users\ana\a.db"
        );
        assert_eq!(
            strip_verbatim_prefix(r"\\?\UNC\server\share\a.db"),
            r"\\server\share\a.db"
        );
        assert_eq!(
            strip_verbatim_prefix(r"\\?\Volume{1234}\a.db"),
            r"\\?\Volume{1234}\a.db"
        );
        assert_eq!(
            strip_verbatim_prefix(r"C:\Users\ana\a.db"),
            r"C:\Users\ana\a.db"
        );
        assert_eq!(strip_verbatim_prefix("/home/ana/a.db"), "/home/ana/a.db");
    }

    #[test]
    fn initial_language_rules() {
        assert_eq!(initial_language(None), "es");
        assert_eq!(initial_language(Some("es")), "es");
        assert_eq!(initial_language(Some("es_MX.UTF-8")), "es");
        assert_eq!(initial_language(Some("es-419")), "es");
        assert_eq!(initial_language(Some("ES_ES@euro")), "es");
        assert_eq!(initial_language(Some("en_US.UTF-8")), "en");
        assert_eq!(initial_language(Some("fr_FR")), "en");
        assert_eq!(initial_language(Some("C")), "en");
        assert_eq!(initial_language(Some("POSIX")), "en");
        assert_eq!(initial_language(Some("est_EE.UTF-8")), "en");
        assert_eq!(initial_language(Some("")), "es");
        assert_eq!(initial_language(Some("  ")), "es");
    }

    #[test]
    fn os_locale_takes_the_first_one_that_is_set() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| (*value).to_owned())
            }
        };
        assert_eq!(locale_from(env(&[])), None);
        assert_eq!(
            locale_from(env(&[("LANG", "es_MX.UTF-8")])).as_deref(),
            Some("es_MX.UTF-8")
        );
        assert_eq!(
            locale_from(env(&[
                ("LANG", "es_MX"),
                ("LC_MESSAGES", "en_US"),
                ("LC_ALL", "fr_FR")
            ]))
            .as_deref(),
            Some("fr_FR")
        );
        assert_eq!(
            locale_from(env(&[
                ("LC_ALL", ""),
                ("LC_MESSAGES", "en_US"),
                ("LANG", "es")
            ]))
            .as_deref(),
            Some("en_US")
        );
        assert_eq!(locale_from(env(&[("LC_ALL", "  "), ("LANG", "")])), None);
    }
}
