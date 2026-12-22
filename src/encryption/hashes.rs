use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use blake2::Blake2b;
use blake2::digest::Digest;
use blake2::digest::consts::U32;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use subtle::ConstantTimeEq as _;

use super::subkeys::{CsrfKey, DocIdKey, keyed_hash};
use super::{KEY_SIZE, Uuid};

/// What the host keeps of a secret it gave out. The secrets are 32 random bytes,
/// so there is nothing to guess and a slow hash would add nothing.
#[derive(Clone, Debug)]
pub struct SecretHash([u8; 32]);

impl SecretHash {
    #[must_use]
    pub fn of(secret: &[u8; KEY_SIZE]) -> Self {
        Self(hash(secret))
    }

    /// Compares in constant time, so an answer's timing says nothing about how
    /// much of a secret was right.
    #[must_use]
    pub fn matches(&self, secret: &[u8; KEY_SIZE]) -> bool {
        hash(secret).ct_eq(&self.0).into()
    }
}

impl Serialize for SecretHash {
    fn serialize<S: Serializer>(&self, out: S) -> Result<S::Ok, S::Error> {
        out.serialize_str(&URL_SAFE_NO_PAD.encode(self.0))
    }
}

impl<'de> Deserialize<'de> for SecretHash {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let raw = URL_SAFE_NO_PAD.decode(String::deserialize(from)?).map_err(de::Error::custom)?;
        raw.try_into().map(Self).map_err(|_| de::Error::custom("not a hash"))
    }
}

/// What the shell has to show to change something in a session. It follows from
/// the session's ID, so it does not have to be kept.
#[must_use]
pub fn csrf_token(key: &CsrfKey, session: Uuid) -> String {
    URL_SAFE_NO_PAD.encode(keyed_hash(&key.0, &[session.as_bytes()]))
}

/// Compares in constant time.
#[must_use]
pub fn good_csrf_token(key: &CsrfKey, session: Uuid, token: &str) -> bool {
    csrf_token(key, session).as_bytes().ct_eq(token.as_bytes()).into()
}

/// Hides a doc's ID in the index, where it can still be looked up.
#[must_use]
pub fn hash_doc_id(key: &DocIdKey, id: &str) -> [u8; 32] {
    keyed_hash(&key.0, &[id.as_bytes()])
}

/// Changes whenever a file does. A browser sends it back to ask whether its copy
/// is still good.
#[must_use]
pub fn file_tag(file: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(&hash(file)[..16])
}

fn hash(value: &[u8]) -> [u8; 32] {
    Blake2b::<U32>::digest(value).into()
}
