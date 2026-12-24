use serde_json::json;

use super::*;
use crate::db::open_seeded;
use crate::id::CounterId;
use crate::router::{dispatch, json_response, message_response};
use crate::test_support::request;

fn rows(db: &Db, sql: &str) -> i64 {
    db.conn().query_row(sql, [], |row| row.get(0)).unwrap()
}

/// The routes check before they write, so what an edit wrote before refusing is shown here.
#[test]
fn an_edit_that_answers_an_error_or_fails_after_writing_leaves_nothing() {
    let db = open_seeded(":memory:", &CounterId::new()).unwrap();
    let written = "SELECT count(*) FROM workers";
    let write = || {
        db.conn().execute_batch(
            "INSERT INTO workers SELECT 'w', id, 'Ada Example', '', '', 'Unassessed', '[]' \
             FROM worksites",
        )
    };

    let refused = save(&db, "en", || {
        write()?;
        Ok(message_response(300, "refused"))
    });
    assert_eq!(refused.unwrap().status, 300);
    assert_eq!(rows(&db, written), 0);

    let failed = save(&db, "en", || {
        write()?;
        Err(crate::Error::Message("failed".to_owned()))
    });
    assert!(failed.is_err());
    assert_eq!(rows(&db, written), 0);
    assert_eq!(rows(&db, "SELECT count(*) FROM temp.edit_rows"), 0);
    assert_eq!(rows(&db, "SELECT count(*) FROM temp.edit_open"), 0);

    let saved = save(&db, "en", || {
        write()?;
        Ok(json_response(200, json!({})))
    });
    assert_eq!(saved.unwrap().status, 200);
    assert_eq!(rows(&db, written), 1);
}

fn insert_worker(db: &Db, id: &str) -> Result<Response> {
    db.conn().execute_batch(&format!(
        "INSERT INTO workers SELECT '{id}', id, 'Ada Example', '', '', 'Unassessed', '[]' \
         FROM worksites"
    ))?;
    Ok(json_response(200, json!({})))
}

fn number(response: &Response) -> u64 {
    let (_, id) = response
        .headers
        .iter()
        .find(|(name, _)| name == "x-wobble-edit")
        .unwrap();
    id.parse().unwrap()
}

/// Removing the Worker the edit added would take the link with it, which the edit never touched.
#[test]
fn an_undo_that_would_touch_more_than_the_edit_did_changes_nothing() {
    let db = open_seeded(":memory:", &CounterId::new()).unwrap();
    // These Workers hold no answers, so with Attributes they would not read, which also refuses.
    db.conn()
        .execute_batch("DELETE FROM worker_attributes")
        .unwrap();
    insert_worker(&db, "other").unwrap();
    let added = number(&save(&db, "en", || insert_worker(&db, "added")).unwrap());
    db.conn()
        .execute_batch("INSERT INTO worker_relationships VALUES ('added', 'other')")
        .unwrap();

    assert_eq!(undo(&db, "en", added).unwrap(), Undone::Kept);
    assert_eq!(rows(&db, "SELECT count(*) FROM workers"), 2);
    assert_eq!(rows(&db, "SELECT count(*) FROM worker_relationships"), 1);
}

#[test]
fn erase_and_restore_forget_the_edits() {
    for path in ["/api/erase", "/api/restore"] {
        let db = open_seeded(":memory:", &CounterId::new()).unwrap();
        let added = number(&save(&db, "en", || insert_worker(&db, "added")).unwrap());

        // Refused here for want of a confirmation, which the edits do not survive either.
        dispatch(
            &db,
            &request("POST", path, Some(json!({}))),
            &CounterId::new(),
        );

        assert_eq!(undo(&db, "en", added).unwrap(), Undone::Expired, "{path}");
    }
}

/// Undo binds what the record holds, so a number has to come back as one.
#[test]
fn a_recorded_column_is_bound_as_what_it_was() {
    let db = Connection::open_in_memory().unwrap();
    let recorded: String = db
        .query_row("SELECT json_array(12, 1.5, '12', NULL)", [], |row| {
            row.get(0)
        })
        .unwrap();
    let values: Vec<serde_json::Value> = serde_json::from_str(&recorded).unwrap();
    let same: bool = db
        .query_row(
            "SELECT ?1 IS 12 AND ?2 IS 1.5 AND ?3 IS '12' AND ?4 IS NULL",
            rusqlite::params_from_iter(values.iter().map(record::sql)),
            |row| row.get(0),
        )
        .unwrap();
    assert!(same);
}

/// Sync has no operation for a deleted Worker yet. Saving it anyway would leave the devices apart.
#[test]
fn a_change_sync_cannot_send_is_refused() {
    use crate::sync::capture::{enable_worksite_sync, save_device_identity};
    use crate::sync::{crypto::DeviceIdentity, SyncMode};

    let db = open_seeded(":memory:", &CounterId::new()).unwrap();
    let conn = db.conn();
    conn.execute_batch(
        "DELETE FROM worker_attributes; \
         INSERT INTO workers SELECT 'w', id, 'Ada Example', '', '', 'Unassessed', '[]' \
         FROM worksites",
    )
    .unwrap();
    let worksite: String = conn
        .query_row("SELECT id FROM worksites", [], |row| row.get(0))
        .unwrap();
    let device = DeviceIdentity::generate("dev-a".to_owned()).unwrap();
    save_device_identity(conn, &device).unwrap();
    enable_worksite_sync(conn, &worksite, SyncMode::AlwaysAvailableDropbox, None).unwrap();
    let queued = rows(&db, "SELECT count(*) FROM sync_outbox");

    let refused = save(&db, "en", || {
        conn.execute("DELETE FROM workers WHERE id = 'w'", [])?;
        Ok(json_response(200, json!({})))
    });

    assert!(refused.is_err());
    assert_eq!(rows(&db, "SELECT count(*) FROM workers"), 1);
    assert_eq!(rows(&db, "SELECT count(*) FROM sync_outbox"), queued);
}
