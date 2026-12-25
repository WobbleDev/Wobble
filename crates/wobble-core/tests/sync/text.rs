//! Text Attributes: one line per Worker, through saves, Undo, merges and Sync.

use serde_json::{json, Value};
use wobble_core::actions::Reply;

use crate::peers::{exchange, pair_after, Peer};

const NICK: &str = "nick";

fn nickname(name: &str, kind: &str) -> Value {
    json!({ "id": NICK, "name": name, "kind": kind, "options": [] })
}

fn fields(definitions: Value) -> Value {
    json!({ "attributes": definitions })
}

fn create_field(peer: &Peer) {
    peer.done(
        "saveAttributes",
        fields(json!([nickname("Nickname", "text")])),
    );
}

fn write(peer: &Peer, worker: &str, value: &str) {
    peer.done("editWorker", edit(worker, value));
}

fn edit(worker: &str, value: &str) -> Value {
    json!({ "id": worker, "change": { "kind": "attribute", "attributeId": NICK, "value": value } })
}

fn worker(peer: &Peer, id: &str) -> Value {
    peer.done("loadDataset", Value::Null)["workers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|worker| worker["id"] == id)
        .unwrap()
        .clone()
}

fn text(peer: &Peer, id: &str) -> Value {
    worker(peer, id)["attributes"][NICK].clone()
}

fn code(peer: &Peer, action: &str, input: Value) -> &'static str {
    match peer.act(action, input) {
        Reply::Failed(failure) => failure.code,
        Reply::Done { value, .. } => panic!("{action} was accepted: {value}"),
    }
}

/// Merges, keeping the survivor's name, with `texts` as the side chosen for the text field.
/// `None` expects no question about it. Answers the edit's number.
fn merge_choosing(peer: &Peer, survivor: &str, absorbed: &str, texts: Option<&str>) -> u64 {
    let ids = json!({ "survivorId": survivor, "absorbedId": absorbed });
    let preview = peer.done("previewMerge", ids.clone());
    let asked = preview["attributeConflicts"].as_array().unwrap().len();
    assert_eq!(asked, usize::from(texts.is_some()));
    let mut input = ids;
    input["readSet"] = preview["readSet"].clone();
    let mut decisions = json!({ "scalars": { "name": "survivor" }, "attributes": {} });
    if let Some(side) = texts {
        decisions["attributes"][NICK] = json!(side);
    }
    input["decisions"] = decisions;
    match peer.act("mergeWorkers", input) {
        Reply::Done { edit, .. } => edit.expect("a merge gives an Undo number"),
        Reply::Failed(failure) => panic!("{failure:?}"),
    }
}

fn merge(peer: &Peer, survivor: &str, absorbed: &str) -> u64 {
    merge_choosing(peer, survivor, absorbed, None)
}

/// Two devices with a text field and two Workers who have not answered it.
fn two_devices() -> (Peer, Peer, String, String) {
    let (mut first, mut second) = (String::new(), String::new());
    let (a, b) = pair_after(|a| {
        create_field(a);
        first = a.add_worker("Ada Example");
        second = a.add_worker("Ada E. Example");
    });
    (a, b, first, second)
}

#[test]
fn a_save_keeps_one_trimmed_line_of_at_most_200_characters() {
    let (a, _, ada, _) = two_devices();
    assert_eq!(text(&a, &ada), "");

    let longest = "é".repeat(200);
    write(&a, &ada, &format!("  {longest}\r\n"));
    assert_eq!(text(&a, &ada), longest.as_str());
    write(&a, &ada, "Night\n\nshift");
    assert_eq!(text(&a, &ada), "Night shift");

    let too_long = "é".repeat(201);
    assert_eq!(
        code(&a, "editWorker", edit(&ada, &too_long)),
        "text_too_long"
    );
    let mut whole = worker(&a, &ada);
    whole["attributes"][NICK] = json!(too_long);
    assert_eq!(code(&a, "saveWorker", whole.clone()), "text_too_long");
    whole.as_object_mut().unwrap().remove("id");
    assert_eq!(code(&a, "createWorker", whole), "text_too_long");
    let contact = |text: &str| json!({ "contacts": [{ "name": "Test Import", "attributes": { NICK: text } }] });
    assert_eq!(
        code(&a, "importWorkers", contact(&too_long)),
        "text_too_long"
    );
    let imported = a.done("importWorkers", contact(" Imp\n"));
    let id = imported["created"][0]["id"].as_str().unwrap();
    assert_eq!(text(&a, id), "Imp");
    let mut list = edit(&ada, "");
    list["change"]["value"] = json!(["Night"]);
    assert!(matches!(a.act("editWorker", list), Reply::Failed(_)));
    assert_eq!(text(&a, &ada), "Night shift");

    write(&a, &ada, " \n ");
    assert_eq!(text(&a, &ada), "");
}

#[test]
fn a_text_field_takes_no_answers_and_its_kind_is_fixed() {
    let (a, _, ada, _) = two_devices();
    write(&a, &ada, "Addie");

    a.done(
        "saveAttributes",
        fields(json!([nickname("Goes by", "text")])),
    );
    for kind in ["category", "tag"] {
        let input = fields(json!([nickname("Goes by", kind)]));
        assert_eq!(code(&a, "saveAttributes", input), "text_kind_fixed");
    }
    let mut with_answer = nickname("Goes by", "text");
    with_answer["options"] = json!([{ "id": "one", "value": "One" }]);
    assert_eq!(
        code(&a, "saveAttributes", fields(json!([with_answer]))),
        "invalid_attribute_definitions"
    );
    assert_eq!(text(&a, &ada), "Addie");

    let role = json!({ "id": "role", "name": "Role", "kind": "category", "options": [] });
    a.done(
        "saveAttributes",
        fields(json!([nickname("Goes by", "text"), role])),
    );
    let input = fields(json!([
        nickname("Goes by", "text"),
        nickname("Role", "text")
    ]));
    assert!(matches!(a.act("saveAttributes", input), Reply::Failed(_)));
    let mut became_text = role.clone();
    became_text["kind"] = json!("text");
    let input = fields(json!([nickname("Goes by", "text"), became_text]));
    assert_eq!(code(&a, "saveAttributes", input), "text_kind_fixed");
}

#[test]
fn a_save_of_text_is_one_edit_and_undo_leaves_a_newer_text_alone() {
    let (a, b, ada, _) = two_devices();
    let saved = |value: &str| match a.act("editWorker", edit(&ada, value)) {
        Reply::Done { edit, .. } => edit.expect("a save gives an Undo number"),
        Reply::Failed(failure) => panic!("{failure:?}"),
    };
    saved("Addie");
    exchange(&a, &b);

    let change = saved("Ace");
    let sent = a.drain();
    assert_eq!(sent.len(), 1, "one save, one envelope");
    b.receive_all(&sent);
    let undone = a.done("undo", json!({ "edit": change }));
    assert_eq!(undone, json!({ "restored": 1, "kept": 0 }));
    assert_eq!(text(&a, &ada), "Addie");

    let change = saved("Ace");
    exchange(&a, &b);
    write(&b, &ada, "Newer");
    exchange(&a, &b);
    let undone = a.done("undo", json!({ "edit": change }));
    assert_eq!(undone, json!({ "restored": 0, "kept": 1 }));
    assert_eq!(text(&a, &ada), "Newer");
}

#[test]
fn two_devices_end_up_equal_after_create_answer_edit_merge_and_delete() {
    let (mut ada, mut other) = (String::new(), String::new());
    let (a, b) = pair_after(|a| {
        ada = a.add_worker("Ada Example");
        other = a.add_worker("Ada E. Example");
    });
    let same = || {
        let shown = |peer: &Peer| {
            let data = peer.done("loadDataset", Value::Null);
            json!([data["attributes"], worker(peer, &ada)["attributes"]])
        };
        assert_eq!(shown(&a), shown(&b));
    };

    create_field(&a);
    exchange(&a, &b);
    same();

    write(&a, &other, "Addie");
    exchange(&a, &b);
    assert_eq!(text(&b, &other), "Addie");

    write(&a, &ada, "From A");
    write(&b, &ada, "From B");
    let (from_a, from_b) = (a.drain(), b.drain());
    b.receive_all(&from_a);
    a.receive_all(&from_b);
    same();
    // Applying a change twice does nothing.
    let before = text(&b, &ada);
    b.receive_all(&from_a);
    assert_eq!(text(&b, &ada), before);
    assert!(b.drain().is_empty());

    // The kept Worker's text is empty, so the other one's is used.
    write(&a, &ada, "");
    exchange(&a, &b);
    merge(&a, &ada, &other);
    exchange(&a, &b);
    same();
    assert_eq!(text(&b, &ada), "Addie");

    a.done(
        "saveAttributes",
        fields(json!([nickname("Nickname", "text")])),
    );
    let preview = a.done(
        "previewConfiguration",
        json!({ "attributes": [], "agitations": [], "languages": [] }),
    );
    a.done(
        "saveConfiguration",
        json!({
            "attributes": [],
            "base": preview["base"],
            "resolutions": {
                "removedAnswers": [],
                "removedAttributes": [{ "attributeId": NICK }],
            },
        }),
    );
    exchange(&a, &b);
    same();
    assert_eq!(worker(&b, &ada)["attributes"], json!({}));
}

#[test]
fn a_merge_asks_which_of_two_texts_to_keep() {
    for (side, kept) in [("survivor", "Kept"), ("absorbed", "Folded")] {
        let (a, b, ada, other) = two_devices();
        write(&a, &ada, "Kept");
        write(&a, &other, "Folded");
        merge_choosing(&a, &ada, &other, Some(side));
        exchange(&a, &b);
        assert_eq!(text(&a, &ada), kept);
        assert_eq!(text(&b, &ada), kept);
    }
}

#[test]
fn undo_of_a_merge_puts_both_texts_back_on_both_devices() {
    for (kept, folded) in [("Kept", "Folded"), ("", "Folded")] {
        let (a, b, ada, other) = two_devices();
        write(&a, &ada, kept);
        write(&a, &other, folded);
        exchange(&a, &b);
        let side = (!kept.is_empty()).then_some("survivor");
        let edit = merge_choosing(&a, &ada, &other, side);
        exchange(&a, &b);
        a.done("undo", json!({ "edit": edit }));
        exchange(&a, &b);
        for peer in [&a, &b] {
            assert_eq!(text(peer, &ada), kept);
            assert_eq!(text(peer, &other), folded);
        }
    }
}

/// A change from another device must not trim or cut what someone is still typing.
#[test]
fn an_unsaved_text_stays_as_typed_when_a_change_arrives() {
    let (a, b, ada, _) = two_devices();
    for typed in ["Night ".to_owned(), "é".repeat(201)] {
        let mut base = worker(&b, &ada);
        base.as_object_mut().unwrap().remove("id");
        let mut update = base.clone();
        update["attributes"][NICK] = json!(typed);
        let draft = json!({ "update": update, "base": base, "pendingNote": { "text": "" } });
        b.call("saveDraft", &ada, Some(draft));
        a.add_worker("Test Arrival");
        b.receive_all(&a.drain());
        let draft = b.call("readDraft", &ada, None)["draft"].clone();
        assert_eq!(draft["update"]["attributes"][NICK], json!(typed));
    }
}

/// Each device merges the pair the other way round, so the surviving record has an empty text
/// on one side; the filled one still wins on both.
#[test]
fn a_filled_text_survives_merges_made_in_opposite_directions() {
    let (a, b, first, second) = two_devices();
    let survivor = first.clone().min(second.clone());
    let other = first.max(second);
    write(&a, &other, "Addie");
    exchange(&a, &b);

    merge(&a, &survivor, &other);
    merge(&b, &other, &survivor);
    exchange(&a, &b);
    exchange(&a, &b);

    assert_eq!(text(&a, &survivor), "Addie");
    assert_eq!(text(&b, &survivor), "Addie");
}

#[test]
fn a_long_text_from_sync_is_cut_to_the_limit() {
    let (a, b, ada, _) = two_devices();
    let long = format!("Line one\n{}", "é".repeat(300));
    a.capture(|crdt| crdt.set_worker_attribute_value(&ada, NICK, &json!(long)));
    b.receive_all(&a.drain());
    assert_eq!(
        text(&b, &ada),
        format!("Line one {}", "é".repeat(191)).as_str()
    );
}

#[test]
fn an_import_with_texts_is_one_message_and_one_undo() {
    let (a, b, ada, _) = two_devices();
    write(&a, &ada, "Addie");
    exchange(&a, &b);
    let contacts = json!([
        { "name": "Test Cam", "attributes": { NICK: "Cam\nbo" } },
        { "name": "Test Dee" },
    ]);
    let Reply::Done { value, edit } = a.act("importWorkers", json!({ "contacts": contacts }))
    else {
        panic!("the import failed");
    };
    let cam = value["created"][0]["id"].as_str().unwrap();
    let sent = a.drain();
    assert_eq!(sent.len(), 1);
    b.receive_all(&sent);
    assert_eq!(text(&b, cam), "Cam bo");

    a.done("undo", json!({ "edit": edit }));
    exchange(&a, &b);
    for peer in [&a, &b] {
        let data = peer.done("loadDataset", Value::Null);
        assert_eq!(data["workers"].as_array().unwrap().len(), 2);
        assert_eq!(text(peer, &ada), "Addie");
    }
}
