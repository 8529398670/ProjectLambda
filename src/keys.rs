//! The one shape of everything that proves who someone is: links, sessions and
//! keys.

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use crate::encryption::{KEY_SIZE, SecretHash, Uuid, random};

/// The scope of a link or a session. A key has the UUID of its instance there.
pub const HOST_SCOPE: &str = "host";

/// Written as `<scope>.<id>.<secret>`. The ID finds the record, and the record has
/// only a hash of the secret.
#[derive(Clone)]
pub struct Credential {
    pub scope: String,
    pub id: Uuid,
    secret: [u8; KEY_SIZE],
}

/// Keeps the secret out of every log.
impl fmt::Debug for Credential {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("[credential]")
    }
}

impl Credential {
    /// Makes one that nobody has yet.
    #[must_use]
    pub fn new(scope: &str) -> Self {
        Self { scope: scope.to_owned(), id: Uuid::random(), secret: random() }
    }

    /// The credential itself, for whoever it is given to.
    #[must_use]
    pub fn reveal(&self) -> String {
        format!("{}.{}.{}", self.scope, self.id, URL_SAFE_NO_PAD.encode(self.secret))
    }

    /// What the host keeps of it.
    #[must_use]
    pub fn hash(&self) -> SecretHash {
        SecretHash::of(&self.secret)
    }

    #[must_use]
    pub fn matches(&self, hash: &SecretHash) -> bool {
        hash.matches(&self.secret)
    }

    /// Reads a credential, which is written in one way only.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.');
        let (scope, id, secret) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some() {
            return None;
        }
        let secret = URL_SAFE_NO_PAD.decode(secret).ok()?.try_into().ok()?;
        Some(Self { scope: scope.to_owned(), id: id.parse().ok()?, secret })
    }

    /// Reads one of the host itself: a link or a session.
    #[must_use]
    pub fn parse_host(text: &str) -> Option<Self> {
        Self::parse(text).filter(|credential| credential.scope == HOST_SCOPE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials() {
        let made = Credential::new(HOST_SCOPE);
        let text = made.reveal();
        let read = Credential::parse_host(&text).unwrap();
        assert!(read.matches(&made.hash()) && read.id == made.id && read.reveal() == text);
        assert!(!Credential::new(HOST_SCOPE).matches(&made.hash()));
        assert_eq!(format!("{made:?}"), "[credential]");

        let (start, secret) = text.rsplit_once('.').unwrap();
        // The last character of 43 has two bits that mean nothing.
        let twin = |last: char| format!("{start}.{}{last}", &secret[..42]);
        let same = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
            .chars()
            .filter(|last| Credential::parse(&twin(*last)).is_some());
        assert_eq!(same.count(), 16);
        for bad in [
            "",
            "host",
            &format!("{text}."),
            &format!("{text}\n"),
            &format!("{text}="),
            &text[..text.len() - 1],
            &text.replacen('-', "", 1),
        ] {
            assert!(Credential::parse(bad).is_none(), "took {bad:?}");
        }
        assert!(Credential::parse_host(&text.replacen("host", "other", 1)).is_none());
    }
}
