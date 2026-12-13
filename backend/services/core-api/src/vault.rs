//! Personal contact details at rest: AES-256-GCM, with a keyed hash to find the same value again.
//! Losing the key (APP_ENCRYPTION_KEY) loses the contact details, so back it up apart from the database.

use hmac::{Hmac, Mac};
use rand::RngCore;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};
use sha2::{Digest, Sha256};
use uuid::Uuid;

#[derive(Clone)]
pub struct Vault {
    key: [u8; 32],
}

impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Vault")
    }
}

impl Vault {
    /// `secret` must be at least 32 characters of random text.
    pub fn new(secret: &str) -> Option<Self> {
        (secret.len() >= 32).then(|| Self {
            key: Sha256::digest(secret.as_bytes()).into(),
        })
    }

    fn derive(&self, purpose: &str) -> [u8; 32] {
        let mut m = <Hmac<Sha256> as Mac>::new_from_slice(&self.key).expect("any key length works");
        m.update(purpose.as_bytes());
        m.finalize().into_bytes().into()
    }

    fn cipher(&self) -> LessSafeKey {
        LessSafeKey::new(
            UnboundKey::new(&AES_256_GCM, &self.derive("encrypt")).expect("the key has 32 bytes"),
        )
    }

    /// Bound to `owner`, so a value copied onto another person's row does not open.
    pub fn seal(&self, owner: Uuid, text: &str) -> Vec<u8> {
        let mut nonce = [0u8; 12];
        rand::rngs::OsRng.fill_bytes(&mut nonce);
        let mut data = text.as_bytes().to_vec();
        self.cipher()
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(owner.as_bytes()),
                &mut data,
            )
            .expect("contact details are short");
        [nonce.to_vec(), data].concat()
    }

    pub fn open(&self, owner: Uuid, sealed: &[u8]) -> Option<String> {
        let (nonce, data) = sealed.split_at_checked(12)?;
        let mut data = data.to_vec();
        let text = self
            .cipher()
            .open_in_place(
                Nonce::try_assume_unique_for_key(nonce).ok()?,
                Aad::from(owner.as_bytes()),
                &mut data,
            )
            .ok()?;
        String::from_utf8(text.to_vec()).ok()
    }

    /// Different in every workspace, so hashes cannot be compared between them.
    pub fn find(&self, workspace: Uuid, text: &str) -> String {
        let mut m = <Hmac<Sha256> as Mac>::new_from_slice(&self.derive("find"))
            .expect("any key length works");
        m.update(workspace.as_bytes());
        m.update(text.as_bytes());
        hex::encode(m.finalize().into_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_only_with_the_same_key_and_owner() {
        let v = Vault::new(&"k".repeat(32)).unwrap();
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let sealed = v.seal(a, "+919876543210");
        assert!(!String::from_utf8_lossy(&sealed).contains("98765"));
        assert_ne!(sealed, v.seal(a, "+919876543210"));
        assert_eq!(v.open(a, &sealed).as_deref(), Some("+919876543210"));
        assert_eq!(v.open(b, &sealed), None);
        assert_eq!(Vault::new(&"x".repeat(32)).unwrap().open(a, &sealed), None);
        assert_eq!(v.open(a, b"short"), None);
        assert_eq!(v.find(a, "x"), v.find(a, "x"));
        assert_ne!(v.find(a, "x"), v.find(b, "x"));
        assert!(Vault::new("too short").is_none());
    }
}
