//! Worksite collaboration core (Spike 1): pure, synchronous, deterministic CRDT,
//! post-merge canonicalization, equal-peer encrypted wire envelopes, and Schema v29 lifecycle.
//!
//! Zero async networking, zero Arti, zero Dropbox HTTP: all transport I/O lives outside
//! `wobble-core`.

pub mod api;
pub mod canonicalize;
pub mod capture;
pub mod crdt;
pub mod crypto;
pub mod lifecycle;

use serde::{Deserialize, Serialize};

/// Per-Worksite sync transport mode stored in `sync_worksite_state.sync_mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum SyncMode {
    Off,
    DirectArti,
    AlwaysAvailableDropbox,
}

impl SyncMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::DirectArti => "direct_arti",
            Self::AlwaysAvailableDropbox => "always_available_dropbox",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "off" => Some(Self::Off),
            "direct_arti" => Some(Self::DirectArti),
            "always_available_dropbox" => Some(Self::AlwaysAvailableDropbox),
            _ => None,
        }
    }

    pub fn is_enabled(self) -> bool {
        !matches!(self, Self::Off)
    }
}

/// Per-Worksite sync lifecycle state stored in `sync_worksite_state.lifecycle_state`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum LifecycleState {
    Active,
    DisconnectedAfterRestore,
    NeedsRelink,
    PeerConflictHalted,
    Revoked,
}

impl LifecycleState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::DisconnectedAfterRestore => "disconnected_after_restore",
            Self::NeedsRelink => "needs_relink",
            Self::Revoked => "revoked",
            Self::PeerConflictHalted => "peer_conflict_halted",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "active" => Some(Self::Active),
            "disconnected_after_restore" => Some(Self::DisconnectedAfterRestore),
            "needs_relink" => Some(Self::NeedsRelink),
            "revoked" => Some(Self::Revoked),
            "peer_conflict_halted" => Some(Self::PeerConflictHalted),
            _ => None,
        }
    }
}
