//! Spike 1.5 lifecycle regressions: export stripping (B5), atomic sync lifecycle (C4),
//! `Erase all data` (C5), journal settling (H8) and restore cleanup (H9).

use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, Transaction, TransactionBehavior};
use serde_json::{json, Value};

use wobble_core::actions::fixtures::dispatch;
use wobble_core::db::{open_seeded, open_seeded_keyed, open_seeded_legacy_fixture, Db};
use wobble_core::handle::{App, Request};
use wobble_core::id::{CounterId, RandomId};
use wobble_core::key::{copy_db_keyed, open_keyed_readonly, settle_to_single_file, Secret};
use wobble_core::open_database::OpenDatabase;
use wobble_core::sync::capture::{
    apply_remote_key_rotation, bootstrap_joined_worksite, capture_worksite_mutation,
    enable_worksite_sync, load_current_epoch_material, save_device_identity,
    update_member_registry, ApplyRotationOutcome, EnrolledArtiKeys,
};
use wobble_core::sync::crdt::WorksiteCrdt;
use wobble_core::sync::crypto::{DeviceIdentity, EpochKey, KeyRotationEnvelope, MemberRegistry};
use wobble_core::sync::lifecycle::worksite_sync_status;
use wobble_core::sync::{LifecycleState, SyncMode};

pub(crate) const PASS: &str = "passphrase-lifecycle-test";

/// Every `sync_worksite_state` column that carries keys or transport state, with the SQL
/// predicate that is true once it has been cleared.
pub(crate) const CLEARED_COLUMNS: [(&str, &str); 14] = [
    ("epoch_keys_blob", "length(epoch_keys_blob) = 0"),
    ("enrollment_id", "length(enrollment_id) = 0"),
    ("member_registry_blob", "length(member_registry_blob) = 0"),
    ("crdt_doc_blob", "length(crdt_doc_blob) = 0"),
    ("current_epoch", "current_epoch = 0"),
    ("current_epoch_id", "length(current_epoch_id) = 0"),
    (
        "last_compacted_frontier",
        "length(last_compacted_frontier) = 0",
    ),
    (
        "peer_ack_frontiers_blob",
        "length(peer_ack_frontiers_blob) = 0",
    ),
    (
        "dropbox_shared_folder_id",
        "dropbox_shared_folder_id IS NULL",
    ),
    ("dropbox_cursor", "dropbox_cursor IS NULL"),
    ("arti_hs_nickname", "arti_hs_nickname IS NULL"),
    ("arti_onion_secret_key", "arti_onion_secret_key IS NULL"),
    (
        "arti_client_auth_secret_key",
        "arti_client_auth_secret_key IS NULL",
    ),
    ("last_synced_at", "last_synced_at IS NULL"),
];

pub(crate) struct TempDir(pub(crate) PathBuf);

impl TempDir {
    pub(crate) fn new(label: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("wobble-sync-life-{label}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn secret() -> Secret {
    Secret::from_passphrase(PASS).unwrap()
}

pub(crate) fn request(
    method: &str,
    path: &str,
    worksite_id: Option<&str>,
    body: Option<Value>,
) -> Request {
    let mut headers = Vec::new();
    if let Some(id) = worksite_id {
        headers.push(("x-wobble-worksite".to_owned(), id.to_owned()));
    }
    if body.is_some() {
        headers.push(("content-type".to_owned(), "application/json".to_owned()));
    }
    Request {
        method: method.to_owned(),
        path: path.to_owned(),
        query: String::new(),
        headers,
        body: body.map(|b| b.to_string()),
    }
}

fn first_worksite_id(conn: &Connection) -> String {
    conn.query_row("SELECT id FROM worksites LIMIT 1", [], |r| r.get(0))
        .unwrap()
}

pub(crate) fn count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

fn has_table(conn: &Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
        params![table],
        |r| r.get::<_, i64>(0),
    )
    .unwrap()
        == 1
}

fn uncleared_columns(conn: &Connection) -> Vec<&'static str> {
    CLEARED_COLUMNS
        .iter()
        .filter(|(_, cleared)| {
            conn.query_row(
                &format!("SELECT COUNT(*) FROM sync_worksite_state WHERE NOT ({cleared})"),
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
                > 0
        })
        .map(|(name, _)| *name)
        .collect()
}

/// Fills every per-Worksite sync table and column with non-empty values.
fn populate_sync_state(conn: &Connection, worksite_id: &str) {
    conn.execute(
        "UPDATE sync_worksite_state SET dropbox_shared_folder_id = 'ns-canary', \
           dropbox_cursor = 'cursor-canary', arti_hs_nickname = 'nick-canary', \
           arti_onion_secret_key = X'0A', arti_client_auth_secret_key = X'0B', \
           peer_ack_frontiers_blob = X'00', last_compacted_frontier = X'02', \
           last_synced_at = 1700000000 \
         WHERE worksite_id = ?1",
        params![worksite_id],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO sync_key_rotations (worksite_id, epoch, epoch_id, prev_epoch_id, envelope_bytes, previous_folder) \
         VALUES (?1, 9, X'09', X'08', X'07','old-folder-canary')",
        params![worksite_id],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO sync_envelopes_seen (worksite_id, envelope_id,delta_for_gc) VALUES (?1, X'CAFE',1)",
        params![worksite_id],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO sync_outbox (envelope_id, worksite_id, envelope_bytes) VALUES (X'BEEF', ?1, X'01')",
        params![worksite_id],
    )
    .unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO sync_dropbox_account (id, account_id, refresh_token, email) \
         VALUES (1, 'dbid:canary', 'refresh-canary', 'canary@example.test')",
        [],
    )
    .unwrap();
    conn.execute(
        "UPDATE sync_device_identity SET device_name = 'Canary laptop'",
        [],
    )
    .unwrap();
    conn.execute("INSERT OR REPLACE INTO sync_peer_activity (worksite_id, device_id, last_seen_at) VALUES (?1, 'dev-canary', 1700000000)", [worksite_id]).unwrap();
    conn.execute("INSERT INTO sync_pending_invites(worksite_id,invite_id,bootstrap_secret,dropbox_target,invite_folder,submitted,ticket_text)
                VALUES(?1,X'01',X'02','target-canary','invite-folder-canary',1,'wobble-invite://canary')",[worksite_id]).unwrap();
    conn.execute(
        "INSERT INTO sync_pending_envelopes(worksite_id,envelope_id,epoch,envelope_bytes)
                VALUES(?1,X'03',1,CAST('held-canary' AS BLOB))",
        [worksite_id],
    )
    .unwrap();
    conn.execute("INSERT INTO sync_pending_approvals(worksite_id,invite_id,invite_folder,dropbox_target,approval_bytes)
                VALUES(?1,X'04','approval-folder-canary','dbid:canary',CAST('approval-canary' AS BLOB))",[worksite_id]).unwrap();
}

/// An encrypted live database with one fully populated synced Worksite.
fn synced_live(dir: &TempDir) -> (PathBuf, String) {
    let live = dir.0.join("workers.sqlite");
    let open_db = OpenDatabase::create(&live, secret()).unwrap();
    let ids = CounterId::new();
    let db = open_db.db().unwrap();
    let ws = dispatch(db, &request("POST", "/api/worksite", None, None), &ids).body["worksite"]
        ["id"]
        .as_str()
        .unwrap()
        .to_owned();
    enable_worksite_sync(db.conn(), &ws, SyncMode::DirectArti, None).unwrap();
    populate_sync_state(db.conn(), &ws);
    (live, ws)
}

pub(crate) fn app_post(live: &Path, path: &str, body: Value) -> wobble_core::handle::Response {
    let ids = CounterId::new();
    let app = App::locked(live.to_str().unwrap());
    let unlock = app.call(
        wobble_core::actions::Call {
            action: "unlock".to_owned(),
            input: json!({ "passphrase": PASS }),
            worksite: None,
            locale: None,
        },
        &ids,
    );
    assert!(
        matches!(unlock, wobble_core::actions::Reply::Done { .. }),
        "{unlock:?}"
    );
    app.handle(&request("POST", path, None, Some(body)), &ids)
}

pub(crate) fn app_erase(live: &Path, passphrase: &str) -> wobble_core::actions::Reply {
    let ids = CounterId::new();
    let app = App::locked(live.to_str().unwrap());
    let unlock = app.call(
        wobble_core::actions::Call {
            action: "unlock".to_owned(),
            input: json!({ "passphrase": passphrase }),
            worksite: None,
            locale: None,
        },
        &ids,
    );
    assert!(
        matches!(unlock, wobble_core::actions::Reply::Done { .. }),
        "{unlock:?}"
    );
    app.call(
        wobble_core::actions::Call {
            action: "erase".to_owned(),
            input: json!({ "confirm": "erase" }),
            worksite: None,
            locale: None,
        },
        &ids,
    )
}

fn db_erase(db: &Db, ids: &CounterId) -> wobble_core::actions::Reply {
    wobble_core::actions::call(
        db,
        wobble_core::actions::Call {
            action: "erase".to_owned(),
            input: json!({ "confirm": "erase" }),
            worksite: None,
            locale: None,
        },
        ids,
    )
}

pub(crate) fn export_backup(live: &Path, destination: &Path) {
    let backup = app_post(
        live,
        "/api/backup",
        json!({ "path": destination.to_str().unwrap() }),
    );
    assert_eq!(backup.status, 200, "{:?}", backup.body);
}

fn assert_stripped(conn: &Connection, ws: &str) {
    assert_eq!(uncleared_columns(conn), Vec::<&str>::new());
    for table in [
        "sync_device_identity",
        "sync_dropbox_account",
        "sync_outbox",
        "sync_key_rotations",
        "sync_envelopes_seen",
        "sync_pending_invites",
        "sync_pending_envelopes",
        "sync_pending_approvals",
        "sync_peer_activity",
    ] {
        assert!(has_table(conn, table), "{table} is missing");
        assert_eq!(count(conn, table), 0, "{table} still has rows");
    }
    assert_eq!(
        worksite_sync_status(conn, ws).unwrap().1,
        LifecycleState::DisconnectedAfterRestore
    );
}

// ---- B5 ----

#[test]
fn b5_export_backup_strips_epoch_keys_and_sync_metadata() {
    let dir = TempDir::new("b5-export");
    let (live, ws) = synced_live(&dir);
    let backup = dir.0.join("backup.sqlite");
    export_backup(&live, &backup);

    let copy = open_keyed_readonly(&backup, Some(&secret())).unwrap();
    assert_stripped(&copy, &ws);
    let free: i64 = copy
        .query_row("PRAGMA freelist_count", [], |r| r.get(0))
        .unwrap();
    assert_eq!(free, 0, "the export must be vacuumed");
}

#[test]
fn b5_pre_erase_copy_strips_sync_data() {
    let dir = TempDir::new("b5-erase");
    let (live, ws) = synced_live(&dir);
    let wobble_core::actions::Reply::Done { value: erased, .. } = app_erase(&live, PASS) else {
        panic!("erase failed");
    };
    let copy_path = PathBuf::from(erased["safetyCopyPath"].as_str().unwrap());
    let copy = open_keyed_readonly(&copy_path, Some(&secret())).unwrap();
    assert_stripped(&copy, &ws);
}

#[test]
fn b5_rotation_copy_keeps_sync_state() {
    let dir = TempDir::new("b5-rotation");
    let (live, _) = synced_live(&dir);
    let mut open_db = OpenDatabase::open(&live, secret()).unwrap();
    let copy_path = open_db
        .rotate(
            &secret(),
            Secret::from_passphrase("passphrase-lifecycle-next").unwrap(),
        )
        .unwrap();
    let copy = open_keyed_readonly(&copy_path, Some(&secret())).unwrap();
    let live_conn = open_db.db().unwrap().conn();
    for conn in [&copy, live_conn] {
        assert_eq!(uncleared_columns(conn).len(), CLEARED_COLUMNS.len());
        for table in [
            "sync_device_identity",
            "sync_dropbox_account",
            "sync_outbox",
            "sync_key_rotations",
            "sync_pending_invites",
            "sync_pending_envelopes",
            "sync_pending_approvals",
            "sync_envelopes_seen",
            "sync_peer_activity",
        ] {
            assert!(count(conn, table) > 0, "{table} was emptied by rotation");
        }
    }
}

#[test]
fn b5_restored_backup_rehydrates_when_sync_is_enabled_again() {
    let dir = TempDir::new("b5-rehydrate");
    let (live, ws) = synced_live(&dir);
    {
        let open_db = OpenDatabase::open(&live, secret()).unwrap();
        let created = dispatch(
            open_db.db().unwrap(),
            &request(
                "POST",
                "/api/workers",
                Some(&ws),
                Some(json!({ "name": "Rehydrate Canary" })),
            ),
            &CounterId::new(),
        );
        assert!(created.status < 300, "{:?}", created.body);
    }
    let backup = dir.0.join("backup.sqlite");
    export_backup(&live, &backup);

    let mut open_db = OpenDatabase::open(&live, secret()).unwrap();
    open_db.restore(&backup, Some(&secret()), false).unwrap();
    let conn = open_db.db().unwrap().conn();
    enable_worksite_sync(conn, &ws, SyncMode::AlwaysAvailableDropbox, None).unwrap();
    assert_eq!(
        worksite_sync_status(conn, &ws).unwrap(),
        (SyncMode::AlwaysAvailableDropbox, LifecycleState::Active)
    );
    let blob: Vec<u8> = conn
        .query_row(
            "SELECT crdt_doc_blob FROM sync_worksite_state WHERE worksite_id = ?1",
            params![ws],
            |r| r.get(0),
        )
        .unwrap();
    let raw = WorksiteCrdt::from_bytes(&blob)
        .unwrap()
        .extract_raw_state()
        .unwrap();
    assert!(format!("{:?}", raw.workers).contains("Rehydrate Canary"));
}

// ---- C4 ----

struct Peers {
    db: Db,
    ws: String,
    remote: DeviceIdentity,
    epoch_id: [u8; 32],
    epoch_key: EpochKey,
    registry: MemberRegistry,
}

/// A synced Worksite whose registry holds this device and one remote peer.
fn two_peers() -> Peers {
    let ids = CounterId::new();
    let db = open_seeded(":memory:", &ids).unwrap();
    let ws = first_worksite_id(db.conn());
    let local_identity = DeviceIdentity::generate("dev-local".to_owned()).unwrap();
    save_device_identity(db.conn(), &local_identity).unwrap();
    enable_worksite_sync(db.conn(), &ws, SyncMode::AlwaysAvailableDropbox, None).unwrap();
    let remote = DeviceIdentity::generate("dev-remote".to_owned()).unwrap();
    let (_, epoch_id, epoch_key, mut registry) =
        load_current_epoch_material(db.conn(), &ws).unwrap();
    registry
        .add_peer(remote.peer_record(None, None, None))
        .unwrap();
    update_member_registry(db.conn(), &ws, &registry).unwrap();
    Peers {
        db,
        ws,
        remote,
        epoch_id,
        epoch_key,
        registry,
    }
}

#[test]
fn c4_failed_rotation_leaves_no_trace() {
    let peers = two_peers();
    let conn = peers.db.conn();
    let (_, bytes, _) = KeyRotationEnvelope::seal(
        &peers.ws,
        1,
        vec![peers.epoch_id],
        2,
        &peers.remote,
        &EpochKey::generate().unwrap(),
        &peers.registry,
        &[],
        Vec::new(),
        None,
    )
    .unwrap();
    conn.execute_batch(
        "CREATE TEMP TRIGGER fail_state BEFORE UPDATE ON sync_worksite_state \
         BEGIN SELECT RAISE(ABORT, 'injected'); END;",
    )
    .unwrap();
    assert!(apply_remote_key_rotation(conn, &peers.ws, &bytes).is_err());
    assert_eq!(count(conn, "sync_key_rotations"), 0);

    conn.execute_batch("DROP TRIGGER fail_state;").unwrap();
    let retried = apply_remote_key_rotation(conn, &peers.ws, &bytes).unwrap();
    assert!(
        matches!(retried, ApplyRotationOutcome::Advanced { new_epoch: 2, .. }),
        "{retried:?}"
    );
}

#[test]
fn c4_failed_enable_leaves_no_trace() {
    let ids = CounterId::new();
    let db = open_seeded(":memory:", &ids).unwrap();
    let ws = first_worksite_id(db.conn());
    db.conn()
        .execute_batch(
            "CREATE TEMP TRIGGER fail_outbox BEFORE INSERT ON sync_outbox \
             BEGIN SELECT RAISE(ABORT, 'injected'); END;",
        )
        .unwrap();
    assert!(enable_worksite_sync(db.conn(), &ws, SyncMode::DirectArti, None).is_err());
    assert_eq!(count(db.conn(), "sync_worksite_state"), 0);
    assert_eq!(count(db.conn(), "sync_device_identity"), 0);
    assert!(db.conn().is_autocommit());
}

struct Joiner {
    db: Db,
    identity: DeviceIdentity,
    snapshot: Vec<u8>,
}

/// A second installation that does not yet have the Worksite.
fn joiner(source: &Peers) -> Joiner {
    let db = open_seeded(":memory:", &RandomId).unwrap();
    let identity = DeviceIdentity::generate("dev-joiner".to_owned()).unwrap();
    save_device_identity(db.conn(), &identity).unwrap();
    let snapshot = source
        .db
        .conn()
        .query_row(
            "SELECT crdt_doc_blob FROM sync_worksite_state WHERE worksite_id = ?1",
            params![source.ws],
            |r| r.get(0),
        )
        .unwrap();
    Joiner {
        db,
        identity,
        snapshot,
    }
}

fn bootstrap(
    conn: &Connection,
    source: &Peers,
    mode: SyncMode,
    registry: &MemberRegistry,
    snapshot: &[u8],
) -> wobble_core::Result<()> {
    bootstrap_joined_worksite(
        conn,
        &source.ws,
        mode,
        1,
        source.epoch_id,
        &source.epoch_key,
        registry,
        snapshot,
        None,
        None,
    )
}

#[test]
fn c4_failed_bootstrap_leaves_no_trace() {
    let source = two_peers();
    let target = joiner(&source);
    let conn = target.db.conn();
    let before = count(conn, "worksites");
    conn.execute_batch(
        "CREATE TEMP TRIGGER fail_state BEFORE INSERT ON sync_worksite_state \
         BEGIN SELECT RAISE(ABORT, 'injected'); END;",
    )
    .unwrap();
    assert!(bootstrap(
        conn,
        &source,
        SyncMode::AlwaysAvailableDropbox,
        &source.registry,
        &target.snapshot
    )
    .is_err());
    assert_eq!(count(conn, "worksites"), before);
    assert!(conn.is_autocommit());
}

#[test]
fn c4_bootstrap_rejects_off_mode() {
    let source = two_peers();
    let target = joiner(&source);
    assert!(bootstrap(
        target.db.conn(),
        &source,
        SyncMode::Off,
        &source.registry,
        &target.snapshot
    )
    .is_err());
}

#[test]
fn c4_bootstrap_refuses_an_existing_worksite() {
    let source = two_peers();
    let snapshot = joiner(&source).snapshot;
    source
        .db
        .conn()
        .execute(
            "UPDATE worksites SET name = 'Keep Me' WHERE id = ?1",
            params![source.ws],
        )
        .unwrap();
    assert!(bootstrap(
        source.db.conn(),
        &source,
        SyncMode::AlwaysAvailableDropbox,
        &source.registry,
        &snapshot
    )
    .is_err());
    let name: String = source
        .db
        .conn()
        .query_row(
            "SELECT name FROM worksites WHERE id = ?1",
            params![source.ws],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(name, "Keep Me");
}

#[test]
fn c4_bootstrap_keeps_the_enrolled_arti_key() {
    let source = two_peers();
    let target = joiner(&source);
    let client_auth_secret = [7u8; 32];
    let enrolled =
        x25519_dalek::PublicKey::from(&x25519_dalek::StaticSecret::from(client_auth_secret))
            .to_bytes();
    let mut registry = source.registry.clone();
    registry
        .add_peer(target.identity.peer_record(None, None, Some(enrolled)))
        .unwrap();
    let join = |keys: Option<&EnrolledArtiKeys>| {
        bootstrap_joined_worksite(
            target.db.conn(),
            &source.ws,
            SyncMode::DirectArti,
            1,
            source.epoch_id,
            &source.epoch_key,
            &registry,
            &target.snapshot,
            None,
            keys,
        )
    };
    assert!(join(None).is_err(), "an enrolled key must not be replaced");
    join(Some(&EnrolledArtiKeys {
        client_auth_secret_key: zeroize::Zeroizing::new(client_auth_secret),
        onion_secret_key: None,
    }))
    .unwrap();
    let stored: Vec<u8> = target
        .db
        .conn()
        .query_row(
            "SELECT arti_client_auth_secret_key FROM sync_worksite_state WHERE worksite_id = ?1",
            params![source.ws],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stored, client_auth_secret.to_vec());
}

#[test]
fn c4_enable_again_resets_per_worksite_sync_rows() {
    let peers = two_peers();
    let conn = peers.db.conn();
    assert_eq!(
        enable_worksite_sync(conn, &peers.ws, SyncMode::AlwaysAvailableDropbox, None)
            .unwrap_err()
            .code(),
        Some("sync_already_active")
    );
    populate_sync_state(conn, &peers.ws);
    conn.execute(
        "UPDATE sync_worksite_state SET lifecycle_state='needs_relink'",
        [],
    )
    .unwrap();
    enable_worksite_sync(conn, &peers.ws, SyncMode::AlwaysAvailableDropbox, None).unwrap();

    let leftover: Vec<&str> = uncleared_columns(conn)
        .into_iter()
        .filter(|name| {
            matches!(
                *name,
                "dropbox_cursor" | "peer_ack_frontiers_blob" | "last_compacted_frontier"
            )
        })
        .collect();
    assert_eq!(leftover, Vec::<&str>::new());
    assert_eq!(count(conn, "sync_key_rotations"), 0);
    assert_eq!(
        count(conn, "sync_envelopes_seen"),
        1,
        "only the new snapshot"
    );
    assert_eq!(
        count(conn, "sync_outbox"),
        1,
        "only the new initial snapshot"
    );
    for table in [
        "sync_pending_invites",
        "sync_pending_envelopes",
        "sync_pending_approvals",
    ] {
        assert_eq!(count(conn, table), 0);
    }
}

#[test]
fn c4_capture_requires_a_transaction() {
    let peers = two_peers();
    let conn = peers.db.conn();
    assert!(capture_worksite_mutation(conn, &peers.ws, |crdt| {
        crdt.set_worksite_meta("Outside", 1)
    })
    .is_err());

    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate).unwrap();
    assert!(capture_worksite_mutation(&tx, &peers.ws, |crdt| {
        crdt.set_worksite_meta("Inside", 1)
    })
    .unwrap()
    .is_some());
    tx.commit().unwrap();
}

// ---- C5 ----

pub(crate) fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn c5_erase_leaves_no_secret_or_worker_bytes_in_the_live_files() {
    let dir = TempDir::new("c5-scan");
    let path = dir.0.join("workers.sqlite");
    let ids = CounterId::new();
    let db = open_seeded_legacy_fixture(path.to_str().unwrap(), &ids).unwrap();
    let ws = first_worksite_id(db.conn());
    let ed_canary = *b"ERASE_ED25519_CANARY_DO_NOT_KEEP";
    let identity = DeviceIdentity::from_raw("dev-erase".to_owned(), ed_canary, [3u8; 32]);
    save_device_identity(db.conn(), &identity).unwrap();
    let created = dispatch(
        &db,
        &request(
            "POST",
            "/api/workers",
            Some(&ws),
            Some(json!({ "name": "ERASE_WORKER_CANARY_NAME" })),
        ),
        &ids,
    );
    assert!(created.status < 300, "{:?}", created.body);
    enable_worksite_sync(db.conn(), &ws, SyncMode::AlwaysAvailableDropbox, None).unwrap();
    populate_sync_state(db.conn(), &ws);
    db.conn()
        .execute(
            "UPDATE sync_worksite_state SET epoch_keys_blob = ?1",
            params![b"ERASE_EPOCH_KEY_CANARY_BYTES".as_slice()],
        )
        .unwrap();

    let erased = db_erase(&db, &ids);
    assert!(
        matches!(erased, wobble_core::actions::Reply::Done { .. }),
        "{erased:?}"
    );

    for table in [
        "sync_pending_invites",
        "sync_pending_envelopes",
        "sync_pending_approvals",
        "sync_envelopes_seen",
        "sync_key_rotations",
    ] {
        assert_eq!(count(db.conn(), table), 0);
    }
    let mut found = Vec::new();
    for suffix in ["", "-wal"] {
        let mut file = path.clone().into_os_string();
        file.push(suffix);
        let bytes = std::fs::read(PathBuf::from(file)).unwrap_or_default();
        for needle in [
            ed_canary.as_slice(),
            b"old-folder-canary",
            b"target-canary",
            b"invite-folder-canary",
            b"held-canary",
            b"approval-canary",
            b"ERASE_WORKER_CANARY_NAME",
            b"ERASE_EPOCH_KEY_CANARY_BYTES",
        ] {
            if contains(&bytes, needle) {
                found.push(format!(
                    "workers.sqlite{suffix}: {}",
                    String::from_utf8_lossy(needle)
                ));
            }
        }
    }
    assert_eq!(found, Vec::<String>::new());
}

#[test]
fn c5_erase_overwrites_rows_already_checkpointed_into_the_main_file() {
    let dir = TempDir::new("c5-main");
    let path = dir.0.join("workers.sqlite");
    let ids = CounterId::new();
    let db = open_seeded_legacy_fixture(path.to_str().unwrap(), &ids).unwrap();
    let ws = first_worksite_id(db.conn());
    enable_worksite_sync(db.conn(), &ws, SyncMode::AlwaysAvailableDropbox, None).unwrap();
    db.conn()
        .execute(
            "UPDATE sync_worksite_state SET epoch_keys_blob = ?1",
            params![b"ERASE_EPOCH_KEY_CANARY_BYTES".as_slice()],
        )
        .unwrap();
    db.conn()
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
    assert!(contains(
        &std::fs::read(&path).unwrap(),
        b"ERASE_EPOCH_KEY_CANARY_BYTES"
    ));

    let erased = db_erase(&db, &ids);
    assert!(
        matches!(erased, wobble_core::actions::Reply::Done { .. }),
        "{erased:?}"
    );
    db.conn()
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
    assert!(!contains(
        &std::fs::read(&path).unwrap(),
        b"ERASE_EPOCH_KEY_CANARY_BYTES"
    ));
}

#[test]
fn c5_erase_reports_the_original_sqlite_error() {
    let dir = TempDir::new("c5-error");
    let (live, _) = synced_live(&dir);
    {
        let open_db = OpenDatabase::open(&live, secret()).unwrap();
        open_db
            .db()
            .unwrap()
            .conn()
            .execute_batch(
                "CREATE TRIGGER fail_identity BEFORE DELETE ON sync_dropbox_account \
                 WHEN (SELECT COUNT(*) FROM worksites) = 0 \
                 BEGIN SELECT RAISE(ABORT, 'canary-erase-failure'); END;",
            )
            .unwrap();
    }
    let erased = app_erase(&live, PASS);
    let wobble_core::actions::Reply::Failed(failure) = erased else {
        panic!("expected erase failure, got {erased:?}");
    };
    assert!(
        failure.message.contains("canary-erase-failure"),
        "{}",
        failure.message
    );
    let open_db = OpenDatabase::open(&live, secret()).unwrap();
    assert!(
        count(open_db.db().unwrap().conn(), "worksites") > 0,
        "the erase rolled back"
    );
}

// ---- H8 ----

#[test]
fn h8_settle_refuses_a_database_it_cannot_take_out_of_wal() {
    let dir = TempDir::new("h8-journal");
    let path = dir.0.join("workers.sqlite");
    let ids = CounterId::new();
    let held = open_seeded_keyed(path.to_str().unwrap(), Some(&secret()), &ids).unwrap();
    assert!(settle_to_single_file(&path, Some(&secret())).is_err());
    drop(held);
    settle_to_single_file(&path, Some(&secret())).unwrap();
    for suffix in ["-wal", "-shm"] {
        let mut sidecar = path.clone().into_os_string();
        sidecar.push(suffix);
        assert!(!PathBuf::from(sidecar).exists(), "{suffix} remains");
    }
}

// ---- H9 ----

/// Restores a full copy (secrets included) that also holds an unsynced Worksite row.
fn restore_full_copy(dir: &TempDir) -> (OpenDatabase, String) {
    let (live, ws) = synced_live(dir);
    let mut open_db = OpenDatabase::open(&live, secret()).unwrap();
    open_db
        .db()
        .unwrap()
        .conn()
        .execute_batch(
            "INSERT INTO worksites (id, name, committee_goal) VALUES ('ws-off', 'Unsynced', 1); \
             INSERT INTO sync_worksite_state (worksite_id, sync_mode, lifecycle_state) \
             VALUES ('ws-off', 'off', 'needs_relink');",
        )
        .unwrap();
    let next = "passphrase-lifecycle-next";
    let full_copy = open_db
        .rotate(&secret(), Secret::from_passphrase(next).unwrap())
        .unwrap();
    open_db.restore(&full_copy, Some(&secret()), false).unwrap();
    (open_db, ws)
}

#[test]
fn h9_restore_clears_every_sync_column() {
    let dir = TempDir::new("h9-columns");
    let (open_db, ws) = restore_full_copy(&dir);
    assert_stripped(open_db.db().unwrap().conn(), &ws);
}

#[test]
fn h9_restore_reactivates_unsynced_rows() {
    let dir = TempDir::new("h9-off");
    let (open_db, _) = restore_full_copy(&dir);
    assert_eq!(
        worksite_sync_status(open_db.db().unwrap().conn(), "ws-off").unwrap(),
        (SyncMode::Off, LifecycleState::Active)
    );
}

// ---- Erase strips older safety copies ----

const EPOCH_CANARY: &[u8] = b"OLDER_COPY_EPOCH_KEY_CANARY_42";

fn epoch_blob_holds_canary(conn: &Connection) -> bool {
    conn.query_row(
        "SELECT COUNT(*) FROM sync_worksite_state WHERE instr(epoch_keys_blob, ?1) > 0",
        params![EPOCH_CANARY],
        |r| r.get::<_, i64>(0),
    )
    .unwrap()
        > 0
}

fn plant_epoch_canary(live: &Path) {
    let open_db = OpenDatabase::open(live, secret()).unwrap();
    open_db
        .db()
        .unwrap()
        .conn()
        .execute(
            "UPDATE sync_worksite_state SET epoch_keys_blob = ?1",
            params![EPOCH_CANARY],
        )
        .unwrap();
}

fn sibling(live: &Path, tail: &str) -> PathBuf {
    let mut path = std::fs::canonicalize(live).unwrap().into_os_string();
    path.push(tail);
    PathBuf::from(path)
}

#[test]
fn erase_strips_sync_keys_from_every_older_safety_copy() {
    let dir = TempDir::new("erase-older");
    let (live, ws) = synced_live(&dir);
    plant_epoch_canary(&live);
    // One full copy of every kind, secrets included, as the live file held them.
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(86_400);
    let copies: Vec<PathBuf> = [
        "auto",
        "erase",
        "restore",
        "rotation",
        "conversion",
        "create",
        "upgrade",
    ]
    .iter()
    .map(|kind| {
        let copy = sibling(&live, &format!(".pre-{kind}-20260101T000000.sqlite"));
        copy_db_keyed(&live, Some(&secret()), &copy, Some(&secret())).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&copy)
            .unwrap()
            .set_modified(old)
            .unwrap();
        copy
    })
    .collect();

    let wobble_core::actions::Reply::Done { value: erased, .. } = app_erase(&live, PASS) else {
        panic!("erase failed");
    };
    assert!(erased.get("unstrippedSafetyCopies").is_none());

    for copy in &copies {
        let conn = open_keyed_readonly(copy, Some(&secret())).unwrap();
        assert!(!epoch_blob_holds_canary(&conn), "{}", copy.display());
        assert_stripped(&conn, &ws);
        assert!(count(&conn, "worksites") > 0, "the data itself is kept");
        let free: i64 = conn
            .query_row("PRAGMA freelist_count", [], |r| r.get(0))
            .unwrap();
        assert_eq!(free, 0, "{}", copy.display());
        assert_eq!(
            std::fs::metadata(copy).unwrap().modified().unwrap(),
            old,
            "pruning orders copies by this"
        );
    }
    let undo = PathBuf::from(erased["safetyCopyPath"].as_str().unwrap());
    let undo = open_keyed_readonly(&undo, Some(&secret())).unwrap();
    assert!(count(&undo, "worksites") > 0);
}

#[test]
fn erase_deletes_the_older_copies_it_cannot_open() {
    let dir = TempDir::new("erase-old-pass");
    let (live, _) = synced_live(&dir);
    plant_epoch_canary(&live);
    let next = "passphrase-lifecycle-next";
    let rotation_copy = OpenDatabase::open(&live, secret())
        .unwrap()
        .rotate(&secret(), Secret::from_passphrase(next).unwrap())
        .unwrap();
    let older_erase = sibling(&live, ".pre-erase-20260101T000000.sqlite");
    copy_db_keyed(
        &rotation_copy,
        Some(&secret()),
        &older_erase,
        Some(&secret()),
    )
    .unwrap();
    // Files that are not safety copies are never Erase's to remove, old passphrase or not.
    let own_export = sibling(&live, ".my-backup.sqlite");
    copy_db_keyed(
        &rotation_copy,
        Some(&secret()),
        &own_export,
        Some(&secret()),
    )
    .unwrap();
    let export_before = std::fs::read(&own_export).unwrap();

    let wobble_core::actions::Reply::Done { value: erased, .. } = app_erase(&live, next) else {
        panic!("erase failed");
    };

    assert!(!rotation_copy.exists(), "made before the passphrase change");
    assert!(!older_erase.exists(), "made before the passphrase change");
    assert!(erased.get("unstrippedSafetyCopies").is_none());
    assert_eq!(std::fs::read(&own_export).unwrap(), export_before);
    let undo = PathBuf::from(erased["safetyCopyPath"].as_str().unwrap());
    let next = Secret::from_passphrase(next).unwrap();
    let undo = open_keyed_readonly(&undo, Some(&next)).unwrap();
    assert!(count(&undo, "worksites") > 0, "the undo copy is kept");
}
