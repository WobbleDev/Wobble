use super::*;

fn compute_attribute_migration_plan(
    existing_definitions: &[PositionedWorkerAttributeDefinition],
    worker_ids: &[String],
    existing_values_by_worker: &HashMap<String, HashMap<String, Value>>,
    definitions: &[WorkerAttributeDefinition],
) -> Result<AttributeMigrationPlan> {
    compute_attribute_migration_plan_in(
        "en",
        existing_definitions,
        worker_ids,
        existing_values_by_worker,
        definitions,
        true,
    )
}

/// Answers whose id is their text, so the expectations below read as the texts did.
fn answers(texts: &[&str]) -> Vec<StoredAnswer> {
    texts
        .iter()
        .map(|text| StoredAnswer {
            id: (*text).to_owned(),
            value: (*text).to_owned(),
            parent_id: None,
            mode: None,
            abbreviation: Some(crate::abbreviation::generate("en", text, &[], &[])),
            abbreviation_origin: Some(crate::abbreviation::ORIGIN_GENERATED.to_owned()),
            merged_into: None,
        })
        .collect()
}

fn definition(id: &str, kind: &str, options: &[&str], name: &str) -> WorkerAttributeDefinition {
    WorkerAttributeDefinition {
        id: id.to_owned(),
        name: name.to_owned(),
        kind: kind.to_owned(),
        options: answers(options),
    }
}

fn existing(
    id: &str,
    position: i64,
    kind: &str,
    options: &[&str],
    name: &str,
) -> PositionedWorkerAttributeDefinition {
    PositionedWorkerAttributeDefinition {
        id: id.to_owned(),
        name: name.to_owned(),
        kind: kind.to_owned(),
        options: answers(options),
        position,
    }
}

/// The spec helper's defaults: a tag with `['one', 'two']` named after its id.
fn default_definition(id: &str) -> WorkerAttributeDefinition {
    definition(id, "tag", &["one", "two"], id)
}

fn default_existing(id: &str, position: i64) -> PositionedWorkerAttributeDefinition {
    existing(id, position, "tag", &["one", "two"], id)
}

fn values(entries: &[(&str, &str, Value)]) -> HashMap<String, HashMap<String, Value>> {
    let mut by_worker: HashMap<String, HashMap<String, Value>> = HashMap::new();
    for (worker_id, attribute_id, value) in entries {
        by_worker
            .entry((*worker_id).to_owned())
            .or_default()
            .insert((*attribute_id).to_owned(), value.clone());
    }
    by_worker
}

fn write(worker_id: &str, attribute_id: &str, value: Value) -> AttributeValueWrite {
    AttributeValueWrite {
        worker_id: worker_id.to_owned(),
        attribute_id: attribute_id.to_owned(),
        value,
    }
}

#[test]
fn empty_values_follow_the_kind() {
    assert_eq!(empty_attribute_value("category"), json!(""));
    assert_eq!(empty_attribute_value("tag"), json!([]));
}

#[test]
fn blanks_exactly_the_renamed_survivors_in_a_name_swap() {
    let plan = compute_attribute_migration_plan(
        &[
            existing("a", 0, "tag", &["one"], "A"),
            existing("b", 1, "tag", &["two"], "B"),
        ],
        &["w1".to_owned()],
        &HashMap::new(),
        &[
            definition("a", "tag", &["one"], "B"),
            definition("b", "tag", &["two"], "A"),
        ],
    )
    .unwrap();

    assert_eq!(plan.delete_definition_ids, Vec::<String>::new());
    assert_eq!(plan.blank_name_ids, ["a", "b"]);
    assert_eq!(
        plan.upsert_definitions,
        [
            existing("a", 0, "tag", &["one"], "B"),
            existing("b", 1, "tag", &["two"], "A"),
        ]
    );
    assert_eq!(plan.value_writes, Vec::new());
}

#[test]
fn blanks_only_the_definition_that_actually_changes_name() {
    let plan = compute_attribute_migration_plan(
        &[
            existing("a", 0, "tag", &["one"], "A"),
            existing("b", 1, "tag", &["two"], "B"),
        ],
        &[],
        &HashMap::new(),
        &[
            definition("a", "tag", &["one"], "A"),
            definition("b", "tag", &["two"], "C"),
        ],
    )
    .unwrap();

    assert_eq!(plan.blank_name_ids, ["b"]);
    assert_eq!(
        plan.upsert_definitions,
        [existing("b", 1, "tag", &["two"], "C")]
    );
}

#[test]
fn converts_a_tag_to_a_category_by_keeping_the_first_surviving_option() {
    let plan = compute_attribute_migration_plan(
        &[default_existing("a", 0)],
        &["w1".to_owned()],
        &values(&[("w1", "a", json!(["one", "two"]))]),
        &[definition("a", "category", &["one", "two"], "a")],
    )
    .unwrap();

    assert_eq!(plan.value_writes, [write("w1", "a", json!("one"))]);
}

#[test]
fn converts_a_category_to_a_tag_by_wrapping_the_surviving_option() {
    let plan = compute_attribute_migration_plan(
        &[existing("a", 0, "category", &["one", "two"], "a")],
        &["w1".to_owned()],
        &values(&[("w1", "a", json!("one"))]),
        &[definition("a", "tag", &["one", "two"], "a")],
    )
    .unwrap();

    assert_eq!(plan.value_writes, [write("w1", "a", json!(["one"]))]);
}

#[test]
fn prunes_removed_options_from_a_tag_value() {
    let plan = compute_attribute_migration_plan(
        &[default_existing("a", 0)],
        &["w1".to_owned()],
        &values(&[("w1", "a", json!(["one", "two"]))]),
        &[definition("a", "tag", &["one"], "a")],
    )
    .unwrap();

    assert_eq!(plan.value_writes, [write("w1", "a", json!(["one"]))]);
}

#[test]
fn falls_back_to_an_empty_category_when_the_stored_option_is_removed() {
    let plan = compute_attribute_migration_plan(
        &[existing("a", 0, "category", &["one", "two"], "a")],
        &["w1".to_owned()],
        &values(&[("w1", "a", json!("two"))]),
        &[definition("a", "category", &["one"], "a")],
    )
    .unwrap();

    assert_eq!(plan.value_writes, [write("w1", "a", json!(""))]);
}

#[test]
fn reordering_options_is_a_definition_change_but_not_a_value_write() {
    let plan = compute_attribute_migration_plan(
        &[existing("a", 0, "tag", &["one", "two"], "a")],
        &["w1".to_owned()],
        &values(&[("w1", "a", json!(["two", "one"]))]),
        &[definition("a", "tag", &["two", "one"], "a")],
    )
    .unwrap();

    // The option reorder alone is a change: `JSON.stringify` order is compared.
    assert_eq!(
        plan.upsert_definitions,
        [existing("a", 0, "tag", &["two", "one"], "a")]
    );
    // The converted value equals the raw stored value, so nothing is rewritten.
    assert_eq!(plan.value_writes, Vec::new());
}

#[test]
fn seeds_empty_values_for_a_newly_added_attribute_across_every_worker() {
    let plan = compute_attribute_migration_plan(
        &[],
        &["w1".to_owned(), "w2".to_owned()],
        &HashMap::new(),
        &[default_definition("a")],
    )
    .unwrap();

    assert_eq!(
        plan.upsert_definitions,
        [existing("a", 0, "tag", &["one", "two"], "a")]
    );
    assert_eq!(
        plan.value_writes,
        [write("w1", "a", json!([])), write("w2", "a", json!([])),]
    );
}

#[test]
fn produces_an_empty_plan_when_nothing_changed() {
    let plan = compute_attribute_migration_plan(
        &[default_existing("a", 0)],
        &["w1".to_owned()],
        &values(&[("w1", "a", json!(["one"]))]),
        &[default_definition("a")],
    )
    .unwrap();

    assert_eq!(
        plan,
        AttributeMigrationPlan {
            delete_definition_ids: Vec::new(),
            blank_name_ids: Vec::new(),
            upsert_definitions: Vec::new(),
            value_writes: Vec::new(),
        }
    );
}

#[test]
fn deletes_a_definition_that_is_absent_from_the_incoming_list() {
    let plan = compute_attribute_migration_plan(
        &[default_existing("a", 0), default_existing("b", 1)],
        &[],
        &HashMap::new(),
        &[default_definition("a")],
    )
    .unwrap();

    assert_eq!(plan.delete_definition_ids, ["b"]);
    assert_eq!(plan.upsert_definitions, Vec::new());
    assert_eq!(plan.value_writes, Vec::new());
}

#[test]
fn repositions_surviving_definitions_when_an_earlier_one_is_removed() {
    let plan = compute_attribute_migration_plan(
        &[
            default_existing("a", 0),
            default_existing("b", 1),
            default_existing("c", 2),
        ],
        &[],
        &HashMap::new(),
        &[default_definition("a"), default_definition("c")],
    )
    .unwrap();

    assert_eq!(plan.delete_definition_ids, ["b"]);
    assert_eq!(plan.blank_name_ids, Vec::<String>::new());
    assert_eq!(plan.upsert_definitions, [default_existing("c", 1)]);
}

#[test]
fn treats_a_stored_null_as_the_previous_kinds_empty_value_but_still_writes() {
    let tag_plan = compute_attribute_migration_plan(
        &[default_existing("a", 0)],
        &["w1".to_owned()],
        &values(&[("w1", "a", Value::Null)]),
        &[definition("a", "tag", &["one"], "a")],
    )
    .unwrap();
    assert_eq!(tag_plan.value_writes, [write("w1", "a", json!([]))]);

    let category_plan = compute_attribute_migration_plan(
        &[existing("a", 0, "category", &["one", "two"], "a")],
        &["w1".to_owned()],
        &values(&[("w1", "a", Value::Null)]),
        &[definition("a", "category", &["one"], "a")],
    )
    .unwrap();
    assert_eq!(category_plan.value_writes, [write("w1", "a", json!(""))]);
}

/// A stored Attribute whose answers keep their parents, for the promotion cases.
fn tree(
    id: &str,
    kind: &str,
    options: &[(&str, Option<&str>)],
) -> PositionedWorkerAttributeDefinition {
    PositionedWorkerAttributeDefinition {
        id: id.to_owned(),
        name: id.to_owned(),
        kind: kind.to_owned(),
        options: options
            .iter()
            .map(|(answer, parent)| StoredAnswer {
                id: (*answer).to_owned(),
                value: (*answer).to_owned(),
                parent_id: parent.map(str::to_owned),
                mode: None,
                abbreviation: Some(crate::abbreviation::generate("en", answer, &[], &[])),
                abbreviation_origin: Some(crate::abbreviation::ORIGIN_GENERATED.to_owned()),
                merged_into: None,
            })
            .collect(),
        position: 0,
    }
}

fn proposed_tree(
    id: &str,
    kind: &str,
    options: &[(&str, Option<&str>)],
) -> WorkerAttributeDefinition {
    let PositionedWorkerAttributeDefinition {
        id,
        name,
        kind,
        options,
        ..
    } = tree(id, kind, options);
    WorkerAttributeDefinition {
        id,
        name,
        kind,
        options,
    }
}

#[test]
fn a_promoted_category_seeds_the_new_attribute_from_the_held_descendant() {
    let existing = [tree(
        "area",
        "category",
        &[
            ("region", None),
            ("north", Some("region")),
            ("store", Some("north")),
            ("other", None),
        ],
    )];
    let definitions = [
        proposed_tree("area", "category", &[("other", None)]),
        proposed_tree(
            "region",
            "category",
            &[("north", None), ("store", Some("north"))],
        ),
    ];
    let plan = compute_attribute_migration_plan(
        &existing,
        &["w1".to_owned(), "w2".to_owned(), "w3".to_owned()],
        &values(&[
            ("w1", "area", json!("north")),
            ("w2", "area", json!("region")),
            ("w3", "area", json!("other")),
        ]),
        &definitions,
    )
    .unwrap();

    assert_eq!(
        plan.value_writes,
        [
            write("w1", "area", json!("")),
            write("w2", "area", json!("")),
            write("w1", "region", json!("north")),
            write("w2", "region", json!("")),
            write("w3", "region", json!("")),
        ]
    );
}

#[test]
fn a_promoted_tag_seeds_every_held_descendant_in_held_order() {
    let existing = [tree(
        "area",
        "tag",
        &[
            ("region", None),
            ("north", Some("region")),
            ("store", Some("north")),
            ("other", None),
        ],
    )];
    let definitions = [
        proposed_tree("area", "tag", &[("other", None)]),
        proposed_tree(
            "region",
            "tag",
            &[("north", None), ("store", Some("north"))],
        ),
    ];
    let plan = compute_attribute_migration_plan(
        &existing,
        &["w1".to_owned()],
        &values(&[("w1", "area", json!(["store", "other", "region", "north"]))]),
        &definitions,
    )
    .unwrap();

    assert_eq!(
        plan.value_writes,
        [
            write("w1", "area", json!(["other"])),
            write("w1", "region", json!(["store", "north"])),
        ]
    );
}

#[test]
fn a_promoted_attribute_takes_the_kind_it_is_proposed_with() {
    let existing = [tree(
        "area",
        "tag",
        &[("region", None), ("north", Some("region"))],
    )];
    let definitions = [
        proposed_tree("area", "tag", &[]),
        proposed_tree("region", "category", &[("north", None)]),
    ];
    let plan = compute_attribute_migration_plan(
        &existing,
        &["w1".to_owned()],
        &values(&[("w1", "area", json!(["north"]))]),
        &definitions,
    )
    .unwrap();

    assert_eq!(
        plan.upsert_definitions
            .last()
            .map(|attribute| attribute.kind.as_str()),
        Some("category")
    );
    assert!(plan
        .value_writes
        .contains(&write("w1", "region", json!("north"))));
}

#[test]
fn a_new_attribute_that_is_not_a_promotion_still_seeds_empty() {
    let existing = [tree("area", "category", &[("north", None)])];
    let definitions = [
        proposed_tree("area", "category", &[("north", None)]),
        proposed_tree("fresh", "category", &[("brand-new", None)]),
    ];
    let plan = compute_attribute_migration_plan(
        &existing,
        &["w1".to_owned()],
        &values(&[("w1", "area", json!("north"))]),
        &definitions,
    )
    .unwrap();

    assert!(plan.value_writes.contains(&write("w1", "fresh", json!(""))));
}

#[test]
fn reports_a_stored_value_that_is_invalid_for_the_previous_kind() {
    let error = compute_attribute_migration_plan(
        &[existing("a", 0, "category", &["one", "two"], "a")],
        &["w".to_owned()],
        &values(&[("w", "a", json!("INVALID"))]),
        &[definition("a", "tag", &["one", "two"], "a")],
    )
    .unwrap_err();

    assert!(
        matches!(error, Error::Message(message) if message == "Invalid value stored for worker attribute a.")
    );
}

/// A stored Attribute with one stale generated Short form ("Cust Serv" is not what the
/// current lists would themselves produce for "Customer Service": ticket 05's lists
/// still shorten it to "Cust. Svc.", as `abbreviation::generate` already proves) and one
/// edited Short form, with neither value renamed or otherwise changed.
fn stale_abbreviation_attribute() -> PositionedWorkerAttributeDefinition {
    PositionedWorkerAttributeDefinition {
        id: "a".to_owned(),
        name: "a".to_owned(),
        kind: "tag".to_owned(),
        options: vec![
            StoredAnswer {
                id: "customer-service".to_owned(),
                value: "Customer Service".to_owned(),
                parent_id: None,
                mode: None,
                abbreviation: Some("Cust Serv".to_owned()),
                abbreviation_origin: Some(crate::abbreviation::ORIGIN_GENERATED.to_owned()),
                merged_into: None,
            },
            StoredAnswer {
                id: "my-choice".to_owned(),
                value: "Maintenance".to_owned(),
                parent_id: None,
                mode: None,
                abbreviation: Some("My Choice".to_owned()),
                abbreviation_origin: Some(crate::abbreviation::ORIGIN_EDITED.to_owned()),
                merged_into: None,
            },
        ],
        position: 0,
    }
}

fn as_proposed(stored: &PositionedWorkerAttributeDefinition) -> WorkerAttributeDefinition {
    WorkerAttributeDefinition {
        id: stored.id.clone(),
        name: stored.name.clone(),
        kind: stored.kind.clone(),
        options: stored.options.clone(),
    }
}

#[test]
fn a_list_revision_change_writes_nothing_while_the_stored_lists_are_current() {
    let stored = stale_abbreviation_attribute();
    let proposed = as_proposed(&stored);

    let plan = compute_attribute_migration_plan_in(
        "en",
        &[stored],
        &[],
        &HashMap::new(),
        &[proposed],
        true,
    )
    .unwrap();

    assert_eq!(plan.upsert_definitions, Vec::new());
}

#[test]
fn a_list_revision_change_regenerates_a_stale_form_but_leaves_an_edited_one_at_the_boundary() {
    let stored = stale_abbreviation_attribute();
    let proposed = as_proposed(&stored);

    let plan = compute_attribute_migration_plan_in(
        "en",
        &[stored],
        &[],
        &HashMap::new(),
        &[proposed],
        false,
    )
    .unwrap();

    let upserted = plan
        .upsert_definitions
        .first()
        .expect("the stale form makes this the one changed Attribute");
    assert_eq!(
        upserted.options[0].abbreviation.as_deref(),
        Some("Cust. Svc."),
        "a stale generated form moves once the bundled lists' revision has moved on"
    );
    assert_eq!(
        upserted.options[1].abbreviation.as_deref(),
        Some("My Choice"),
        "an edited Short form is never touched by a list revision change"
    );
}
