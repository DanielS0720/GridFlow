//! Validation of the fields that several routes accept in the same shape.

use gridflow_store::normalize_username;

use crate::error::ApiError;

const MIN_USERNAME_CHARS: usize = 3;
pub(crate) const MAX_USERNAME_CHARS: usize = 32;
const MAX_DISPLAY_NAME_CHARS: usize = 100;
const MAX_NAME_CHARS: usize = 200;
const MAX_SKU_CHARS: usize = 64;
const MAX_UNIT_CHARS: usize = 16;
const MAX_TAX_ID_CHARS: usize = 20;
const MAX_MEMO_CHARS: usize = 500;
const MAX_SERIAL_CHARS: usize = 64;

/// Fails if `value` has a control character, such as NUL, a newline or a tab. PostgreSQL text
/// cannot hold NUL while SQLite can, so refusing them keeps both engines alike.
fn no_control_characters(field: &str, value: &str) -> Result<(), ApiError> {
    if value.chars().any(char::is_control) {
        Err(ApiError::Validation(format!(
            "{field} must not contain control characters"
        )))
    } else {
        Ok(())
    }
}

/// `value` without surrounding whitespace, if it is 1 to `max_chars` characters long and has no
/// control characters.
pub(crate) fn trimmed(field: &str, value: &str, max_chars: usize) -> Result<String, ApiError> {
    let value = value.trim();
    let length = value.chars().count();
    if !(1..=max_chars).contains(&length) {
        return Err(ApiError::Validation(format!(
            "{field} must be between 1 and {max_chars} characters"
        )));
    }
    no_control_characters(field, value)?;
    Ok(value.to_owned())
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

/// The name of a business, category, contact, money account or product: 1 to 200 characters
/// after trimming.
pub(crate) fn name(raw: &str) -> Result<String, ApiError> {
    trimmed("name", raw, MAX_NAME_CHARS)
}

/// The business name: 1 to 200 characters after trimming.
pub(crate) fn business_name(raw: &str) -> Result<String, ApiError> {
    trimmed("business_name", raw, MAX_NAME_CHARS)
}

/// A product SKU: 1 to 64 characters after trimming.
pub(crate) fn sku(raw: &str) -> Result<String, ApiError> {
    trimmed("sku", raw, MAX_SKU_CHARS)
}

/// A unit of measure: 1 to 16 characters after trimming.
pub(crate) fn unit(raw: &str) -> Result<String, ApiError> {
    trimmed("unit", raw, MAX_UNIT_CHARS)
}

/// An operation memo: at most 500 characters after trimming, without control characters. Left
/// out means an empty memo.
pub(crate) fn memo(raw: Option<&str>) -> Result<String, ApiError> {
    optional_text("memo", raw)
}

/// The notes of a recipe, under the same rules as a [`memo`].
pub(crate) fn notes(raw: Option<&str>) -> Result<String, ApiError> {
    optional_text("notes", raw)
}

fn optional_text(field: &str, raw: Option<&str>) -> Result<String, ApiError> {
    let value = raw.unwrap_or_default().trim();
    if value.chars().count() > MAX_MEMO_CHARS {
        return Err(ApiError::Validation(format!(
            "{field} must be at most {MAX_MEMO_CHARS} characters"
        )));
    }
    no_control_characters(field, value)?;
    Ok(value.to_owned())
}

/// The description of an expense line: 1 to 200 characters after trimming.
pub(crate) fn line_description(raw: &str) -> Result<String, ApiError> {
    trimmed("description", raw, MAX_NAME_CHARS)
}

/// A serial number: 1 to 64 characters after trimming.
pub(crate) fn serial(raw: &str) -> Result<String, ApiError> {
    trimmed("serial", raw, MAX_SERIAL_CHARS)
}

/// A tax id of at most 20 characters after trimming, without control characters. Blank means
/// there is none.
pub(crate) fn tax_id(raw: &str) -> Result<Option<String>, ApiError> {
    let value = raw.trim();
    if value.chars().count() > MAX_TAX_ID_CHARS {
        return Err(ApiError::Validation(format!(
            "tax_id must be at most {MAX_TAX_ID_CHARS} characters"
        )));
    }
    no_control_characters("tax_id", value)?;
    Ok((!value.is_empty()).then(|| value.to_owned()))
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
    fn names_skus_and_units_are_trimmed_and_bounded() {
        assert_eq!(name(" Ventas ").unwrap(), "Ventas");
        assert!(name(&"x".repeat(200)).is_ok());
        assert_eq!(sku(" A-1 ").unwrap(), "A-1");
        assert!(sku(&"x".repeat(64)).is_ok());
        assert_eq!(unit(" pza ").unwrap(), "pza");
        assert!(unit(&"x".repeat(16)).is_ok());
        for (bad, max) in [(name as fn(&str) -> _, 200), (sku, 64), (unit, 16)] {
            for value in ["", "   ", &"x".repeat(max + 1)] {
                assert!(matches!(bad(value), Err(ApiError::Validation(_))));
            }
        }
        assert!(business_name(&"x".repeat(201)).is_err());
        assert!(business_name("  ").is_err());
    }

    #[test]
    fn tax_ids_may_be_blank_and_are_bounded() {
        assert_eq!(
            tax_id(" XAXX010101000 ").unwrap().as_deref(),
            Some("XAXX010101000")
        );
        assert_eq!(tax_id("").unwrap(), None);
        assert_eq!(tax_id("   ").unwrap(), None);
        assert!(tax_id(&"x".repeat(20)).is_ok());
        assert!(matches!(
            tax_id(&"x".repeat(21)),
            Err(ApiError::Validation(_))
        ));
    }

    #[test]
    fn text_with_control_characters_is_refused() {
        for bad in ["a\0b", "\0", "a\nb", "a\tb", "a\u{7f}b", "a\u{85}b"] {
            assert!(matches!(name(bad), Err(ApiError::Validation(_))), "{bad:?}");
            assert!(sku(bad).is_err(), "{bad:?}");
            assert!(unit(bad).is_err(), "{bad:?}");
            assert!(display_name(bad).is_err(), "{bad:?}");
            assert!(business_name(bad).is_err(), "{bad:?}");
            assert!(tax_id(bad).is_err(), "{bad:?}");
        }
        assert_eq!(
            name("  tab ok\t").unwrap(),
            "tab ok",
            "surrounding whitespace is trimmed"
        );
        assert_eq!(name("Papelería y oficina").unwrap(), "Papelería y oficina");
        assert_eq!(name("Café 東京 \u{1F600}").unwrap(), "Café 東京 \u{1F600}");
    }

    #[test]
    fn memos_may_be_empty_and_are_bounded() {
        assert_eq!(memo(None).unwrap(), "");
        assert_eq!(memo(Some("  ")).unwrap(), "");
        assert_eq!(memo(Some(" Factura 12 ")).unwrap(), "Factura 12");
        assert!(memo(Some(&"x".repeat(500))).is_ok());
        assert!(matches!(
            memo(Some(&"x".repeat(501))),
            Err(ApiError::Validation(_))
        ));
        assert!(memo(Some("a\nb")).is_err());
    }

    #[test]
    fn serials_are_trimmed_and_bounded() {
        assert_eq!(serial(" SN-1 ").unwrap(), "SN-1");
        assert!(serial(&"x".repeat(64)).is_ok());
        for bad in ["", "  ", &"x".repeat(65), "a\0b"] {
            assert!(
                matches!(serial(bad), Err(ApiError::Validation(_))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn line_descriptions_are_trimmed_and_bounded() {
        assert_eq!(
            line_description(" Renta de enero ").unwrap(),
            "Renta de enero"
        );
        assert!(line_description(&"x".repeat(200)).is_ok());
        for bad in ["", "   ", &"x".repeat(201), "a\nb", "a\0b"] {
            assert!(
                matches!(line_description(bad), Err(ApiError::Validation(_))),
                "{bad:?}"
            );
        }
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
