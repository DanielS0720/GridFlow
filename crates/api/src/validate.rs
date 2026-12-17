//! Validation of the fields that several routes accept in the same shape.

use gridflow_store::normalize_username;

use crate::error::ApiError;

const MIN_USERNAME_CHARS: usize = 3;
pub(crate) const MAX_USERNAME_CHARS: usize = 32;
const MAX_DISPLAY_NAME_CHARS: usize = 100;

/// `value` without surrounding whitespace, if it is 1 to `max_chars` characters long.
pub(crate) fn trimmed(field: &str, value: &str, max_chars: usize) -> Result<String, ApiError> {
    let value = value.trim();
    let length = value.chars().count();
    if (1..=max_chars).contains(&length) {
        Ok(value.to_owned())
    } else {
        Err(ApiError::Validation(format!(
            "{field} must be between 1 and {max_chars} characters"
        )))
    }
}

/// The canonical form of a login name, if it is 3 to 32 characters of `a-z`, `0-9`, `.`, `_` and
/// `-` once normalized.
pub(crate) fn username(raw: &str) -> Result<String, ApiError> {
    let username = normalize_username(raw);
    let length = username.chars().count();
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c);
    if (MIN_USERNAME_CHARS..=MAX_USERNAME_CHARS).contains(&length) && username.chars().all(allowed)
    {
        Ok(username)
    } else {
        Err(ApiError::Validation(format!(
            "username must be {MIN_USERNAME_CHARS} to {MAX_USERNAME_CHARS} characters of a-z, 0-9, '.', '_' or '-'"
        )))
    }
}

/// A display name without surrounding whitespace, 1 to 100 characters long.
pub(crate) fn display_name(raw: &str) -> Result<String, ApiError> {
    trimmed("display_name", raw, MAX_DISPLAY_NAME_CHARS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usernames_allow_only_lowercase_ascii_digits_and_separators() {
        for good in ["abc", "a.b_c-9", &"a".repeat(32)] {
            assert_eq!(username(good).unwrap(), good);
        }
        for bad in ["", "ab", &"a".repeat(33), "a b", "a@b", "ñandú", "a/b"] {
            assert!(username(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn usernames_are_normalized_before_they_are_checked() {
        assert_eq!(username(" Daniel ").unwrap(), "daniel");
        assert_eq!(username("A.B_C").unwrap(), "a.b_c");
        assert!(username("  ab  ").is_err());
        assert!(username(&format!(" {} ", "A".repeat(33))).is_err());
    }

    #[test]
    fn display_names_are_trimmed_and_bounded() {
        assert_eq!(display_name(" Ana ").unwrap(), "Ana");
        assert!(display_name(&"x".repeat(100)).is_ok());
        for bad in ["", "   ", &"x".repeat(101)] {
            assert!(matches!(display_name(bad), Err(ApiError::Validation(_))));
        }
    }
}
