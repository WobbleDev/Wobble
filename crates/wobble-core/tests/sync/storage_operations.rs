//! What each storage operation leaves in every table of a database holding two synced
//! Worksites. The expected results are written out here on purpose: reading them from the
//! core's own table list would let a mistake in that list hide itself.
//!
//! A full copy (made by a passphrase change or a restore) keeps its Sync secrets until Erase.
//! An exported copy never has them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rusqlite::types::Value as SqlValue;
use rusqlite::{params, Connection};
use serde_json::{json, Value};

use wobble_core::actions::fixtures::dispatch;
use wobble_core::db::Db;
use wobble_core::id::{CounterId, IdSource};
use wobble_core::key::{open_keyed_readonly, Secret};
use wobble_core::open_database::OpenDatabase;
use wobble_core::sync::capture::enable_worksite_sync;
use wobble_core::sync::SyncMode;

use crate::lifecycle::{contains, count, export_backup, request, secret, TempDir, CLEARED_COLUMNS};

/// What one operation does to one table.
#[derive(Debug, Clone, Copy)]
enum After {
    /// Every row as it was.
    Kept,
    /// Every row as the restored full copy has it.
    FromTheCopy,
    Empty,
    /// The rows of the deleted Worksite are gone and every other row is as it was.
    ThatWorksiteGone,
    /// Every row stays, with its 14 key and transport columns reset.
    ColumnsReset,
}

use After::{ColumnsReset, Empty, FromTheCopy, Kept, ThatWorksiteGone};

#[derive(Debug, Clone, Copy)]
enum Operation {
    Export,
    RestoreFullCopy,
    PassphraseChange,
    DeleteWorksite,
    Erase,
}

/// One row per table: after Export, after restoring a full copy, after a passphrase change,
/// after deleting one Worksite, and after Erase.
#[rustfmt::skip]
const EXPECTED: [(&str, [After; 5]); 25] = [
    ("worksites",               [Kept,  FromTheCopy, Kept, ThatWorksiteGone, Empty]),
    ("workers",                 [Kept,  FromTheCopy, Kept, ThatWorksiteGone, Empty]),
    ("worker_relationships",    [Kept,  FromTheCopy, Kept, ThatWorksiteGone, Empty]),
    ("worker_attributes",       [Kept,  FromTheCopy, Kept, ThatWorksiteGone, Empty]),
    ("worker_attribute_values", [Kept,  FromTheCopy, Kept, ThatWorksiteGone, Empty]),
    ("agitations",              [Kept,  FromTheCopy, Kept, ThatWorksiteGone, Empty]),
    ("worker_agitations",       [Kept,  FromTheCopy, Kept, ThatWorksiteGone, Empty]),
    ("languages",               [Kept,  FromTheCopy, Kept, ThatWorksiteGone, Empty]),
    ("worker_languages",        [Kept,  FromTheCopy, Kept, ThatWorksiteGone, Empty]),
    ("saved_views",             [Kept,  FromTheCopy, Kept, ThatWorksiteGone, Empty]),
    ("worker_drafts",           [Kept,  FromTheCopy, Kept, ThatWorksiteGone, Empty]),
    ("app_settings",            [Kept,  FromTheCopy, Kept, Kept,             Kept]),
    ("schema_migrations",       [Kept,  FromTheCopy, Kept, Kept,             Kept]),
    ("sync_device_identity",    [Empty, Empty,       Kept, Kept,             Empty]),
    ("sync_dropbox_account",    [Empty, Empty,       Kept, Kept,             Empty]),
    ("sync_join_attempts",      [Empty, Empty,       Kept, ThatWorksiteGone, Empty]),
    ("sync_delivery",           [Empty, Empty,       Kept, ThatWorksiteGone, Empty]),
    ("sync_outbox",             [Empty, Empty,       Kept, ThatWorksiteGone, Empty]),
    ("sync_key_rotations",      [Empty, Empty,       Kept, ThatWorksiteGone, Empty]),
    ("sync_envelopes_seen",     [Empty, Empty,       Kept, ThatWorksiteGone, Empty]),
    ("sync_pending_approvals",  [Empty, Empty,       Kept, ThatWorksiteGone, Empty]),
    ("sync_pending_invites",    [Empty, Empty,       Kept, ThatWorksiteGone, Empty]),
    ("sync_pending_envelopes",  [Empty, Empty,       Kept, ThatWorksiteGone, Empty]),
    ("sync_peer_activity",      [Empty, Empty,       Kept, ThatWorksiteGone, Empty]),
    ("sync_worksite_state",     [ColumnsReset, ColumnsReset, Kept, ThatWorksiteGone, Empty]),
];

/// The condition true of a table's rows that belong to the Worksite `?1`, or `None` for a
/// table that belongs to the installation.
fn of_worksite(table: &str) -> Option<&'static str> {
    match table {
        "app_settings" | "schema_migrations" | "sync_device_identity" | "sync_dropbox_account" => {
            None
        }
        "worksites" => Some("id = ?1"),
        "worker_relationships" => {
            Some("worker_a_id IN (SELECT id FROM workers WHERE worksite_id = ?1)")
        }
        "worker_attribute_values" | "worker_agitations" | "worker_languages" => {
            Some("worker_id IN (SELECT id FROM workers WHERE worksite_id = ?1)")
        }
        "sync_join_attempts" => Some("replace_worksite = ?1"),
        _ => Some("worksite_id = ?1"),
    }
}

/// Every row of every table, each table sorted.
type Snapshot = BTreeMap<&'static str, Vec<String>>;

fn rows(conn: &Connection, sql: &str, parameters: &[&str]) -> Vec<String> {
    let mut statement = conn.prepare(sql).unwrap();
    let columns = statement.column_count();
    let mut found = statement
        .query_map(rusqlite::params_from_iter(parameters), |row| {
            let values = (0..columns)
                .map(|index| row.get::<_, SqlValue>(index))
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(format!("{values:?}"))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    found.sort();
    found
}

fn snapshot(conn: &Connection) -> Snapshot {
    let mut listed: Vec<String> = EXPECTED
        .iter()
        .map(|(table, _)| format!("{:?}", [SqlValue::Text((*table).to_owned())]))
        .collect();
    listed.sort();
    let actual = rows(
        conn,
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        &[],
    );
    assert_eq!(actual, listed, "EXPECTED must name every table");
    EXPECTED
        .iter()
        .map(|&(table, _)| (table, rows(conn, &format!("SELECT * FROM {table}"), &[])))
        .collect()
}

/// Every table has a row, and every sync column that an operation may reset holds a value.
fn assert_filled(conn: &Connection) {
    for (table, rows) in snapshot(conn) {
        assert!(!rows.is_empty(), "{table} has no rows before the operation");
    }
    for (column, cleared) in CLEARED_COLUMNS {
        let already: i64 = conn
            .query_row(
                &format!("SELECT COUNT(*) FROM sync_worksite_state WHERE {cleared}"),
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(already, 0, "{column} is already reset before the operation");
    }
}

/// Compares all 25 tables with the operation's column of `EXPECTED` and names each that
/// differs. `reference` holds the rows that are meant to survive.
fn assert_tables(conn: &Connection, operation: Operation, reference: &Snapshot) {
    let actual = snapshot(conn);
    let mut wrong = Vec::new();
    for (table, after) in EXPECTED {
        let (found, expected) = (&actual[table], &reference[table]);
        match after[operation as usize] {
            Kept | FromTheCopy | ThatWorksiteGone => {
                if found != expected {
                    wrong.push(format!(
                        "{table}: expected {:?} ({} rows), found {} rows",
                        after[operation as usize],
                        expected.len(),
                        found.len()
                    ));
                }
            }
            Empty => {
                if !found.is_empty() {
                    wrong.push(format!(
                        "{table}: expected Empty, found {} rows",
                        found.len()
                    ));
                }
            }
            ColumnsReset => {
                if found.len() != expected.len() {
                    wrong.push(format!(
                        "{table}: expected {} rows, found {}",
                        expected.len(),
                        found.len()
                    ));
                }
                for (column, cleared) in CLEARED_COLUMNS {
                    let kept: i64 = conn
                        .query_row(
                            &format!("SELECT COUNT(*) FROM {table} WHERE NOT ({cleared})"),
                            [],
                            |row| row.get(0),
                        )
                        .unwrap();
                    if kept != 0 {
                        wrong.push(format!("{table}.{column}: not reset in {kept} rows"));
                    }
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "after {operation:?}:\n{}",
        wrong.join("\n")
    );
}

/// The `sync_worksite_state` columns that are not reset: the Worksite, its mode and the state.
fn sync_state_identity(conn: &Connection) -> Vec<String> {
    rows(
        conn,
        "SELECT worksite_id, sync_mode, lifecycle_state FROM sync_worksite_state",
        &[],
    )
}

/// A copy's Worksites keep their sync mode and are marked disconnected.
fn assert_disconnected(conn: &Connection, source: &[String]) {
    let expected: Vec<String> = source
        .iter()
        .map(|row| row.replace("Text(\"active\")", "Text(\"disconnected_after_restore\")"))
        .collect();
    assert_ne!(expected, source, "the source Worksites were active");
    assert_eq!(sync_state_identity(conn), expected);
}

struct Filled {
    worksite_a: String,
    worksite_b: String,
    /// Every key, credential and transport value written into a private table or column.
    secrets: Vec<String>,
}

/// Sends a request that must succeed and returns the reply's body.
fn send(
    db: &Db,
    ids: &impl IdSource,
    method: &str,
    path: &str,
    worksite: Option<&str>,
    body: Option<Value>,
) -> Value {
    let response = dispatch(db, &request(method, path, worksite, body), ids);
    assert!(response.status < 300, "{method} {path}: {}", response.body);
    response.body
}

fn id_of(value: &Value) -> String {
    value["id"].as_str().expect("an id").to_owned()
}

/// A Worksite with rows in every shared table and in `worker_drafts`, made through the routes.
fn add_worksite(db: &Db, ids: &impl IdSource, tag: &str) -> String {
    let ws = id_of(&send(db, ids, "POST", "/api/worksite", None, None)["worksite"]);
    let ws_header = Some(ws.as_str());

    let mut attributes =
        send(db, ids, "GET", "/api/dataset", ws_header, None)["attributes"].clone();
    let answer = format!("answer-{tag}");
    attributes[0]["options"] = json!([{ "id": answer, "value": "Kitchen" }]);
    send(
        db,
        ids,
        "PUT",
        "/api/attributes",
        ws_header,
        Some(attributes.clone()),
    );

    let [first, second] = ["One", "Two"].map(|n| {
        let body = json!({ "name": format!("Synthetic {tag} {n}") });
        id_of(&send(db, ids, "POST", "/api/workers", ws_header, Some(body))["worker"])
    });
    let agitation = json!({ "text": "Scheduling" });
    let agitation = id_of(
        &send(
            db,
            ids,
            "POST",
            "/api/agitations",
            ws_header,
            Some(agitation),
        )["agitation"],
    );
    let language = json!({ "name": "Spanish" });
    let language =
        id_of(&send(db, ids, "POST", "/api/languages", ws_header, Some(language))["language"]);

    let worker = format!("/api/workers/{first}");
    for patch in [
        json!({ "field": "relationships", "action": "add", "value": { "id": second } }),
        json!({ "field": "agitations", "action": "assign", "value": { "id": agitation } }),
        json!({ "field": "languages", "value": [language] }),
        json!({ "attributeId": attributes[0]["id"], "value": answer }),
    ] {
        send(db, ids, "PATCH", &worker, ws_header, Some(patch));
    }

    let view = json!({ "name": format!("View {tag}"), "snapshot": {
        "version": 1,
        "kind": "workers",
        "workers": {
            "filters": {
                "population": { "answers": {}, "exactAnswers": {}, "missing": [] },
                "agitations": [], "languages": [], "assessments": []
            },
            "sort": [{ "column": "name", "descending": false }],
            "hiddenColumns": [],
            "order": []
        }
    }});
    send(db, ids, "POST", "/api/views", ws_header, Some(view));

    let blank: serde_json::Map<String, Value> = attributes
        .as_array()
        .unwrap()
        .iter()
        .map(|a| {
            let empty = if a["kind"] == "tag" {
                json!([])
            } else {
                json!("")
            };
            (id_of(a), empty)
        })
        .collect();
    let draft = json!({
        "update": {
            "name": format!("Synthetic {tag} Draft"), "email": "", "phone": "",
            "assessment": "Unassessed", "attributes": blank, "agitations": [],
            "languages": [], "relationships": [], "notes": []
        },
        "pendingNote": { "text": "half a synthetic note" },
        "base": null
    });
    send(
        db,
        ids,
        "PUT",
        "/api/worker-drafts/new",
        ws_header,
        Some(draft),
    );
    ws
}

/// Writes one row for the Worksite into each of its private tables, and a secret into each of
/// its key and transport columns.
fn add_private_rows(conn: &Connection, ws: &str, tag: &str, secrets: &mut Vec<String>) {
    let mut planted = |label: &str| {
        let value = format!("planted-{label}-{tag}");
        secrets.push(value.clone());
        value
    };
    conn.execute(
        "UPDATE sync_worksite_state SET crdt_doc_blob = ?2, current_epoch = 7, \
           current_epoch_id = ?3, epoch_keys_blob = ?4, member_registry_blob = ?5, \
           dropbox_shared_folder_id = ?6, dropbox_cursor = ?7, arti_hs_nickname = ?8, \
           arti_onion_secret_key = ?9, arti_client_auth_secret_key = ?10, \
           peer_ack_frontiers_blob = ?11, last_compacted_frontier = ?12, enrollment_id = ?13, \
           last_synced_at = 1700000000 \
         WHERE worksite_id = ?1",
        params![
            ws,
            planted("crdt-doc").as_bytes(),
            planted("epoch-id").as_bytes(),
            planted("epoch-keys").as_bytes(),
            planted("registry").as_bytes(),
            planted("shared-folder"),
            planted("cursor"),
            planted("nickname"),
            planted("onion-key").as_bytes(),
            planted("client-auth-key").as_bytes(),
            planted("ack-frontiers").as_bytes(),
            planted("compacted-frontier").as_bytes(),
            planted("enrollment").as_bytes(),
        ],
    )
    .unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO sync_delivery (worksite_id, confirmed_at, uploaded_at) \
         VALUES (?1, 1700000000, 1700000001)",
        [ws],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO sync_outbox (envelope_id, worksite_id, envelope_bytes) VALUES (?1, ?2, ?3)",
        params![
            planted("outbox-id").as_bytes(),
            ws,
            planted("outbox-envelope").as_bytes()
        ],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO sync_key_rotations \
           (worksite_id, epoch, epoch_id, prev_epoch_id, previous_folder, envelope_bytes) \
         VALUES (?1, 9, ?2, ?3, ?4, ?5)",
        params![
            ws,
            planted("rotation-epoch").as_bytes(),
            planted("previous-epoch").as_bytes(),
            planted("previous-folder"),
            planted("rotation-envelope").as_bytes()
        ],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO sync_envelopes_seen (worksite_id, envelope_id, latest_ack_author) \
         VALUES (?1, ?2, ?3)",
        params![ws, planted("seen-id").as_bytes(), planted("ack-author")],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO sync_pending_approvals \
           (worksite_id, invite_id, invite_folder, dropbox_target, direct_request_hash, \
            direct_auth_public, approval_bytes) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            ws,
            planted("approval-id").as_bytes(),
            planted("approval-folder"),
            planted("approval-target"),
            planted("request-hash").as_bytes(),
            planted("auth-public").as_bytes(),
            planted("approval").as_bytes()
        ],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO sync_pending_invites \
           (worksite_id, invite_id, bootstrap_secret, dropbox_target, invite_folder, \
            request_bytes, delegation, ticket_text) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            ws,
            planted("invite-id").as_bytes(),
            planted("bootstrap-secret").as_bytes(),
            planted("invite-target"),
            planted("invite-folder"),
            planted("invite-request").as_bytes(),
            planted("delegation").as_bytes(),
            planted("ticket")
        ],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO sync_pending_envelopes (worksite_id, envelope_id, epoch, envelope_bytes) \
         VALUES (?1, ?2, 1, ?3)",
        params![
            ws,
            planted("held-id").as_bytes(),
            planted("held-envelope").as_bytes()
        ],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO sync_peer_activity (worksite_id, device_id, last_seen_at) \
         VALUES (?1, ?2, 1700000000)",
        params![ws, planted("peer-device")],
    )
    .unwrap();
}

/// The device identity, the Dropbox account, and join attempts that replace each Worksite and
/// none.
fn add_installation_secrets(
    conn: &Connection,
    worksite_a: &str,
    worksite_b: &str,
    secrets: &mut Vec<String>,
) {
    let mut planted = |label: &str| {
        let value = format!("planted-{label}");
        secrets.push(value.clone());
        value
    };
    conn.execute(
        "UPDATE sync_device_identity SET device_id = ?1, device_name = ?2, \
           ed25519_secret_key = ?3, x25519_secret_key = ?4",
        params![
            planted("device-id"),
            planted("device-name"),
            planted("signing-key").as_bytes(),
            planted("agreement-key").as_bytes()
        ],
    )
    .unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO sync_dropbox_account \
           (id, account_id, refresh_token, email, access_token) VALUES (1, ?1, ?2, ?3, ?4)",
        params![
            planted("account-id"),
            planted("refresh-token"),
            planted("account@example.test"),
            planted("access-token")
        ],
    )
    .unwrap();
    for (tag, replaces) in [
        ("replaces-a", Some(worksite_a)),
        ("replaces-b", Some(worksite_b)),
        ("replaces-none", None),
    ] {
        conn.execute(
            "INSERT INTO sync_join_attempts \
               (invite_id, request_bytes, client_key, onion_key, consent_hash, replace_worksite) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                planted(&format!("join-id-{tag}")).as_bytes(),
                planted(&format!("join-request-{tag}")).as_bytes(),
                planted(&format!("join-client-key-{tag}")).as_bytes(),
                planted(&format!("join-onion-key-{tag}")).as_bytes(),
                planted(&format!("join-consent-{tag}")).as_bytes(),
                replaces
            ],
        )
        .unwrap();
    }
}

/// Fills every table with rows for two synced Worksites, A and B.
fn fill(db: &Db) -> Filled {
    let ids = CounterId::new();
    let worksite_a = add_worksite(db, &ids, "a");
    let worksite_b = add_worksite(db, &ids, "b");
    let reply = wobble_core::actions::call(
        db,
        wobble_core::actions::Call {
            action: "saveSettings".to_owned(),
            input: json!({ "theme": "dark" }),
            worksite: None,
            locale: None,
        },
        &ids,
    );
    assert!(
        matches!(reply, wobble_core::actions::Reply::Done { .. }),
        "{reply:?}"
    );

    let conn = db.conn();
    enable_worksite_sync(conn, &worksite_a, SyncMode::DirectArti, None).unwrap();
    enable_worksite_sync(conn, &worksite_b, SyncMode::AlwaysAvailableDropbox, None).unwrap();
    let mut secrets = Vec::new();
    add_private_rows(conn, &worksite_a, "a", &mut secrets);
    add_private_rows(conn, &worksite_b, "b", &mut secrets);
    add_installation_secrets(conn, &worksite_a, &worksite_b, &mut secrets);

    for (table, _) in EXPECTED {
        let Some(condition) = of_worksite(table) else {
            continue;
        };
        for ws in [&worksite_a, &worksite_b] {
            let sql = format!("SELECT * FROM {table} WHERE {condition}");
            assert!(!rows(conn, &sql, &[ws]).is_empty(), "{table} lacks {ws}");
        }
    }
    assert_filled(conn);
    Filled {
        worksite_a,
        worksite_b,
        secrets,
    }
}

/// An encrypted database filled by `fill`, closed again.
fn filled_live(dir: &TempDir) -> (PathBuf, Filled) {
    let live = dir.0.join("workers.sqlite");
    let open_db = OpenDatabase::create(&live, secret()).unwrap();
    let filled = fill(open_db.db().unwrap());
    (live, filled)
}

fn next_secret() -> Secret {
    Secret::from_passphrase("passphrase-storage-operations-next").unwrap()
}

// ---- One test per operation, all 25 tables ----

#[test]
fn an_exported_copy_never_has_the_sync_secrets() {
    let dir = TempDir::new("ops-export");
    let (live, _) = filled_live(&dir);
    let (before, state) = {
        let open_db = OpenDatabase::open(&live, secret()).unwrap();
        let conn = open_db.db().unwrap().conn();
        assert_filled(conn);
        (snapshot(conn), sync_state_identity(conn))
    };
    let exported = dir.0.join("export.sqlite");
    export_backup(&live, &exported);

    let copy = open_keyed_readonly(&exported, Some(&secret())).unwrap();
    assert_tables(&copy, Operation::Export, &before);
    assert_disconnected(&copy, &state);
}

#[test]
fn restoring_a_full_copy_takes_its_records_and_leaves_its_sync_secrets_behind() {
    let dir = TempDir::new("ops-restore");
    let (live, filled) = filled_live(&dir);
    let mut open_db = OpenDatabase::open(&live, secret()).unwrap();
    open_db
        .db()
        .unwrap()
        .conn()
        .execute(
            "UPDATE schema_migrations SET applied_at = 'in the copy'",
            [],
        )
        .unwrap();
    // A passphrase change leaves a full copy, secrets included, under the old passphrase.
    let full_copy = open_db.rotate(&secret(), next_secret()).unwrap();
    let (copied, state) = {
        let copy = open_keyed_readonly(&full_copy, Some(&secret())).unwrap();
        assert_filled(&copy);
        (snapshot(&copy), sync_state_identity(&copy))
    };

    // Move the live database on, so that only the copy can supply what is compared.
    let db = open_db.db().unwrap();
    let ids = CounterId::new();
    send(
        db,
        &ids,
        "DELETE",
        "/api/worksite",
        Some(&filled.worksite_b),
        None,
    );
    let reply = wobble_core::actions::call(
        db,
        wobble_core::actions::Call {
            action: "saveSettings".to_owned(),
            input: json!({ "theme": "light" }),
            worksite: None,
            locale: None,
        },
        &ids,
    );
    assert!(
        matches!(reply, wobble_core::actions::Reply::Done { .. }),
        "{reply:?}"
    );
    db.conn()
        .execute("UPDATE schema_migrations SET applied_at = 'live'", [])
        .unwrap();
    assert_filled(db.conn());
    let moved_on = snapshot(db.conn());
    for (table, after) in EXPECTED {
        if matches!(after[Operation::RestoreFullCopy as usize], FromTheCopy) {
            assert_ne!(
                moved_on[table], copied[table],
                "{table} matches the copy already"
            );
        }
    }

    open_db.restore(&full_copy, Some(&secret()), false).unwrap();
    let conn = open_db.db().unwrap().conn();
    assert_tables(conn, Operation::RestoreFullCopy, &copied);
    assert_disconnected(conn, &state);
}

#[test]
fn a_passphrase_change_keeps_every_table_and_its_full_copy_keeps_the_sync_secrets() {
    let dir = TempDir::new("ops-rotate");
    let (live, _) = filled_live(&dir);
    let mut open_db = OpenDatabase::open(&live, secret()).unwrap();
    let conn = open_db.db().unwrap().conn();
    assert_filled(conn);
    let before = snapshot(conn);

    let full_copy = open_db.rotate(&secret(), next_secret()).unwrap();

    assert_tables(
        open_db.db().unwrap().conn(),
        Operation::PassphraseChange,
        &before,
    );
    let copy = open_keyed_readonly(&full_copy, Some(&secret())).unwrap();
    assert_tables(&copy, Operation::PassphraseChange, &before);
}

#[test]
fn deleting_a_worksite_takes_only_its_rows() {
    let dir = TempDir::new("ops-delete");
    let (live, filled) = filled_live(&dir);
    let open_db = OpenDatabase::open(&live, secret()).unwrap();
    let db = open_db.db().unwrap();
    assert_filled(db.conn());
    // Read before deleting: some tables reach their Worksite only through `workers`.
    let survivors: Snapshot = EXPECTED
        .iter()
        .map(|&(table, _)| {
            let found = match of_worksite(table) {
                Some(condition) => rows(
                    db.conn(),
                    &format!("SELECT * FROM {table} WHERE NOT COALESCE(({condition}), 0)"),
                    &[&filled.worksite_a],
                ),
                None => rows(db.conn(), &format!("SELECT * FROM {table}"), &[]),
            };
            (table, found)
        })
        .collect();

    send(
        db,
        &CounterId::new(),
        "DELETE",
        "/api/worksite",
        Some(&filled.worksite_a),
        None,
    );

    assert_tables(db.conn(), Operation::DeleteWorksite, &survivors);
    assert_eq!(count(db.conn(), "worksites"), 1);
}

#[test]
fn erase_empties_every_table_but_settings_and_migrations() {
    let dir = TempDir::new("ops-erase");
    let (live, _) = filled_live(&dir);
    let before = {
        let open_db = OpenDatabase::open(&live, secret()).unwrap();
        assert_filled(open_db.db().unwrap().conn());
        snapshot(open_db.db().unwrap().conn())
    };

    let erased = super::lifecycle::app_erase(&live, super::lifecycle::PASS);
    assert!(
        matches!(erased, wobble_core::actions::Reply::Done { .. }),
        "{erased:?}"
    );

    let open_db = OpenDatabase::open(&live, secret()).unwrap();
    assert_tables(open_db.db().unwrap().conn(), Operation::Erase, &before);
}

// ---- Raw bytes ----
//
// An encrypted file never shows a secret as raw bytes, whatever it holds, so these two run on
// an unencrypted fixture database, where a secret left in a row or a freed page would show.

fn filled_unencrypted(dir: &TempDir) -> (PathBuf, Db, Filled) {
    let live = dir.0.join("workers.sqlite");
    let db = Db::open_legacy_fixture(live.to_str().unwrap()).unwrap();
    let filled = fill(&db);
    db.conn()
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
    let bytes = std::fs::read(&live).unwrap();
    for planted in &filled.secrets {
        assert!(
            contains(&bytes, planted.as_bytes()),
            "{planted} is not in the source file"
        );
    }
    (live, db, filled)
}

/// The secrets found in the database file or any file SQLite keeps beside it.
fn secrets_in(database: &Path, secrets: &[String]) -> Vec<String> {
    let mut found = Vec::new();
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut file = database.as_os_str().to_owned();
        file.push(suffix);
        let bytes = match std::fs::read(&file) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && !suffix.is_empty() => {
                continue
            }
            Err(error) => panic!("{}: {error}", Path::new(&file).display()),
        };
        for planted in secrets {
            if contains(&bytes, planted.as_bytes()) {
                found.push(format!("{planted} in file{suffix}"));
            }
        }
    }
    found
}

#[test]
fn an_exported_copy_holds_no_planted_secret_as_raw_bytes() {
    let dir = TempDir::new("ops-export-bytes");
    let (_, db, filled) = filled_unencrypted(&dir);
    let exported = dir.0.join("export.sqlite");

    let reply = wobble_core::actions::call(
        &db,
        wobble_core::actions::Call {
            action: "backUp".to_owned(),
            input: json!({ "path": exported.to_str().unwrap() }),
            worksite: None,
            locale: None,
        },
        &CounterId::new(),
    );
    assert!(
        matches!(reply, wobble_core::actions::Reply::Done { .. }),
        "{reply:?}"
    );

    assert!(
        contains(&std::fs::read(&exported).unwrap(), b"Synthetic a One"),
        "the copy is readable bytes"
    );
    assert_eq!(secrets_in(&exported, &filled.secrets), Vec::<String>::new());
}

#[test]
fn erase_leaves_no_planted_secret_as_raw_bytes_in_the_live_files() {
    let dir = TempDir::new("ops-erase-bytes");
    let (live, db, filled) = filled_unencrypted(&dir);

    let erased = wobble_core::actions::call(
        &db,
        wobble_core::actions::Call {
            action: "erase".to_owned(),
            input: json!({ "confirm": "erase" }),
            worksite: None,
            locale: None,
        },
        &CounterId::new(),
    );
    assert!(
        matches!(erased, wobble_core::actions::Reply::Done { .. }),
        "{erased:?}"
    );

    assert_eq!(secrets_in(&live, &filled.secrets), Vec::<String>::new());
}
