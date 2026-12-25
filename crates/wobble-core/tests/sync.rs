//! Sync CRDT, lifecycle, rotation, convergence, and transport integration tests.

#[path = "common/mod.rs"]
mod common;

#[path = "sync/bulk.rs"]
mod bulk;
#[path = "sync/convergence.rs"]
mod convergence;
#[path = "sync/crdt.rs"]
mod crdt;
#[path = "sync/delivery.rs"]
mod delivery;
#[path = "sync/edits.rs"]
mod edits;
#[path = "sync/lifecycle.rs"]
mod lifecycle;
#[path = "sync/peers.rs"]
mod peers;
#[path = "sync/record.rs"]
mod record;
#[path = "sync/record_attributes.rs"]
mod record_attributes;
#[path = "sync/record_lists.rs"]
mod record_lists;
#[path = "sync/record_merge.rs"]
mod record_merge;
#[path = "sync/record_workers.rs"]
mod record_workers;
#[path = "sync/record_worksite.rs"]
mod record_worksite;
#[path = "sync/rotation.rs"]
mod rotation;
#[path = "sync/storage_operations.rs"]
mod storage_operations;
#[path = "sync/text.rs"]
mod text;
#[path = "sync/transport.rs"]
mod transport;
#[path = "sync/undo.rs"]
mod undo;
#[path = "sync/undo_timing.rs"]
mod undo_timing;
#[path = "sync/worksite_change_timing.rs"]
mod worksite_change_timing;
