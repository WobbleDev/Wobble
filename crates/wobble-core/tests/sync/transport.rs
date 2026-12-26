use wobble_core::{
    db::{open_seeded, Db},
    id::RandomId,
    sync::{capture::*, crypto::*, lifecycle::worksite_sync_status, LifecycleState, SyncMode},
    Result,
};
use zeroize::Zeroizing;
const MODE: SyncMode = SyncMode::AlwaysAvailableDropbox;
fn peer(id: &str) -> Db {
    let db = open_seeded(":memory:", &RandomId).unwrap();
    save_device_identity(db.conn(), &DeviceIdentity::generate(id.into()).unwrap()).unwrap();
    db
}
fn founder() -> (Db, String) {
    let db = peer("a");
    let ws: String = db
        .conn()
        .query_row("SELECT id FROM worksites LIMIT 1", [], |r| r.get(0))
        .unwrap();
    enable_worksite_sync_on_db(&db, &ws, MODE, Some("12".into())).unwrap();
    (db, ws)
}
fn enroll(a: &Db, ws: &str, b: &Db) -> (Invite, JoinRequest, JoinApproval) {
    let ticket = create_join_invite(a.conn(), ws).unwrap();
    let ticket = Invite::decode(&ticket.encode().unwrap()).unwrap();
    assert!(ticket.check_submission(ticket.submit_by).is_err());
    let mut request = JoinRequest::create_with_transport(
        ticket.worksite_tag,
        &load_device_identity(b.conn()).unwrap().unwrap(),
        &ticket.bootstrap_secret,
        Some([5; 32]),
        None,
    )
    .unwrap();
    request = JoinRequest::decode(&request.encode().unwrap()).unwrap();
    let mut bad = request.clone();
    bad.arti_client_auth_public_key = None;
    assert!(bad
        .verify(&ticket.worksite_tag, &ticket.bootstrap_secret)
        .is_err());
    let approval = approve_join_request(a.conn(), ws, ticket.invite_id, &request).unwrap();
    assert_eq!(
        DataEnvelope::decode(&approval.payload.encrypted_snapshot)
            .unwrap()
            .header
            .kind,
        DataEnvelopeKind::Snapshot
    );
    let mut bytes = approval.encode().unwrap();
    bytes.push(0);
    assert!(JoinApproval::decode(&bytes).is_err());
    bytes.pop();
    (ticket, request, JoinApproval::decode(&bytes).unwrap())
}
fn join(a: &Db, ws: &str, b: &Db) {
    let (ticket, request, approval) = enroll(a, ws, b);
    join_from_approval_on_db(b, &ticket, &request, &approval, None).unwrap();
}
fn edit(db: &Db, ws: &str, name: &str) -> Result<Option<[u8; 32]>> {
    let tx = db.conn().unchecked_transaction()?;
    tx.execute("UPDATE worksites SET name=?2 WHERE id=?1", [ws, name])?;
    let id = capture_worksite_mutation(&tx, ws, |doc| doc.set_worksite_name(name))?;
    tx.commit()?;
    Ok(id)
}
fn name(db: &Db, ws: &str) -> String {
    db.conn()
        .query_row("SELECT name FROM worksites WHERE id=?1", [ws], |r| r.get(0))
        .unwrap()
}
fn pending(db: &Db, ws: &str) -> Vec<OutboxEntry> {
    list_pending_outbox(db.conn(), ws, 32).unwrap()
}

#[test]
fn membership_rotation_propagates_and_echo_skips_projection() {
    let (a, ws) = founder();
    let (b, c) = (peer("b"), peer("c"));
    join(&a, &ws, &c);
    join(&a, &ws, &b);
    let rotation = pending(&a, &ws)
        .into_iter()
        .find(|e| KeyRotationEnvelope::decode(&e.bytes).is_ok_and(|r| r.payload.new_epoch == 3))
        .unwrap();
    apply_remote_key_rotation_on_db(&c, &ws, &rotation.bytes).unwrap();
    assert_eq!(
        list_synced_worksites(c.conn()).unwrap()[0]
            .dropbox_shared_folder_id
            .as_deref(),
        Some("12")
    );
    edit(&b, &ws, "Shared").unwrap();
    let delta = &pending(&b, &ws)[0].bytes;
    assert_eq!(
        apply_remote_data_envelope(b.conn(), &ws, delta).unwrap(),
        ApplyDataOutcome::Duplicate
    );
    c.conn().execute_batch("CREATE TEMP TRIGGER fail_seen BEFORE INSERT ON sync_envelopes_seen BEGIN SELECT RAISE(ABORT,'fail'); END;").unwrap();
    assert!(apply_remote_data_envelope(c.conn(), &ws, delta).is_err());
    assert_ne!(name(&c, &ws), "Shared");
    c.conn().execute_batch("DROP TRIGGER fail_seen").unwrap();
    apply_remote_data_envelope(c.conn(), &ws, delta).unwrap();
    assert_eq!(name(&c, &ws), "Shared");
    assert!(compute_f_ack(c.conn(), &ws).unwrap().is_none());
    for p in [&a, &b] {
        apply_peer_ack(c.conn(), &ws, &seal_peer_ack(p.conn(), &ws).unwrap()).unwrap();
    }
    let f = compute_f_ack(c.conn(), &ws).unwrap().unwrap();
    assert!(try_compact_local_history_at_f_ack(c.conn(), &ws, &f).unwrap());
}

#[test]
fn revocation_reseals_queued_edits_and_disables_the_removed_peer() {
    let (a, ws) = founder();
    let b = peer("b");
    join(&a, &ws, &b);
    let (epoch, head, key, registry) = load_current_epoch_material(b.conn(), &ws).unwrap();
    edit(&a, &ws, "Private").unwrap();
    edit(&b, &ws, "Local").unwrap();
    let rotation = revoke_peer_and_rotate_on_db(&a, &ws, "b", Some("13".into())).unwrap();
    let delta = pending(&a, &ws)
        .into_iter()
        .find(|e| {
            DataEnvelope::decode(&e.bytes).is_ok_and(|d| d.header.kind == DataEnvelopeKind::Delta)
        })
        .unwrap();
    assert!(DataEnvelope::open(&delta.bytes, &ws, epoch, &head, &key, &registry).is_err());
    let (epoch, head, new_key, registry) = load_current_epoch_material(a.conn(), &ws).unwrap();
    assert!(DataEnvelope::open(&delta.bytes, &ws, epoch, &head, &key, &registry).is_err());
    DataEnvelope::open(&delta.bytes, &ws, epoch, &head, &new_key, &registry).unwrap();
    assert_eq!(
        apply_remote_key_rotation_on_db(&b, &ws, &rotation).unwrap(),
        ApplyRotationOutcome::SelfRevoked
    );
    assert_eq!(
        worksite_sync_status(b.conn(), &ws).unwrap().1,
        LifecycleState::Revoked
    );
    assert!(edit(&b, &ws, "Still local").unwrap().is_none());
    assert!(pending(&b, &ws).is_empty());
}

#[test]
fn relink_and_snapshot_are_verified_and_atomic() {
    let (a, ws) = founder();
    let b = peer("b");
    let (ticket, request, approval) = enroll(&a, &ws, &b);
    b.conn()
        .execute(
            "INSERT INTO worksites(id,name,committee_goal) VALUES(?1,'Old',1)",
            [&ws],
        )
        .unwrap();
    b.conn().execute("INSERT INTO sync_worksite_state(worksite_id,sync_mode,lifecycle_state) VALUES(?1,'always_available_dropbox','disconnected_after_restore')",[&ws]).unwrap();
    let mut bad = approval.clone();
    bad.payload.encrypted_snapshot.clear();
    assert!(relink_restored_worksite_on_db(&b, &ticket, &request, &bad, None).is_err());
    assert_eq!(name(&b, &ws), "Old");
    relink_restored_worksite_on_db(&b, &ticket, &request, &approval, None).unwrap();
    edit(&a, &ws, "Recovered").unwrap();
    let snapshot = seal_snapshot(a.conn(), &ws).unwrap();
    assert!(apply_remote_snapshot_on_db(&b, &ws, &snapshot[1..]).is_err());
    apply_remote_snapshot_on_db(&b, &ws, &snapshot).unwrap();
    assert_eq!(name(&b, &ws), "Recovered");
    assert_eq!(
        apply_remote_snapshot_on_db(&b, &ws, &snapshot).unwrap(),
        ApplyDataOutcome::Duplicate
    );
}

#[test]
fn persistence_retry_disable_and_halt_guards() {
    let (a, ws) = founder();
    let conn = a.conn();
    save_dropbox_account(
        conn,
        &DropboxAccount {
            account_id: "dbid:a".into(),
            refresh_token: Zeroizing::new("fixture".into()),
            email: None,
        },
    )
    .unwrap();
    assert_eq!(
        *load_dropbox_account(conn).unwrap().unwrap().refresh_token,
        "fixture"
    );
    clear_dropbox_account(conn).unwrap();
    assert!(load_dropbox_account(conn).unwrap().is_none());
    update_dropbox_sync_metadata(conn, &ws, Some("42"), Some("cursor")).unwrap();
    assert_eq!(
        list_synced_worksites(conn).unwrap()[0]
            .dropbox_cursor
            .as_deref(),
        Some("cursor")
    );
    let id = pending(&a, &ws)[0].envelope_id;
    record_outbox_retry(conn, &ws, &id, 42).unwrap();
    assert_eq!(pending(&a, &ws)[0].next_retry_at, Some(42));
    mark_outbox_delivered(conn, &ws, &id).unwrap();
    assert!(pending(&a, &ws).is_empty());
    conn.execute(
        "UPDATE sync_worksite_state SET lifecycle_state='peer_conflict_halted'",
        [],
    )
    .unwrap();
    assert!(edit(&a, &ws, "Private").unwrap().is_some());
    assert_eq!(name(&a, &ws), "Private");
    assert!(list_synced_worksites(conn).unwrap().is_empty());
    resolve_peer_conflict_on_db(&a, &ws, ConflictResolution::LocalOnly).unwrap();
    assert!(edit(&a, &ws, "Offline").unwrap().is_none());
    enable_worksite_sync_on_db(&a, &ws, SyncMode::DirectArti, None).unwrap();
    assert!(!disable_worksite_sync_on_db(&a, &ws).unwrap());
    assert!(list_synced_worksites(conn).unwrap().is_empty());
}

#[test]
fn approval_survives_until_delivery_and_cascades_on_delete() {
    let (a, ws) = founder();
    let (ticket, _, approval) = enroll(&a, &ws, &peer("b"));
    let conn = a.conn();
    let row = list_pending_approvals(conn, &ws).unwrap().pop().unwrap();
    assert_eq!(row.bytes, approval.encode().unwrap());
    assert_eq!(row.folder.as_deref(), Some("12"));
    mark_approval_delivered(conn, &ws, &ticket.invite_id).unwrap();
    assert!(list_pending_approvals(conn, &ws).unwrap().is_empty());
    enroll(&a, &ws, &peer("c"));
    conn.execute("DELETE FROM worksites WHERE id=?1", [&ws])
        .unwrap();
    assert!(list_pending_approvals(conn, &ws).unwrap().is_empty());
}

#[test]
fn enrollment_and_repair_keep_the_history_offline_edits_build_on() {
    let (a, ws) = founder();
    let (_, _, approval) = enroll(&a, &ws, &peer("b"));
    let (epoch, id, key, registry) = load_current_epoch_material(a.conn(), &ws).unwrap();
    let mode = |bytes: &[u8]| {
        let (_, body, _) = DataEnvelope::open(bytes, &ws, epoch, &id, &key, &registry).unwrap();
        loro::LoroDoc::decode_import_blob_meta(&body.crdt_bytes, true)
            .unwrap()
            .mode
    };
    assert!(matches!(
        mode(&approval.payload.encrypted_snapshot),
        loro::EncodedBlobMode::Snapshot
    ));
    assert!(matches!(
        mode(&seal_snapshot(a.conn(), &ws).unwrap()),
        loro::EncodedBlobMode::Snapshot
    ));
    assert!(seal_ack_if_drained(a.conn(), &ws).unwrap().is_none());
}

#[test]
fn revoked_authors_cannot_extend_the_cutoff() {
    let (a, ws) = founder();
    let b = peer("b");
    join(&a, &ws, &b);
    edit(&b, &ws, "Held back").unwrap();
    let bytes = pending(&b, &ws).remove(0).bytes;
    revoke_peer_and_rotate_on_db(&a, &ws, "b", Some("13".into())).unwrap();
    let registry = load_current_epoch_material(a.conn(), &ws).unwrap().3;
    assert!(!loro::VersionVector::decode(&registry.cutoffs["b"])
        .unwrap()
        .is_empty());
    let err = apply_remote_data_envelope_on_db(&a, &ws, &bytes).unwrap_err();
    assert_eq!(err.code(), Some("sync_unauthorized_author"));
    assert_ne!(name(&a, &ws), "Held back");
}

/// A change `from` makes, which `to` reads from the folder. Answers its file.
fn deliver(from: &Db, to: &[&Db], ws: &str, name: &str) -> [u8; 32] {
    edit(from, ws, name).unwrap();
    let sent = pending(from, ws).pop().unwrap();
    mark_outbox_delivered(from.conn(), ws, &sent.envelope_id).unwrap();
    for db in to {
        apply_remote_data_envelope_on_db(db, ws, &sent.bytes).unwrap();
    }
    sent.envelope_id
}
fn copy(from: &Db, to: &Db, ws: &str, replaced: &[[u8; 32]]) -> [u8; 32] {
    let bytes = seal_replacement(from.conn(), ws, replaced).unwrap();
    apply_remote_snapshot_on_db(to, ws, &bytes).unwrap();
    *blake3::hash(&bytes).as_bytes()
}

#[test]
fn a_file_is_needed_until_a_copy_replaces_it() {
    let (a, ws) = founder();
    let b = peer("b");
    join(&a, &ws, &b);
    let needed = |db: &Db, id| needed_files(db.conn(), &ws).unwrap().contains(&id);
    let none = needed_files(b.conn(), &ws).unwrap();
    assert!(none.is_empty(), "B's first copy was never in the folder");

    let one = deliver(&a, &[&b], &ws, "One");
    assert!(needed(&b, one) && needed(&a, one));
    let read = copy(&a, &b, &ws, &[]);
    assert!(needed(&b, one));
    assert!(needed(&b, read), "a copy, which a new device may need");

    // B's own change in the meantime does not matter.
    let two = deliver(&b, &[], &ws, "Two");
    let last = copy(&a, &b, &ws, &[one, read]);
    assert!(!needed(&b, one) && !needed(&a, one) && !needed(&b, read));
    assert!(needed(&b, two) && needed(&b, last));
}

#[test]
fn the_longest_standing_device_tidies_the_folder() {
    let (a, ws) = founder();
    let [b, c, d] = ["b", "c", "d"].map(peer);
    for joiner in [&d, &b, &c] {
        join(&a, &ws, joiner);
    }
    let tidies = || {
        let all = [(&a, "a"), (&b, "b"), (&c, "c"), (&d, "d")];
        let mut who = all.to_vec();
        who.retain(|(db, _)| tidies_folder(db.conn(), &ws).unwrap());
        who.into_iter().map(|(_, id)| id).collect::<Vec<_>>()
    };
    let rotate = |from: &Db, to: &[&Db]| {
        for sent in pending(from, &ws) {
            for db in to {
                let _ = apply_remote_key_rotation_on_db(db, &ws, &sent.bytes);
            }
        }
    };
    assert_eq!(tidies(), ["a"]);
    rotate(&a, &[&b, &c, &d]);
    assert_eq!(tidies(), ["a"]);

    revoke_peer_and_rotate_on_db(&b, &ws, "a", Some("13".into())).unwrap();
    rotate(&b, &[&c, &d]);
    assert_eq!(tidies(), ["a", "d"], "A has not heard");
}

#[test]
fn whoever_wrote_a_change_need_not_confirm_it() {
    let (a, ws) = founder();
    let b = peer("b");
    join(&a, &ws, &b);
    let one = deliver(&a, &[&b], &ws, "One");
    apply_peer_ack(b.conn(), &ws, &seal_peer_ack(a.conn(), &ws).unwrap()).unwrap();
    let two = deliver(&a, &[&b], &ws, "Two");
    assert!(compact_for_gc(b.conn(), &ws, &[one, two]).unwrap());

    // Of what B wrote, A has said nothing.
    let three = deliver(&b, &[&a], &ws, "Three");
    assert!(!compact_for_gc(b.conn(), &ws, &[three]).unwrap());
    deliver(&a, &[&b], &ws, "Four");
    assert!(!compact_for_gc(b.conn(), &ws, &[three]).unwrap());
}

/// Its first copy may hold values that everyone else has since dropped.
#[test]
fn a_new_device_clears_the_history_it_joined_with() {
    let (a, ws) = founder();
    let b = peer("b");
    edit(&a, &ws, "Before").unwrap();
    edit(&a, &ws, "After").unwrap();
    join(&a, &ws, &b);
    apply_peer_ack(b.conn(), &ws, &seal_peer_ack(a.conn(), &ws).unwrap()).unwrap();
    let ids = gc_candidates(b.conn(), &ws).unwrap();
    assert_eq!(ids.len(), 1);
    assert!(compact_for_gc(b.conn(), &ws, &ids).unwrap());
}
