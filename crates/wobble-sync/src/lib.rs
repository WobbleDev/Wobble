//! Transport I/O for Wobble. Only the embedding host owns the open database.
#![forbid(unsafe_code)]
pub mod arti;
pub mod coordinator;
pub mod dropbox;
pub mod oauth;

use async_trait::async_trait;
pub use coordinator::SyncCoordinator;
pub use dropbox::DropboxApiTransport;
use std::{
    collections::BTreeSet,
    future::Future,
    pin::Pin,
    time::{SystemTime, UNIX_EPOCH},
};
use wobble_core::{
    db::Db,
    sync::capture::{FolderRotation, SyncedWorksite},
};

/// No request bodies, bearer tokens, paths or peer identities in diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Core(&'static str),
    Network,
    Protocol,
    TooLarge,
    UnverifiedEmail,
    EmailMismatch,
    RevokedDuringInvite,
    Expired,
    AccessDenied,
    NotMember,
    FolderOwner,
    NotFound,
    AlreadyExists,
    Reset,
    RateLimited,
    OAuth,
    Timeout,
    Inactive,
    MissingAccount,
}
pub type Result<T> = std::result::Result<T, Error>;
impl From<wobble_core::Error> for Error {
    fn from(e: wobble_core::Error) -> Self {
        Self::Core(e.code().unwrap_or("sync_storage"))
    }
}
impl From<reqwest::Error> for Error {
    fn from(_: reqwest::Error) -> Self {
        Self::Network
    }
}

/// Synchronous closures cannot carry a connection, statement or mutex guard across an await.
pub trait Host: Clone + Send + Sync + 'static {
    fn retrying(&self, _ws: &str, _retry: bool) {}
    /// Reports whether a Direct Sync peer was reachable during reconciliation.
    fn peer_reachable(&self, _ws: &str, _peer: &str, _reachable: bool) {}
    fn sync_updated(&self, _ws: &str) {}
    /// How long one batch of held changes keeps the database before others get a turn.
    fn held_batch(&self) -> std::time::Duration {
        std::time::Duration::from_millis(100)
    }
    fn delivery_updated(&self, ws: &str) {
        self.sync_updated(ws)
    }
    fn with_db<T>(&self, work: impl FnOnce(&Db) -> wobble_core::Result<T>) -> Result<T>;
}
pub type Listener = Pin<Box<dyn Future<Output = Result<()>> + Send>>;
pub struct Page {
    pub envelopes: Vec<Vec<u8>>,
    pub cursor: Option<String>,
    pub more: bool,
    /// The files in it, also those not read.
    pub listed: BTreeSet<[u8; 32]>,
    pub deleted: Vec<[u8; 32]>,
}

#[async_trait]
pub trait SyncTransport: Send + Sync {
    async fn publish(&self, site: &SyncedWorksite, bytes: &[u8]) -> Result<()>;
    async fn fetch_unseen(&self, site: &SyncedWorksite) -> Result<Page>;
    async fn subscribe(&self, site: &SyncedWorksite) -> Result<Listener>;
    async fn fetch_rotations_since(&self, site: &SyncedWorksite) -> Result<Vec<Vec<u8>>>;
    async fn delete_pruned_deltas(&self, site: &SyncedWorksite, ids: &[[u8; 32]]) -> Result<()>;
    /// Dropbox publication can span two namespaces. Direct peers need only the rotation.
    async fn publish_rotation(
        &self,
        site: &SyncedWorksite,
        plan: &FolderRotation,
        _snapshot: &[u8],
    ) -> Result<()> {
        self.publish(site, &plan.bytes).await
    }
    async fn prepare_merge(
        &self,
        _accounts: &[String],
    ) -> Result<Option<wobble_core::sync::capture::MergeFolder>> {
        Ok(None)
    }
    async fn flush_approvals(&self, _site: &SyncedWorksite) -> Result<()> {
        Ok(())
    }
    async fn maintain(&self, _site: &SyncedWorksite) -> Result<()> {
        Ok(())
    }
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
