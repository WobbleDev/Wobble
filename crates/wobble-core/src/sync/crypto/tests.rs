use std::collections::BTreeSet;

use super::*;

#[test]
fn purpose_keys_and_boxes_are_not_interchangeable() {
    let key = EpochKey::generate().unwrap();
    let keys: BTreeSet<_> = [DATA_DOMAIN, TAG_DOMAIN, REGISTRY_DOMAIN, MEMBERSHIP_DOMAIN]
        .map(|context| *key.derive(context))
        .into();
    assert_eq!(keys.len(), 4);
    let peer = DeviceIdentity::generate("peer".into()).unwrap();
    let sealed = seal_box(
        JOIN_BOX,
        "w",
        1,
        &[],
        "peer",
        &peer.x25519_public_key(),
        &key,
    )
    .unwrap();
    assert!(open_sealed_epoch_key_box(&sealed, "w", 1, &[], &peer).is_err());
    assert!(open_box(JOIN_BOX, &sealed, "w", 1, &[], &peer).is_ok());
}

#[test]
fn future_schema_is_refused() {
    assert_eq!(
        check_schema(SYNC_SCHEMA_VERSION + 1).unwrap_err().code(),
        Some("sync_unsupported_schema_version")
    );
}

/// A malicious approver seals a key that is not the invite's Worksite key.
#[test]
fn h5_the_unwrapped_key_must_match_the_invite_tag() {
    let inviter = DeviceIdentity::generate("dev-a".into()).unwrap();
    let joiner = DeviceIdentity::generate("dev-j".into()).unwrap();
    let secret = BootstrapSecret::generate().unwrap();
    let (real, other) = (EpochKey::generate().unwrap(), EpochKey::generate().unwrap());
    let tag = real.worksite_tag();
    let request = JoinRequest::create(tag, &joiner, &secret).unwrap();
    let mut registry = MemberRegistry::with_peer(inviter.peer_record(None, None, None));
    let delegation = InviterDelegation::sign("ws", tag, &secret, &registry, &inviter).unwrap();
    registry.add_peer(request.peer_record()).unwrap();
    let mut approval = JoinApproval::approve(
        &request,
        "ws",
        1,
        [1; 32],
        &real,
        &secret,
        &inviter,
        &delegation,
        &registry,
        Vec::new(),
    )
    .unwrap();
    approval.payload.sealed_epoch_key = seal_box(
        JOIN_BOX,
        "ws",
        1,
        &[[1; 32]],
        "dev-j",
        &joiner.x25519_public_key(),
        &other,
    )
    .unwrap();
    approval.payload.binding_mac = *join_approval_mac(&secret, &approval.payload)
        .unwrap()
        .as_bytes();
    let bytes = postcard::to_allocvec(&approval.payload).unwrap();
    approval.signature = inviter.sign(&join_approval_transcript(&bytes)).to_vec();
    let error = approval
        .verify_and_unwrap(
            &inviter.ed25519_public_key(),
            &tag,
            &request.joiner_nonce,
            &secret,
            &joiner,
        )
        .unwrap_err();
    assert_eq!(error.code(), Some("sync_invite_mismatch"));
}

/// A box sealed under an all-zero shared secret is refused, not opened.
#[test]
fn b4_opening_a_box_with_a_low_order_ephemeral_key_is_refused() {
    let recipient = DeviceIdentity::generate("dev-r".into()).unwrap();
    let sealed = SealedEpochKeyBox {
        recipient_device_id: "dev-r".into(),
        ephemeral_x25519_pk: [0; 32],
        nonce: [0; 24],
        ciphertext: vec![0; 48],
    };
    let error = open_sealed_epoch_key_box(&sealed, "ws", 2, &[[1; 32]], &recipient).unwrap_err();
    assert_eq!(error.code(), Some("sync_low_order_point"));
}
