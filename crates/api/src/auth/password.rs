//! Password policy and Argon2id hashing.

use std::sync::{Arc, LazyLock};

use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::{Argon2, PasswordHash};
use tokio::sync::Semaphore;

use crate::error::ApiError;

/// The shortest accepted password, in characters.
pub const MIN_PASSWORD_CHARS: usize = 10;
/// The longest accepted password, in characters.
pub const MAX_PASSWORD_CHARS: usize = 128;

/// An Argon2id hash made with [`Argon2::default`] parameters, so that verifying against it costs
/// the same as verifying a real hash. A test keeps its parameters in step with `hash_password`.
const DUMMY_HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$s5fjPN4B+OYWAd3ub7G5+Q$wY5zKPZH+KkjeP3u9j27QsTKd6LfWjAooIadXBMoi9A";

/// How many Argon2 computations may run at once: one per CPU, and never fewer than two.
///
/// Each one needs about 19 MiB and a full core for tens of milliseconds, so an unbounded number
/// of concurrent logins would exhaust memory and the blocking thread pool.
fn max_concurrent_hashes() -> usize {
    std::thread::available_parallelism()
        .map_or(2, std::num::NonZero::get)
        .max(2)
}

static HASH_PERMITS: LazyLock<Arc<Semaphore>> =
    LazyLock::new(|| Arc::new(Semaphore::new(max_concurrent_hashes())));

/// Runs `work` on the blocking thread pool once one of the global Argon2 permits is free.
///
/// The permit travels into the blocking task, so it is held for exactly as long as the
/// computation runs, even if the request that asked for it is dropped meanwhile.
async fn run_limited<T, F>(work: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let permit = Arc::clone(&HASH_PERMITS)
        .acquire_owned()
        .await
        .map_err(|error| ApiError::Backend(format!("the hashing semaphore is closed: {error}")))?;
    tokio::task::spawn_blocking(move || {
        let output = work();
        drop(permit);
        output
    })
    .await
    .map_err(|error| ApiError::Backend(format!("the hashing task failed: {error}")))
}

/// Rejects passwords shorter than [`MIN_PASSWORD_CHARS`] or longer than [`MAX_PASSWORD_CHARS`],
/// counted as Unicode scalar values and not bytes.
pub fn validate_password(plain: &str) -> Result<(), ApiError> {
    let length = plain.chars().count();
    if (MIN_PASSWORD_CHARS..=MAX_PASSWORD_CHARS).contains(&length) {
        Ok(())
    } else {
        Err(ApiError::Validation(format!(
            "password must be between {MIN_PASSWORD_CHARS} and {MAX_PASSWORD_CHARS} characters"
        )))
    }
}

/// Hashes `plain` with Argon2id (default parameters, random salt) into a PHC string.
///
/// Slow by design: async callers use [`hash_password_blocking`].
pub fn hash_password(plain: &str) -> Result<String, ApiError> {
    Argon2::default()
        .hash_password(plain.as_bytes())
        .map(|hash| hash.to_string())
        .map_err(|error| ApiError::Backend(format!("cannot hash a password: {error}")))
}

/// Whether `plain` matches the PHC string `phc`. A malformed `phc` never matches.
///
/// Slow by design: async callers use [`verify_password_blocking`].
pub fn verify_password(plain: &str, phc: &str) -> bool {
    PasswordHash::new(phc).is_ok_and(|hash| {
        Argon2::default()
            .verify_password(plain.as_bytes(), &hash)
            .is_ok()
    })
}

/// [`hash_password`] on the blocking thread pool, within the global Argon2 concurrency limit.
pub async fn hash_password_blocking(plain: String) -> Result<String, ApiError> {
    run_limited(move || hash_password(&plain)).await?
}

/// [`verify_password`] on the blocking thread pool, within the global Argon2 concurrency limit.
pub async fn verify_password_blocking(plain: String, phc: String) -> Result<bool, ApiError> {
    run_limited(move || verify_password(&plain, &phc)).await
}

/// [`dummy_verify`] on the blocking thread pool, within the global Argon2 concurrency limit.
pub async fn dummy_verify_blocking(plain: String) -> Result<(), ApiError> {
    run_limited(move || dummy_verify(&plain)).await
}

/// Spends the time of one real verification without matching anything, so that a login for an
/// unknown user cannot be told apart from a wrong password by its response time.
///
/// Slow by design: async callers use [`dummy_verify_blocking`].
pub fn dummy_verify(plain: &str) {
    let _ = verify_password(plain, DUMMY_HASH);
}

#[cfg(test)]
mod tests {
    use super::*;

    const DUMMY_PLAIN: &str = "gridflow dummy password";

    #[test]
    fn the_length_policy_counts_characters_not_bytes() {
        let accepted = [
            "a".repeat(10),
            "a".repeat(128),
            "ñ".repeat(10),
            "ñ".repeat(128),
            "😀".repeat(10),
        ];
        for password in accepted {
            assert!(validate_password(&password).is_ok(), "{password:?}");
        }
        let rejected = [
            String::new(),
            "a".repeat(9),
            "ñ".repeat(9),
            "😀".repeat(9),
            "a".repeat(129),
            "ñ".repeat(129),
        ];
        for password in rejected {
            assert!(
                matches!(validate_password(&password), Err(ApiError::Validation(_))),
                "{password:?}"
            );
        }
    }

    #[test]
    fn hashes_are_argon2id_phc_strings() {
        let hash = hash_password("correct horse battery").unwrap();
        assert!(hash.starts_with("$argon2id$v=19$"), "{hash}");
        assert!(!hash.contains("correct horse battery"));
    }

    #[test]
    fn every_hash_has_its_own_salt() {
        let first = hash_password("correct horse battery").unwrap();
        let second = hash_password("correct horse battery").unwrap();
        assert_ne!(first, second);
    }

    #[test]
    fn a_hash_verifies_only_its_own_password() {
        let hash = hash_password("correct horse battery").unwrap();
        assert!(verify_password("correct horse battery", &hash));
        assert!(!verify_password("correct horse batterz", &hash));
        assert!(!verify_password("", &hash));
    }

    #[test]
    fn a_malformed_hash_never_matches() {
        for phc in ["", "not a hash", "$argon2id$", "plaintext password"] {
            assert!(!verify_password("plaintext password", phc), "{phc:?}");
        }
    }

    #[test]
    fn the_dummy_hash_is_valid_and_costs_what_a_real_hash_costs() {
        assert!(verify_password(DUMMY_PLAIN, DUMMY_HASH));
        let dummy: Vec<&str> = DUMMY_HASH.split('$').collect();
        let real = hash_password(DUMMY_PLAIN).unwrap();
        let real: Vec<&str> = real.split('$').collect();
        assert_eq!(dummy.len(), real.len());
        assert_eq!(
            dummy[..4],
            real[..4],
            "algorithm, version and cost parameters"
        );
        assert_eq!(dummy[4].len(), real[4].len(), "salt length");
        assert_eq!(dummy[5].len(), real[5].len(), "output length");
    }

    #[test]
    fn dummy_verify_matches_nothing_and_does_not_panic() {
        dummy_verify("wrong password");
        dummy_verify("");
        dummy_verify(&"x".repeat(MAX_PASSWORD_CHARS * 4));
        assert!(!verify_password("wrong password", DUMMY_HASH));
    }

    #[test]
    fn at_least_two_computations_may_run_at_once() {
        assert!(max_concurrent_hashes() >= 2);
    }

    #[tokio::test]
    async fn the_blocking_wrappers_agree_with_the_plain_functions() {
        let hash = hash_password_blocking("correct horse battery".into())
            .await
            .unwrap();
        assert!(hash.starts_with("$argon2id$v=19$"), "{hash}");
        assert!(
            verify_password_blocking("correct horse battery".into(), hash.clone())
                .await
                .unwrap()
        );
        assert!(
            !verify_password_blocking("wrong horse battery".into(), hash)
                .await
                .unwrap()
        );
        assert!(
            !verify_password_blocking("anything".into(), "not a hash".into())
                .await
                .unwrap()
        );
        dummy_verify_blocking("anything".into()).await.unwrap();
    }

    #[tokio::test]
    async fn no_more_than_the_permitted_computations_run_at_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::Duration;

        let limit = max_concurrent_hashes();
        let running = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let tasks: Vec<_> = (0..limit * 4)
            .map(|_| {
                let running = Arc::clone(&running);
                let peak = Arc::clone(&peak);
                tokio::spawn(run_limited(move || {
                    let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(now, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(20));
                    running.fetch_sub(1, Ordering::SeqCst);
                }))
            })
            .collect();
        for task in tasks {
            task.await.unwrap().unwrap();
        }
        let peak = peak.load(Ordering::SeqCst);
        assert!(peak >= 1);
        assert!(
            peak <= limit,
            "{peak} computations ran at once, limit {limit}"
        );
    }
}
