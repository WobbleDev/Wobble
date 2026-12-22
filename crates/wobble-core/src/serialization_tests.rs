use super::*;
use crate::domain::assessment::ASSESSMENT_OPTIONS;
use serde_json::json;

fn department() -> Value {
    json!({
        "id": "a1",
        "name": "Department",
        "kind": "category",
        "options": [{"id": "d-foh", "value": "Front of House"}, {"id": "d-boh", "value": "Back of House"}]
    })
}

fn shifts() -> Value {
    json!({
        "id": "a2",
        "name": "Shifts",
        "kind": "tag",
        "options": [{"id": "s-dinner", "value": "Dinner"}, {"id": "s-brunch", "value": "Brunch"}]
    })
}

fn attributes() -> Vec<Value> {
    vec![department(), shifts()]
}

fn valid_update() -> Value {
    json!({
        "name": "Lise Meitner",
        "email": "lise.meitner@example.test",
        "phone": "",
        "assessment": "Supporter",
        "attributes": { "a1": "d-foh", "a2": ["s-dinner"] },
        "agitations": ["g1"],
        "languages": [],
        "relationships": ["w02"],
        "notes": []
    })
}

/// The TS `{ ...validUpdate, key: value }` spread.
fn with(update: &Value, key: &str, value: Value) -> Value {
    let mut spread = update.clone();
    spread[key] = value;
    spread
}

fn without(update: &Value, key: &str) -> Value {
    let mut spread = update.clone();
    spread.as_object_mut().expect("an update").remove(key);
    spread
}

#[test]
fn is_assessment_option_accepts_every_configured_option() {
    for option in ASSESSMENT_OPTIONS {
        assert!(is_assessment_option(&json!(option)));
    }
}

#[test]
fn is_assessment_option_rejects_unknown_mistyped_or_untrimmed_values() {
    assert!(!is_assessment_option(&json!("supporter")));
    assert!(!is_assessment_option(&json!("Supporter ")));
    assert!(!is_assessment_option(&json!(42)));
    assert!(!is_assessment_option(&Value::Null));
}

#[test]
fn accepts_a_definition_with_no_options() {
    assert!(is_worker_attribute_definition(
        &json!({ "id": "a3", "name": "Notes", "kind": "category", "options": [] })
    ));
}

#[test]
fn rejects_unknown_keys_unknown_kinds_and_untrimmed_identities() {
    assert!(!is_worker_attribute_definition(&with(
        &department(),
        "extra",
        json!(true)
    )));
    assert!(!is_worker_attribute_definition(&with(
        &department(),
        "kind",
        json!("single")
    )));
    assert!(!is_worker_attribute_definition(&with(
        &department(),
        "id",
        json!(" a1")
    )));
    assert!(!is_worker_attribute_definition(&with(
        &department(),
        "name",
        json!("   ")
    )));
}

#[test]
fn rejects_options_that_repeat_apart_from_case_or_padding() {
    assert!(!is_worker_attribute_definition(&with(
        &department(),
        "options",
        json!([{"id": "s-1", "value": "Dinner"}, {"id": "s-2", "value": "dinner"}])
    )));
    assert!(!is_worker_attribute_definition(&with(
        &department(),
        "options",
        json!([{"id": "s-1", "value": "Dinner"}, {"id": "s-2", "value": " Dinner "}])
    )));
}

/// An Attribute whose answers form Central / Store A, Central / Packing and a root
/// Other / Packing: the same label under two different parents is legitimate.
fn hierarchy() -> Value {
    json!({
        "id": "a4",
        "name": "Location",
        "kind": "category",
        "options": [
            { "id": "central", "value": "Central" },
            { "id": "store-a", "value": "Store A", "parentId": "central" },
            { "id": "central-packing", "value": "Packing", "parentId": "central" },
            { "id": "other", "value": "Other" },
            { "id": "other-packing", "value": "Packing", "parentId": "other" }
        ]
    })
}

#[test]
fn accepts_a_hierarchy_and_keeps_same_named_answers_under_different_parents() {
    assert!(is_worker_attribute_definition(&hierarchy()));
}

#[test]
fn rejects_a_label_repeated_under_one_parent_but_not_under_another() {
    // Two roots named "Other" collide with each other.
    assert!(!is_worker_attribute_definition(&with(
        &hierarchy(),
        "options",
        json!([
            { "id": "other", "value": "Other" },
            { "id": "other-2", "value": " other " }
        ])
    )));

    // Two children of Central named "Packing" collide, apart from case and padding.
    assert!(!is_worker_attribute_definition(&with(
        &hierarchy(),
        "options",
        json!([
            { "id": "central", "value": "Central" },
            { "id": "central-packing", "value": "Packing", "parentId": "central" },
            { "id": "central-packing-2", "value": " packing ", "parentId": "central" }
        ])
    )));

    // The same label one level apart is a different path, not a collision.
    assert!(is_worker_attribute_definition(&with(
        &hierarchy(),
        "options",
        json!([
            { "id": "central", "value": "Packing" },
            { "id": "central-packing", "value": "Packing", "parentId": "central" }
        ])
    )));
}

#[test]
fn rejects_self_parented_cross_attribute_dangling_and_cyclic_parents() {
    let with_parent = |parent: &str| {
        with(
            &hierarchy(),
            "options",
            json!([
                { "id": "central", "value": "Central", "parentId": parent },
                { "id": "store-a", "value": "Store A", "parentId": "central" }
            ]),
        )
    };

    assert!(!is_worker_attribute_definition(&with_parent("central")));
    assert!(!is_worker_attribute_definition(&with_parent("missing")));
    assert!(!is_worker_attribute_definition(&with_parent("s-dinner")));

    // A two-answer cycle and a longer chain back to its start.
    for options in [
        json!([
            { "id": "a", "value": "A", "parentId": "b" },
            { "id": "b", "value": "B", "parentId": "a" }
        ]),
        json!([
            { "id": "a", "value": "A", "parentId": "c" },
            { "id": "b", "value": "B", "parentId": "a" },
            { "id": "c", "value": "C", "parentId": "b" }
        ]),
    ] {
        assert!(!is_worker_attribute_definition(&with(
            &hierarchy(),
            "options",
            options
        )));
    }
}

#[test]
fn rejects_a_merge_or_removal_that_would_strand_a_surviving_child() {
    // Folding Central away while its child survives leaves a dangling parent.
    assert!(!is_worker_attribute_definition(&json!({
        "id": "a5",
        "name": "Location",
        "kind": "category",
        "options": [
            { "id": "central", "value": "Central", "mergedInto": "other" },
            { "id": "other", "value": "Other" },
            { "id": "store-a", "value": "Store A", "parentId": "central" }
        ]
    })));

    // Folding a leaf is still a merge: its surviving siblings keep a valid parent.
    assert!(is_worker_attribute_definition(&json!({
        "id": "a5",
        "name": "Location",
        "kind": "category",
        "options": [
            { "id": "central", "value": "Central" },
            { "id": "store-a", "value": "Store A", "parentId": "central" },
            { "id": "store-a-2", "value": "Store A2", "parentId": "central", "mergedInto": "store-a" }
        ]
    })));
}

#[test]
fn diagnoses_sibling_label_clashes_and_hierarchy_breakage() {
    let sibling = json!([{
        "id": "loc",
        "name": "Location",
        "kind": "category",
        "options": [
            { "id": "central", "value": "Central" },
            { "id": "a", "value": "Packing", "parentId": "central" },
            { "id": "b", "value": " packing ", "parentId": "central" }
        ]
    }]);
    let diagnosis = diagnose_attribute_hierarchy(&sibling).expect("a sibling clash");
    assert_eq!(diagnosis.code, "configuration_sibling_label_conflict");
    assert!(diagnosis.message.contains("\"a\""), "{}", diagnosis.message);
    assert!(diagnosis.message.contains("\"b\""), "{}", diagnosis.message);

    let same_label_elsewhere = json!([{
        "id": "loc",
        "name": "Location",
        "kind": "category",
        "options": [
            { "id": "central", "value": "Central" },
            { "id": "other", "value": "Other" },
            { "id": "a", "value": "Packing", "parentId": "central" },
            { "id": "b", "value": "Packing", "parentId": "other" }
        ]
    }]);
    assert!(diagnose_attribute_hierarchy(&same_label_elsewhere).is_none());

    let invalid = [
        json!([{
            "id": "loc",
            "name": "Location",
            "kind": "category",
            "options": [
                { "id": "a", "value": "A", "parentId": "b" },
                { "id": "b", "value": "B", "parentId": "a" }
            ]
        }]),
        json!([{
            "id": "loc",
            "name": "Location",
            "kind": "category",
            "options": [{ "id": "a", "value": "A", "parentId": "missing" }]
        }]),
        json!([{
            "id": "loc",
            "name": "Location",
            "kind": "category",
            "options": [{ "id": "a", "value": "A", "parentId": "a" }]
        }]),
    ];
    for value in invalid {
        let diagnosis = diagnose_attribute_hierarchy(&value).expect("a hierarchy problem");
        assert_eq!(diagnosis.code, "configuration_hierarchy_invalid", "{value}");
    }

    // A shape that is not readable enough to diagnose stays with the generic refusal.
    assert!(diagnose_attribute_hierarchy(&json!([{ "id": "loc" }])).is_none());
    assert!(diagnose_attribute_hierarchy(&json!([{
        "id": "loc",
        "options": [{ "id": "a" }]
    }]))
    .is_none());
}

#[test]
fn diagnoses_an_attribute_name_repeated_ignoring_case_and_spacing() {
    let repeated = json!([
        { "id": "loc", "name": "Location", "kind": "category", "options": [] },
        { "id": "area", "name": " location ", "kind": "tag", "options": [] }
    ]);
    let diagnosis = diagnose_attribute_hierarchy(&repeated).expect("a repeated name");
    assert_eq!(diagnosis.code, "configuration_attribute_name_exists");
    assert_eq!(
        diagnosis.message,
        "An Attribute named \"location\" already exists. Attribute names must be different, ignoring case and spacing."
    );

    let distinct = json!([
        { "id": "loc", "name": "Location", "kind": "category", "options": [] },
        { "id": "area", "name": "Locations", "kind": "tag", "options": [] }
    ]);
    assert!(diagnose_attribute_hierarchy(&distinct).is_none());
}

#[test]
fn configuration_accepts_the_configured_columns() {
    assert!(is_worker_attribute_configuration(&Value::Array(
        attributes()
    )));
    assert!(is_worker_attribute_configuration(&json!([])));
}

#[test]
fn configuration_rejects_repeated_ids_or_case_variant_names() {
    let repeated_id = vec![department(), with(&shifts(), "id", json!("a1"))];
    assert!(!is_worker_attribute_configuration(&Value::Array(
        repeated_id
    )));

    let repeated_name = vec![department(), with(&shifts(), "name", json!("department"))];
    assert!(!is_worker_attribute_configuration(&Value::Array(
        repeated_name
    )));
}

#[test]
fn attribute_value_allows_a_category_to_be_cleared_but_not_invented() {
    assert!(is_worker_attribute_value(&json!(""), &department()));
    assert!(is_worker_attribute_value(&json!("d-foh"), &department()));
    assert!(!is_worker_attribute_value(
        &json!("d-kitchen"),
        &department()
    ));
    assert!(!is_worker_attribute_value(&json!(["d-foh"]), &department()));
}

#[test]
fn attribute_value_requires_a_tag_to_be_a_unique_subset_of_options() {
    assert!(is_worker_attribute_value(
        &json!(["s-dinner", "s-brunch"]),
        &shifts()
    ));
    assert!(is_worker_attribute_value(&json!([]), &shifts()));
    assert!(!is_worker_attribute_value(
        &json!(["s-dinner", "s-dinner"]),
        &shifts()
    ));
    assert!(!is_worker_attribute_value(&json!(["s-lunch"]), &shifts()));
    assert!(!is_worker_attribute_value(&json!("s-dinner"), &shifts()));
}

#[test]
fn worker_update_accepts_a_complete_worker_update() {
    assert!(is_worker_update(&valid_update(), &attributes()));
}

#[test]
fn worker_update_rejects_unknown_keys_and_missing_fields() {
    assert!(!is_worker_update(
        &with(&valid_update(), "id", json!("w01")),
        &attributes()
    ));
    assert!(!is_worker_update(
        &without(&valid_update(), "phone"),
        &attributes()
    ));
    assert!(!is_worker_update(
        &with(&valid_update(), "assignments", json!([])),
        &attributes()
    ));
}

#[test]
fn worker_update_rejects_attribute_values_that_do_not_line_up() {
    assert!(!is_worker_update(
        &with(&valid_update(), "attributes", json!({ "a1": "d-foh" })),
        &attributes()
    ));
    assert!(!is_worker_update(
        &with(
            &valid_update(),
            "attributes",
            json!({ "a1": "d-foh", "a2": ["s-dinner"], "a3": "x" })
        ),
        &attributes()
    ));
    assert!(!is_worker_update(
        &with(
            &valid_update(),
            "attributes",
            json!({ "a1": "d-kitchen", "a2": ["s-dinner"] })
        ),
        &attributes()
    ));
}

#[test]
fn worker_update_rejects_repeated_relationships_and_ids() {
    assert!(!is_worker_update(
        &with(&valid_update(), "relationships", json!(["w02", "w02"])),
        &attributes()
    ));
    assert!(!is_worker_update(
        &with(&valid_update(), "agitations", json!(["g1", "g1"])),
        &attributes()
    ));
    assert!(!is_worker_update(
        &with(&valid_update(), "agitations", json!([""])),
        &attributes()
    ));
    assert!(!is_worker_update(
        &with(&valid_update(), "languages", json!(["la1", "la1"])),
        &attributes()
    ));
    assert!(!is_worker_update(
        &with(&valid_update(), "languages", json!([""])),
        &attributes()
    ));
}

#[test]
fn worker_update_rejects_note_lists_that_are_missing_blank_or_garbage() {
    assert!(!is_worker_update(
        &without(&valid_update(), "notes"),
        &attributes()
    ));
    assert!(!is_worker_update(
        &with(
            &valid_update(),
            "notes",
            json!([{ "id": "n1", "text": "", "timestamp": "2026-01-01T00:00:00.000Z" }])
        ),
        &attributes()
    ));
    assert!(!is_worker_update(
        &with(
            &valid_update(),
            "notes",
            json!([{ "id": "n1", "text": "Called", "timestamp": "yesterday" }])
        ),
        &attributes()
    ));
    assert!(!is_worker_update(
        &with(
            &valid_update(),
            "notes",
            json!([
                { "id": "n1", "text": "Called", "timestamp": "2026-01-01T00:00:00.000Z" },
                { "id": "n1", "text": "Called again", "timestamp": "2026-01-02T00:00:00.000Z" }
            ])
        ),
        &attributes()
    ));
}

#[test]
fn worker_update_still_rejects_the_retired_details_blob() {
    assert!(!is_worker_update(
        &with(
            &valid_update(),
            "details",
            json!({ "agitations": [], "notes": [] })
        ),
        &attributes()
    ));
}

#[test]
fn agitation_list_accepts_a_list_of_distinct_agitations() {
    assert!(is_agitation_list(&json!([
        { "id": "g1", "text": "Unpaid overtime" },
        { "id": "g2", "text": "Broken rota" }
    ])));
}

#[test]
fn agitation_list_rejects_repeated_ids_repeated_text_and_blank_text() {
    assert!(!is_agitation_list(&json!([
        { "id": "g1", "text": "Unpaid overtime" },
        { "id": "g1", "text": "Broken rota" }
    ])));
    assert!(!is_agitation_list(&json!([
        { "id": "g1", "text": "Unpaid overtime" },
        { "id": "g2", "text": "unpaid OVERTIME" }
    ])));
    assert!(!is_agitation_list(&json!([{ "id": "g1", "text": "   " }])));
    assert!(!is_agitation_list(
        &json!([{ "id": "g1", "text": "x", "extra": true }])
    ));
}

#[test]
fn agitation_ids_require_a_unique_list_of_non_empty_strings() {
    assert!(is_agitation_ids(&json!(["g1", "g2"])));
    assert!(is_agitation_ids(&json!([])));
    assert!(!is_agitation_ids(&json!(["g1", "g1"])));
    assert!(!is_agitation_ids(&json!([""])));
    assert!(!is_agitation_ids(&json!([1])));
}

#[test]
fn agitation_text_requires_a_non_blank_string() {
    assert!(is_agitation_text(&json!("Unpaid overtime")));
    assert!(!is_agitation_text(&json!("   ")));
    assert!(!is_agitation_text(&json!(42)));
}

#[test]
fn language_list_accepts_a_list_of_distinct_languages() {
    assert!(is_language_list(&json!([
        { "id": "la1", "name": "Spanish" },
        { "id": "la2", "name": "Polish" }
    ])));
}

#[test]
fn language_list_rejects_repeated_ids_repeated_names_and_blank_names() {
    assert!(!is_language_list(&json!([
        { "id": "la1", "name": "Spanish" },
        { "id": "la1", "name": "Polish" }
    ])));
    assert!(!is_language_list(&json!([
        { "id": "la1", "name": "Spanish" },
        { "id": "la2", "name": "spanish" }
    ])));
    assert!(!is_language_list(&json!([{ "id": "la1", "name": "   " }])));
    assert!(!is_language_list(
        &json!([{ "id": "la1", "name": "Spanish", "extra": true }])
    ));
}

#[test]
fn language_ids_require_a_unique_list_of_non_empty_strings() {
    assert!(is_language_ids(&json!(["la1", "la2"])));
    assert!(is_language_ids(&json!([])));
    assert!(!is_language_ids(&json!(["la1", "la1"])));
    assert!(!is_language_ids(&json!([""])));
    assert!(!is_language_ids(&json!([1])));
}

#[test]
fn language_name_requires_a_non_blank_string() {
    assert!(is_language_name(&json!("Spanish")));
    assert!(!is_language_name(&json!("   ")));
    assert!(!is_language_name(&json!(42)));
}

#[test]
fn committee_goal_accepts_whole_numbers_from_one_to_one_hundred() {
    assert!(is_committee_goal(&json!(1)));
    assert!(is_committee_goal(&json!(5)));
    assert!(is_committee_goal(&json!(100)));
}

#[test]
fn committee_goal_rejects_non_integers_out_of_range_values_and_non_numbers() {
    assert!(!is_committee_goal(&json!(0)));
    assert!(!is_committee_goal(&json!(101)));
    assert!(!is_committee_goal(&json!(1.5)));
    assert!(!is_committee_goal(&json!(-1)));
    assert!(!is_committee_goal(&json!("5")));
    // Number.NaN and Number.POSITIVE_INFINITY have no JSON representation.
    assert!(!is_committee_goal(&Value::Null));
}

#[test]
fn committee_goal_accepts_integer_valued_floats_like_js() {
    // JS is_committee_goal = Number.isInteger(value) && 1 <= value <= 100.
    assert!(is_committee_goal(&json!(5.0))); // Number.isInteger(5.0) === true
    assert!(is_committee_goal(&json!(1e2))); // 100.0
    assert!(!is_committee_goal(&json!(1.5)));
    assert!(!is_committee_goal(&json!(0.0)));
}

#[test]
fn import_contacts_require_a_non_empty_batch_of_named_contacts() {
    assert!(!is_worker_import_contacts(&json!([])));
    assert!(is_worker_import_contacts(
        &json!([{ "name": "Rosalind Franklin" }])
    ));
    assert!(!is_worker_import_contacts(&json!([{ "name": "   " }])));
    assert!(!is_worker_import_contacts(
        &json!([{ "name": "Rosalind Franklin" }, { "name": "" }])
    ));
}

#[test]
fn import_contacts_reject_non_string_but_present_contact_details() {
    assert!(!is_worker_import_contacts(
        &json!([{ "name": "Rosalind Franklin", "email": 42 }])
    ));
    assert!(is_worker_import_contacts(
        &json!([{ "name": "Rosalind Franklin", "phone": "(555) 010-0199" }])
    ));
}

// The asymmetries the TS guards rely on, pinned so a tidy-up cannot erase them.

#[test]
fn attribute_definition_enforces_trim_equality_on_the_id_only() {
    assert!(!is_worker_attribute_definition(&with(
        &department(),
        "id",
        json!("a1 ")
    )));
    assert!(is_worker_attribute_definition(&with(
        &department(),
        "name",
        json!(" Department ")
    )));
}

#[test]
fn worker_update_allows_empty_strings_in_the_free_text_fields() {
    let blank = with(&valid_update(), "phone", json!(""));
    assert!(is_worker_update(&blank, &attributes()));
    assert!(is_worker_update(
        &with(&blank, "name", json!("")),
        &attributes()
    ));
    assert!(is_worker_update(
        &with(&blank, "email", json!("")),
        &attributes()
    ));
}

#[test]
fn worker_update_allows_empty_string_relationship_ids() {
    assert!(is_worker_update(
        &with(&valid_update(), "relationships", json!(["", "w02"])),
        &attributes()
    ));
}

#[test]
fn worker_notes_allow_extra_keys() {
    assert!(is_worker_notes(&json!([
        { "id": "n1", "text": "Called", "timestamp": "2026-01-01T00:00:00.000Z", "extra": true }
    ])));
}

#[test]
fn worker_notes_accept_edited_at_when_it_is_valid() {
    assert!(is_worker_notes(&json!([
        {
            "id": "n1",
            "text": "Called",
            "timestamp": "2026-01-01T00:00:00.000Z",
            "editedAt": "2026-01-02T09:30:00.000Z"
        }
    ])));
}

#[test]
fn worker_notes_ignore_a_legacy_occurred_on() {
    assert!(is_worker_notes(&json!([
        { "id": "n1", "text": "Called", "timestamp": "2026-01-01T00:00:00.000Z", "occurredOn": "2026-02-30" }
    ])));
}

#[test]
fn worker_notes_reject_an_unparseable_edited_at() {
    assert!(!is_worker_notes(&json!([
        {
            "id": "n1",
            "text": "Called",
            "timestamp": "2026-01-01T00:00:00.000Z",
            "editedAt": "yesterday"
        }
    ])));
}

#[test]
fn import_contacts_allow_extra_keys() {
    assert!(is_worker_import_contacts(&json!([
        { "name": "Rosalind Franklin", "extra": true }
    ])));
}

#[test]
fn note_timestamps_accept_the_iso_shape_and_reject_everything_else() {
    assert!(is_note_timestamp("2026-01-01T00:00:00.000Z"));
    assert!(is_note_timestamp("2026-01-01T00:00:00Z"));
    assert!(is_note_timestamp("2026-01-01T00:00:00+01:00"));
    assert!(is_note_timestamp("2026-01-01T00:00:00.5-05:30"));
    assert!(!is_note_timestamp("yesterday"));
    assert!(!is_note_timestamp("2026-01-01"));
    assert!(!is_note_timestamp("2026-01-01T00:00:00"));
    assert!(!is_note_timestamp("2026-01-01T00:00:00.Z"));
    assert!(!is_note_timestamp("2026-01-01T00:00:00+0100"));
    assert!(!is_note_timestamp("2026-01-01T00:00:00Z "));
}
