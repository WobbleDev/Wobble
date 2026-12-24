use serde_json::json;

use super::*;
use crate::db::open_seeded;
use crate::id::CounterId;
use crate::router::{json_response, message_response};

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
