use serde_json::{json, Value};

use crate::actions::fixtures::dispatch;
use crate::actions::{call, Call, Failure, Reply};
use crate::assembly::read_workers;
use crate::attribute_persistence::get_worker_attributes;
use crate::db::Db;
use crate::id::CounterId;
use crate::test_support::{first_worksite, request, seeded};
use crate::worksite_persistence::{create_worksite, delete_worksite, resolve_active_worksite};

fn save_attributes_call(
    db: &Db,
    ids: &CounterId,
    worksite: Option<&str>,
    attributes: Value,
) -> Reply {
    call(
        db,
        Call {
            action: "saveAttributes".to_owned(),
            input: json!({ "attributes": attributes }),
            worksite: worksite.map(str::to_owned),
            locale: None,
        },
        ids,
    )
}

fn expect_done(reply: Reply) -> Value {
    match reply {
        Reply::Done { value, .. } => value,
        Reply::Failed(failure) => panic!("expected success, got {failure:?}"),
    }
}

fn expect_failed(reply: Reply) -> Failure {
    match reply {
        Reply::Failed(failure) => failure,
        Reply::Done { value, .. } => panic!("expected failure, got {value}"),
    }
}

#[test]
fn save_attributes_refuses_when_there_is_no_active_worksite_or_worksite_is_gone() {
    let (db, ids) = seeded();
    let second = create_worksite(db.conn(), &ids).unwrap();
    delete_worksite(db.conn(), &second.id).unwrap();

    // A gone Worksite is refused rather than falling back to the first Worksite.
    let gone = expect_failed(save_attributes_call(&db, &ids, Some(&second.id), json!([])));
    assert_eq!(gone.code, "no_active_worksite");
    assert_eq!(gone.message, "There is no Active Worksite.");

    // Deleting the remaining Worksite refuses too, even with invalid input.
    let id = first_worksite(&db);
    delete_worksite(db.conn(), &id).unwrap();
    let missing = expect_failed(call(
        &db,
        Call {
            action: "saveAttributes".to_owned(),
            input: json!({}),
            worksite: None,
            locale: None,
        },
        &ids,
    ));
    assert_eq!(missing.code, "no_active_worksite");
    assert_eq!(missing.message, "There is no Active Worksite.");
}

#[test]
fn save_attributes_trims_names_and_options_and_answers_the_stored_configuration() {
    let (db, ids) = seeded();

    let saved = expect_done(save_attributes_call(
        &db,
        &ids,
        None,
        json!([
            {
                "id": "dept",
                "name": "  Department  ",
                "kind": "tag",
                "options": [
                    { "id": "dinner", "value": "  Dinner  " },
                    { "id": "prep", "value": " Prep " }
                ]
            }
        ]),
    ));

    assert_eq!(
        saved,
        json!([
            { "id": "dept", "name": "Department", "kind": "tag", "options": [
                { "id": "dinner", "value": "Dinner", "abbreviation": "Dinner", "abbreviationOrigin": "generated" },
                { "id": "prep", "value": "Prep", "abbreviation": "Prep", "abbreviationOrigin": "generated" }
            ] }
        ])
    );
}

fn configuration(departments: Value, shifts: Value) -> Value {
    json!([
        { "id": "dept", "name": "Department", "kind": "category", "options": departments },
        { "id": "shifts", "name": "Shifts", "kind": "tag", "options": shifts }
    ])
}

fn save_configuration(db: &Db, ids: &CounterId, departments: Value, shifts: Value) -> Reply {
    save_attributes_call(db, ids, None, configuration(departments, shifts))
}

/// Adds a Worker holding the given answer ids through `createWorker`.
fn add_worker(db: &Db, ids: &CounterId, name: &str, department: &str, shifts: Value) {
    let response = dispatch(
        db,
        &request(
            "createWorker",
            "",
            Some(json!({
                "name": name,
                "email": "",
                "phone": "",
                "assessment": "Unassessed",
                "attributes": { "dept": department, "shifts": shifts },
                "agitations": [],
                "languages": [],
                "relationships": [],
                "notes": []
            })),
        ),
        ids,
    );
    assert_eq!(response.status, 201, "{:?}", response.body);
}

/// One Worker's stored answer ids, read back through the assembly.
fn held_by(db: &Db, name: &str) -> Value {
    let worksite = resolve_active_worksite(db.conn(), None).unwrap();
    read_workers(db.conn(), &worksite)
        .unwrap()
        .into_iter()
        .find(|worker| worker.name == name)
        .expect("the Worker")
        .attributes
}

#[test]
fn a_renamed_answer_keeps_every_holder_because_the_id_stays() {
    let (db, ids) = seeded();
    expect_done(save_configuration(
        &db,
        &ids,
        json!([{ "id": "d1", "value": "Front" }, { "id": "d2", "value": "Back" }]),
        json!([{ "id": "s1", "value": "Dinner" }, { "id": "s2", "value": "Brunch" }]),
    ));
    add_worker(&db, &ids, "Ann", "d2", json!(["s1", "s2"]));
    add_worker(&db, &ids, "Bo", "", json!(["s2"]));

    expect_done(save_configuration(
        &db,
        &ids,
        json!([{ "id": "d1", "value": "Front" }, { "id": "d2", "value": "Rear" }]),
        json!([{ "id": "s1", "value": "Supper" }, { "id": "s2", "value": "Brunch" }]),
    ));

    // A second rename, chained onto the first, still resolves by id.
    let chained = expect_done(save_configuration(
        &db,
        &ids,
        json!([{ "id": "d1", "value": "Front" }, { "id": "d2", "value": "Behind" }]),
        json!([{ "id": "s1", "value": "Late" }, { "id": "s2", "value": "Brunch" }]),
    ));

    assert_eq!(
        held_by(&db, "Ann"),
        json!({ "dept": "d2", "shifts": ["s1", "s2"] })
    );
    assert_eq!(held_by(&db, "Bo"), json!({ "dept": "", "shifts": ["s2"] }));
    assert_eq!(chained[0]["options"][1]["value"], "Behind");
}

#[test]
fn a_removed_answer_is_pruned_from_every_worker_who_holds_it() {
    let (db, ids) = seeded();
    expect_done(save_configuration(
        &db,
        &ids,
        json!([{ "id": "d1", "value": "Front" }, { "id": "d2", "value": "Back" }]),
        json!([{ "id": "s1", "value": "Dinner" }, { "id": "s2", "value": "Brunch" }]),
    ));
    add_worker(&db, &ids, "Ann", "d2", json!(["s1", "s2"]));
    add_worker(&db, &ids, "Bo", "", json!(["s2"]));

    expect_done(save_configuration(
        &db,
        &ids,
        json!([{ "id": "d1", "value": "Front" }]),
        json!([{ "id": "s1", "value": "Dinner" }]),
    ));

    assert_eq!(held_by(&db, "Ann"), json!({ "dept": "", "shifts": ["s1"] }));
    assert_eq!(held_by(&db, "Bo"), json!({ "dept": "", "shifts": [] }));
}

#[test]
fn a_category_merge_moves_every_holder_of_the_folded_answer_to_the_survivor() {
    let (db, ids) = seeded();
    expect_done(save_configuration(
        &db,
        &ids,
        json!([{ "id": "d1", "value": "Front" }, { "id": "d2", "value": "Back" }]),
        json!([]),
    ));
    add_worker(&db, &ids, "Ann", "d2", json!([]));
    add_worker(&db, &ids, "Bo", "d1", json!([]));

    let merged = expect_done(save_configuration(
        &db,
        &ids,
        json!([
            { "id": "d1", "value": "Front" },
            { "id": "d2", "value": "Back", "mergedInto": "d1" }
        ]),
        json!([]),
    ));
    assert_eq!(
        merged[0]["options"],
        json!([{ "id": "d1", "value": "Front", "abbreviation": "Front", "abbreviationOrigin": "generated" }])
    );

    assert_eq!(held_by(&db, "Ann"), json!({ "dept": "d1", "shifts": [] }));
    assert_eq!(held_by(&db, "Bo"), json!({ "dept": "d1", "shifts": [] }));
}

#[test]
fn a_tag_merge_ends_a_worker_who_held_both_with_the_survivor_once() {
    let (db, ids) = seeded();
    expect_done(save_configuration(
        &db,
        &ids,
        json!([]),
        json!([{ "id": "s1", "value": "Dinner" }, { "id": "s2", "value": "Brunch" }]),
    ));
    add_worker(&db, &ids, "Ann", "", json!(["s1", "s2"]));
    add_worker(&db, &ids, "Bo", "", json!(["s2"]));

    expect_done(save_configuration(
        &db,
        &ids,
        json!([]),
        json!([
            { "id": "s1", "value": "Dinner" },
            { "id": "s2", "value": "Brunch", "mergedInto": "s1" }
        ]),
    ));

    assert_eq!(held_by(&db, "Ann"), json!({ "dept": "", "shifts": ["s1"] }));
    assert_eq!(held_by(&db, "Bo"), json!({ "dept": "", "shifts": ["s1"] }));
}

#[test]
fn swapping_two_answers_texts_by_id_moves_no_worker() {
    let (db, ids) = seeded();
    expect_done(save_configuration(
        &db,
        &ids,
        json!([{ "id": "d1", "value": "Front" }, { "id": "d2", "value": "Back" }]),
        json!([]),
    ));
    add_worker(&db, &ids, "Ann", "d1", json!([]));
    add_worker(&db, &ids, "Bo", "d2", json!([]));

    let swapped = expect_done(save_configuration(
        &db,
        &ids,
        json!([{ "id": "d1", "value": "Back" }, { "id": "d2", "value": "Front" }]),
        json!([]),
    ));

    // Ann still holds d1, which now reads "Back": identity followed the id, not the text.
    assert_eq!(held_by(&db, "Ann"), json!({ "dept": "d1", "shifts": [] }));
    assert_eq!(held_by(&db, "Bo"), json!({ "dept": "d2", "shifts": [] }));
    assert_eq!(swapped[0]["options"][0]["value"], "Back");
}

#[test]
fn a_failed_save_rolls_back_the_definitions_and_the_worker_rewrites_together() {
    let (db, ids) = seeded();
    expect_done(save_configuration(
        &db,
        &ids,
        json!([{ "id": "d1", "value": "Front" }, { "id": "d2", "value": "Back" }]),
        json!([{ "id": "s1", "value": "Dinner" }, { "id": "s2", "value": "Brunch" }]),
    ));
    add_worker(&db, &ids, "Ann", "d2", json!(["s1", "s2"]));
    let worksite = resolve_active_worksite(db.conn(), None).unwrap();
    let definitions_before = get_worker_attributes(db.conn(), &worksite).unwrap();
    let held_before = held_by(&db, "Ann");

    // Refuse every worker answer rewrite, so the Save fails after the definitions moved.
    db.conn()
        .execute_batch(
            "CREATE TRIGGER refuse_answer_insert BEFORE INSERT ON worker_attribute_values \
                 BEGIN SELECT RAISE(ABORT, 'refused'); END; \
                 CREATE TRIGGER refuse_answer_update BEFORE UPDATE ON worker_attribute_values \
                 BEGIN SELECT RAISE(ABORT, 'refused'); END;",
        )
        .unwrap();

    // A rename, a merge into d1 that Ann must follow, and a removal of s2 that Ann holds.
    let failed = expect_failed(save_configuration(
        &db,
        &ids,
        json!([
            { "id": "d1", "value": "Front" },
            { "id": "d2", "value": "Rear", "mergedInto": "d1" }
        ]),
        json!([{ "id": "s1", "value": "Supper" }]),
    ));
    assert_eq!(failed.code, "database");

    assert_eq!(
        get_worker_attributes(db.conn(), &worksite).unwrap(),
        definitions_before
    );
    assert_eq!(held_by(&db, "Ann"), held_before);
}

/// Two ordinary Attributes, each with a Central parent and a Store A child. The extra
/// Role answer is appended for a hierarchy edit.
fn hierarchy_configuration(extra_role: Value) -> Value {
    let mut role = vec![
        json!({ "id": "r-central", "value": "Central" }),
        json!({ "id": "r-store-a", "value": "Store A", "parentId": "r-central" }),
    ];
    if !extra_role.is_null() {
        role.push(extra_role);
    }
    json!([
        { "id": "role", "name": "Role", "kind": "category", "options": role },
        { "id": "location", "name": "Location", "kind": "category", "options": [
            { "id": "l-central", "value": "Central" },
            { "id": "l-store-a", "value": "Store A", "parentId": "l-central" }
        ] }
    ])
}

#[test]
fn hierarchy_saves_parents_and_preserves_ids_order_holders_and_drafts() {
    let (db, ids) = seeded();
    expect_done(save_attributes_call(
        &db,
        &ids,
        None,
        hierarchy_configuration(Value::Null),
    ));

    let created = dispatch(
        &db,
        &request(
            "createWorker",
            "",
            Some(json!({
                "name": "Ann", "email": "", "phone": "", "assessment": "Unassessed",
                "attributes": { "role": "r-central", "location": "l-central" },
                "agitations": [], "languages": [], "relationships": [], "notes": []
            })),
        ),
        &ids,
    );
    assert_eq!(created.status, 201, "{:?}", created.body);

    let draft = dispatch(
        &db,
        &request(
            "saveDraft",
            "new",
            Some(json!({
                "update": {
                    "name": "Draft Worker", "email": "", "phone": "", "assessment": "Unassessed",
                    "attributes": { "role": "r-store-a", "location": "" },
                    "agitations": [], "languages": [], "relationships": [], "notes": []
                },
                "base": null,
                "pendingNote": { "text": "keep this note" }
            })),
        ),
        &ids,
    );
    assert_eq!(draft.status, 200, "{:?}", draft.body);

    // Rename the parent, add a child beneath Store A, and keep every id and position.
    let edited = expect_done(save_attributes_call(
        &db,
        &ids,
        None,
        json!([
            { "id": "role", "name": "Role", "kind": "category", "options": [
                { "id": "r-central", "value": "Downtown" },
                { "id": "r-store-a", "value": "Store A", "parentId": "r-central" },
                { "id": "r-dock", "value": "Loading dock", "parentId": "r-store-a" }
            ] },
            { "id": "location", "name": "Location", "kind": "category", "options": [
                { "id": "l-central", "value": "Downtown" },
                { "id": "l-store-a", "value": "Store A", "parentId": "l-central" }
            ] }
        ]),
    ));
    assert_eq!(
        edited[0]["options"],
        json!([
            { "id": "r-central", "value": "Downtown", "abbreviation": "Downtown", "abbreviationOrigin": "generated" },
            { "id": "r-store-a", "value": "Store A", "parentId": "r-central", "abbreviation": "Store A", "abbreviationOrigin": "generated" },
            { "id": "r-dock", "value": "Loading dock", "parentId": "r-store-a", "abbreviation": "Loading d…", "abbreviationOrigin": "generated" }
        ])
    );

    let dataset = dispatch(&db, &request("loadDataset", "", None), &ids);
    assert_eq!(dataset.status, 200, "{:?}", dataset.body);
    let worker = &dataset.body["workers"][0];
    assert_eq!(
        worker["attributes"],
        json!({ "role": "r-central", "location": "l-central" })
    );

    let restored = dispatch(&db, &request("readDraft", "new", None), &ids);
    assert_eq!(
        restored.body["draft"]["update"]["attributes"],
        json!({ "role": "r-store-a", "location": "" })
    );
    assert_eq!(
        restored.body["draft"]["pendingNote"]["text"],
        "keep this note"
    );
}

#[test]
fn a_direct_parent_selection_saves_the_parent_without_inventing_a_child() {
    let (db, ids) = seeded();
    expect_done(save_attributes_call(
        &db,
        &ids,
        None,
        hierarchy_configuration(Value::Null),
    ));
    let created = dispatch(
        &db,
        &request(
            "createWorker",
            "",
            Some(json!({
                "name": "Casey", "email": "", "phone": "", "assessment": "Unassessed",
                "attributes": { "role": "r-central", "location": "l-central" },
                "agitations": [], "languages": [], "relationships": [], "notes": []
            })),
        ),
        &ids,
    );
    assert_eq!(created.status, 201, "{:?}", created.body);

    let dataset = dispatch(&db, &request("loadDataset", "", None), &ids);
    let worker = &dataset.body["workers"][0];
    assert_eq!(
        worker["attributes"],
        json!({ "role": "r-central", "location": "l-central" })
    );
    // Selecting the parent created no child answer.
    assert_eq!(
        dataset.body["attributes"][1]["options"],
        json!([
            { "id": "l-central", "value": "Central", "abbreviation": "Central", "abbreviationOrigin": "generated" },
            { "id": "l-store-a", "value": "Store A", "parentId": "l-central", "abbreviation": "Store A", "abbreviationOrigin": "generated" }
        ])
    );
    assert_eq!(
        dataset.body["attributes"][0]["options"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn a_legacy_save_cannot_remove_a_branch_that_still_has_children() {
    let (db, ids) = seeded();
    expect_done(save_attributes_call(
        &db,
        &ids,
        None,
        hierarchy_configuration(Value::Null),
    ));
    let created = dispatch(
        &db,
        &request(
            "createWorker",
            "",
            Some(json!({
                "name": "Dana", "email": "", "phone": "", "assessment": "Unassessed",
                "attributes": { "role": "", "location": "l-store-a" }, "agitations": [], "languages": [], "relationships": [], "notes": []
            })),
        ),
        &ids,
    );
    assert_eq!(created.status, 201, "{:?}", created.body);
    let _worker_id = created.body["worker"]["id"].as_str().unwrap().to_owned();
    let before = dispatch(&db, &request("loadDataset", "", None), &ids).body;

    // Removing the parent and its child in one array Save is a branch removal the
    // legacy shape cannot prove, so it is refused and nothing moves.
    let mut without_branch = hierarchy_configuration(Value::Null);
    without_branch[1]["options"] = json!([]);
    let refused = expect_failed(save_attributes_call(&db, &ids, None, without_branch));
    assert_eq!(refused.code, "configuration_answer_has_children");
    assert_eq!(
        dispatch(&db, &request("loadDataset", "", None), &ids).body,
        before
    );
}

/// Every kind of change another device can save, against a page that has not read it yet.
#[test]
fn a_save_from_an_outdated_list_is_refused_and_undoes_nothing() {
    let (db, ids) = seeded();
    let field = |name: &str, kind: &str, options: Value| json!({ "id": "shift", "name": name, "kind": kind, "options": options });
    let note = json!({ "id": "note", "name": "Note", "kind": "text", "options": [] });
    let (day, night) = (
        json!({ "id": "day", "value": "Day" }),
        json!({ "id": "night", "value": "Night" }),
    );
    let stored =
        || dispatch(&db, &request("loadDataset", "", None), &ids).body["attributes"].clone();
    let save = |action: &str, input: Value| {
        call(
            &db,
            Call {
                action: action.to_owned(),
                input,
                worksite: None,
                locale: None,
            },
            &ids,
        )
    };

    let resolutions = json!({
        "removedAnswers": [], "removedAttributes": [], "cardinality": [], "attributeMoves": [], "modeChanges": []
    });

    let first = json!([field("Shift", "tag", json!([day, night])), note]);
    for changed in [
        json!([field("Shift", "tag", json!([day, night]))]),
        json!([field("Shift", "tag", json!([day, night])), note, { "id": "new", "name": "New", "kind": "text", "options": [] }]),
        json!([note, field("Shift", "tag", json!([day, night]))]),
        json!([field("Rota", "tag", json!([day, night])), note]),
        json!([field("Shift", "category", json!([day, night])), note]),
        json!([
            field(
                "Shift",
                "tag",
                json!([day, night, { "id": "eve", "value": "Evening" }])
            ),
            note
        ]),
        json!([
            field(
                "Shift",
                "tag",
                json!([{ "id": "day", "value": "Early" }, night])
            ),
            note
        ]),
        json!([field("Shift", "tag", json!([night, day])), note]),
        json!([
            field(
                "Shift",
                "tag",
                json!([day, { "id": "night", "value": "Night", "parentId": "day" }])
            ),
            note
        ]),
        json!([
            field(
                "Shift",
                "tag",
                json!([{ "id": "day", "value": "Day", "abbreviation": "DD", "abbreviationOrigin": "edited" }, night])
            ),
            note
        ]),
    ] {
        expect_done(save_attributes_call(&db, &ids, None, first.clone()));
        let known = stored();
        // The page's own list is what it read, so an ordinary save goes through.
        expect_done(save(
            "saveAttributes",
            json!({ "attributes": first, "known": known }),
        ));

        expect_done(save_attributes_call(&db, &ids, None, changed.clone()));
        let after = stored();
        let refused = expect_failed(save(
            "saveAttributes",
            json!({ "attributes": first, "known": known }),
        ));
        assert_eq!(refused.code, "stale_configuration_preview", "{changed}");

        // A preview is computed from the stored list, so its base alone would let this through.
        let base = expect_done(save(
            "previewConfiguration",
            json!({ "attributes": first, "agitations": [], "languages": [] }),
        ))["base"]
            .clone();
        let refused = expect_failed(save(
            "saveConfiguration",
            json!({
                "attributes": first,
                "base": base,
                "resolutions": resolutions,
                "known": known
            }),
        ));
        assert_eq!(refused.code, "stale_configuration_preview", "{changed}");
        assert_eq!(stored(), after);

        // Read again, the same save is allowed.
        expect_done(save(
            "saveConfiguration",
            json!({
                "attributes": first,
                "base": base,
                "resolutions": resolutions,
                "known": after
            }),
        ));
    }
}

#[test]
fn invalid_hierarchies_are_refused_through_the_request_boundary_without_writes() {
    let (db, ids) = seeded();
    expect_done(save_attributes_call(
        &db,
        &ids,
        None,
        hierarchy_configuration(Value::Null),
    ));
    let before = dispatch(&db, &request("loadDataset", "", None), &ids).body;

    let mut cross_attribute = hierarchy_configuration(Value::Null);
    cross_attribute[0]["options"][1]["parentId"] = json!("l-central");
    let invalid = [
        // Two answers parent each other.
        json!([
            { "id": "role", "name": "Role", "kind": "category", "options": [
                { "id": "a", "value": "A", "parentId": "b" },
                { "id": "b", "value": "B", "parentId": "a" }
            ] }
        ]),
        // A longer loop back to its own start.
        json!([
            { "id": "role", "name": "Role", "kind": "category", "options": [
                { "id": "a", "value": "A", "parentId": "b" },
                { "id": "b", "value": "B", "parentId": "c" },
                { "id": "c", "value": "C", "parentId": "a" }
            ] }
        ]),
        // An answer as its own parent.
        json!([
            { "id": "role", "name": "Role", "kind": "category", "options": [
                { "id": "a", "value": "A", "parentId": "a" }
            ] }
        ]),
        // A parent in another Attribute.
        cross_attribute,
        // A parent that does not exist.
        json!([
            { "id": "role", "name": "Role", "kind": "category", "options": [
                { "id": "a", "value": "A", "parentId": "nope" }
            ] }
        ]),
        // Two siblings under Central with the same label.
        json!([
            { "id": "role", "name": "Role", "kind": "category", "options": [
                { "id": "central", "value": "Central" },
                { "id": "a", "value": "Packing", "parentId": "central" },
                { "id": "b", "value": " packing ", "parentId": "central" }
            ] }
        ]),
        // A merge that folds a parent away while a child still points at it.
        json!([
            { "id": "role", "name": "Role", "kind": "category", "options": [
                { "id": "central", "value": "Central", "mergedInto": "other" },
                { "id": "other", "value": "Other" },
                { "id": "store-a", "value": "Store A", "parentId": "central" }
            ] }
        ]),
    ];
    for body in invalid {
        expect_failed(save_attributes_call(&db, &ids, None, body.clone()));
        assert_eq!(
            dispatch(&db, &request("loadDataset", "", None), &ids).body,
            before,
            "{body} changed the dataset"
        );
    }
}

#[test]
fn a_save_refuses_text_on_the_wire_duplicate_ids_and_dangling_merges() {
    let (db, ids) = seeded();
    let refused = [
        // The pre-v14 contract: answers as plain text.
        configuration(json!(["Front"]), json!([])),
        // An answer id repeated across the Worksite.
        configuration(
            json!([{ "id": "x", "value": "Front" }]),
            json!([{ "id": "x", "value": "Dinner" }]),
        ),
        // Two answers whose texts differ only by case.
        configuration(
            json!([{ "id": "d1", "value": "Front" }, { "id": "d2", "value": "front" }]),
            json!([]),
        ),
        // A merge into an answer the Attribute does not keep.
        configuration(
            json!([
                { "id": "d1", "value": "Front", "mergedInto": "nope" },
                { "id": "d2", "value": "Back" }
            ]),
            json!([]),
        ),
        // A merge into an answer that is itself being folded.
        configuration(
            json!([
                { "id": "d1", "value": "Front", "mergedInto": "d2" },
                { "id": "d2", "value": "Back", "mergedInto": "d1" }
            ]),
            json!([]),
        ),
    ];
    for body in refused {
        expect_failed(save_attributes_call(&db, &ids, None, body));
    }
}
