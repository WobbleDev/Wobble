//! Spike 1.5 regressions for key rotation (B1, B2, B3), registry and key hardening (B4),
//! envelope size and compression limits (H1) and joining (H5).

use wobble_core::db::{open_seeded, Db};
use wobble_core::id::CounterId;
use wobble_core::sync::capture::{
    apply_remote_data_envelope_on_db, apply_remote_key_rotation, approve_join_request,
    create_join_invite, enable_worksite_sync, load_crdt, load_current_epoch_material,
    save_device_identity, update_member_registry, ApplyRotationOutcome, Invite,
};
use wobble_core::sync::crypto::{
    decompress_zstd_capped, seal_epoch_key_for_recipient, BootstrapSecret, DataEnvelope,
    DataEnvelopeKind, DeviceIdentity, EpochKey, InviterDelegation, JoinApproval, JoinRequest,
    KeyRotationEnvelope, MemberRegistry, MAX_DELTA_DECOMPRESSED_BYTES,
};
use wobble_core::sync::lifecycle::worksite_sync_status;
use wobble_core::sync::{LifecycleState, SyncMode};

fn identity(id: &str) -> DeviceIdentity {
    DeviceIdentity::generate(id.to_owned()).unwrap()
}

/// One installation's synced database: a fork point at epoch 1 whose registry holds every peer.
struct Node {
    db: Db,
    ws: String,
    epoch_id: [u8; 32],
    epoch_key: EpochKey,
    registry: MemberRegistry,
}

impl Node {
    /// `local` is this device; `others` are the remote peers.
    fn new(local: &DeviceIdentity, others: &[&DeviceIdentity]) -> Self {
        let db = open_seeded(":memory:", &CounterId::new()).unwrap();
        let ws: String = db
            .conn()
            .query_row("SELECT id FROM worksites LIMIT 1", [], |r| r.get(0))
            .unwrap();
        save_device_identity(db.conn(), local).unwrap();
        enable_worksite_sync(db.conn(), &ws, SyncMode::AlwaysAvailableDropbox, None).unwrap();
        let (_, epoch_id, epoch_key, mut registry) =
            load_current_epoch_material(db.conn(), &ws).unwrap();
        for peer in others {
            registry
                .add_peer(peer.peer_record(None, None, None))
                .unwrap();
        }
        update_member_registry(db.conn(), &ws, &registry).unwrap();
        Self {
            db,
            ws,
            epoch_id,
            epoch_key,
            registry,
        }
    }

    /// A second installation holding the same Worksite at the same fork point.
    fn twin(&self, local: &DeviceIdentity) -> Self {
        let db = open_seeded(":memory:", &CounterId::new()).unwrap();
        save_device_identity(db.conn(), local).unwrap();
        // Copy the worksite's sync row, keys and registry included.
        let columns = [
            "worksite_id",
            "sync_mode",
            "lifecycle_state",
            "crdt_doc_blob",
            "current_epoch",
            "current_epoch_id",
            "epoch_keys_blob",
            "member_registry_blob",
        ];
        let row: Vec<rusqlite::types::Value> = self
            .db
            .conn()
            .query_row(
                &format!("SELECT {} FROM sync_worksite_state", columns.join(", ")),
                [],
                |r| (0..columns.len()).map(|i| r.get(i)).collect(),
            )
            .unwrap();
        db.conn()
            .execute(
                &format!(
                    "INSERT INTO sync_worksite_state ({}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                    columns.join(", ")
                ),
                rusqlite::params_from_iter(row),
            )
            .unwrap();
        let changes: Vec<Vec<u8>> = self
            .db
            .conn()
            .prepare("SELECT change_bytes FROM sync_doc_changes ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        for change in changes {
            db.conn()
                .execute(
                    "INSERT INTO sync_doc_changes (worksite_id, change_bytes) VALUES (?1, ?2)",
                    rusqlite::params![self.ws, change],
                )
                .unwrap();
        }
        Self {
            db,
            ws: self.ws.clone(),
            epoch_id: self.epoch_id,
            epoch_key: self.epoch_key.clone(),
            registry: self.registry.clone(),
        }
    }

    fn apply(&self, bytes: &[u8]) -> wobble_core::Result<ApplyRotationOutcome> {
        apply_remote_key_rotation(self.db.conn(), &self.ws, bytes)
    }

    fn head(&self) -> (u64, [u8; 32]) {
        let (epoch, id, _, _) = load_current_epoch_material(self.db.conn(), &self.ws).unwrap();
        (epoch, id)
    }

    fn lifecycle(&self) -> LifecycleState {
        worksite_sync_status(self.db.conn(), &self.ws).unwrap().1
    }

    /// A rotation of the fork point by `signer`, revoking `revoked`.
    fn branch(&self, signer: &DeviceIdentity, revoked: &[&DeviceIdentity]) -> (Vec<u8>, [u8; 32]) {
        let mut registry = self.registry.clone();
        for peer in revoked {
            registry.revoke_peer(&peer.device_id);
        }
        rotate(&self.ws, 1, self.epoch_id, 2, signer, &registry, revoked)
    }
}

fn rotate(
    ws: &str,
    prev: u64,
    prev_id: [u8; 32],
    new: u64,
    signer: &DeviceIdentity,
    registry: &MemberRegistry,
    revoked: &[&DeviceIdentity],
) -> (Vec<u8>, [u8; 32]) {
    let revoked: Vec<String> = revoked.iter().map(|p| p.device_id.clone()).collect();
    let (_, bytes, id) = KeyRotationEnvelope::seal(
        ws,
        prev,
        vec![prev_id],
        new,
        signer,
        &EpochKey::generate().unwrap(),
        registry,
        &revoked,
        Vec::new(),
        None,
    )
    .unwrap();
    (bytes, id)
}

// ---- B1 ----

#[test]
fn b1_a_skipped_epoch_is_rejected() {
    let (a, b) = (identity("dev-a"), identity("dev-b"));
    let node = Node::new(&a, &[&b]);
    let (bytes, _) = rotate(&node.ws, 1, node.epoch_id, 7, &b, &node.registry, &[]);
    assert!(node.apply(&bytes).is_err());
    assert_eq!(node.head(), (1, node.epoch_id));
}

#[test]
fn b1_a_wrong_parent_id_is_rejected() {
    let (a, b) = (identity("dev-a"), identity("dev-b"));
    let node = Node::new(&a, &[&b]);
    let (bytes, _) = rotate(&node.ws, 1, [9u8; 32], 2, &b, &node.registry, &[]);
    assert!(node.apply(&bytes).is_err());
    assert_eq!(node.head(), (1, node.epoch_id));
}

#[test]
fn b1_an_epoch_beyond_i64_cannot_brick_the_worksite() {
    let (a, b) = (identity("dev-a"), identity("dev-b"));
    let node = Node::new(&a, &[&b]);
    let (bytes, _) = rotate(
        &node.ws,
        1,
        node.epoch_id,
        u64::MAX,
        &b,
        &node.registry,
        &[],
    );
    assert!(node.apply(&bytes).is_err());
    assert_eq!(node.head(), (1, node.epoch_id));
}

#[test]
fn b1_a_revoked_peer_cannot_act_from_an_old_epoch() {
    let (a, b, c) = (identity("dev-a"), identity("dev-b"), identity("dev-c"));
    let node = Node::new(&a, &[&b, &c]);
    let (revoke_c, id_2) = node.branch(&a, &[&c]);
    node.apply(&revoke_c).unwrap();
    let mut registry = node.registry.clone();
    registry.revoke_peer(&c.device_id);
    let (next, id_3) = rotate(&node.ws, 2, id_2, 3, &a, &registry, &[]);
    node.apply(&next).unwrap();

    let (stale, _) = node.branch(&c, &[&b]);
    assert!(node.apply(&stale).is_err());
    assert_eq!(node.lifecycle(), LifecycleState::Active);
    assert_eq!(node.head(), (3, id_3));
}

// ---- B2 ----

#[test]
fn b2_trailing_bytes_do_not_make_a_second_rotation() {
    let (a, b) = (identity("dev-a"), identity("dev-b"));
    let node = Node::new(&a, &[&b]);
    let (mut bytes, id) = node.branch(&b, &[]);
    node.apply(&bytes).unwrap();
    bytes.push(0);
    assert!(node.apply(&bytes).is_err());
    assert_eq!(node.head(), (2, id));
}

/// Rewrites the one-byte varint at `index` as two bytes holding the same value.
fn overlong_varint(bytes: &[u8], index: usize) -> Vec<u8> {
    assert!(bytes[index] < 0x80);
    let mut out = bytes.to_vec();
    out[index] |= 0x80;
    out.insert(index + 1, 0);
    out
}

#[test]
fn b2_an_overlong_varint_does_not_make_a_second_rotation() {
    let (a, b) = (identity("dev-a"), identity("dev-b"));
    let node = Node::new(&a, &[&b]);
    let (bytes, id) = node.branch(&b, &[]);
    node.apply(&bytes).unwrap();
    // payload: magic[4], format_version, then the worksite_id length varint.
    assert!(node.apply(&overlong_varint(&bytes, 5)).is_err());
    assert_eq!(node.head(), (2, id));
}

#[test]
fn b2_one_signer_with_two_branches_halts() {
    let (a, b, c) = (identity("dev-a"), identity("dev-b"), identity("dev-c"));
    let node = Node::new(&a, &[&b, &c]);
    let (first, _) = node.branch(&b, &[]);
    let (second, _) = node.branch(&b, &[&c]);
    node.apply(&first).unwrap();
    let outcome = node.apply(&second).unwrap();
    assert!(
        matches!(outcome, ApplyRotationOutcome::ConflictHalted { .. }),
        "{outcome:?}"
    );
    assert_eq!(node.lifecycle(), LifecycleState::PeerConflictHalted);
}

#[test]
fn b2_a_late_sibling_never_moves_the_head() {
    let (a, b) = (identity("dev-a"), identity("dev-b"));
    let node = Node::new(&a, &[&b]);
    let (first, id_2) = node.branch(&a, &[]);
    node.apply(&first).unwrap();
    let (next, id_3) = rotate(&node.ws, 2, id_2, 3, &a, &node.registry, &[]);
    node.apply(&next).unwrap();

    let (late, _) = node.branch(&b, &[]);
    let _ = node.apply(&late);
    assert_eq!(node.head(), (3, id_3));
}

// ---- B3 ----

#[test]
fn b3_mutual_revocation_of_two_peers_halts_on_the_revoked_side() {
    let (a, b) = (identity("dev-a"), identity("dev-b"));
    let node = Node::new(&a, &[&b]);
    let (mine, _) = node.branch(&a, &[&b]);
    let (theirs, _) = node.branch(&b, &[&a]);
    node.apply(&mine).unwrap();
    let outcome = node.apply(&theirs).unwrap();
    assert!(
        matches!(
            outcome,
            ApplyRotationOutcome::ConflictHalted {
                reason: "mutual_peer_revocation",
                ..
            }
        ),
        "{outcome:?}"
    );
    assert_eq!(node.lifecycle(), LifecycleState::PeerConflictHalted);
    use wobble_core::sync::capture::{resolve_peer_conflict_on_db, ConflictResolution};
    let head = node.head().1;
    assert!(
        resolve_peer_conflict_on_db(&node.db, &node.ws, ConflictResolution::Adopt([0; 32]))
            .is_err()
    );
    resolve_peer_conflict_on_db(&node.db, &node.ws, ConflictResolution::Adopt(head)).unwrap();
    assert_eq!(node.lifecycle(), LifecycleState::Active);
}

#[test]
fn b3_a_three_way_conflict_halts_in_every_arrival_order() {
    let (a, b, c) = (identity("dev-a"), identity("dev-b"), identity("dev-c"));
    let (d, z) = (identity("dev-d"), identity("dev-z"));
    let origin = Node::new(&z, &[&a, &b, &c, &d]);
    let branches = [
        origin.branch(&a, &[]).0,
        origin.branch(&b, &[&d]).0,
        origin.branch(&c, &[&a]).0,
    ];
    let mut merged = Vec::new();
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let node = origin.twin(&z);
        for index in order {
            let _ = node.apply(&branches[index]);
        }
        if node.lifecycle() != LifecycleState::PeerConflictHalted {
            merged.push(order);
        }
    }
    assert!(merged.is_empty(), "not halted for orders {merged:?}");
}

#[test]
fn b3_only_the_elected_peer_merges_and_others_accept_it() {
    let (a, b, c) = (identity("dev-a"), identity("dev-b"), identity("dev-c"));
    let observer = Node::new(&c, &[&a, &b]);
    let elected = observer.twin(&a);
    let (first, _) = observer.branch(&a, &[]);
    let (second, _) = observer.branch(&b, &[]);

    observer.apply(&first).unwrap();
    observer.apply(&second).unwrap();
    assert_eq!(observer.head().0, 2, "a non-elected peer must not merge");

    elected.apply(&first).unwrap();
    elected.apply(&second).unwrap();
    assert_eq!(elected.head().0, 3);
    let merge: Vec<u8> = elected
        .db
        .conn()
        .query_row(
            "SELECT envelope_bytes FROM sync_key_rotations WHERE epoch = 3",
            [],
            |r| r.get(0),
        )
        .unwrap();
    observer.apply(&merge).unwrap();
    assert_eq!(observer.head(), elected.head());
}

#[test]
fn b3_a_merge_by_a_peer_that_was_not_elected_is_rejected() {
    let (a, b, c) = (identity("dev-a"), identity("dev-b"), identity("dev-c"));
    let node = Node::new(&c, &[&a, &b]);
    let (first, first_id) = node.branch(&a, &[]);
    let (second, second_id) = node.branch(&b, &[]);
    node.apply(&first).unwrap();
    node.apply(&second).unwrap();
    let (_, merge, _) = KeyRotationEnvelope::seal(
        &node.ws,
        2,
        vec![first_id, second_id],
        3,
        &b,
        &EpochKey::generate().unwrap(),
        &node.registry,
        &[],
        Vec::new(),
        None,
    )
    .unwrap();
    let error = node.apply(&merge).unwrap_err();
    assert_eq!(error.code(), Some("sync_unauthorized_signer"));
    assert_eq!(node.head(), (2, first_id));
}

#[test]
fn b3_a_late_branch_that_enrolls_someone_halts_after_the_merge() {
    let (a, b, c) = (identity("dev-a"), identity("dev-b"), identity("dev-c"));
    let node = Node::new(&a, &[&b, &c]);
    node.apply(&node.branch(&a, &[]).0).unwrap();
    node.apply(&node.branch(&b, &[]).0).unwrap();
    let mut registry = node.registry.clone();
    registry
        .add_peer(identity("dev-n").peer_record(None, None, None))
        .unwrap();
    let (late, _) = rotate(&node.ws, 1, node.epoch_id, 2, &c, &registry, &[]);
    let outcome = node.apply(&late).unwrap();
    assert!(
        matches!(
            outcome,
            ApplyRotationOutcome::ConflictHalted {
                reason: "late_concurrent_enrollment",
                ..
            }
        ),
        "{outcome:?}"
    );
}

#[test]
fn b2_an_overlong_varint_is_rejected_on_data_envelopes() {
    let (a, b) = (identity("dev-a"), identity("dev-b"));
    let node = Node::new(&a, &[&b]);
    let bytes = delta(&node, &b, DataEnvelopeKind::Delta, Vec::new());
    // header: magic[4], format_version, then the `kind` variant varint.
    let error = DataEnvelope::open(
        &overlong_varint(&bytes, 5),
        &node.ws,
        1,
        &node.epoch_id,
        &node.epoch_key,
        &node.registry,
    )
    .unwrap_err();
    assert_eq!(error.code(), Some("sync_malformed_envelope"));
}

fn assert_rejected(node: &Node, bytes: &[u8], what: &str) {
    assert!(node.apply(bytes).is_err(), "accepted: {what}");
    assert_eq!(node.head(), (1, node.epoch_id), "{what}");
}

#[test]
fn b3_a_rotation_cannot_rewrite_the_registry() {
    let (a, b, c) = (identity("dev-a"), identity("dev-b"), identity("dev-c"));
    let node = Node::new(&a, &[&b, &c]);
    let seal = |registry: &MemberRegistry, revoked: &[&DeviceIdentity]| {
        rotate(&node.ws, 1, node.epoch_id, 2, &b, registry, revoked).0
    };

    let mut dropped = node.registry.clone();
    dropped.active_peers.remove(&c.device_id);
    assert_rejected(
        &node,
        &seal(&dropped, &[]),
        "a peer dropped without revocation",
    );

    let mut rekeyed = node.registry.clone();
    let impostor = identity("dev-c");
    rekeyed
        .active_peers
        .insert(c.device_id.clone(), impostor.peer_record(None, None, None));
    assert_rejected(&node, &seal(&rekeyed, &[]), "a peer's keys replaced");

    let mut overlapping = node.registry.clone();
    overlapping.revoked_device_ids.insert(c.device_id.clone());
    assert_rejected(
        &node,
        &seal(&overlapping, &[]),
        "active and revoked at once",
    );

    let mut unannounced = node.registry.clone();
    unannounced.revoke_peer(&c.device_id);
    assert_rejected(
        &node,
        &seal(&unannounced, &[]),
        "a revocation not in the signed list",
    );

    // Un-revoking needs a registry that already revoked someone.
    let (revoke_c, id_2) = node.branch(&a, &[&c]);
    node.apply(&revoke_c).unwrap();
    let (restore_c, _) = rotate(&node.ws, 2, id_2, 3, &a, &node.registry, &[]);
    assert!(node.apply(&restore_c).is_err(), "accepted: un-revocation");
}

#[test]
fn b3_no_rotation_applies_while_halted() {
    let (a, b) = (identity("dev-a"), identity("dev-b"));
    let node = Node::new(&a, &[&b]);
    let (next, _) = node.branch(&b, &[]);
    node.db
        .conn()
        .execute(
            "UPDATE sync_worksite_state SET lifecycle_state = 'peer_conflict_halted'",
            [],
        )
        .unwrap();
    assert!(node.apply(&next).is_err());
    assert_eq!(node.head(), (1, node.epoch_id));
}

#[test]
fn b3_a_late_branch_that_revokes_someone_new_halts_after_the_merge() {
    let (a, b, c) = (identity("dev-a"), identity("dev-b"), identity("dev-c"));
    let d = identity("dev-d");
    let node = Node::new(&a, &[&b, &c, &d]);
    node.apply(&node.branch(&a, &[]).0).unwrap();
    node.apply(&node.branch(&b, &[]).0).unwrap();
    assert_eq!(node.head().0, 3);
    let outcome = node.apply(&node.branch(&c, &[&d]).0).unwrap();
    assert!(
        matches!(outcome, ApplyRotationOutcome::ConflictHalted { .. }),
        "{outcome:?}"
    );
    assert_eq!(node.lifecycle(), LifecycleState::PeerConflictHalted);
}

// ---- B4 ----

/// The all-zero X25519 point has low order: every scalar maps it to an all-zero secret.
const LOW_ORDER: [u8; 32] = [0u8; 32];

#[test]
fn b4_sealing_to_a_low_order_key_is_refused() {
    let key = EpochKey::generate().unwrap();
    assert!(
        seal_epoch_key_for_recipient("ws", 2, &[[1u8; 32]], "dev-x", &LOW_ORDER, &key).is_err()
    );
}

#[test]
fn b4_the_registry_refuses_unusable_peer_keys() {
    let (a, b) = (identity("dev-a"), identity("dev-b"));
    let node = Node::new(&a, &[]);
    let mut record = b.peer_record(None, None, None);
    record.x25519_public_key = LOW_ORDER;
    let mut registry = node.registry.clone();
    registry
        .active_peers
        .insert(record.device_id.clone(), record);
    assert!(update_member_registry(node.db.conn(), &node.ws, &registry).is_err());
}

#[test]
fn b4_a_join_request_with_a_low_order_key_is_refused() {
    let joiner = identity("dev-joiner");
    let secret = BootstrapSecret::generate().unwrap();
    let key = EpochKey::generate().unwrap();
    let tag = key.worksite_tag();
    let mut request = JoinRequest::create(tag, &joiner, &secret).unwrap();
    assert!(request.verify(&tag, &secret).is_ok());
    // A joiner holding the invite can MAC any keys it likes.
    request.joiner_x25519_pk = LOW_ORDER;
    let encoded = postcard::to_allocvec(&(
        &request.worksite_tag,
        request.joiner_device_id.as_str(),
        &request.joiner_ed25519_pk,
        &request.joiner_x25519_pk,
        &request.joiner_nonce,
    ))
    .unwrap();
    let mut mac = blake3::Hasher::new_keyed(secret.as_bytes());
    mac.update(b"wobble-join-request-mac-v1");
    mac.update(&encoded);
    request.mac = *mac.finalize().as_bytes();
    assert!(request.verify(&tag, &secret).is_err());
}

// ---- H1 ----

fn delta(node: &Node, author: &DeviceIdentity, kind: DataEnvelopeKind, crdt: Vec<u8>) -> Vec<u8> {
    DataEnvelope::seal(
        kind,
        1,
        node.epoch_id,
        &node.epoch_key,
        author,
        &node.ws,
        Vec::new(),
        crdt,
    )
    .unwrap()
    .1
}

#[test]
fn h1_a_snapshot_is_not_ingested_as_a_delta() {
    let (a, b) = (identity("dev-a"), identity("dev-b"));
    let node = Node::new(&a, &[&b]);
    let crdt = load_crdt(node.db.conn(), &node.ws)
        .unwrap()
        .export_full_snapshot()
        .unwrap();
    let bytes = delta(&node, &b, DataEnvelopeKind::Snapshot, crdt);
    assert!(apply_remote_data_envelope_on_db(&node.db, &node.ws, &bytes).is_err());
}

#[test]
fn h1_an_oversize_envelope_is_refused_before_decoding() {
    let (a, b) = (identity("dev-a"), identity("dev-b"));
    let node = Node::new(&a, &[&b]);
    let huge = vec![0u8; 16 * 1024 * 1024];
    let error = apply_remote_data_envelope_on_db(&node.db, &node.ws, &huge).unwrap_err();
    assert_eq!(error.code(), Some("sync_payload_too_large"), "{error}");
}

#[test]
fn h1_trailing_bytes_on_a_data_envelope_are_rejected() {
    let (a, b) = (identity("dev-a"), identity("dev-b"));
    let node = Node::new(&a, &[&b]);
    let mut bytes = delta(&node, &b, DataEnvelopeKind::Delta, Vec::new());
    bytes.push(0);
    let error = DataEnvelope::open(
        &bytes,
        &node.ws,
        1,
        &node.epoch_id,
        &node.epoch_key,
        &node.registry,
    )
    .unwrap_err();
    assert_eq!(error.code(), Some("sync_malformed_envelope"));
}

fn zstd_frame(data: &[u8], window_log: Option<u32>) -> Vec<u8> {
    let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), 3).unwrap();
    if let Some(log) = window_log {
        encoder.window_log(log).unwrap();
    }
    std::io::Write::write_all(&mut encoder, data).unwrap();
    encoder.finish().unwrap()
}

#[test]
fn h1_a_second_zstd_frame_is_rejected() {
    let mut two = zstd_frame(b"first", None);
    two.extend(zstd_frame(b"second", None));
    assert!(decompress_zstd_capped(&two, MAX_DELTA_DECOMPRESSED_BYTES).is_err());
}

#[test]
fn h1_a_window_larger_than_the_cap_is_rejected() {
    let frame = zstd_frame(b"small", Some(27));
    assert!(decompress_zstd_capped(&frame, MAX_DELTA_DECOMPRESSED_BYTES).is_err());
}

// ---- H5 ----

#[test]
fn h5_add_peer_never_overwrites() {
    let a = identity("dev-a");
    let mut registry = MemberRegistry::with_peer(a.peer_record(None, None, None));
    let impostor = identity("dev-a");
    assert!(registry
        .add_peer(impostor.peer_record(None, None, None))
        .is_err());
    assert_eq!(
        registry.active_peers["dev-a"].ed25519_public_key,
        a.ed25519_public_key()
    );
}

#[test]
fn h5_add_peer_rejects_unusable_device_ids() {
    let mut registry = MemberRegistry::default();
    for id in ["", "  ", " padded", "new"] {
        let peer = identity(id).peer_record(None, None, None);
        assert!(registry.add_peer(peer).is_err(), "accepted {id:?}");
    }
}

fn request_for(invite: &Invite, joiner: &DeviceIdentity) -> JoinRequest {
    JoinRequest::create(invite.worksite_tag, joiner, &invite.bootstrap_secret).unwrap()
}

#[test]
fn h5_an_invite_admits_one_device_once() {
    let (a, joiner) = (identity("dev-a"), identity("dev-j"));
    let node = Node::new(&a, &[]);
    let conn = node.db.conn();
    let invite = create_join_invite(conn, &node.ws).unwrap();
    let request = request_for(&invite, &joiner);
    let approval = approve_join_request(conn, &node.ws, invite.invite_id, &request).unwrap();
    let unwrapped = approval
        .verify_and_unwrap(
            &invite.inviter_ed25519_pk,
            &invite.worksite_tag,
            &request.joiner_nonce,
            &invite.bootstrap_secret,
            &joiner,
        )
        .unwrap();
    assert!(unwrapped.registry.active_peer("dev-j").is_some());

    let second = request_for(&invite, &identity("dev-k"));
    let replay = approve_join_request(conn, &node.ws, invite.invite_id, &second);
    assert_eq!(replay.unwrap_err().code(), Some("sync_invite_unknown"));
}

#[test]
fn h5_a_failed_approval_keeps_the_invite_and_the_registry() {
    let (a, joiner) = (identity("dev-a"), identity("dev-j"));
    let node = Node::new(&a, &[]);
    let conn = node.db.conn();
    let invite = create_join_invite(conn, &node.ws).unwrap();
    let request = request_for(&invite, &joiner);
    conn.execute_batch(
        "CREATE TEMP TRIGGER keep_invite BEFORE DELETE ON sync_pending_invites \
         BEGIN SELECT RAISE(ABORT, 'injected'); END;",
    )
    .unwrap();
    assert!(approve_join_request(conn, &node.ws, invite.invite_id, &request).is_err());
    let (_, _, _, registry) = load_current_epoch_material(conn, &node.ws).unwrap();
    assert!(registry.active_peer("dev-j").is_none());
    assert!(
        wobble_core::sync::capture::list_pending_approvals(conn, &node.ws)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn h5_a_joiner_cannot_take_a_members_or_a_revoked_id() {
    let (a, b) = (identity("dev-a"), identity("dev-b"));
    let node = Node::new(&a, &[&b]);
    let conn = node.db.conn();
    let mut registry = node.registry.clone();
    registry.revoke_peer("dev-b");
    update_member_registry(conn, &node.ws, &registry).unwrap();
    for (id, code) in [
        ("dev-a", "sync_peer_exists"),
        ("dev-b", "sync_peer_revoked"),
    ] {
        let invite = create_join_invite(conn, &node.ws).unwrap();
        let request = request_for(&invite, &identity(id));
        let error = approve_join_request(conn, &node.ws, invite.invite_id, &request).unwrap_err();
        assert_eq!(error.code(), Some(code), "{id}");
    }
}

/// The inviter's invite, approved by another member who was given the invite secret.
fn approve_as_peer(
    listed: &[&DeviceIdentity],
    approver: &DeviceIdentity,
) -> wobble_core::Result<()> {
    let (inviter, joiner) = (identity("dev-a"), identity("dev-j"));
    let secret = BootstrapSecret::generate().unwrap();
    let key = EpochKey::generate().unwrap();
    let tag = key.worksite_tag();
    let mut invited = MemberRegistry::with_peer(inviter.peer_record(None, None, None));
    for peer in listed {
        invited
            .add_peer(peer.peer_record(None, None, None))
            .unwrap();
    }
    let delegation = InviterDelegation::sign("ws", tag, &secret, &invited, &inviter).unwrap();
    let request = JoinRequest::create(tag, &joiner, &secret).unwrap();
    let mut joined = invited.clone();
    if joined.active_peer(&approver.device_id).is_none() {
        joined
            .add_peer(approver.peer_record(None, None, None))
            .unwrap();
    }
    joined.add_peer(request.peer_record()).unwrap();
    let approval = JoinApproval::approve(
        &request,
        "ws",
        1,
        [1u8; 32],
        &key,
        &secret,
        approver,
        &delegation,
        &joined,
        Vec::new(),
    )?;
    approval
        .verify_and_unwrap(
            &inviter.ed25519_public_key(),
            &tag,
            &request.joiner_nonce,
            &secret,
            &joiner,
        )
        .map(|_| ())
}

#[test]
fn h5_any_member_listed_by_the_inviter_may_approve() {
    let peer = identity("dev-b");
    approve_as_peer(&[&peer], &peer).unwrap();
}

#[test]
fn h5_a_device_the_inviter_did_not_list_may_not_approve() {
    let error = approve_as_peer(&[], &identity("dev-b")).unwrap_err();
    assert_eq!(error.code(), Some("sync_unauthorized_approver"));
}

// ---- H7 ----

#[test]
fn h7_secret_types_wipe_on_drop_and_redact() {
    fn wipes<T: zeroize::ZeroizeOnDrop>() {}
    wipes::<BootstrapSecret>();
    wipes::<DeviceIdentity>();
    wipes::<EpochKey>();
    let secret = BootstrapSecret::from_bytes([171u8; 32]);
    let device = DeviceIdentity::from_raw("dev-a".to_owned(), [171u8; 32], [171u8; 32]);
    let shown = format!("{secret:?} {device:?}");
    assert!(!shown.contains("171"), "{shown}");
}
