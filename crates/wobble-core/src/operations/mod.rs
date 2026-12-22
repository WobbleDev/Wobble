//! What a request does to stored data: each operation owns its transaction, from the first
//! read to the Sync capture and the commit. No HTTP replies here.

pub(crate) mod workers;
