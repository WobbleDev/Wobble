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
    assert_eq!(
        edits::undo(&db, "en", edit).unwrap(),
        edits::Undone::Restored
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
        fn read<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
            self.0.push(name);
        }
        fn save<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
            self.0.push(name);
        }
    }
    let mut names = Names(Vec::new());
    actions(&mut names);
    let unique: BTreeSet<_> = names.0.iter().collect();
    assert_eq!(unique.len(), names.0.len(), "{:?}", names.0);
}
