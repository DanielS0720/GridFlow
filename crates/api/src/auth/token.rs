//! Session tokens: opaque random bearer secrets of which only the SHA-256 hash is stored.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};

/// The number of random bytes in a token.
const TOKEN_BYTES: usize = 32;
/// The length of a token once encoded as unpadded base64url.
const TOKEN_CHARS: usize = 43;

/// Makes a new session token: 32 bytes from the operating system's CSPRNG.
///
/// Returns the token as unpadded base64url, which is what the client keeps and sends, and the
/// SHA-256 hash of its bytes, which is the only thing the server stores. A leaked database
/// therefore holds no usable token. The token has 256 bits of entropy, so a fast hash is enough
/// and the lookup by hash is not a timing oracle.
///
/// # Panics
///
/// If the operating system cannot provide random bytes. Continuing without them would mean
/// predictable tokens, and there is nothing a request can do about it.
pub fn new_token() -> (String, [u8; 32]) {
    let mut bytes = [0u8; TOKEN_BYTES];
    getrandom::fill(&mut bytes).expect("the operating system cannot provide random bytes");
    (URL_SAFE_NO_PAD.encode(bytes), sha256(&bytes))
}

/// The hash under which the session of `token` is stored, or `None` if `token` is not exactly the
/// unpadded base64url of 32 bytes that [`new_token`] produces.
///
/// Every token has one spelling: padding, other alphabets and non-canonical trailing bits are
/// all rejected.
pub fn hash_token(token: &str) -> Option<[u8; 32]> {
    if token.len() != TOKEN_CHARS {
        return None;
    }
    let bytes = URL_SAFE_NO_PAD.decode(token).ok()?;
    let bytes: [u8; TOKEN_BYTES] = bytes.try_into().ok()?;
    Some(sha256(&bytes))
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_43_url_safe_characters() {
        let (token, _) = new_token();
        assert_eq!(token.len(), TOKEN_CHARS);
        assert!(
            token
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
            "{token}"
        );
    }

    #[test]
    fn the_returned_hash_is_the_hash_of_the_token() {
        let (token, hash) = new_token();
        assert_eq!(hash_token(&token), Some(hash));
    }

    #[test]
    fn the_hash_is_the_sha256_of_the_decoded_bytes() {
        let bytes = [7u8; TOKEN_BYTES];
        let token = URL_SAFE_NO_PAD.encode(bytes);
        let expected = Sha256::digest(bytes);
        assert_eq!(hash_token(&token).unwrap().as_slice(), expected.as_slice());
        assert_ne!(hash_token(&token).unwrap(), bytes);
    }

    #[test]
    fn tokens_do_not_repeat() {
        let tokens: std::collections::HashSet<String> = (0..1000).map(|_| new_token().0).collect();
        assert_eq!(tokens.len(), 1000);
    }

    #[test]
    fn only_the_canonical_spelling_of_32_bytes_is_accepted() {
        let (token, _) = new_token();
        let rejected = [
            String::new(),
            "garbage".to_owned(),
            token[..42].to_owned(),
            format!("{token}A"),
            format!("{token}="),
            format!(" {token}"),
            format!("{token} "),
            token.replace(&token[..1], "+"),
            "A".repeat(44),
            "é".repeat(22),
            "a".repeat(10_000),
        ];
        for candidate in rejected {
            assert_eq!(hash_token(&candidate), None, "{candidate:?}");
        }
        assert!(hash_token(&"A".repeat(43)).is_some());
        assert_eq!(hash_token(&"B".repeat(43)), None, "non-zero trailing bits");
    }

    #[test]
    fn the_standard_alphabet_is_rejected() {
        let token = URL_SAFE_NO_PAD.encode([0xfb; TOKEN_BYTES]);
        assert!(token.contains('-') || token.contains('_'), "{token}");
        let standard = token.replace('-', "+").replace('_', "/");
        assert!(hash_token(&token).is_some());
        assert_eq!(hash_token(&standard), None);
    }
}
