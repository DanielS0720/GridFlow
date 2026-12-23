//! The code a new server asks for before it creates its business, so that a stranger who finds
//! the server first cannot become its owner. Only who reads the server's log knows it.

use std::fmt;
use std::hint::black_box;

use gridflow_store::{Store, StoreError};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::dto::REDACTED;

/// Crockford's base 32: no I, L, O or U, which are easy to misread.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// The characters of a generated code (60 random bits), and the fewest of a chosen one.
const CODE_CHARS: usize = 12;
/// The most characters of a chosen code.
const MAX_CODE_CHARS: usize = 64;
/// The fewest different characters of a chosen code. It refuses `XXXX-XXXX-XXXX` and the like; a
/// random code has fewer about once in 2 million times.
const MIN_DIFFERENT_CHARS: usize = 5;
/// How many characters go between two dashes when a code is shown.
const GROUP: usize = 4;

/// The code as it is compared: capitals, without spaces or dashes, and with the letters that
/// Crockford's alphabet leaves out read as the digits they look like.
fn normalize(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && !is_dash(*c))
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        })
        .collect()
}

/// The hyphen, and the dashes that word processors and chats put in its place.
fn is_dash(c: char) -> bool {
    matches!(c, '-' | '\u{2010}'..='\u{2015}' | '\u{2212}')
}

/// A setup code. `Debug` hides it; only [`SetupCode::reveal`] shows it.
#[derive(Clone, PartialEq, Eq)]
pub struct SetupCode(String);

impl SetupCode {
    /// Makes a new code from the operating system's CSPRNG.
    ///
    /// # Panics
    ///
    /// If the operating system cannot provide random bytes, like
    /// [`new_token`](crate::auth::token::new_token): the code would be predictable.
    pub fn generate() -> SetupCode {
        let mut bytes = [0u8; CODE_CHARS];
        getrandom::fill(&mut bytes).expect("the operating system cannot provide random bytes");
        // 256 is a multiple of 32, so every character is equally likely.
        let code = bytes
            .iter()
            .map(|byte| char::from(ALPHABET[usize::from(byte % 32)]))
            .collect();
        SetupCode(code)
    }

    /// Reads a code chosen by the administrator, written in any case, with or without spaces and
    /// dashes. `None` when it is too easy to guess or could not be a code: fewer than 12 or more
    /// than 64 characters, one outside Crockford's base 32, or fewer than 5 different ones.
    pub fn parse(text: &str) -> Option<SetupCode> {
        let code = normalize(text);
        let known = |c: char| u8::try_from(c).is_ok_and(|byte| ALPHABET.contains(&byte));
        if !code.chars().all(known) || !(CODE_CHARS..=MAX_CODE_CHARS).contains(&code.len()) {
            return None;
        }
        let different = ALPHABET
            .iter()
            .filter(|byte| code.as_bytes().contains(byte))
            .count();
        (different >= MIN_DIFFERENT_CHARS).then_some(SetupCode(code))
    }

    /// The code as a person reads it: `XXXX-XXXX-XXXX`. For the server's log and nothing else.
    pub fn reveal(&self) -> String {
        let mut shown = String::new();
        for (index, c) in self.0.chars().enumerate() {
            if index > 0 && index % GROUP == 0 {
                shown.push('-');
            }
            shown.push(c);
        }
        shown
    }
}

impl fmt::Debug for SetupCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED)
    }
}

/// `GRIDFLOW_SETUP_CODE` holds something that [`SetupCode::parse`] refuses. The message does not
/// repeat it, as it is a secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error(
    "GRIDFLOW_SETUP_CODE is too easy to guess or not a valid code: use 12 to 64 digits and \
     letters (no U), at least 5 of them different, or leave it empty and the server makes one"
)]
pub struct InvalidSetupCode;

/// What the first-run setup asks for, besides the business and its owner.
#[derive(Clone, PartialEq, Eq)]
pub enum SetupGate {
    /// Nothing: the API embedded in the desktop app, which only that computer reaches.
    Open,
    /// The setup code with this SHA-256.
    Code([u8; 32]),
}

impl SetupGate {
    /// A gate that opens with `code`, of which it keeps only the hash.
    pub fn new(code: &SetupCode) -> SetupGate {
        SetupGate::Code(Sha256::digest(code.0.as_bytes()).into())
    }

    /// Whether `typed` opens the gate, compared in constant time.
    pub fn accepts(&self, typed: &str) -> bool {
        match self {
            SetupGate::Open => true,
            SetupGate::Code(expected) => {
                let hash: [u8; 32] = Sha256::digest(normalize(typed).as_bytes()).into();
                let differing = expected
                    .iter()
                    .zip(hash)
                    .fold(0u8, |differing, (a, b)| black_box(differing | (a ^ b)));
                differing == 0
            }
        }
    }
}

/// Hides the hash too: a code is short enough to be searched for from it.
impl fmt::Debug for SetupGate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SetupGate::Open => f.write_str("Open"),
            SetupGate::Code(_) => write!(f, "Code({REDACTED})"),
        }
    }
}

/// Why [`server_gate`] gave no gate.
#[derive(Debug, Error)]
pub enum GateError {
    #[error("cannot read the database: {0}")]
    Store(#[from] StoreError),
    #[error(transparent)]
    Code(#[from] InvalidSetupCode),
}

/// The gate of a server that starts over `store`, and the code to write in its log: `chosen`, or
/// a new one. A `chosen` code that is not valid is an error only when it is needed.
///
/// Without a code to write, the business exists already. The gate then has a code that nobody
/// knows, so that a server whose database is emptied under it stays closed until it restarts.
pub async fn server_gate(
    store: &dyn Store,
    chosen: Option<Result<SetupCode, InvalidSetupCode>>,
) -> Result<(SetupGate, Option<SetupCode>), GateError> {
    if store.is_initialized().await? {
        if let Some(Err(InvalidSetupCode)) = chosen {
            tracing::warn!(
                "GRIDFLOW_SETUP_CODE is not a valid code; it is ignored, because this server has \
                 a business already"
            );
        }
        return Ok((SetupGate::new(&SetupCode::generate()), None));
    }
    let code = chosen.transpose()?.unwrap_or_else(SetupCode::generate);
    Ok((SetupGate::new(&code), Some(code)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_generated_code_is_three_groups_of_four_and_opens_its_gate() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..200 {
            let code = SetupCode::generate();
            let shown = code.reveal();
            let groups: Vec<&str> = shown.split('-').collect();
            assert_eq!(groups.len(), 3, "{shown}");
            assert!(groups.iter().all(|group| group.len() == 4), "{shown}");
            assert!(
                groups.concat().bytes().all(|byte| ALPHABET.contains(&byte)),
                "{shown}"
            );
            assert!(SetupGate::new(&code).accepts(&shown));
            assert!(seen.insert(shown));
        }
    }

    #[test]
    fn a_code_is_read_however_a_person_types_it() {
        let gate = SetupGate::new(&SetupCode::parse("7KQ0-M1XW-93TB").unwrap());
        for typed in [
            "7KQ0-M1XW-93TB",
            "7kq0m1xw93tb",
            " 7kq0 m1xw 93tb\n",
            "7KQO-MIXW-93TB",
            "7kqo-mlxw-93tb",
            "7KQ0\u{2013}M1XW\u{2014}93TB",
        ] {
            assert!(gate.accepts(typed), "{typed:?}");
        }
        for typed in ["", "7KQ0-M1XW-93T", "7KQ0-M1XW-93TBB", "8KQ0-M1XW-93TB"] {
            assert!(!gate.accepts(typed), "{typed:?}");
        }
        assert!(SetupGate::Open.accepts(""));
    }

    #[test]
    fn a_chosen_code_that_is_weak_or_malformed_is_refused() {
        for weak in [
            "",
            "7KQ0-M1XW-93T",
            "7KQ0-M1XW-93TU",
            "7KQ0-M1XW-93T!",
            "7KQ0-M1XW-93TÑ",
            "XXXX-XXXX-XXXX",
            "1234-1234-1234",
            &"7KQ0M1XW".repeat(9),
        ] {
            assert_eq!(SetupCode::parse(weak), None, "{weak:?}");
        }
        let long = SetupCode::parse("0f8e2c71b6d94a35").unwrap();
        assert_eq!(long.reveal(), "0F8E-2C71-B6D9-4A35");
    }

    #[test]
    fn debug_never_shows_the_code() {
        let code = SetupCode::parse("7KQ0-M1XW-93TB").unwrap();
        let gate = SetupGate::new(&code);
        assert_eq!(format!("{code:?}"), REDACTED);
        assert_eq!(format!("{gate:?}"), format!("Code({REDACTED})"));
        assert_eq!(format!("{:?}", SetupGate::Open), "Open");
    }
}
