use super::*;
use crate::db::{open_seeded_keyed, Db};
use crate::id::CounterId;
use crate::key::Secret;

/// `PRAGMA temp_store`: 2 is memory.
fn temp_store(db: &Db) -> i64 {
    db.conn()
        .query_row("PRAGMA temp_store", [], |row| row.get(0))
        .unwrap()
}

/// The record holds names, and the file it would otherwise be written beside is encrypted.
#[test]
fn the_record_of_an_encrypted_database_stays_in_memory() {
    let dir = std::env::temp_dir().join(format!("wobble-edit-record-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("worksite.db");
    let path = path.to_str().unwrap();
    let secret = Secret::from_passphrase("example passphrase").unwrap();

    for reopened in [false, true] {
        let db = if reopened {
            Db::reopen_verified(path, &secret).unwrap()
        } else {
            open_seeded_keyed(path, Some(&secret), &CounterId::new()).unwrap()
        };
        assert_eq!(temp_store(&db), 2, "reopened={reopened}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// A column added to a recorded table has to be added to the record too, or a change to it
/// would be neither saved for Sync nor noticed.
#[test]
fn every_column_of_a_recorded_table_is_recorded() {
    let db = Db::open(":memory:").unwrap();
    for table in &TABLES {
        let mut statement = db
            .conn()
            .prepare("SELECT name, pk FROM pragma_table_info(?1) ORDER BY cid")
            .unwrap();
        let columns: Vec<(String, u32)> = statement
            .query_map([table.name], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let names: Vec<&str> = columns.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, table.columns, "{}", table.name);
        let keys = columns.iter().filter(|(_, key)| *key > 0).count();
        assert_eq!(keys, table.keys, "{}", table.name);
    }
}

/// One row as it was and as it is.
type Change = (Option<Vec<Value>>, Option<Vec<Value>>);

fn record(db: &Db, sql: &str) -> Vec<Change> {
    let tx = db.conn().unchecked_transaction().unwrap();
    start(&tx).unwrap();
    tx.execute_batch(sql).unwrap();
    let rows = finish(&tx).unwrap();
    tx.commit().unwrap();
    rows.into_iter().map(|row| (row.old, row.new)).collect()
}

fn worker(name: &str) -> Option<Vec<Value>> {
    let values = serde_json::json!(["w", "ws", name, "", "", "Unassessed", "[]"]);
    values.as_array().cloned()
}

#[test]
fn a_row_changed_twice_is_one_net_change_and_one_put_back_is_none() {
    let db = Db::open(":memory:").unwrap();
    let insert =
        "INSERT INTO workers VALUES ('w', 'ws', 'Ada Example', '', '', 'Unassessed', '[]');";
    let rename = |name: &str| format!("UPDATE workers SET name = '{name}' WHERE id = 'w';");
    db.conn()
        .execute_batch("INSERT INTO worksites (id, name) VALUES ('ws', 'Example Works')")
        .unwrap();

    let gone_again = format!("{insert} DELETE FROM workers WHERE id = 'w';");
    assert_eq!(record(&db, &gone_again), []);
    assert_eq!(record(&db, insert), [(None, worker("Ada Example"))]);
    assert_eq!(
        record(
            &db,
            &[rename("Bea Example"), rename("Cam Example")].concat()
        ),
        [(worker("Ada Example"), worker("Cam Example"))]
    );
    let replaced = "DELETE FROM workers WHERE id = 'w'; \
                    INSERT INTO workers VALUES ('w', 'ws', 'Cam Example', '', '', 'Unassessed', '[]');";
    assert_eq!(record(&db, replaced), []);
    // Outside an edit nothing is recorded.
    db.conn().execute_batch(&rename("Dee Example")).unwrap();
    assert_eq!(record(&db, ""), []);
}

/// A name column compares without case, and Sync still has to hear of the new spelling.
#[test]
fn a_change_of_case_is_recorded() {
    let db = Db::open(":memory:").unwrap();
    db.conn()
        .execute_batch(
            "INSERT INTO worksites (id, name) VALUES ('ws', 'Example Works');
             INSERT INTO agitations (id, worksite_id, text) VALUES ('a', 'ws', 'pay')",
        )
        .unwrap();
    let text = |text: &str| serde_json::json!(["a", "ws", text]).as_array().cloned();

    assert_eq!(
        record(&db, "UPDATE agitations SET text = 'Pay'"),
        [(text("pay"), text("Pay"))]
    );
}

/// Merging one Agitation into another moves its assignments this way.
#[test]
fn a_row_whose_key_changes_is_one_row_gone_and_another_there() {
    let db = Db::open(":memory:").unwrap();
    db.conn()
        .execute_batch(
            "INSERT INTO worksites (id, name) VALUES ('ws', 'Example Works');
             INSERT INTO workers VALUES ('w', 'ws', 'Ada Example', '', '', 'Unassessed', '[]');
             INSERT INTO agitations (id, worksite_id, text) VALUES ('a', 'ws', 'Pay'), ('b', 'ws', 'Hours');
             INSERT INTO worker_agitations VALUES ('w', 'a')",
        )
        .unwrap();
    let link = |id: &str| serde_json::json!(["w", id]).as_array().cloned();

    assert_eq!(
        record(&db, "UPDATE worker_agitations SET agitation_id = 'b'"),
        [(link("a"), None), (None, link("b"))]
    );
}

/// Two Workers and one row or more in every recorded table.
const ONE_OF_EACH: &str = "
    INSERT INTO worksites (id, name) VALUES ('ws', 'Example Works');
    INSERT INTO worker_attributes VALUES ('at', 'ws', 'Shift', 'category', '[]', 0);
    INSERT INTO saved_views VALUES ('v', 'ws', 'Night', 'workers', '{}', 'now', 'now');
    INSERT INTO agitations VALUES ('ag', 'ws', 'Pay');
    INSERT INTO languages VALUES ('la', 'ws', 'Welsh');
    INSERT INTO workers VALUES ('w', 'ws', 'Ada Example', '', '', 'Unassessed', '[]'),
                               ('x', 'ws', 'Bea Example', '', '', 'Unassessed', '[]');
    INSERT INTO worker_attribute_values VALUES ('w', 'at', '\"\"');
    INSERT INTO worker_agitations VALUES ('w', 'ag');
    INSERT INTO worker_languages VALUES ('w', 'la');
    INSERT INTO worker_relationships VALUES ('w', 'x');";

fn refused(db: &Db, sql: &str) -> Option<String> {
    let done = db.conn().execute_batch(sql);
    done.err().map(|error| error.to_string())
}

#[test]
fn the_guard_refuses_every_change_to_every_recorded_table() {
    let db = Db::open(":memory:").unwrap();
    db.conn().execute_batch(ONE_OF_EACH).unwrap();
    let before = db.conn().total_changes();
    let guarded = guard(db.conn());
    for Table { name, columns, .. } in &TABLES {
        for change in [
            format!("INSERT INTO {name} SELECT * FROM {name}"),
            format!("UPDATE {name} SET {0} = {0}", columns[0]),
            format!("DELETE FROM {name}"),
        ] {
            let message = refused(&db, &change).unwrap_or_default();
            let expected = format!("Table {name} changed outside edits::save");
            assert!(message.contains(&expected), "{change}: {message}");
        }
    }
    drop(guarded);
    // `actions` finds a read that writes by this count, so the guard must not add to it.
    assert_eq!(db.conn().total_changes(), before);
    assert_eq!(refused(&db, "DELETE FROM worksites"), None);
}

#[test]
fn the_guard_lets_an_edit_an_exemption_and_other_tables_through() {
    let db = Db::open(":memory:").unwrap();
    db.conn().execute_batch(ONE_OF_EACH).unwrap();
    let rename = "UPDATE workers SET name = 'Cam Example' WHERE id = 'w'";
    let _guarded = guard(db.conn());

    let other = "INSERT INTO app_settings (key, value) VALUES ('example', 'yes')";
    assert_eq!(refused(&db, other), None);
    assert_eq!(record(&db, rename).len(), 1);
    assert!(refused(&db, rename).is_some(), "the edit is over");

    let outer = exempt(db.conn(), Exempt::SyncApply);
    drop(exempt(db.conn(), Exempt::DeleteWorksite));
    assert_eq!(
        refused(&db, rename),
        None,
        "the outer exemption still holds"
    );
    drop(outer);
    assert!(refused(&db, rename).is_some(), "the exemption is over");
}

/// The switch lives in the database, so a rollback takes it back too.
#[test]
fn a_rollback_inside_or_around_an_exemption_leaves_the_guard_on() {
    let db = Db::open(":memory:").unwrap();
    db.conn().execute_batch(ONE_OF_EACH).unwrap();
    let rename = "UPDATE workers SET name = 'Cam Example' WHERE id = 'w'";
    let _guarded = guard(db.conn());

    let around = db.conn().unchecked_transaction().unwrap();
    let exemption = exempt(&around, Exempt::SyncApply);
    assert_eq!(refused(&db, rename), None);
    drop(exemption);
    around.rollback().unwrap();
    assert!(refused(&db, rename).is_some());

    let inside = db.conn().unchecked_transaction().unwrap();
    let exemption = exempt(db.conn(), Exempt::SyncApply);
    inside.rollback().unwrap();
    drop(exemption);
    assert!(refused(&db, rename).is_some());
}
