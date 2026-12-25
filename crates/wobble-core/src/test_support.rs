//! Test-only helpers for the crate's unit tests: temp database paths, a seeded database and the
//! requests the handler tests share. Integration tests keep their own copy in `tests/common`,
//! because they cannot see `#[cfg(test)]` code in this crate.

/// A scratch database path under this process's temp directory. The directory is
/// created; the file is not, so a test removes any leftover copy before it writes.
pub fn temp_db_path(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("wobble-core-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name).to_string_lossy().into_owned()
}

use crate::actions::fixtures::{self, Request};
use crate::db::{open_seeded, Db};
use crate::id::CounterId;
use crate::worksite_persistence::list_worksites;
use serde_json::Value;

/// An in-memory database with its first Worksite seeded, and the id source that seeded it.
pub fn seeded() -> (Db, CounterId) {
    let id_source = CounterId::new();
    let db = open_seeded(":memory:", &id_source).expect("a seeded database");
    (db, id_source)
}

/// A request that names no Worksite.
pub fn request(action: &str, id: &str, body: Option<Value>) -> Request {
    fixtures::request(action, id, None, body)
}

/// A request in the Worksite `worksite`.
pub fn request_for(action: &str, id: &str, worksite: &str, body: Option<Value>) -> Request {
    fixtures::request(action, id, Some(worksite), body)
}

/// The id of the first Worksite.
pub fn first_worksite(db: &Db) -> String {
    list_worksites(db.conn()).unwrap().remove(0).id
}
