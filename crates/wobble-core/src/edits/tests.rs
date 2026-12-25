use serde_json::json;

use super::*;
use crate::actions::fixtures::dispatch;
use crate::db::open_seeded;
use crate::id::CounterId;
use crate::router::{json_response, message_response};
use crate::test_support::request;

fn rows(db: &Db, sql: &str) -> i64 {
    db.conn().query_row(sql, [], |row| row.get(0)).unwrap()
}

/// What Undo answers for an edit of one part.
const PUT_BACK: Option<Undone> = Some(Undone {
    restored: 1,
    kept: 0,
});
const LEFT: Option<Undone> = Some(Undone {
    restored: 0,
    kept: 1,
});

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

    assert_eq!(undo(&db, "en", added).unwrap(), LEFT);
    assert_eq!(rows(&db, "SELECT count(*) FROM workers"), 2);
    assert_eq!(rows(&db, "SELECT count(*) FROM worker_relationships"), 1);
}

#[test]
fn erase_forgets_the_edits() {
    let db = open_seeded(":memory:", &CounterId::new()).unwrap();
    let added = number(&save(&db, "en", || insert_worker(&db, "added")).unwrap());

    // Refused here for want of a confirmation, which the edits do not survive either.
    crate::actions::call(
        &db,
        crate::actions::Call {
            action: "erase".to_owned(),
            input: json!({ "confirm": "no" }),
            worksite: None,
            locale: None,
        },
        &CounterId::new(),
    );

    assert_eq!(undo(&db, "en", added).unwrap(), None);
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

/// Sync has no operation for merging Worksites. Saving it anyway would leave the devices
/// apart.
#[test]
fn a_change_sync_cannot_send_is_refused() {
    use crate::sync::capture::{enable_worksite_sync, save_device_identity};
    use crate::sync::{crypto::DeviceIdentity, SyncMode};

    let db = open_seeded(":memory:", &CounterId::new()).unwrap();
    let conn = db.conn();
    insert_worker(&db, "w").unwrap();
    let worksite: String = conn
        .query_row("SELECT id FROM worksites", [], |row| row.get(0))
        .unwrap();
    conn.execute_batch("DELETE FROM worker_attributes").unwrap();
    let device = DeviceIdentity::generate("dev-a".to_owned()).unwrap();
    save_device_identity(conn, &device).unwrap();
    enable_worksite_sync(conn, &worksite, SyncMode::AlwaysAvailableDropbox, None).unwrap();
    let queued = rows(&db, "SELECT count(*) FROM sync_outbox");

    let refused = save(&db, "en", || {
        conn.execute("UPDATE workers SET name = 'Bea Example'", [])?;
        fold(conn, "worksite", "gone", "w")?;
        Ok(json_response(200, json!({})))
    });

    assert!(refused.is_err());
    assert_eq!(
        rows(
            &db,
            "SELECT count(*) FROM workers WHERE name = 'Ada Example'"
        ),
        1
    );
    assert_eq!(rows(&db, "SELECT count(*) FROM sync_outbox"), queued);
}

/// A new Worker through the route, as New Worker saves them, with an empty value for every
/// Attribute.
fn new_worker(db: &Db, ids: &CounterId) -> (String, u64) {
    let body = json!({ "name": "Ada Example" });
    let response = dispatch(db, &request("POST", "/api/workers", Some(body)), ids);
    assert_eq!(response.status, 201, "{}", response.body);
    let id = response.body["worker"]["id"].as_str().unwrap().to_owned();
    (id, number(&response))
}

/// Undo removes a row the edit added only while it holds all that the edit left, and a row
/// that has changed since is not one that is already gone.
#[test]
fn an_undo_of_a_new_worker_leaves_one_whose_name_or_answer_has_changed() {
    for change in [
        "UPDATE workers SET name = 'Bea Example'",
        "UPDATE worker_attribute_values SET value = '\"changed\"'",
    ] {
        let ids = CounterId::new();
        let db = open_seeded(":memory:", &ids).unwrap();
        let (_, added) = new_worker(&db, &ids);
        assert!(rows(&db, "SELECT count(*) FROM worker_attribute_values") > 0);
        // The changed answer still reads, so only the comparison stands in the way.
        db.conn().execute_batch(change).unwrap();

        assert_eq!(undo(&db, "en", added).unwrap(), LEFT, "{change}");
        assert_eq!(rows(&db, "SELECT count(*) FROM workers"), 1, "{change}");
    }
}

/// Rows go back last first, so a deleted Worker is there again before their answers and links.
#[test]
fn an_undo_of_a_delete_puts_the_worker_back_before_their_answers() {
    let ids = CounterId::new();
    let db = open_seeded(":memory:", &ids).unwrap();
    let (worker, _) = new_worker(&db, &ids);
    let answers = rows(&db, "SELECT count(*) FROM worker_attribute_values");
    let path = format!("/api/workers/{worker}");
    let deleted = dispatch(&db, &request("DELETE", &path, None), &ids);

    assert_eq!(undo(&db, "en", number(&deleted)).unwrap(), PUT_BACK);
    assert_eq!(rows(&db, "SELECT count(*) FROM workers"), 1);
    assert_eq!(
        rows(&db, "SELECT count(*) FROM worker_attribute_values"),
        answers
    );
}

/// With Sync off nothing but the record can bring a deleted Worker's links back.
#[test]
fn an_undo_of_a_delete_puts_every_link_back_with_sync_off() {
    let ids = CounterId::new();
    let db = open_seeded(":memory:", &ids).unwrap();
    let call = |method: &str, path: &str, body: Option<serde_json::Value>| {
        let response = dispatch(&db, &request(method, path, body), &ids);
        assert!(response.status < 300, "{method} {path}: {}", response.body);
        response
    };
    let made = |path: &str, kind: &str, body: serde_json::Value| {
        let id = call("POST", path, Some(body)).body[kind]["id"].clone();
        id.as_str().unwrap().to_owned()
    };
    let pay = made("/api/agitations", "agitation", json!({ "text": "Pay" }));
    let french = made("/api/languages", "language", json!({ "name": "French" }));
    let [ada, bea] = ["Ada Example", "Bea Example"]
        .map(|name| made("/api/workers", "worker", json!({ "name": name })));
    for change in [
        json!({ "field": "agitations", "value": [pay] }),
        json!({ "field": "languages", "value": [french] }),
        json!({ "field": "relationships", "action": "add", "value": { "id": bea } }),
        json!({ "field": "notes", "action": "add", "value": { "text": "Asked about the rota" } }),
    ] {
        call("PATCH", &format!("/api/workers/{ada}"), Some(change));
    }
    let shown = || {
        let mut workers = call("GET", "/api/dataset", None).body["workers"].clone();
        let list = workers.as_array_mut().unwrap();
        list.sort_by_key(|worker| worker["id"].to_string());
        workers
    };
    let before = shown();

    let one = call("DELETE", &format!("/api/workers/{ada}"), None);
    assert_eq!(undo(&db, "en", number(&one)).unwrap(), PUT_BACK);
    assert_eq!(shown(), before);

    let both = json!([{ "id": ada, "delete": true }, { "id": bea, "delete": true }]);
    let both = call(
        "POST",
        "/api/workers/batch",
        Some(json!({ "patches": both })),
    );
    let undone = undo(&db, "en", number(&both)).unwrap().unwrap();
    assert_eq!((undone.restored, undone.kept), (2, 0));
    assert_eq!(shown(), before);
}

/// Something else that writes to a recorded table on the back of a settings change, as a route
/// that forgot [`save`] would.
const FORGETFUL: &str = "CREATE TEMP TRIGGER forgetful BEFORE INSERT ON main.app_settings BEGIN \
     INSERT INTO agitations SELECT 'a', id, 'Pay' FROM worksites; END";

#[test]
fn a_route_that_skips_save_fails_and_names_the_table() {
    let ids = CounterId::new();
    let db = open_seeded(":memory:", &ids).unwrap();
    db.conn().execute_batch(FORGETFUL).unwrap();
    let settings = json!({ "theme": "dark" });

    let response =
        crate::router::dispatch(&db, &request("PUT", "/api/settings", Some(settings)), &ids);

    assert_eq!(response.status, 500, "{}", response.body);
    let message = response.body["message"].as_str().unwrap();
    assert!(
        message.contains("Table agitations changed outside edits::save"),
        "{message}"
    );
    assert_eq!(rows(&db, "SELECT count(*) FROM agitations"), 0);
    // The request is over, and with it the guard.
    db.conn()
        .execute_batch("INSERT INTO agitations SELECT 'a', id, 'Pay' FROM worksites")
        .unwrap();
}
