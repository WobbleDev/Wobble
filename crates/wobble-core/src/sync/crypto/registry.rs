use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

use super::keys::{validate_device_name, validate_peer_keys};

/// Equal peer record inside `MemberRegistry` (no Admin/Member role split).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerRecord {
    pub device_id: String,
    pub device_name: String,
    pub ed25519_public_key: [u8; 32],
    pub x25519_public_key: [u8; 32],
    pub dropbox_account_id: Option<String>,
    pub arti_onion_address: Option<String>,
    pub arti_client_auth_public_key: Option<[u8; 32]>,
}

/// Equal-peer membership registry for one Worksite epoch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberRegistry {
    pub active_peers: BTreeMap<String, PeerRecord>,
    pub revoked_device_ids: BTreeSet<String>,
    pub cutoffs: BTreeMap<String, Vec<u8>>,
    #[serde(default)]
    pub revoked_peer_names: BTreeMap<String, String>,
}

impl MemberRegistry {
    pub fn with_peer(peer: PeerRecord) -> Self {
        let mut active_peers = BTreeMap::new();
        active_peers.insert(peer.device_id.clone(), peer);
        Self {
            active_peers,
            revoked_device_ids: BTreeSet::new(),
            cutoffs: BTreeMap::new(),
            revoked_peer_names: BTreeMap::new(),
        }
    }

    pub fn active_peer(&self, device_id: &str) -> Option<&PeerRecord> {
        if self.revoked_device_ids.contains(device_id) {
            return None;
        }
        self.active_peers.get(device_id)
    }

    /// Adds a new device. An id already active or revoked is refused, never overwritten.
    pub fn add_peer(&mut self, peer: PeerRecord) -> Result<()> {
        if self.revoked_device_ids.contains(&peer.device_id) {
            return Err(Error::coded(
                "sync_peer_revoked",
                "A revoked device cannot be re-added with the same device id.",
            ));
        }
        if self.active_peers.contains_key(&peer.device_id) {
            return Err(Error::coded(
                "sync_peer_exists",
                "A device with this id is already a member.",
            ));
        }
        validate_device_id(&peer.device_id)?;
        if !peer.device_name.is_empty() {
            validate_device_name(&peer.device_name)?;
        }
        validate_peer_keys(&peer.ed25519_public_key, &peer.x25519_public_key)?;
        self.active_peers.insert(peer.device_id.clone(), peer);
        Ok(())
    }

    /// The invariants every stored or received registry satisfies.
    pub fn validate(&self) -> Result<()> {
        for (id, peer) in &self.active_peers {
            if id != &peer.device_id || self.revoked_device_ids.contains(id) {
                return Err(Error::coded(
                    "sync_invalid_registry",
                    "Member registry entries are inconsistent.",
                ));
            }
            validate_device_id(id)?;
            if !peer.device_name.is_empty() {
                validate_device_name(&peer.device_name)?;
            }
            validate_peer_keys(&peer.ed25519_public_key, &peer.x25519_public_key)?;
        }
        for name in self.revoked_peer_names.values() {
            if !name.is_empty() {
                validate_device_name(name)?;
            }
        }
        Ok(())
    }

    /// `next` may follow `self` only by adding devices and revoking exactly `revoked`:
    /// revocations are permanent, nobody is dropped silently and keys never change.
    pub fn validate_successor(&self, next: &Self, revoked: &[String]) -> Result<()> {
        next.validate()?;
        let mut expected = self.revoked_device_ids.clone();
        expected.extend(revoked.iter().cloned());
        let kept = self.active_peers.iter().all(|(id, peer)| {
            expected.contains(id)
                || next.active_peers.get(id).is_some_and(|kept| {
                    kept.ed25519_public_key == peer.ed25519_public_key
                        && kept.x25519_public_key == peer.x25519_public_key
                })
        });
        // By value, as the merge check does: Loro versions write the same cutoff's entries in
        // different orders. Nothing re-encodes a kept cutoff today; it is copied.
        let preserved = self.cutoffs.iter().all(|(id, vv)| {
            next.cutoffs.get(id).is_some_and(|kept| {
                loro::VersionVector::decode(kept).ok() == loro::VersionVector::decode(vv).ok()
            })
        });
        if next.revoked_device_ids != expected
            || !kept
            || !preserved
            || next
                .cutoffs
                .iter()
                .any(|(id, vv)| !expected.contains(id) || loro::VersionVector::decode(vv).is_err())
        {
            return Err(Error::coded(
                "sync_invalid_registry",
                "Member registry change is not allowed.",
            ));
        }
        Ok(())
    }

    pub fn revoke_peer(&mut self, device_id: &str) {
        if let Some(peer) = self.active_peers.remove(device_id) {
            if !peer.device_name.is_empty() {
                self.revoked_peer_names
                    .insert(device_id.to_owned(), peer.device_name);
            }
        }
        self.revoked_device_ids.insert(device_id.to_owned());
    }

    /// Human-readable name for a peer that is no longer active, falling back to its id.
    pub fn revoked_name(&self, device_id: &str) -> String {
        self.revoked_peer_names
            .get(device_id)
            .filter(|name| !name.is_empty())
            .cloned()
            .unwrap_or_else(|| device_id.to_owned())
    }
}

pub(super) fn validate_device_id(device_id: &str) -> Result<()> {
    if device_id.is_empty()
        || device_id.len() > 128
        || device_id.trim() != device_id
        || device_id == "new"
        || device_id.chars().any(char::is_control)
    {
        return Err(Error::coded("sync_invalid_device_id", "Invalid device id."));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A version vector as Loro stores it: entry count, then (peer, counter zigzag) pairs.
    fn cutoff(entries: &[(u8, u8)]) -> Vec<u8> {
        let mut bytes = vec![entries.len() as u8];
        for (peer, counter) in entries {
            bytes.extend([*peer, counter * 2]);
        }
        bytes
    }

    #[test]
    fn a_kept_cutoff_may_list_its_entries_in_another_order() {
        let with = |bytes: Vec<u8>| {
            let mut registry = MemberRegistry::default();
            registry.revoked_device_ids.insert("gone".into());
            registry.cutoffs.insert("gone".into(), bytes);
            registry
        };
        let stored = with(cutoff(&[(2, 5), (1, 3)]));
        let reordered = with(cutoff(&[(1, 3), (2, 5)]));
        assert!(stored.validate_successor(&reordered, &[]).is_ok());
        for (case, entries) in [
            ("a higher count", &[(1, 3), (2, 6)][..]),
            ("a lower count", &[(1, 2), (2, 5)]),
            ("a missing peer", &[(1, 3)]),
            ("an extra peer", &[(1, 3), (2, 5), (3, 1)]),
            ("another peer", &[(1, 3), (3, 5)]),
        ] {
            let changed = with(cutoff(entries));
            assert!(stored.validate_successor(&changed, &[]).is_err(), "{case}");
        }
        let unreadable = with(vec![9]);
        assert!(stored.validate_successor(&unreadable, &[]).is_err());
        assert!(unreadable.validate_successor(&unreadable, &[]).is_err());
        let mut dropped = stored.clone();
        dropped.cutoffs.clear();
        assert!(stored.validate_successor(&dropped, &[]).is_err());
    }

    /// Pins what the comparison by value lets through that a byte comparison did not.
    #[test]
    fn trailing_bytes_do_not_change_a_cutoff() {
        let stored = cutoff(&[(1, 3)]);
        let mut padded = stored.clone();
        padded.push(0);
        assert_eq!(
            loro::VersionVector::decode(&stored).unwrap(),
            loro::VersionVector::decode(&padded).unwrap()
        );
    }
}
