use super::*;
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

fn valid_update() -> WorkerUpdate {
    WorkerUpdate {
        name: "  Lise Meitner  ".to_owned(),
        email: "  lise.meitner@example.test ".to_owned(),
        phone: "  ".to_owned(),
        assessment: "Supporter".to_owned(),
        attributes: json!({ "a1": "d-foh", "a2": ["s-dinner"] }),
        agitations: vec!["g1".to_owned()],
        languages: vec![],
        relationships: vec!["w02".to_owned()],
        notes: json!([]),
    }
}

#[test]
fn normalize_worker_update_trims_free_text_fields() {
    assert_eq!(
        normalize_worker_update(valid_update(), &attributes()),
        Ok(WorkerUpdate {
            name: "Lise Meitner".to_owned(),
            email: "lise.meitner@example.test".to_owned(),
            phone: String::new(),
            assessment: "Supporter".to_owned(),
            attributes: json!({ "a1": "d-foh", "a2": ["s-dinner"] }),
            agitations: vec!["g1".to_owned()],
            languages: vec![],
            relationships: vec!["w02".to_owned()],
            notes: json!([]),
        })
    );
}

#[test]
fn normalize_worker_update_formats_clean_phone_and_keeps_legacy_phone_trimmed() {
    let mut clean = valid_update();
    clean.phone = " 555.010.0100 ".to_owned();
    assert_eq!(
        normalize_worker_update(clean, &attributes()).unwrap().phone,
        "(555) 010-0100"
    );

    let mut legacy = valid_update();
    legacy.phone = "  ext 42  ".to_owned();
    assert_eq!(
        normalize_worker_update(legacy, &attributes())
            .unwrap()
            .phone,
        "ext 42"
    );
}

#[test]
fn normalize_worker_update_rejects_attribute_value_outside_worksite_vocabulary() {
    let mut update = valid_update();
    update.attributes = json!({ "a1": "d-nope", "a2": ["s-dinner"] });
    assert_eq!(
        normalize_worker_update(update, &attributes()),
        Err("Request must contain valid editable worker fields.")
    );
}

#[test]
fn normalize_worker_update_rejects_duplicate_or_empty_list_ids() {
    let mut dup_agitations = valid_update();
    dup_agitations.agitations = vec!["g1".to_owned(), "g1".to_owned()];
    assert_eq!(
        normalize_worker_update(dup_agitations, &attributes()),
        Err("Request must contain valid editable worker fields.")
    );

    let mut dup_languages = valid_update();
    dup_languages.languages = vec!["la1".to_owned(), "la1".to_owned()];
    assert_eq!(
        normalize_worker_update(dup_languages, &attributes()),
        Err("Request must contain valid editable worker fields.")
    );

    let mut dup_relationships = valid_update();
    dup_relationships.relationships = vec!["w02".to_owned(), "w02".to_owned()];
    assert_eq!(
        normalize_worker_update(dup_relationships, &attributes()),
        Err("Request must contain valid editable worker fields.")
    );
}

#[test]
fn validate_agitation_and_language_ids_require_unique_non_empty_strings() {
    assert_eq!(validate_agitation_ids(&["g1".to_owned()]), Ok(()));
    assert_eq!(
        validate_agitation_ids(&["g1".to_owned(), "g1".to_owned()]),
        Err("Invalid agitations value.")
    );
    assert_eq!(
        validate_agitation_ids(&[String::new()]),
        Err("Invalid agitations value.")
    );

    assert_eq!(validate_language_ids(&["la1".to_owned()]), Ok(()));
    assert_eq!(
        validate_language_ids(&["la1".to_owned(), "la1".to_owned()]),
        Err("Invalid languages value.")
    );
    assert_eq!(
        validate_language_ids(&[String::new()]),
        Err("Invalid languages value.")
    );
}

#[test]
fn validate_text_field_trims_and_enforces_name_email_and_phone_rules() {
    assert_eq!(
        validate_text_field(WorkerTextField::Name, "  Ada Lovelace  "),
        Ok("Ada Lovelace".to_owned())
    );
    assert_eq!(
        validate_text_field(WorkerTextField::Email, " ada@example.test "),
        Ok("ada@example.test".to_owned())
    );
    assert_eq!(
        validate_text_field(WorkerTextField::Email, "   "),
        Ok(String::new())
    );
    assert_eq!(
        validate_text_field(WorkerTextField::Phone, "  (555) 010-0100  "),
        Ok("(555) 010-0100".to_owned())
    );
    assert_eq!(
        validate_text_field(WorkerTextField::Name, "   "),
        Err("Worker name cannot be empty.")
    );
    for email in [
        "ada",
        "ada@",
        "@example.test",
        "ada@example",
        "ada @example.test",
    ] {
        assert_eq!(
            validate_text_field(WorkerTextField::Email, email),
            Err("Worker email must look like an email address."),
            "{email}"
        );
    }
    assert_eq!(
        validate_text_field(WorkerTextField::Phone, "call 555-010-0100"),
        Err("Worker phone must be a 10-digit US or Canada number.")
    );
}

#[test]
fn validate_note_text_and_non_empty_id() {
    assert_eq!(
        validate_note_text("  Called back  "),
        Ok("Called back".to_owned())
    );
    assert_eq!(validate_note_text("   "), Err("A note needs text."));
    assert_eq!(
        validate_non_empty_id("", "Request must include a valid note change."),
        Err("Request must include a valid note change.")
    );
    assert_eq!(
        validate_non_empty_id("n1", "Request must include a valid note change."),
        Ok("n1")
    );
}

#[test]
fn validate_attribute_value_checks_worksite_vocabulary() {
    assert_eq!(
        validate_attribute_value("a1", &json!("d-foh"), &attributes()),
        Ok(())
    );
    assert_eq!(
        validate_attribute_value("a2", &json!(["s-dinner"]), &attributes()),
        Ok(())
    );
    assert_eq!(
        validate_attribute_value("missing", &json!("x"), &attributes()),
        Err("Invalid value for worker attribute \"missing\".".to_owned())
    );
    assert_eq!(
        validate_attribute_value("a1", &json!("d-nope"), &attributes()),
        Err("Invalid value for worker attribute \"a1\".".to_owned())
    );
}
