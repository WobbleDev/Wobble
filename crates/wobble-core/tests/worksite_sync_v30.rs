//! Schema v30 / Wire Format v2 protocol metadata: device names, safety numbers, inspect
//! previews, open invite tickets, activity timestamps, account summaries and conflict branches.

use rusqlite::params;
use serde_json::{json, Value};
use wobble_core::db::{open_seeded, Db};
use wobble_core::handle::Request;
use wobble_core::id::RandomId;
use wobble_core::sync::api;
use wobble_core::sync::capture::{
    direct_request, direct_submission, load_current_epoch_material, load_device_identity,
    record_last_synced,
};
use wobble_core::sync::crypto::{
    branch_safety_number, join_safety_number, sanitize_device_name, DeviceIdentity,
    KeyRotationEnvelope,
};
use zeroize::Zeroizing;

fn req(method: &str, path: &str, ws: Option<&str>, body: Option<Value>) -> Request {
    Request {
        method: method.into(),
        path: path.into(),
        query: String::new(),
        headers: ws
            .map(|id| vec![("x-wobble-worksite".to_string(), id.to_string())])
            .unwrap_or_default(),
        body: body.map(|b| b.to_string()),
    }
}

fn status(db: &Db, ws: &str) -> Value {
    api::dispatch(
        db,
        &req("GET", "/api/sync/status", Some(ws), None),
        true,
        true,
    )
    .unwrap()
    .body
}

fn account(db: &Db) -> Value {
    api::dispatch(db, &req("GET", "/api/sync/account", None, None), true, true)
        .unwrap()
        .body
}

fn command(db: &Db, ws: Option<&str>, body: Value) -> Value {
    api::dispatch(db, &req("POST", "/api/sync", ws, Some(body)), true, true)
        .unwrap()
        .body
}

fn seeded() -> (Db, String) {
    let db = open_seeded(":memory:", &RandomId).unwrap();
    let ws = wobble_core::worksite_persistence::list_worksites(db.conn()).unwrap()[0]
        .id
        .clone();
    (db, ws)
}

#[test]
fn device_names_are_sanitized_and_renamed_across_registries() {
    assert_eq!(
        sanitize_device_name("  Ana\u{0007}'s\n laptop  "),
        "Ana's laptop"
    );
    let long: String = "ab".repeat(80);
    assert_eq!(sanitize_device_name(&long).chars().count(), 64);

    let (db, ws) = seeded();
    command(
        &db,
        Some(&ws),
        json!({"action": "enable", "mode": "direct_arti"}),
    );
    let renamed = command(
        &db,
        Some(&ws),
        json!({"action": "renameDevice", "name": "  Kitchen\n laptop  "}),
    );
    assert_eq!(renamed["pending"], false);
    let identity = load_device_identity(db.conn()).unwrap().unwrap();
    assert_eq!(identity.device_name, "Kitchen laptop");
    let status = status(&db, &ws);
    assert_eq!(status["deviceName"], "Kitchen laptop");
    assert_eq!(status["peers"][0]["deviceName"], "Kitchen laptop");
    assert_eq!(status["peers"][0]["thisComputer"], true);
    let invalid = api::dispatch(
        &db,
        &req(
            "POST",
            "/api/sync",
            Some(&ws),
            Some(json!({"action": "renameDevice", "name": "   "})),
        ),
        true,
        true,
    );
    match invalid {
        Err(error) => assert_eq!(error.code(), Some("sync_invalid_device_name")),
        Ok(response) => panic!("expected failure, got {:?}", response.body),
    }
    let account = account(&db);
    assert_eq!(account["deviceName"], "Kitchen laptop");
    assert_eq!(account["worksites"][0]["worksiteId"], ws);
    assert_eq!(account["worksites"][0]["activeCount"], 1);
}

#[test]
fn direct_invites_persist_ticket_safety_numbers_and_clear_on_request() {
    let (db, ws) = seeded();
    command(
        &db,
        Some(&ws),
        json!({"action": "enable", "mode": "direct_arti"}),
    );
    let invite_reply = command(&db, Some(&ws), json!({"action": "invite", "target": ""}));
    let ticket = invite_reply["ticket"].as_str().unwrap().to_string();
    assert!(ticket.starts_with("wobble-invite://"));

    let status_value = status(&db, &ws);
    let invite = &status_value["invites"][0];
    assert_eq!(invite["ticket"], ticket);
    assert_eq!(invite["requester"], Value::Null);

    let preview =
        command(&db, None, json!({"action": "inspect", "ticket": ticket}))["preview"].clone();
    assert_eq!(preview["mode"], "direct_arti");
    assert_eq!(preview["worksiteName"], "My Worksite");
    assert_eq!(preview["inviterName"], "This computer");
    assert_eq!(preview["expired"], false);

    let ticket_obj = wobble_core::sync::capture::Invite::decode(&Zeroizing::new(ticket)).unwrap();
    let request = direct_request(db.conn(), &ticket_obj).unwrap().0;
    let expected = join_safety_number(&request).unwrap();
    assert_eq!(expected.len(), 7);
    assert_eq!(&expected[3..4], " ");
    direct_submission(
        db.conn(),
        &ws,
        &ticket_obj.invite_id,
        &request.encode().unwrap(),
    )
    .unwrap();
    let after = status(&db, &ws);
    let invite = &after["invites"][0];
    assert_eq!(invite["ticket"], Value::Null);
    assert_eq!(invite["requester"], request.joiner_device_id);
    assert_eq!(invite["requesterName"], request.joiner_device_name);
    assert_eq!(invite["safetyNumber"], expected);
    assert_eq!(account(&db)["worksites"][0]["pendingRequests"], 1);

    let stored: Option<String> = db
        .conn()
        .query_row(
            "SELECT ticket_text FROM sync_pending_invites WHERE worksite_id=?1",
            [&ws],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stored, None);
}

#[test]
fn join_request_mac_binds_device_name_and_rejects_bad_names() {
    let (db, ws) = seeded();
    command(
        &db,
        Some(&ws),
        json!({"action": "enable", "mode": "direct_arti"}),
    );
    let invite_reply = command(&db, Some(&ws), json!({"action": "invite", "target": ""}));
    let ticket = wobble_core::sync::capture::Invite::decode(&Zeroizing::new(
        invite_reply["ticket"].as_str().unwrap().to_string(),
    ))
    .unwrap();
    let joiner = DeviceIdentity::generate_named("dev-j".into(), "Sam’s laptop".into()).unwrap();
    let request = wobble_core::sync::crypto::JoinRequest::create(
        ticket.worksite_tag,
        &joiner,
        &ticket.bootstrap_secret,
    )
    .unwrap();
    request
        .verify(&ticket.worksite_tag, &ticket.bootstrap_secret)
        .unwrap();
    let mut tampered = request.clone();
    tampered.joiner_device_name = "Other laptop".into();
    assert_eq!(
        tampered
            .verify(&ticket.worksite_tag, &ticket.bootstrap_secret)
            .unwrap_err()
            .code(),
        Some("sync_invalid_join_mac")
    );
}

#[test]
fn conflict_branches_have_safety_numbers_and_resolved_names() {
    let (db, ws) = seeded();
    command(
        &db,
        Some(&ws),
        json!({"action": "enable", "mode": "direct_arti"}),
    );
    api::seed_fixture_conflict(&db, &ws).unwrap();
    let value = status(&db, &ws);
    assert_eq!(value["lifecycleState"], "peer_conflict_halted");
    let branches = value["conflictBranches"].as_array().unwrap();
    assert_eq!(branches.len(), 2);
    for branch in branches {
        let id: [u8; 32] = api::parse_id(branch["branchId"].as_str().unwrap()).unwrap();
        assert_eq!(branch["safetyNumber"], branch_safety_number(&id));
        assert!(branch["safetyNumber"].as_str().unwrap().len() == 7);
        assert!(
            branch["signerDeviceName"].as_str().unwrap()
                != branch["signerDeviceId"].as_str().unwrap()
        );
        assert_eq!(branch["revokedDeviceNames"].as_array().unwrap().len(), 1);
        assert_ne!(
            branch["revokedDeviceNames"][0],
            branch["revokedDeviceIds"][0]
        );
    }
    // Adopting a stored branch resumes active editing.
    let adopted = command(
        &db,
        Some(&ws),
        json!({"action": "adopt", "branch": branches[0]["branchId"]}),
    );
    assert_eq!(adopted["pending"], false);
    assert_eq!(status(&db, &ws)["lifecycleState"], "active");
    let (_, _, _, registry) = load_current_epoch_material(db.conn(), &ws).unwrap();
    assert_eq!(registry.revoked_peer_names.len(), 1);
}

#[test]
fn activity_and_last_synced_round_trip_through_status() {
    let (db, ws) = seeded();
    command(
        &db,
        Some(&ws),
        json!({"action": "enable", "mode": "direct_arti"}),
    );
    record_last_synced(db.conn(), &ws).unwrap();
    let value = status(&db, &ws);
    assert!(value["lastSyncedAt"].is_number());
    assert_eq!(value["epoch"], 1);
    let id = value["peers"][0]["deviceId"].as_str().unwrap().to_string();
    db.conn()
        .execute(
            "INSERT OR REPLACE INTO sync_peer_activity (worksite_id, device_id, last_seen_at) VALUES (?1, ?2, ?3)",
            params![ws, id, 1_700_000_000],
        )
        .unwrap();
    assert_eq!(status(&db, &ws)["peers"][0]["lastSeenAt"], 1_700_000_000);
    let _ = (
        DeviceIdentity::generate("x".into()),
        KeyRotationEnvelope::decode,
    );
}

#[test]
fn v29_member_registry_blob_upgrades_to_v30_shape() {
    use serde::Serialize;
    use std::collections::{BTreeMap, BTreeSet};
    use wobble_core::sync::crypto::{MemberRegistry, PeerRecord};

    #[derive(Serialize)]
    struct LegacyPeer {
        device_id: String,
        ed25519_public_key: [u8; 32],
        x25519_public_key: [u8; 32],
        dropbox_account_id: Option<String>,
        arti_onion_address: Option<String>,
        arti_client_auth_public_key: Option<[u8; 32]>,
    }
    #[derive(Serialize)]
    struct LegacyRegistry {
        active_peers: BTreeMap<String, LegacyPeer>,
        revoked_device_ids: BTreeSet<String>,
        cutoffs: BTreeMap<String, Vec<u8>>,
    }

    let peer = DeviceIdentity::generate_named("dev-old".into(), "Old laptop".into()).unwrap();
    let mut active_peers = BTreeMap::new();
    active_peers.insert(
        "dev-old".to_string(),
        LegacyPeer {
            device_id: "dev-old".into(),
            ed25519_public_key: peer.ed25519_public_key(),
            x25519_public_key: peer.x25519_public_key(),
            dropbox_account_id: None,
            arti_onion_address: None,
            arti_client_auth_public_key: None,
        },
    );
    let legacy = LegacyRegistry {
        active_peers,
        revoked_device_ids: BTreeSet::from(["dev-gone".to_string()]),
        cutoffs: BTreeMap::new(),
    };
    let blob = postcard::to_allocvec(&legacy).unwrap();

    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE worksites (id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, committee_goal INTEGER NOT NULL DEFAULT 5);
         CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY NOT NULL, name TEXT NOT NULL, applied_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);
         INSERT INTO schema_migrations (version, name) VALUES (29, 'worksite-sync-tables');
         CREATE TABLE sync_device_identity (
           id INTEGER PRIMARY KEY CHECK (id = 1),
           device_id TEXT NOT NULL,
           ed25519_secret_key BLOB NOT NULL,
           x25519_secret_key BLOB NOT NULL,
           created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
         );
         CREATE TABLE sync_dropbox_account (
           id INTEGER PRIMARY KEY CHECK (id = 1),
           account_id TEXT NOT NULL,
           refresh_token TEXT NOT NULL,
           access_token TEXT,
           access_token_expires_at TEXT,
           updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
         );
         CREATE TABLE sync_worksite_state (
           worksite_id TEXT PRIMARY KEY NOT NULL,
           sync_mode TEXT NOT NULL DEFAULT 'off',
           lifecycle_state TEXT NOT NULL DEFAULT 'active',
           crdt_doc_blob BLOB NOT NULL DEFAULT X'',
           current_epoch INTEGER NOT NULL DEFAULT 0,
           current_epoch_id BLOB NOT NULL DEFAULT X'',
           epoch_keys_blob BLOB NOT NULL DEFAULT X'',
           member_registry_blob BLOB NOT NULL DEFAULT X'',
           dropbox_shared_folder_id TEXT,
           dropbox_cursor TEXT,
           arti_hs_nickname TEXT,
           arti_onion_secret_key BLOB,
           arti_client_auth_secret_key BLOB,
           peer_ack_frontiers_blob BLOB NOT NULL DEFAULT X'',
           last_compacted_frontier BLOB NOT NULL DEFAULT X'',
           enrollment_id BLOB NOT NULL DEFAULT X''
         );
         CREATE TABLE sync_pending_invites (
           worksite_id TEXT NOT NULL,
           invite_id BLOB NOT NULL,
           bootstrap_secret BLOB NOT NULL,
           dropbox_target TEXT,
           invite_folder TEXT,
           request_bytes BLOB,
           submitted INTEGER NOT NULL DEFAULT 0,
           delegation BLOB NOT NULL DEFAULT X'',
           created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
           PRIMARY KEY (worksite_id, invite_id)
         );
         INSERT INTO sync_worksite_state (worksite_id, sync_mode, member_registry_blob)
         VALUES ('ws', 'direct_arti', X'00');",
    )
    .unwrap();
    conn.execute(
        "UPDATE sync_worksite_state SET member_registry_blob = ?1 WHERE worksite_id='ws'",
        params![blob],
    )
    .unwrap();
    wobble_core::schema::apply_migrations(&conn).unwrap();
    let migrated: Vec<u8> = conn
        .query_row(
            "SELECT member_registry_blob FROM sync_worksite_state WHERE worksite_id='ws'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let registry: MemberRegistry = postcard::from_bytes(&migrated).unwrap();
    registry.validate().unwrap();
    let restored = registry.active_peers.get("dev-old").unwrap();
    let _ = PeerRecord {
        device_id: restored.device_id.clone(),
        device_name: restored.device_name.clone(),
        ..restored.clone()
    };
    assert_eq!(restored.device_name, "");
    assert!(registry.revoked_device_ids.contains("dev-gone"));
    assert!(registry.revoked_peer_names.is_empty());
    let version: i64 = conn
        .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(version, 30);
}
