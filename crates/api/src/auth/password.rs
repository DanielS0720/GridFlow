//! Password policy and Argon2id hashing.

use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::{Argon2, PasswordHash};

use crate::error::ApiError;

/// The shortest accepted password, in characters.
pub const MIN_PASSWORD_CHARS: usize = 10;
/// The longest accepted password, in characters.
pub const MAX_PASSWORD_CHARS: usize = 128;

/// An Argon2id hash made with [`Argon2::default`] parameters, so that verifying against it costs
/// the same as verifying a real hash. A test keeps its parameters in step with `hash_password`.
const DUMMY_HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$s5fjPN4B+OYWAd3ub7G5+Q$wY5zKPZH+KkjeP3u9j27QsTKd6LfWjAooIadXBMoi9A";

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
/// Slow by design: async callers run it inside `tokio::task::spawn_blocking`.
pub fn hash_password(plain: &str) -> Result<String, ApiError> {
    Argon2::default()
        .hash_password(plain.as_bytes())
        .map(|hash| hash.to_string())
        .map_err(|error| ApiError::Backend(format!("cannot hash a password: {error}")))
}

/// Whether `plain` matches the PHC string `phc`. A malformed `phc` never matches.
///
/// Slow by design: async callers run it inside `tokio::task::spawn_blocking`.
pub fn verify_password(plain: &str, phc: &str) -> bool {
    PasswordHash::new(phc).is_ok_and(|hash| {
        Argon2::default()
            .verify_password(plain.as_bytes(), &hash)
            .is_ok()
    })
}

/// Spends the time of one real verification without matching anything, so that a login for an
/// unknown user cannot be told apart from a wrong password by its response time.
///
/// Slow by design: async callers run it inside `tokio::task::spawn_blocking`.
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
}
