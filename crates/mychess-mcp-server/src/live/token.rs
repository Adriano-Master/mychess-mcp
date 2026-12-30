//! The token of one live session (spec M10-2 section 4.2, D5162).
//!
//! The token exists only in memory, for as long as the live mode is on: it is
//! never saved in the preferences and never logged. `Debug` and `Display`
//! hide it, the memory is wiped on drop, and the comparison takes the same
//! time whichever byte differs, as the API key of the assistant does
//! (`mychess_llm::ApiKey`, D4920).

use std::fmt;

use ring::rand::{SecureRandom, SystemRandom};
use subtle::ConstantTimeEq;
use zeroize::{Zeroize, Zeroizing};

/// How many random bytes a token has (spec 4.2).
const TOKEN_BYTES: usize = 32;

/// The alphabet of base64url without padding (RFC 4648 section 5).
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Base64url without padding, the spelling of the token (RFC 4648 section 5).
///
/// `mychess-online` has the same function for PKCE; this crate cannot depend
/// on it (`ALLOWED_DEPS`), and the function is eight lines.
fn base64url(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk.first().copied().unwrap_or(0),
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        let sextets = [(n >> 18) & 63, (n >> 12) & 63, (n >> 6) & 63, n & 63];
        // 1 byte -> 2 characters, 2 bytes -> 3, 3 bytes -> 4.
        for &s in sextets.iter().take(chunk.len() + 1) {
            if let Some(&c) = usize::try_from(s).ok().and_then(|i| ALPHABET.get(i)) {
                out.push(char::from(c));
            }
        }
    }
    out
}

/// The system random source failed, so no token could be made.
#[derive(Debug, thiserror::Error)]
#[error("the system random source failed")]
pub struct RandomFailed;

/// The bearer token of one live session.
///
/// Never put it in a log line, an error message or a snapshot: `Debug` and
/// `Display` write `***` on purpose.
#[derive(Clone)]
pub struct LiveToken(Zeroizing<String>);

impl LiveToken {
    /// A fresh token: 32 random bytes in base64url (43 characters).
    ///
    /// # Errors
    ///
    /// [`RandomFailed`] when the system random source does not answer.
    pub fn generate() -> Result<LiveToken, RandomFailed> {
        let mut bytes = [0_u8; TOKEN_BYTES];
        SystemRandom::new().fill(&mut bytes).map_err(|_| {
            // The value is still all zeros; nothing to wipe.
            RandomFailed
        })?;
        let text = base64url(&bytes);
        bytes.zeroize();
        Ok(LiveToken(Zeroizing::new(text)))
    }

    /// Wraps a token that already exists (the presentation file, a test).
    #[must_use]
    pub fn from_text(text: impl Into<String>) -> LiveToken {
        LiveToken(Zeroizing::new(text.into()))
    }

    /// The token itself. Only for the `Authorization` header of a client and
    /// for the presentation file; never for a log line.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Whether `candidate` is this token, compared in constant time.
    ///
    /// The length of a token is not a secret (every one of them is 43
    /// characters), so a candidate of another length is refused at once; the
    /// comparison of equal lengths is the one that must not say which byte
    /// differed.
    #[must_use]
    pub fn matches(&self, candidate: &str) -> bool {
        let ours = self.0.as_bytes();
        let candidate = candidate.as_bytes();
        ours.len() == candidate.len() && bool::from(ours.ct_eq(candidate))
    }

    /// Whether the token is empty (which no generated token ever is).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for LiveToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LiveToken(***)")
    }
}

impl fmt::Display for LiveToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64url_matches_rfc_4648_vectors() {
        for (input, want) in [
            ("", ""),
            ("f", "Zg"),
            ("fo", "Zm8"),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg"),
            ("fooba", "Zm9vYmE"),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64url(input.as_bytes()), want);
        }
        // The two characters that tell base64url from base64.
        assert_eq!(base64url(&[0xfb, 0xff, 0xfe]), "-__-");
    }

    #[test]
    fn a_generated_token_is_43_characters_of_base64url() {
        let token = LiveToken::generate().expect("token");
        assert_eq!(token.expose().len(), 43);
        assert!(
            token
                .expose()
                .bytes()
                .all(|b| ALPHABET.contains(&b) && b != b'=')
        );
        assert!(!token.is_empty());
    }

    #[test]
    fn two_tokens_differ() {
        let one = LiveToken::generate().expect("token");
        let other = LiveToken::generate().expect("token");
        assert_ne!(one.expose(), other.expose());
    }

    #[test]
    fn debug_and_display_hide_the_value() {
        let token = LiveToken::from_text("s3cret-value");
        assert_eq!(format!("{token:?}"), "LiveToken(***)");
        assert_eq!(format!("{token}"), "***");
        assert!(!format!("{token:?} {token}").contains("s3cret"));
    }

    #[test]
    fn matches_only_the_exact_token() {
        let token = LiveToken::from_text("abc");
        assert!(token.matches("abc"));
        for candidate in ["", "ab", "abcd", "abd", "ABC", " abc"] {
            assert!(!token.matches(candidate), "{candidate:?}");
        }
    }
}
