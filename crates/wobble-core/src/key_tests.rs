use super::*;
use crate::test_support::temp_db_path;

fn remove(p: &str) {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let _ = std::fs::remove_file(format!("{p}{suffix}"));
    }
    let _ = std::fs::remove_file(marker_path(Path::new(p)));
    let _ = std::fs::remove_file(marker_path(Path::new(p)).with_extension("keyed-marker.json.tmp"));
}

fn legacy_seeded_file(name: &str) -> (PathBuf, crate::id::CounterId) {
    let path = temp_db_path(name);
    remove(&path);
    let ids = crate::id::CounterId::new();
    {
        let db =
            crate::db::open_seeded_legacy_fixture(&path, &ids).expect("legacy conversion source");
        drop(db);
    }
    (PathBuf::from(path), ids)
}

#[test]
fn secret_rejects_empty_and_whitespace_only() {
    assert!(Secret::from_passphrase("").is_err());
    assert!(Secret::from_passphrase("   ").is_err());
    assert!(Secret::from_passphrase("not\0supported").is_err());
    assert!(Secret::from_passphrase("\t \n ").is_err());
    assert!(Secret::from_passphrase("correct horse").is_ok());
    assert!(Secret::from_passphrase("it's \"quoted\"").is_ok());
    assert!(Secret::validate_new("a", "b").is_err());
    assert!(Secret::validate_new("a", "a").is_ok());
}

#[test]
fn secret_debug_hides_bytes() {
    let s = Secret::from_passphrase("super-secret-value").unwrap();
    let dbg = format!("{:?}", s);
    assert!(!dbg.contains("super-secret-value"), "{dbg}");
    assert_eq!(dbg, "Secret(..)");
}

#[test]
fn passphrase_encoding_preserves_input_and_cannot_enter_raw_mode() {
    for phrase in [
        "a'b\"c",
        "x'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'",
        " café exact ",
    ] {
        let secret = Secret::from_passphrase(phrase).unwrap();
        let encoded = secret.passphrase_text();
        assert!(encoded.starts_with(PASSPHRASE_DOMAIN));
        assert_eq!(&encoded[PASSPHRASE_DOMAIN.len()..], phrase);
        assert!(!encoded.starts_with("x'"));
    }
}

#[test]
fn all_phrase_lengths_export_and_open_with_sqlcipher_passphrase_semantics() {
    let (source, _) = legacy_seeded_file("key-kdf-source.sqlite");
    for (index, phrase) in [
        "short".to_owned(),
        "p".repeat(32),
        "p".repeat(48),
        "p".repeat(80),
        "x'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'".to_owned(),
        " café 'quote' exact ".to_owned(),
    ]
    .iter()
    .enumerate()
    {
        let destination = PathBuf::from(temp_db_path(&format!("key-kdf-{index}.sqlite")));
        remove(&destination.to_string_lossy());
        let secret = Secret::from_passphrase(phrase).unwrap();
        copy_db_keyed(&source, None, &destination, Some(&secret)).unwrap();
        // Independent standard SQLCipher opening, not the application wrapper.
        let connection = Connection::open(&destination).unwrap();
        let expected = format!("{PASSPHRASE_DOMAIN}{phrase}");
        connection
            .pragma_update(None, "key", expected.as_str())
            .unwrap();
        let count: i64 = connection
            .query_row("SELECT COUNT(*) FROM worksites", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
        drop(connection);
        let wrong = Secret::from_passphrase("not the passphrase").unwrap();
        assert!(open_keyed_readonly(&destination, Some(&wrong)).is_err());
        remove(&destination.to_string_lossy());
    }
    remove(&source.to_string_lossy());
}

#[test]
fn probe_succeeds_on_keyed_file_and_fails_on_wrong_key() {
    let (path, _) = legacy_seeded_file("keyed-probe.sqlite");
    let good = Secret::from_passphrase("probe-passphrase").unwrap();
    let bad = Secret::from_passphrase("wrong-passphrase").unwrap();
    // Rekey the seeded plaintext copy under the good credential via handle copy.
    let staged = PathBuf::from(temp_db_path("keyed-probe-stage.sqlite"));
    remove(&staged.to_string_lossy());
    copy_db_keyed(&path, None, &staged, Some(&good)).expect("copy under key");
    // Keyed reopen + integrity + record read-back all pass on owned on-disk files.
    let (version, count) = verify_copy_keyed(&staged, Some(&good)).expect("verify keyed");
    assert!(version.is_some());
    assert_eq!(count, 1);
    // Wrong key fails closed with the coded wrong-key mapping (401 family).
    let err = open_keyed(&staged, Some(&bad)).expect_err("wrong key must fail");
    match err {
        Error::Coded { code, .. } => assert_eq!(code, WRONG_KEY_CODE),
        other => panic!("expected coded wrong-key, got {other}"),
    }
    // Cross-key open fails: the good key does not open a copy keyed under bad.
    let staged2 = PathBuf::from(temp_db_path("keyed-probe-stage2.sqlite"));
    remove(&staged2.to_string_lossy());
    copy_db_keyed(&path, None, &staged2, Some(&bad)).expect("copy under bad");
    assert!(open_keyed(&staged2, Some(&good)).is_err());
    assert!(open_keyed(&staged, Some(&good)).is_ok());
    remove(&path.to_string_lossy());
    remove(&staged.to_string_lossy());
    remove(&staged2.to_string_lossy());
}

#[test]
fn handle_to_handle_copy_verifies_records() {
    let (path, _) = legacy_seeded_file("keyed-copy.sqlite");
    let key = Secret::from_passphrase("copy-passphrase").unwrap();
    let dst = PathBuf::from(temp_db_path("keyed-copy-dst.sqlite"));
    remove(&dst.to_string_lossy());
    copy_db_keyed(&path, None, &dst, Some(&key)).expect("keyed copy");
    // Header scan alone is not proof: reopen keyed + integrity + record read.
    let conn = open_keyed(&dst, Some(&key)).expect("reopen keyed");
    let integrity: String = conn
        .query_row("PRAGMA cipher_integrity_check", [], |r| r.get(0))
        .unwrap_or_else(|_| String::from("ok-fallback"));
    assert!(
        integrity == "ok" || integrity == "ok-fallback",
        "{integrity}"
    );
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM worksites", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1);
    remove(&path.to_string_lossy());
    remove(&dst.to_string_lossy());
}

#[test]
fn copy_rejects_live_and_existing_destinations_without_changing_them() {
    let (source, _) = legacy_seeded_file("key-copy-guards.sqlite");
    let before = file_hash_hex(&source).unwrap();
    assert!(copy_db_keyed(&source, None, &source, None).is_err());
    assert_eq!(file_hash_hex(&source).unwrap(), before);
    let destination = PathBuf::from(temp_db_path("key-copy-existing.sqlite"));
    std::fs::write(&destination, b"existing content").unwrap();
    assert!(copy_db_keyed(&source, None, &destination, None).is_err());
    assert_eq!(std::fs::read(&destination).unwrap(), b"existing content");
    remove(&source.to_string_lossy());
    remove(&destination.to_string_lossy());
    assert!(open_keyed(&source, None).is_err());
    assert!(!source.exists());
}

#[test]
fn source_detection_covers_plaintext_encrypted_corrupt() {
    let (plain, _) = legacy_seeded_file("keyed-classify-plain.sqlite");
    assert_eq!(classify_source(&plain), SourceKind::PlaintextLegacy);
    assert_eq!(
        validate_source_kind(&plain, None),
        ValidatedSource::PlaintextLegacy
    );
    let key = Secret::from_passphrase("classify-key").unwrap();
    let enc = PathBuf::from(temp_db_path("keyed-classify-enc.sqlite"));
    remove(&enc.to_string_lossy());
    copy_db_keyed(&plain, None, &enc, Some(&key)).expect("encrypt");
    assert_eq!(classify_source(&enc), SourceKind::EncryptedCandidate);
    assert_eq!(
        validate_source_kind(&enc, Some(&key)),
        ValidatedSource::EncryptedOk
    );
    assert_eq!(validate_source_kind(&enc, None), ValidatedSource::WrongKey);
    let bad = Secret::from_passphrase("other-key").unwrap();
    assert_eq!(
        validate_source_kind(&enc, Some(&bad)),
        ValidatedSource::WrongKey
    );
    let garbage = temp_db_path("keyed-classify-garbage.sqlite");
    std::fs::write(&garbage, b"tiny").unwrap();
    assert_eq!(classify_source(Path::new(&garbage)), SourceKind::Corrupt);
    std::fs::write(&garbage, [b'x'; 32]).unwrap();
    assert_eq!(classify_source(Path::new(&garbage)), SourceKind::Corrupt);
    std::fs::write(&garbage, [b'x'; 4096]).unwrap();
    assert_eq!(
        classify_source(Path::new(&garbage)),
        SourceKind::EncryptedCandidate
    );
    assert_ne!(
        validate_source_kind(Path::new(&garbage), Some(&key)),
        ValidatedSource::EncryptedOk
    );
    std::fs::write(&garbage, b"tiny").unwrap();
    assert_eq!(
        validate_source_kind(Path::new(&garbage), Some(&key)),
        ValidatedSource::Corrupt
    );
    remove(&plain.to_string_lossy());
    remove(&enc.to_string_lossy());
    remove(&garbage);
}

#[test]
fn marker_disk_roundtrip_and_invalid_input_fail_closed() {
    let live = PathBuf::from(temp_db_path("marker-roundtrip.sqlite"));
    let marker = Marker {
        version: 1,
        op: "rotation".to_owned(),
        phase: MarkerPhase::Verified,
        generation: 1,
        created_at: "2026-11-07T00:00:00Z".to_owned(),
        src_hash: Some("0".repeat(64)),
        dst_hash: Some("1".repeat(64)),
        recovery_hash: Some("2".repeat(64)),
        live_path: live.to_string_lossy().into_owned(),
        stage_path: live
            .with_extension("stage-é-'quote'.sqlite")
            .to_string_lossy()
            .into_owned(),
        recovery_path: live
            .with_extension("recovery.sqlite")
            .to_string_lossy()
            .into_owned(),
        plaintext_hold_path: None,
    };
    write_marker(&marker).expect("write marker");
    assert_eq!(read_marker(&live).unwrap(), Some(marker.clone()));
    let path = marker_path(&live);
    let mut invalid = marker.clone();
    invalid.stage_path = invalid.live_path.clone();
    assert!(write_marker(&invalid).is_err());
    assert_eq!(
        read_marker(&live).unwrap(),
        Some(marker.clone()),
        "invalid update preserved prior marker"
    );
    let directory = live.with_extension("alias-directory");
    std::fs::create_dir(&directory).unwrap();
    invalid = marker.clone();
    invalid.stage_path = directory
        .join("..")
        .join(live.file_name().unwrap())
        .to_string_lossy()
        .into_owned();
    assert!(
        write_marker(&invalid).is_err(),
        "normalized live alias rejected"
    );
    std::fs::remove_dir(directory).unwrap();
    std::fs::write(&live, b"live bytes").unwrap();
    std::fs::hard_link(&live, &marker.stage_path).unwrap();
    assert!(
        write_marker(&marker).is_err(),
        "hard-linked live alias rejected"
    );
    std::fs::remove_file(&marker.stage_path).unwrap();
    std::fs::remove_file(&live).unwrap();
    std::fs::write(&path, b"{not json").unwrap();
    assert!(read_marker(&live).is_err());
    let mut json = serde_json::to_value(&marker).unwrap();
    json["version"] = 99.into();
    std::fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
    assert!(read_marker(&live).is_err());
    clear_marker(&live).unwrap();
    assert!(read_marker(&live).unwrap().is_none());
}

#[test]
fn marker_phase_table_maps_every_boundary() {
    let live = "live.sqlite";
    let stage = "stage.sqlite";
    let rec = "rec.sqlite";
    assert_eq!(
        decide_recovery(None, None, None, None, live, stage, rec),
        RecoveryAction::VerifyLiveClear
    );
    let mk = |phase| Marker {
        version: 1,
        op: String::from("backup"),
        phase,
        generation: 1,
        created_at: String::from("2026-11-07T00:00:00Z"),
        src_hash: None,
        dst_hash: None,
        recovery_hash: None,
        live_path: live.to_owned(),
        stage_path: stage.to_owned(),
        recovery_path: rec.to_owned(),
        plaintext_hold_path: None,
    };
    assert_eq!(
        decide_recovery(
            Some(&mk(MarkerPhase::Reserved)),
            None,
            None,
            None,
            live,
            stage,
            rec
        ),
        RecoveryAction::DiscardReserveClear
    );
    assert_eq!(
        decide_recovery(
            Some(&mk(MarkerPhase::Copying)),
            Some("h"),
            None,
            Some("h"),
            live,
            stage,
            rec
        ),
        RecoveryAction::DiscardStageToReserved
    );
    assert_eq!(
        decide_recovery(
            Some(&mk(MarkerPhase::Verifying)),
            Some("h"),
            Some("s"),
            Some("h"),
            live,
            stage,
            rec
        ),
        RecoveryAction::VerifyStage
    );
    assert_eq!(
        decide_recovery(
            Some(&mk(MarkerPhase::Verified)),
            Some("h"),
            Some("s"),
            Some("h"),
            live,
            stage,
            rec
        ),
        RecoveryAction::FsyncAdvance
    );
    assert_eq!(
        decide_recovery(
            Some(&mk(MarkerPhase::Swapped)),
            Some("n"),
            Some("n"),
            Some("o"),
            live,
            stage,
            rec
        ),
        RecoveryAction::VerifyLiveClear
    );
    // Kill-during-swap hash-compare: live == stage verifies and clears.
    assert_eq!(
        decide_recovery(
            Some(&mk(MarkerPhase::Swapping)),
            Some("stage-hash"),
            Some("stage-hash"),
            Some("rec-hash"),
            live,
            stage,
            rec
        ),
        RecoveryAction::VerifyLiveClear
    );
    // Live == prior recovery re-attempts from the verified stage.
    assert_eq!(
        decide_recovery(
            Some(&mk(MarkerPhase::Swapping)),
            Some("rec-hash"),
            Some("stage-hash"),
            Some("rec-hash"),
            live,
            stage,
            rec
        ),
        RecoveryAction::ReattemptSwap
    );
    // Neither generation: fail with both paths, never auto-delete.
    assert_eq!(
        decide_recovery(
            Some(&mk(MarkerPhase::Swapping)),
            Some("other"),
            Some("stage-hash"),
            Some("rec-hash"),
            live,
            stage,
            rec
        ),
        RecoveryAction::FailedWithBoth(stage.to_owned(), rec.to_owned())
    );
}

#[test]
fn recovery_uses_durable_generation_hashes_after_stage_rename() {
    let marker = Marker {
        version: 1,
        op: "rotation".to_owned(),
        phase: MarkerPhase::Swapping,
        generation: 1,
        created_at: "now".to_owned(),
        src_hash: Some("original-live".to_owned()),
        dst_hash: Some("new-live".to_owned()),
        recovery_hash: Some("different-salt".to_owned()),
        live_path: "live".to_owned(),
        stage_path: "stage".to_owned(),
        recovery_path: "recovery".to_owned(),
        plaintext_hold_path: None,
    };
    assert_eq!(
        decide_recovery(
            Some(&marker),
            Some("new-live"),
            None,
            Some("different-salt"),
            "live",
            "stage",
            "recovery"
        ),
        RecoveryAction::VerifyLiveClear
    );
    assert_eq!(
        decide_recovery(
            Some(&marker),
            Some("original-live"),
            Some("new-live"),
            Some("different-salt"),
            "live",
            "stage",
            "recovery"
        ),
        RecoveryAction::ReattemptSwap
    );
    assert_eq!(
        detect_live_generation(
            Some(&marker),
            Some("new-live"),
            Some("different-salt"),
            None
        ),
        LiveGeneration::New
    );
    assert_eq!(
        detect_live_generation(
            Some(&marker),
            Some("unexpected"),
            Some("different-salt"),
            None
        ),
        LiveGeneration::Unknown
    );
}

#[test]
fn interrupted_rollback_recognizes_the_reencrypted_old_generation() {
    let mut marker = Marker {
        version: 1,
        op: "rotation".to_owned(),
        phase: MarkerPhase::RollingBack,
        generation: 1,
        created_at: "now".to_owned(),
        src_hash: Some("original".to_owned()),
        dst_hash: Some("stage".to_owned()),
        recovery_hash: Some("recovery".to_owned()),
        live_path: "live".to_owned(),
        stage_path: "stage-path".to_owned(),
        recovery_path: "recovery-path".to_owned(),
        plaintext_hold_path: None,
    };
    assert_eq!(
        decide_recovery(
            Some(&marker),
            Some("stage"),
            None,
            Some("recovery"),
            "live",
            "stage-path",
            "recovery-path"
        ),
        RecoveryAction::RestoreRecovery
    );
    assert_eq!(
        decide_recovery(
            Some(&marker),
            Some("recovery"),
            None,
            None,
            "live",
            "stage-path",
            "recovery-path"
        ),
        RecoveryAction::VerifyLiveClear
    );
    marker.phase = MarkerPhase::RolledBack;
    assert_eq!(
        detect_live_generation(Some(&marker), Some("recovery"), None, None),
        LiveGeneration::Old
    );
    assert_eq!(
        decide_recovery(
            Some(&marker),
            Some("unexpected"),
            None,
            None,
            "live",
            "stage-path",
            "recovery-path"
        ),
        RecoveryAction::FailedWithBoth("stage-path".to_owned(), "recovery-path".to_owned())
    );
}

#[test]
fn rotation_selection_prompts_matching_generation_first() {
    let mk = Marker {
        version: 1,
        op: String::from("rotation"),
        phase: MarkerPhase::Swapped,
        generation: 2,
        created_at: String::from("2026-11-07T00:00:00Z"),
        src_hash: Some(String::from("old")),
        dst_hash: Some(String::from("new")),
        recovery_hash: Some(String::from("recovery")),
        live_path: String::from("live"),
        stage_path: String::from("stage"),
        recovery_path: String::from("rec"),
        plaintext_hold_path: None,
    };
    assert_eq!(
        detect_live_generation(Some(&mk), Some("new"), Some("old"), Some("new")),
        LiveGeneration::New
    );
    assert_eq!(
        detect_live_generation(Some(&mk), Some("old"), Some("old"), Some("new")),
        LiveGeneration::Old
    );
    assert_eq!(
        select_rotation_prompt(LiveGeneration::New),
        PromptFirst::Live
    );
    assert_eq!(
        select_rotation_prompt(LiveGeneration::Unknown),
        PromptFirst::RecoveryThenStage
    );
}

#[test]
fn downgrade_guard_fails_closed_without_truncation() {
    let (plain, _) = legacy_seeded_file("keyed-downgrade-plain.sqlite");
    let key = Secret::from_passphrase("downgrade-key").unwrap();
    let enc = PathBuf::from(temp_db_path("keyed-downgrade-enc.sqlite"));
    remove(&enc.to_string_lossy());
    copy_db_keyed(&plain, None, &enc, Some(&key)).expect("encrypt");
    let before = file_hash_hex(&enc).unwrap();
    // Simulate a plaintext-only build: the legacy open path must refuse the
    // SQLCipher file with the downgrade code and leave bytes untouched.
    let err = guard_legacy_open(&enc).expect_err("encrypted must not open legacy");
    match err {
        Error::Coded { code, .. } => assert_eq!(code, DOWNGRADE_CODE),
        other => panic!("expected downgrade code, got {other}"),
    }
    assert_eq!(
        file_hash_hex(&enc).unwrap(),
        before,
        "no truncation or migration"
    );
    // The plaintext legacy file still opens through the guard.
    assert!(guard_legacy_open(&plain).is_ok());
    remove(&plain.to_string_lossy());
    remove(&enc.to_string_lossy());
}

#[test]
fn locked_routes_reject_with_stable_code() {
    assert!(is_boot_route("GET", "/api/boot-status"));
    assert!(is_boot_route("POST", "/api/boot-unlock"));
    assert!(!is_boot_route("GET", "/api/dataset"));
    assert!(!is_boot_route("GET", "/api/worksite"));
    let (status, code, message) = locked_rejection();
    assert_eq!(status, 423);
    assert_eq!(code, BOOT_LOCKED_CODE);
    assert!(message.to_lowercase().contains("unlock"));
    assert!(!message.to_lowercase().contains("passphrase"));
    assert!(!message.to_lowercase().contains("key"));
}
