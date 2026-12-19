//! The secret store: where the app keeps what must not sit in a plain file, the session token of
//! each mode and the Banxico token.
//!
//! The operating system's secure store is used when there is one (Windows Credential Manager,
//! macOS Keychain, Secret Service on Linux). When there is none, or it does not work, the secrets
//! stay in memory and are lost when the app closes: the user signs in at every start. Nothing
//! secret is ever written to a file (owner decision D3-B).

use std::collections::HashMap;
use std::fmt;
use std::sync::{Mutex, PoisonError};

/// The service name under which the operating system's store keeps GridFlow's secrets.
pub const SERVICE: &str = "GridFlow";

/// The key of the Banxico token. Session tokens use [`crate::prefs::Mode::secret_key`].
pub const BANXICO_TOKEN_KEY: &str = "banxico-token";

/// What the startup probe writes. It is not a secret.
const PROBE_VALUE: &str = "probe";

/// Why a secret could not be read, written or deleted. The message never holds a secret.
#[derive(Debug, thiserror::Error)]
#[error("secret store: {0}")]
pub struct SecretError(String);

impl SecretError {
    /// An error with a message that holds no secret.
    pub fn new(message: impl Into<String>) -> SecretError {
        SecretError(message.into())
    }
}

impl From<keyring::Error> for SecretError {
    /// Uses the `Display` text of the error, never its `Debug` text: `Debug` of `BadEncoding` and
    /// `BadDataFormat` holds the bytes that were stored.
    fn from(error: keyring::Error) -> SecretError {
        SecretError(error.to_string())
    }
}

/// Somewhere to keep secrets by name.
pub trait SecretStore: Send + Sync {
    /// The secret kept under `key`, or `None` when there is none.
    fn get(&self, key: &str) -> Result<Option<String>, SecretError>;
    /// Keeps `value` under `key`, replacing what was there.
    fn set(&self, key: &str, value: &str) -> Result<(), SecretError>;
    /// Forgets the secret kept under `key`. A key with no secret is not an error.
    fn delete(&self, key: &str) -> Result<(), SecretError>;
    /// Whether secrets outlive the app: `true` for the operating system's store, `false` for
    /// memory. `true` only means the probe at start-up worked; a later `set` can still fail, so
    /// a caller claims a saved session only after its `set` returned `Ok`.
    fn persistent(&self) -> bool;
}

/// The operating system's secure store, through the `keyring` crate.
#[derive(Debug, Default, Clone, Copy)]
pub struct KeyringStore;

impl KeyringStore {
    /// The entry for `key`. When the platform store could not start (no Secret Service on a
    /// headless Linux, say), `Entry::new` only says "no default store"; the start-up error says
    /// why, so that one is reported.
    fn entry(key: &str) -> Result<keyring::Entry, SecretError> {
        keyring::Entry::new(SERVICE, key).map_err(|error| match keyring::Entry::store_status() {
            Err(reason) => SecretError(reason.to_string()),
            Ok(()) => SecretError::from(error),
        })
    }
}

impl SecretStore for KeyringStore {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        match KeyringStore::entry(key)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn set(&self, key: &str, value: &str) -> Result<(), SecretError> {
        Ok(KeyringStore::entry(key)?.set_password(value)?)
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        match KeyringStore::entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    fn persistent(&self) -> bool {
        true
    }
}

/// Secrets kept in memory only: they are gone when the app closes.
#[derive(Default)]
pub struct MemoryStore {
    entries: Mutex<HashMap<String, String>>,
}

impl MemoryStore {
    /// An empty store.
    pub fn new() -> MemoryStore {
        MemoryStore::default()
    }

    fn entries(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl fmt::Debug for MemoryStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryStore")
            .field("entries", &self.entries().len())
            .finish()
    }
}

impl SecretStore for MemoryStore {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        Ok(self.entries().get(key).cloned())
    }

    fn set(&self, key: &str, value: &str) -> Result<(), SecretError> {
        self.entries().insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        self.entries().remove(key);
        Ok(())
    }

    fn persistent(&self) -> bool {
        false
    }
}

/// The store to use: `candidate` when a set, a get and a delete of a probe key all work, and a
/// [`MemoryStore`] otherwise (with one warning in the log). The probe key is not one a secret
/// uses, and it is deleted again.
pub fn select_secret_store(candidate: Box<dyn SecretStore>) -> Box<dyn SecretStore> {
    match probe(candidate.as_ref()) {
        Ok(()) => candidate,
        Err(error) => {
            tracing::warn!(
                %error,
                "no usable operating system secret store: sessions stay in memory and you sign in at every start"
            );
            Box::new(MemoryStore::new())
        }
    }
}

/// The key the start-up probe uses. It carries the process id: two GridFlow processes that start
/// together (different data folders share one operating system store) must not delete each
/// other's probe.
fn probe_key() -> String {
    format!("probe:{}", std::process::id())
}

/// Sets, reads back and deletes a probe key. The delete is tried even when the read fails, so a
/// failed probe leaves as little behind as it can. A process killed between the set and the
/// delete can still leave a `probe:<pid>` entry in the operating system's store; it holds the
/// non-secret text `probe` and nothing reads it.
fn probe(store: &dyn SecretStore) -> Result<(), SecretError> {
    let key = probe_key();
    store.set(&key, PROBE_VALUE)?;
    let read = store.get(&key);
    let deleted = store.delete(&key);
    if read?.as_deref() != Some(PROBE_VALUE) {
        return Err(SecretError::new("the probe value was not read back"));
    }
    deleted
}

/// The operating system's secure store when it works, memory otherwise (D3-B).
pub fn open_secret_store() -> Box<dyn SecretStore> {
    select_secret_store(Box::new(KeyringStore))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Break {
        Set,
        GetFails,
        GetForgets,
        Delete,
    }

    /// A store that behaves like the operating system's (`persistent()` is `true`) but fails in
    /// one chosen way.
    struct Pretend {
        inner: MemoryStore,
        broken: Option<Break>,
    }

    impl Pretend {
        fn working() -> Pretend {
            Pretend {
                inner: MemoryStore::new(),
                broken: None,
            }
        }

        fn broken(broken: Break) -> Pretend {
            Pretend {
                inner: MemoryStore::new(),
                broken: Some(broken),
            }
        }
    }

    impl SecretStore for Pretend {
        fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
            match self.broken {
                Some(Break::GetFails) => Err(SecretError::new("the store is locked")),
                Some(Break::GetForgets) => Ok(None),
                _ => self.inner.get(key),
            }
        }

        fn set(&self, key: &str, value: &str) -> Result<(), SecretError> {
            match self.broken {
                Some(Break::Set) => Err(SecretError::new("the store is read only")),
                _ => self.inner.set(key, value),
            }
        }

        fn delete(&self, key: &str) -> Result<(), SecretError> {
            match self.broken {
                Some(Break::Delete) => Err(SecretError::new("the store refuses deletes")),
                _ => self.inner.delete(key),
            }
        }

        fn persistent(&self) -> bool {
            true
        }
    }

    #[test]
    fn memory_store_round_trip_and_delete() {
        let store = MemoryStore::new();
        assert!(!store.persistent());
        store.set("session:remote:https://a", "token-1").unwrap();
        assert_eq!(
            store.get("session:remote:https://a").unwrap().as_deref(),
            Some("token-1")
        );
        store.set("session:remote:https://a", "token-2").unwrap();
        assert_eq!(
            store.get("session:remote:https://a").unwrap().as_deref(),
            Some("token-2")
        );
        store.set(BANXICO_TOKEN_KEY, "banxico").unwrap();
        store.delete("session:remote:https://a").unwrap();
        assert_eq!(store.get("session:remote:https://a").unwrap(), None);
        assert_eq!(
            store.get(BANXICO_TOKEN_KEY).unwrap().as_deref(),
            Some("banxico")
        );
    }

    #[test]
    fn missing_key_is_none() {
        let store = MemoryStore::new();
        assert_eq!(store.get("nothing").unwrap(), None);
        store.delete("nothing").unwrap();
    }

    #[test]
    fn fallback_when_the_keyring_fails() {
        for broken in [
            Break::Set,
            Break::GetFails,
            Break::GetForgets,
            Break::Delete,
        ] {
            let store = select_secret_store(Box::new(Pretend::broken(broken)));
            assert!(!store.persistent(), "{broken:?}");
            assert_eq!(store.get("session:x").unwrap(), None, "{broken:?}");
            store.set("session:x", "token").unwrap();
            assert_eq!(
                store.get("session:x").unwrap().as_deref(),
                Some("token"),
                "{broken:?}"
            );
            store.delete("session:x").unwrap();
            assert_eq!(store.get("session:x").unwrap(), None, "{broken:?}");
        }
    }

    #[test]
    fn a_working_store_is_kept_and_the_probe_leaves_nothing_behind() {
        let candidate = Pretend::working();
        candidate.set("session:x", "token").unwrap();
        let store = select_secret_store(Box::new(candidate));
        assert!(store.persistent());
        assert_eq!(store.get("session:x").unwrap().as_deref(), Some("token"));
        store.set("session:y", "other").unwrap();
        assert_eq!(store.get("session:y").unwrap().as_deref(), Some("other"));
    }

    /// A store that logs every call it gets and can fail its reads.
    struct Recording {
        calls: Arc<Mutex<Vec<String>>>,
        inner: Arc<MemoryStore>,
        get_fails: bool,
    }

    impl Recording {
        fn new(get_fails: bool) -> (Recording, Arc<Mutex<Vec<String>>>, Arc<MemoryStore>) {
            let calls = Arc::new(Mutex::new(Vec::new()));
            let inner = Arc::new(MemoryStore::new());
            let store = Recording {
                calls: calls.clone(),
                inner: inner.clone(),
                get_fails,
            };
            (store, calls, inner)
        }
    }

    impl SecretStore for Recording {
        fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
            self.calls.lock().unwrap().push(format!("get {key}"));
            if self.get_fails {
                return Err(SecretError::new("the store is locked"));
            }
            self.inner.get(key)
        }
        fn set(&self, key: &str, value: &str) -> Result<(), SecretError> {
            self.calls.lock().unwrap().push(format!("set {key}"));
            self.inner.set(key, value)
        }
        fn delete(&self, key: &str) -> Result<(), SecretError> {
            self.calls.lock().unwrap().push(format!("delete {key}"));
            self.inner.delete(key)
        }
        fn persistent(&self) -> bool {
            true
        }
    }

    #[test]
    fn the_probe_touches_no_real_key_and_cleans_up() {
        let (recording, calls, inner) = Recording::new(false);
        inner.set("session:x", "token").unwrap();
        let store = select_secret_store(Box::new(recording));
        assert!(store.persistent());

        let calls = calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 3, "{calls:?}");
        let key = calls[0].strip_prefix("set ").expect("the probe sets first");
        assert_eq!(calls[1], format!("get {key}"));
        assert_eq!(calls[2], format!("delete {key}"));
        assert_eq!(key, probe_key());
        assert_eq!(inner.entries().len(), 1, "the probe key is deleted again");
        assert_eq!(inner.get("session:x").unwrap().as_deref(), Some("token"));
    }

    #[test]
    fn the_probe_still_deletes_its_key_when_the_read_fails() {
        let (recording, calls, inner) = Recording::new(true);
        inner.set("session:x", "token").unwrap();
        let store = select_secret_store(Box::new(recording));
        assert!(!store.persistent());

        let calls = calls.lock().unwrap().clone();
        assert_eq!(
            calls,
            [
                format!("set {}", probe_key()),
                format!("get {}", probe_key()),
                format!("delete {}", probe_key()),
            ]
        );
        assert_eq!(inner.entries().len(), 1, "the probe key is deleted again");
        assert_eq!(
            inner.entries().get("session:x").map(String::as_str),
            Some("token")
        );
    }

    #[test]
    fn debug_output_never_shows_a_secret() {
        let store = MemoryStore::new();
        store.set("session:x", "s3cr3t-token").unwrap();
        let shown = format!("{store:?}");
        assert!(!shown.contains("s3cr3t-token"), "{shown}");
        assert!(!shown.contains("session:x"), "{shown}");
        assert!(!format!("{KeyringStore:?}").contains("token"));
    }

    #[test]
    fn keyring_errors_never_carry_the_secret() {
        let bytes = b"s3cr3t-token".to_vec();
        let errors = [
            keyring::Error::BadEncoding(bytes.clone()),
            keyring::Error::BadDataFormat(bytes.clone(), "bad".into()),
            keyring::Error::NoDefaultStore,
            keyring::Error::NoStorageAccess("locked".into()),
            keyring::Error::TooLong("user".into(), 10),
        ];
        for error in errors {
            let converted = SecretError::from(error);
            let shown = format!("{converted} {converted:?}");
            assert!(!shown.contains("s3cr3t-token"), "{shown}");
            assert!(!shown.contains("115, 51, 99"), "{shown}");
        }
    }

    #[test]
    #[ignore = "uses the real operating system secret store; run by hand"]
    fn keyring_round_trip() {
        let store = KeyringStore;
        assert!(store.persistent());
        let key = format!("test:round-trip:{}", std::process::id());
        assert_eq!(store.get(&key).unwrap(), None);
        store.set(&key, "token-1").unwrap();
        assert_eq!(store.get(&key).unwrap().as_deref(), Some("token-1"));
        assert_eq!(
            KeyringStore.get(&key).unwrap().as_deref(),
            Some("token-1"),
            "a second handle sees the value"
        );
        store.set(&key, "token-2").unwrap();
        assert_eq!(store.get(&key).unwrap().as_deref(), Some("token-2"));
        store.delete(&key).unwrap();
        assert_eq!(store.get(&key).unwrap(), None);
        store.delete(&key).unwrap();

        let opened = open_secret_store();
        assert!(opened.persistent(), "the probe worked on this machine");
        assert_eq!(
            opened.get(&probe_key()).unwrap(),
            None,
            "the probe cleaned up after itself"
        );
    }
}
