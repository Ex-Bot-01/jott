//! Where endpoint tokens are kept: the operating system's credential store, never a file Jott writes.
//!
//! Callers depend on [`SecretStore`] so tests and the browser harness can use memory instead of the real store.

use std::collections::HashMap;
use std::sync::Mutex;

/// Which token.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    Chat,
    Rerank,
    Embed,
    /// One token for every endpoint, used instead of the three above when the person chose that in Settings.
    Shared,
}

impl Slot {
    /// The account name under the `Jott` service. In Windows Credential Manager it shows as `chat-endpoint.Jott`.
    pub fn account(self) -> &'static str {
        match self {
            Slot::Chat => "chat-endpoint",
            Slot::Rerank => "rerank-endpoint",
            Slot::Embed => "embed-endpoint",
            Slot::Shared => "shared-endpoint",
        }
    }

    /// The window's name for a slot: `chat`, `rerank`, `embed` or `shared`.
    pub fn from_label(label: &str) -> Option<Slot> {
        match label {
            "chat" => Some(Slot::Chat),
            "rerank" => Some(Slot::Rerank),
            "embed" => Some(Slot::Embed),
            "shared" => Some(Slot::Shared),
            _ => None,
        }
    }
}

pub const SERVICE: &str = "Jott";

/// The store's failures carry its own words. They never carry the token.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the credential store refused: {0}")]
pub struct SecretError(pub String);

pub trait SecretStore: Send + Sync {
    fn get(&self, slot: Slot) -> Result<Option<String>, SecretError>;
    fn set(&self, slot: Slot, token: &str) -> Result<(), SecretError>;
    /// Removing a token that is not there is not an error.
    fn remove(&self, slot: Slot) -> Result<(), SecretError>;
}

/// Windows Credential Manager, the macOS Keychain, or the Linux kernel keyring.
pub struct SystemSecrets;

impl SystemSecrets {
    fn entry(slot: Slot) -> Result<keyring::Entry, SecretError> {
        keyring::Entry::new(SERVICE, slot.account()).map_err(|e| SecretError(e.to_string()))
    }
}

impl SecretStore for SystemSecrets {
    fn get(&self, slot: Slot) -> Result<Option<String>, SecretError> {
        match Self::entry(slot)?.get_password() {
            Ok(token) => Ok(Some(token)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(SecretError(e.to_string())),
        }
    }

    fn set(&self, slot: Slot, token: &str) -> Result<(), SecretError> {
        Self::entry(slot)?.set_password(token).map_err(|e| SecretError(e.to_string()))
    }

    fn remove(&self, slot: Slot) -> Result<(), SecretError> {
        match Self::entry(slot)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(SecretError(e.to_string())),
        }
    }
}

/// Tokens in memory, gone when the process ends.
#[derive(Default)]
pub struct MemorySecrets(Mutex<HashMap<Slot, String>>);

impl SecretStore for MemorySecrets {
    fn get(&self, slot: Slot) -> Result<Option<String>, SecretError> {
        Ok(crate::sync::guarded(&self.0).get(&slot).cloned())
    }
    fn set(&self, slot: Slot, token: &str) -> Result<(), SecretError> {
        crate::sync::guarded(&self.0).insert(slot, token.to_string());
        Ok(())
    }
    fn remove(&self, slot: Slot) -> Result<(), SecretError> {
        crate::sync::guarded(&self.0).remove(&slot);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_keeps_each_slot_apart_and_removing_twice_is_fine() {
        let s = MemorySecrets::default();
        s.set(Slot::Chat, "a").unwrap();
        s.set(Slot::Rerank, "b").unwrap();
        assert_eq!(s.get(Slot::Chat).unwrap().as_deref(), Some("a"));
        s.remove(Slot::Chat).unwrap();
        s.remove(Slot::Chat).unwrap();
        assert_eq!(s.get(Slot::Chat).unwrap(), None);
        assert_eq!(s.get(Slot::Rerank).unwrap().as_deref(), Some("b"));
    }

    #[test]
    fn the_window_names_slots_by_role() {
        assert_eq!(Slot::from_label("chat"), Some(Slot::Chat));
        assert_eq!(Slot::from_label("rerank"), Some(Slot::Rerank));
        assert_eq!(Slot::from_label("Chat"), None);
    }
}
