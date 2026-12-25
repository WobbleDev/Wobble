use serde_json::json;

use super::document::FOLD_AT_ONCE;
use super::newer_tests::{join, pair, Device};
use super::*;
use crate::sync::SyncMode;

const DROPBOX: SyncMode = SyncMode::AlwaysAvailableDropbox;

fn stored(device: &Device) -> Vec<u8> {
    let sql = "SELECT crdt_doc_blob FROM sync_worksite_state";
    device.db.conn().query_row(sql, [], |r| r.get(0)).unwrap()
}

fn changes(device: &Device) -> i64 {
    device.count("sync_doc_changes")
}

/// What the document and its changes hold together.
fn content(device: &Device) -> String {
    let document = load_crdt(device.db.conn(), &device.ws).unwrap();
    format!("{:?}", document.extract_raw_state().unwrap())
}

fn worker(device: &Device) -> String {
    let sql = "SELECT id FROM workers ORDER BY rowid LIMIT 1";
    device.db.conn().query_row(sql, [], |r| r.get(0)).unwrap()
}

fn edit(device: &Device, worker: &str, field: &str, value: &str) {
    let body = json!({ "field": field, "value": value });
    device.call("editWorker", worker, Some(body));
}

/// Two devices with one Worker, whose Email is `email`.
fn pair_with_worker(email: &str) -> (Device, Device, String) {
    let (a, b) = pair(DROPBOX);
    a.add_worker("Test Ada");
    let id = worker(&a);
    edit(&a, &id, "email", email);
    for envelope in a.drain() {
        b.receive(&envelope).unwrap();
    }
    (a, b, id)
}

/// The clean-up on `b`, once `a` has everything `b` wrote and has said so.
fn clean_up(a: &Device, b: &Device) {
    for envelope in b.drain() {
        a.receive(&envelope).unwrap();
    }
    let ack = seal_peer_ack(a.db.conn(), &a.ws).unwrap();
    apply_peer_ack(b.db.conn(), &b.ws, &ack).unwrap();
    let ids = gc_candidates(b.db.conn(), &b.ws).unwrap();
    assert!(compact_for_gc(b.db.conn(), &b.ws, &ids).unwrap().is_some());
    finish_gc(b.db.conn(), &b.ws, &ids).unwrap();
}

/// Whether `value` can be read from what `device` stores: as it now stands, at any version the
/// history reaches back to, or in a change beside the document.
fn keeps(device: &Device, value: &str) -> bool {
    let doc = loro::LoroDoc::new();
    doc.import(&stored(device)).unwrap();
    let mut found = format!("{:?}", doc.get_deep_value());
    let updates = doc
        .export_json_updates(&doc.shallow_since_vv().to_vv(), &doc.oplog_vv())
        .unwrap();
    found += &serde_json::to_string(&updates).unwrap();
    if doc.is_shallow() {
        doc.checkout(&doc.shallow_since_frontiers()).unwrap();
        found += &format!("{:?}", doc.get_deep_value());
    }
    let sql = "SELECT change_bytes FROM sync_doc_changes";
    let mut rows = device.db.conn().prepare(sql).unwrap();
    let in_changes = rows
        .query_map([], |r| r.get::<_, Vec<u8>>(0))
        .unwrap()
        .any(|change| {
            let change = change.unwrap();
            change.windows(value.len()).any(|w| w == value.as_bytes())
        });
    in_changes || found.contains(value)
}

#[test]
fn an_edit_adds_a_change_and_leaves_the_document() {
    let (_, b, id) = pair_with_worker("first@example.test");
    let (document, before) = (stored(&b), changes(&b));
    edit(&b, &id, "name", "Test Bo");
    assert_eq!(stored(&b), document);
    assert_eq!(changes(&b), before + 1);
    assert!(content(&b).contains("Test Bo"));
}

#[test]
fn a_clean_up_leaves_an_old_value_in_neither_place() {
    let (a, b, id) = pair_with_worker("first@example.test");
    edit(&b, &id, "email", "old@example.test");
    edit(&b, &id, "email", "new@example.test");
    assert!(keeps(&b, "old@example.test"), "the check finds it before");
    clean_up(&a, &b);
    assert_eq!(changes(&b), 0);
    assert!(!keeps(&b, "old@example.test"));
    assert!(!keeps(&b, "first@example.test"));
    assert!(keeps(&b, "new@example.test"));
}

#[test]
fn a_thousand_edits_on_a_compacted_device_fold_and_reach_the_other() {
    let (a, b, id) = pair_with_worker("first@example.test");
    clean_up(&a, &b);
    assert!(
        loro::LoroDoc::decode_import_blob_meta(&stored(&b), true)
            .unwrap()
            .mode
            == loro::EncodedBlobMode::ShallowSnapshot
    );
    let mut document = stored(&b);
    let mut folds = 0;
    for n in 0..1050 {
        edit(&b, &id, "name", &format!("Test {n}"));
        assert!(changes(&b) < FOLD_AT_ONCE.0, "after edit {n}");
        if stored(&b) != document {
            document = stored(&b);
            folds += 1;
        }
    }
    assert_eq!(folds, 4);
    // As one copy: the other tests send changes one by one.
    let copy = seal_snapshot(b.db.conn(), &b.ws).unwrap();
    apply_remote_snapshot_on_db(&a.db, &a.ws, &copy).unwrap();
    assert_eq!(content(&a), content(&b));
    assert!(a.has_worker("Test 1049"));
}

#[test]
fn a_large_change_is_folded_at_once_where_it_is_made_and_where_it_arrives() {
    let (a, b, _) = pair_with_worker("first@example.test");
    let name = "n".repeat(FOLD_AT_ONCE.1 as usize);
    let tx = b.db.conn().unchecked_transaction().unwrap();
    capture_worksite_mutation(&tx, &b.ws, |doc| doc.set_worksite_name(&name)).unwrap();
    tx.commit().unwrap();
    assert_eq!(changes(&b), 0);
    for envelope in b.drain() {
        a.receive(&envelope).unwrap();
    }
    assert_eq!(changes(&a), 0);
    assert_eq!(content(&a), content(&b));
}

#[test]
fn the_sync_worker_folds_only_once_enough_has_gathered() {
    let (_, b, id) = pair_with_worker("first@example.test");
    assert!(!fold_sync_changes(&b.db, &b.ws).unwrap());
    for n in 0..200 {
        edit(&b, &id, "name", &format!("Test {n}"));
    }
    let before = content(&b);
    assert!(fold_sync_changes(&b.db, &b.ws).unwrap());
    assert_eq!(changes(&b), 0);
    assert_eq!(content(&b), before);
}

#[test]
fn a_restart_or_a_failed_fold_loses_no_change() {
    let (a, mut b, id) = pair_with_worker("first@example.test");
    for n in 0..200 {
        edit(&b, &id, "name", &format!("Test {n}"));
    }
    let (before, document, rows) = (content(&b), stored(&b), changes(&b));
    b.reopen("changes.sqlite");
    assert_eq!(content(&b), before);

    // The fold stops between writing the document and clearing the changes.
    b.db.conn()
        .execute_batch(
            "CREATE TEMP TRIGGER stop BEFORE DELETE ON sync_doc_changes \
             BEGIN SELECT RAISE(ABORT, 'stopped'); END",
        )
        .unwrap();
    assert!(fold_sync_changes(&b.db, &b.ws).is_err());
    assert_eq!(stored(&b), document);
    assert_eq!(changes(&b), rows);
    b.db.conn().execute_batch("DROP TRIGGER stop").unwrap();

    assert!(fold_sync_changes(&b.db, &b.ws).unwrap());
    edit(&b, &id, "name", "Test After");
    for envelope in b.drain() {
        a.receive(&envelope).unwrap();
    }
    assert_eq!(content(&a), content(&b));
}

#[test]
fn a_version_32_database_keeps_its_document_and_takes_changes() {
    let a = Device::new("dev-a");
    enable_worksite_sync_on_db(&a.db, &a.ws, DROPBOX, None).unwrap();
    let b = join(&a, "dev-b", DROPBOX);
    a.drain();
    a.add_worker("Test Ada");
    let id = worker(&a);
    for envelope in a.drain() {
        b.receive(&envelope).unwrap();
    }
    // As version 32 left it: everything in the document, and no table of changes.
    let crdt = load_crdt(b.db.conn(), &b.ws).unwrap();
    super::document::store_crdt(b.db.conn(), &b.ws, &crdt).unwrap();
    b.db.conn()
        .execute_batch(
            "DROP TABLE sync_doc_changes;
             UPDATE schema_migrations SET version = 32;",
        )
        .unwrap();
    let before = stored(&b);
    crate::schema::apply_migrations(b.db.conn()).unwrap();
    assert_eq!(stored(&b), before);
    assert_eq!(changes(&b), 0);
    edit(&b, &id, "name", "Test Bo");
    assert_eq!(changes(&b), 1);
    for envelope in b.drain() {
        a.receive(&envelope).unwrap();
    }
    assert_eq!(content(&a), content(&b));
}
