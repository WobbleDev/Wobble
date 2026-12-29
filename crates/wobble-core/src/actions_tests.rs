use std::collections::BTreeSet;

use serde_json::json;

use super::*;
use crate::id::CounterId;
use crate::test_support::{first_worksite, seeded};
use crate::worksite_persistence::{create_worksite, delete_worksite};

fn named(action: &str, input: Value, worksite: Option<&str>) -> Call {
    Call {
        action: action.to_owned(),
        input,
        worksite: worksite.map(str::to_owned),
        locale: None,
    }
}

fn send(db: &Db, ids: &CounterId, action: &str, input: Value) -> Value {
    serde_json::to_value(call(db, named(action, input, None), ids)).unwrap()
}

fn languages(db: &Db, ids: &CounterId) -> Value {
    send(db, ids, "listLanguages", Value::Null)["value"].take()
}

#[test]
fn a_good_call_answers_its_value_and_a_save_answers_an_edit_number_undo_takes() {
    let (db, ids) = seeded();
    let before = languages(&db, &ids);

    let added = send(&db, &ids, "addLanguage", json!({ "name": "  Welsh " }));
    assert_eq!(added["value"]["name"], json!("Welsh"));
    let edit = added["edit"].as_u64().expect("an edit number");
    let undone = edits::undo(&db, "en", edit).unwrap();
    assert_eq!(
        undone,
        Some(edits::Undone {
            restored: 1,
            kept: 0
        })
    );
    assert_eq!(languages(&db, &ids), before);

    let read = send(&db, &ids, "listLanguages", Value::Null);
    assert_eq!(read["edit"], Value::Null);
}

#[test]
fn an_unknown_action_an_unknown_field_and_a_refusal_answer_their_codes() {
    let (db, ids) = seeded();
    for (action, input, code) in [
        ("addAnything", Value::Null, "unknown_action"),
        (
            "addLanguage",
            json!({ "name": "Welsh", "extra": 1 }),
            "invalid_input",
        ),
        (
            "saveLanguages",
            json!({ "languages": [{ "id": "a", "name": "A", "extra": 1 }] }),
            "invalid_input",
        ),
        ("addLanguage", json!({ "name": "  " }), "language_empty"),
        ("addAgitation", json!({ "text": "" }), "agitation_empty"),
        (
            "saveLanguages",
            json!({ "languages": [{ "id": "a", "name": "" }] }),
            "language_list_invalid",
        ),
    ] {
        let reply = send(&db, &ids, action, input);
        assert_eq!(reply["code"], json!(code), "{action}");
        assert!(reply.get("value").is_none(), "{action}");
    }
}

#[test]
fn a_save_that_fails_after_writing_rolls_back() {
    fn write_then_fail(ctx: &Ctx, _: ()) -> Answer<()> {
        vocabulary::add_language(
            ctx,
            serde_json::from_value(json!({ "name": "Welsh" })).unwrap(),
        )?;
        Err(Failure::new("refused_late", "No."))
    }
    let (db, ids) = seeded();
    let before = languages(&db, &ids);
    let reply = dispatch(
        |a| a.save("writeThenFail", write_then_fail),
        &db,
        named("writeThenFail", Value::Null, None),
        &ids,
    );
    assert!(matches!(reply, Reply::Failed(failure) if failure.code == "refused_late"));
    assert_eq!(languages(&db, &ids), before);
}

#[test]
fn a_save_naming_a_missing_worksite_is_refused_and_a_read_falls_back() {
    let (db, ids) = seeded();
    let first = first_worksite(&db);
    let gone = create_worksite(db.conn(), &ids).unwrap().id;
    delete_worksite(db.conn(), &gone).unwrap();
    // Something to read, or an empty answer would pass for the fallback.
    send(&db, &ids, "addLanguage", json!({ "name": "Breton" }));
    let before = languages(&db, &ids);

    let save = call(
        &db,
        named("addLanguage", json!({ "name": "Welsh" }), Some(&gone)),
        &ids,
    );
    assert!(matches!(save, Reply::Failed(failure) if failure.code == "no_active_worksite"));
    assert_eq!(languages(&db, &ids), before);

    let read = call(&db, named("listLanguages", Value::Null, Some(&gone)), &ids);
    assert!(matches!(read, Reply::Done { value, .. } if value == before));

    delete_worksite(db.conn(), &first).unwrap();
    assert_eq!(languages(&db, &ids), json!([]));
}

#[test]
fn no_two_actions_have_the_same_name() {
    struct Names(Vec<&'static str>);
    impl Actions for Names {
        fn boot_read<I: Input, O: Output>(&mut self, name: &'static str, _: BootRun<I, O>) {
            self.0.push(name);
        }
        fn unlock<I: Input, O: Output>(&mut self, name: &'static str, _: BootRun<I, O>) {
            self.0.push(name);
        }
        fn app_lock<I: Input, O: Output>(&mut self, name: &'static str, _: BootRun<I, O>) {
            self.0.push(name);
        }
        fn swap<I: Input, O: Output>(&mut self, name: &'static str, _: BootRun<I, O>) {
            self.0.push(name);
        }
        fn read<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
            self.0.push(name);
        }
        fn save<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
            self.0.push(name);
        }
        fn change<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
            self.0.push(name);
        }
        fn replace<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
            self.0.push(name);
        }
    }
    let mut names = Names(Vec::new());
    actions(&mut names);
    let unique: BTreeSet<_> = names.0.iter().collect();
    assert_eq!(unique.len(), names.0.len(), "{:?}", names.0);
}

/// Every action, and whether it may run without an open database.
fn every_action() -> Vec<(&'static str, bool)> {
    struct Listed(Vec<(&'static str, bool)>);
    impl Actions for Listed {
        fn boot_read<I: Input, O: Output>(&mut self, name: &'static str, _: BootRun<I, O>) {
            self.0.push((name, true));
        }
        fn unlock<I: Input, O: Output>(&mut self, name: &'static str, _: BootRun<I, O>) {
            self.0.push((name, true));
        }
        fn app_lock<I: Input, O: Output>(&mut self, name: &'static str, _: BootRun<I, O>) {
            self.0.push((name, false));
        }
        fn swap<I: Input, O: Output>(&mut self, name: &'static str, _: BootRun<I, O>) {
            self.0.push((name, false));
        }
        fn read<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
            self.0.push((name, false));
        }
        fn save<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
            self.0.push((name, false));
        }
        fn change<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
            self.0.push((name, false));
        }
        fn replace<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
            self.0.push((name, false));
        }
    }
    let mut listed = Listed(Vec::new());
    actions(&mut listed);
    listed.0
}

/// The names are written out, so that listing one more action as `boot_read` or `unlock` is a
/// decision and not a slip.
#[test]
fn only_start_up_runs_without_an_open_database() {
    let path = std::env::temp_dir().join(format!("wobble-closed-{}.sqlite", std::process::id()));
    let ids = CounterId::new();
    let mut allowed = Vec::new();
    for (name, runs_while_closed) in every_action() {
        if runs_while_closed {
            allowed.push(name);
            continue;
        }
        let locked = handle::App::locked(path.to_str().unwrap());
        // A file that is no database cannot be unlocked, only recovered.
        std::fs::write(&path, "not a database").unwrap();
        let broken = handle::App::locked(path.to_str().unwrap());
        std::fs::remove_file(&path).unwrap();
        for (app, expected) in [
            (locked, "database_locked"),
            (broken, "database_recovery_required"),
        ] {
            let reply = app.call(named(name, Value::Null, None), &ids);
            assert!(
                matches!(&reply, Reply::Failed(failure) if failure.code == expected),
                "{name}: {reply:?}"
            );
        }
    }
    assert_eq!(allowed, ["bootStatus", "readLogs", "createData", "unlock"]);
}

#[test]
fn every_text_in_an_input_is_wiped() {
    let mut input = json!({
        "passphrase": "synthetic",
        "legacy": true,
        "nested": [{ "ticket": "synthetic" }, "synthetic"],
    });
    zeroize_value(&mut input);
    assert_eq!(
        input,
        json!({ "passphrase": "", "legacy": true, "nested": [{ "ticket": "" }, ""] })
    );
}

fn undo_it(ctx: &Ctx, edit: u64) -> Answer<()> {
    edits::undo(ctx.db, &ctx.locale, edit)?;
    Ok(())
}

#[test]
fn a_change_runs_its_own_transaction_and_a_replace_ends_undo() {
    fn new_worksite(ctx: &Ctx, _: ()) -> Answer<String> {
        Ok(create_worksite(ctx.db.conn(), &ctx.ids)?.id)
    }
    fn delete(ctx: &Ctx, _: ()) -> Answer<bool> {
        let id = &ctx.worksite.as_ref().expect("a Worksite").id;
        Ok(delete_worksite(ctx.db.conn(), id)?)
    }
    let (db, ids) = seeded();
    let before = languages(&db, &ids);
    let added = send(&db, &ids, "addLanguage", json!({ "name": "Welsh" }));
    let undone = dispatch(
        |a| a.change("undo", undo_it),
        &db,
        named("undo", added["edit"].clone(), None),
        &ids,
    );
    assert!(matches!(undone, Reply::Done { edit: None, .. }));
    assert_eq!(languages(&db, &ids), before);

    let edit = send(&db, &ids, "addLanguage", json!({ "name": "Welsh" }))["edit"].take();
    let gone = dispatch(
        |a| a.replace("delete", delete),
        &db,
        named("delete", Value::Null, None),
        &ids,
    );
    assert!(matches!(gone, Reply::Done { .. }));
    let expired = edits::undo(&db, "en", edit.as_u64().unwrap()).unwrap();
    assert_eq!(expired, None);

    // With no Worksite left, a change still runs.
    let made = dispatch(
        |a| a.change("create", new_worksite),
        &db,
        named("create", Value::Null, None),
        &ids,
    );
    assert!(matches!(made, Reply::Done { .. }));
}

#[test]
fn each_kind_tells_sync_what_to_do() {
    fn nothing(_: &Ctx, _: ()) -> Answer<()> {
        Ok(())
    }
    fn boot_nothing(_: &mut AppCtx, _: ()) -> Answer<()> {
        Ok(())
    }
    fn list(a: &mut Find) {
        a.boot_read("boot_read", boot_nothing);
        a.unlock("unlock", boot_nothing);
        a.swap("swap", boot_nothing);
        a.read("read", nothing);
        a.save("save", nothing);
        a.change("change", nothing);
        a.replace("replace", nothing);
    }
    for (name, effect) in [
        ("boot_read", Effect::Read),
        ("unlock", Effect::Unlocks),
        ("swap", Effect::ReplacesData),
        ("read", Effect::Read),
        ("save", Effect::Save),
        ("change", Effect::Save),
        ("replace", Effect::ReplacesData),
    ] {
        assert_eq!(find(list, name), Some((name, effect)));
    }
}

/// A read listed as anything else would wake Sync on every page load, and would show nothing
/// when the remembered Worksite is gone.
#[test]
fn loading_a_worksite_is_a_read_and_deleting_one_pauses_sync() {
    for (action, effect) in [
        ("loadDataset", Effect::Read),
        ("countWorkers", Effect::Read),
        ("readRuntime", Effect::Read),
        ("changeWorksite", Effect::Save),
        ("deleteWorksite", Effect::ReplacesData),
    ] {
        assert_eq!(action_effect(action), Some(effect), "{action}");
    }
}

#[test]
#[should_panic(expected = "is listed as a read, but it wrote")]
fn a_read_that_writes_fails_its_test() {
    let (db, ids) = seeded();
    dispatch(
        |a| a.read("addLanguage", vocabulary::add_language),
        &db,
        named("addLanguage", json!({ "name": "Welsh" }), None),
        &ids,
    );
}

#[test]
fn an_action_gets_the_language_of_the_call_or_english() {
    fn language(ctx: &Ctx, _: ()) -> Answer<String> {
        Ok(ctx.locale.clone())
    }
    let (db, ids) = seeded();
    for (locale, expected) in [
        (Some(" es-419 "), "es-419"),
        (Some(" "), "en"),
        (None, "en"),
    ] {
        let mut call = named("language", Value::Null, None);
        call.locale = locale.map(str::to_owned);
        let reply = dispatch(|a| a.read("language", language), &db, call, &ids);
        assert!(matches!(reply, Reply::Done { value, .. } if value == json!(expected)));
    }
}

#[test]
fn a_change_that_writes_to_a_recorded_table_fails_and_names_it() {
    let (db, ids) = seeded();
    let before = languages(&db, &ids);
    let reply = dispatch(
        |a| a.change("unrecordedLanguage", vocabulary::add_language),
        &db,
        named("unrecordedLanguage", json!({ "name": "Welsh" }), None),
        &ids,
    );
    assert!(
        matches!(&reply, Reply::Failed(failure)
            if failure.message.contains("Table languages changed outside edits::save")),
        "{reply:?}"
    );
    assert_eq!(languages(&db, &ids), before);
}

#[test]
fn app_lock_refuses_every_unlisted_action_and_unlocks_only_with_exact_passphrase() {
    struct Names(Vec<&'static str>);
    impl Actions for Names {
        fn boot_read<I: Input, O: Output>(&mut self, name: &'static str, _: BootRun<I, O>) {
            self.0.push(name);
        }
        fn unlock<I: Input, O: Output>(&mut self, name: &'static str, _: BootRun<I, O>) {
            self.0.push(name);
        }
        fn app_lock<I: Input, O: Output>(&mut self, name: &'static str, _: BootRun<I, O>) {
            self.0.push(name);
        }
        fn swap<I: Input, O: Output>(&mut self, name: &'static str, _: BootRun<I, O>) {
            self.0.push(name);
        }
        fn read<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
            self.0.push(name);
        }
        fn save<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
            self.0.push(name);
        }
        fn change<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
            self.0.push(name);
        }
        fn replace<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
            self.0.push(name);
        }
    }

    let path = crate::test_support::temp_db_path("app-lock-allowlist");
    let _ = std::fs::remove_file(&path);
    let ids = CounterId::new();
    let passphrase = "  exact synthetic passphrase  ";
    let key = Secret::from_passphrase(passphrase).unwrap();

    // Nothing to lock before the database is open.
    let unopened = handle::App::locked(&path);
    let before_open = unopened.call(named("lock", Value::Null, None), &ids);
    assert!(
        matches!(before_open, Reply::Failed(ref failure) if failure.code == crate::key::BOOT_LOCKED_CODE),
        "{before_open:?}"
    );

    let app = handle::App::open_keyed(&path, Some(&key));
    let locked = app.call(named("lock", Value::Null, None), &ids);
    assert!(matches!(locked, Reply::Done { .. }), "{locked:?}");
    assert!(app.is_app_locked());

    // bootStatus reports locked (with appLocked: true), so a reloaded page shows the lock screen.
    let status =
        serde_json::to_value(app.call(named("bootStatus", Value::Null, None), &ids)).unwrap();
    assert_eq!(status["value"]["state"], json!("locked"));
    assert_eq!(status["value"]["appLocked"], json!(true));

    // Walk every registered action: only the four listed actions pass while locked.
    let mut names = Names(Vec::new());
    actions(&mut names);
    assert!(names.0.len() > 20, "expected full action list");
    for name in &names.0 {
        if matches!(
            *name,
            "bootStatus" | "unlockApp" | "readAutoBackup" | "runAutoBackup"
        ) {
            continue;
        }
        let reply = app.call(named(name, Value::Null, None), &ids);
        assert!(
            matches!(reply, Reply::Failed(ref failure) if failure.code == crate::key::APP_LOCKED_CODE),
            "action {name} should be refused with app_locked while locked, got {reply:?}"
        );
    }

    // Auto-backup actions keep working while locked.
    let read_auto = app.call(named("readAutoBackup", Value::Null, None), &ids);
    assert!(matches!(read_auto, Reply::Done { .. }), "{read_auto:?}");
    let run_auto = app.call(
        named("runAutoBackup", json!({ "force": false }), None),
        &ids,
    );
    assert!(matches!(run_auto, Reply::Done { .. }), "{run_auto:?}");

    // with_sync_db keeps working while locked.
    let sync_ok = app.with_sync_db(|db| {
        let count: i64 = db
            .conn()
            .query_row("SELECT COUNT(*) FROM worksites", [], |row| row.get(0))?;
        Ok(count)
    });
    assert!(sync_ok.is_ok(), "{sync_ok:?}");

    // Wrong passphrase and trimmed passphrase (spaces count) stay locked.
    for wrong in ["wrong passphrase", passphrase.trim()] {
        let reply = app.call(
            named("unlockApp", json!({ "passphrase": wrong }), None),
            &ids,
        );
        assert!(
            matches!(reply, Reply::Failed(ref failure) if failure.code == crate::key::WRONG_KEY_CODE),
            "{reply:?}"
        );
        assert!(app.is_app_locked());
    }

    // Exact passphrase unlocks and restores normal access.
    let unlocked = serde_json::to_value(app.call(
        named("unlockApp", json!({ "passphrase": passphrase }), None),
        &ids,
    ))
    .unwrap();
    assert_eq!(unlocked["value"]["state"], json!("open"));
    assert!(!app.is_app_locked());
    let settings = app.call(named("readSettings", Value::Null, None), &ids);
    assert!(matches!(settings, Reply::Done { .. }), "{settings:?}");

    drop(app);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(format!("{path}-wal"));
    let _ = std::fs::remove_file(format!("{path}-shm"));
}

#[test]
fn host_unlock_requires_touch_id_setting_and_current_lock_generation() {
    let path = crate::test_support::temp_db_path("app-lock-host-unlock");
    let _ = std::fs::remove_file(&path);
    let ids = CounterId::new();
    let passphrase = "synthetic touch id unlock passphrase";
    let key = Secret::from_passphrase(passphrase).unwrap();

    let app = handle::App::open_keyed(&path, Some(&key));
    assert!(!app.touch_id_unlock_enabled());
    assert_eq!(app.app_lock_generation(), None);

    // Lock with touchIdUnlock off: host unlock is refused even with the current generation.
    let locked = app.call(named("lock", Value::Null, None), &ids);
    assert!(matches!(locked, Reply::Done { .. }), "{locked:?}");
    let gen0 = app
        .app_lock_generation()
        .expect("locked app reports generation");
    assert!(!app.unlock_from_host(gen0));
    assert!(app.is_app_locked());

    // Unlock with passphrase and enable touchIdUnlock.
    let unlocked = app.call(
        named("unlockApp", json!({ "passphrase": passphrase }), None),
        &ids,
    );
    assert!(matches!(unlocked, Reply::Done { .. }), "{unlocked:?}");
    let saved = app.call(
        named("saveSettings", json!({ "touchIdUnlock": true }), None),
        &ids,
    );
    assert!(matches!(saved, Reply::Done { .. }), "{saved:?}");
    assert!(app.touch_id_unlock_enabled());

    // Lock again: a wrong generation is refused, the current generation unlocks.
    let locked = app.call(named("lock", Value::Null, None), &ids);
    assert!(matches!(locked, Reply::Done { .. }), "{locked:?}");
    let gen1 = app.app_lock_generation().expect("generation after lock");
    assert!(gen1 > gen0);
    assert!(!app.unlock_from_host(gen0));
    assert!(!app.unlock_from_host(gen1 + 1));
    assert!(app.is_app_locked());

    assert!(app.unlock_from_host(gen1));
    assert!(!app.is_app_locked());
    assert_eq!(app.app_lock_generation(), None);

    // A stale success from before the latest lock is refused.
    let locked = app.call(named("lock", Value::Null, None), &ids);
    assert!(matches!(locked, Reply::Done { .. }), "{locked:?}");
    let gen2 = app.app_lock_generation().expect("generation after relock");
    assert!(gen2 > gen1);
    assert!(
        !app.unlock_from_host(gen1),
        "stale lock generation from before the latest lock must be refused"
    );
    assert!(app.is_app_locked());
    assert!(app.unlock_from_host(gen2));
    assert!(!app.is_app_locked());

    drop(app);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(format!("{path}-wal"));
    let _ = std::fs::remove_file(format!("{path}-shm"));
}

#[test]
fn verify_open_passphrase_requires_unlocked_encrypted_db_and_exact_match() {
    let path = crate::test_support::temp_db_path("app-lock-verify-open-passphrase");
    let _ = std::fs::remove_file(&path);
    let ids = CounterId::new();
    let passphrase = "  synthetic launch setup phrase  ";
    let key = Secret::from_passphrase(passphrase).unwrap();

    // Closed database refuses.
    let closed = handle::App::locked(&path);
    assert!(!closed.verify_open_passphrase(passphrase));

    // Open unlocked database accepts only the exact passphrase.
    let app = handle::App::open_keyed(&path, Some(&key));
    assert!(app.verify_open_passphrase(passphrase));
    assert!(!app.verify_open_passphrase(passphrase.trim()));
    assert!(!app.verify_open_passphrase("wrong passphrase"));
    assert!(!app.verify_open_passphrase(""));

    // Locked database refuses even the right passphrase.
    let locked = app.call(named("lock", Value::Null, None), &ids);
    assert!(matches!(locked, Reply::Done { .. }), "{locked:?}");
    assert!(!app.verify_open_passphrase(passphrase));

    drop(app);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(format!("{path}-wal"));
    let _ = std::fs::remove_file(format!("{path}-shm"));
}
