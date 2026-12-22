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

fn valid_update() -> Value {
    json!({
        "name": "  Lise Meitner  ",
        "email": "  lise.meitner@example.test ",
        "phone": "  ",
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

#[test]
fn decode_worker_update_returns_the_update_with_its_free_text_fields_trimmed() {
    assert_eq!(
        decode_worker_update(&valid_update(), &attributes()),
        WorkerUpdateDecode::Ok {
            update: json!({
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
    );
}

#[test]
fn decode_worker_update_rejects_a_payload_whose_shape_does_not_match_an_update() {
    let expected = WorkerUpdateDecode::Invalid {
        message: "Request must contain valid editable worker fields.".to_owned(),
    };

    assert_eq!(
        decode_worker_update(&with(&valid_update(), "name", json!(42)), &attributes()),
        expected
    );
    assert_eq!(
        decode_worker_update(
            &with(&valid_update(), "unexpected", json!(true)),
            &attributes()
        ),
        expected
    );
}

#[test]
fn decode_worker_update_rejects_an_attribute_value_outside_the_worksite_vocabulary() {
    assert_eq!(
        decode_worker_update(
            &with(
                &valid_update(),
                "attributes",
                json!({ "a1": "d-nope", "a2": ["s-dinner"] })
            ),
            &attributes()
        ),
        WorkerUpdateDecode::Invalid {
            message: "Request must contain valid editable worker fields.".to_owned(),
        }
    );
}

#[test]
fn decode_worker_patch_accepts_an_assessment_patch_with_only_the_field_and_value() {
    assert_eq!(
        decode_worker_patch(
            &json!({ "field": "assessment", "value": "Supporter" }),
            &attributes()
        ),
        WorkerPatchDecode::Ok {
            patch: WorkerPatch::Assessment {
                value: AssessmentOption::Supporter,
                expected: None
            }
        }
    );
}

#[test]
fn decode_worker_patch_rejects_an_assessment_patch_with_extra_keys_or_an_unknown_value() {
    assert_eq!(
        decode_worker_patch(
            &json!({ "field": "assessment", "value": "Supporter", "extra": true }),
            &attributes()
        ),
        WorkerPatchDecode::Invalid {
            message: "Assessment patch must contain only the field, value and expected.".to_owned()
        }
    );
    assert_eq!(
        decode_worker_patch(
            &json!({ "field": "assessment", "value": "supporter" }),
            &attributes()
        ),
        WorkerPatchDecode::Invalid {
            message: "Invalid assessment value.".to_owned()
        }
    );
}

#[test]
fn decode_worker_patch_reports_a_missing_assessment_value_after_the_key_check() {
    assert_eq!(
        decode_worker_patch(&json!({ "field": "assessment" }), &attributes()),
        WorkerPatchDecode::Invalid {
            message: "Invalid assessment value.".to_owned()
        }
    );
}

#[test]
fn decode_worker_patch_accepts_an_agitations_patch_and_rejects_a_malformed_one() {
    assert_eq!(
        decode_worker_patch(
            &json!({ "field": "agitations", "value": ["g1"] }),
            &attributes()
        ),
        WorkerPatchDecode::Ok {
            patch: WorkerPatch::Agitations {
                value: vec!["g1".to_owned()]
            }
        }
    );

    let expected = WorkerPatchDecode::Invalid {
        message: "Invalid agitations value.".to_owned(),
    };
    assert_eq!(
        decode_worker_patch(
            &json!({ "field": "agitations", "value": "g1" }),
            &attributes()
        ),
        expected
    );
    assert_eq!(
        decode_worker_patch(
            &json!({ "field": "agitations", "value": ["g1", "g1"] }),
            &attributes()
        ),
        expected
    );
}

#[test]
fn decode_worker_patch_accepts_an_agitation_change_and_rejects_a_malformed_one() {
    for (action, expected) in [
        ("assign", WorkerAgitationAction::Assign),
        ("unassign", WorkerAgitationAction::Unassign),
    ] {
        assert_eq!(
            decode_worker_patch(
                &json!({ "field": "agitations", "action": action, "value": { "id": "g1" } }),
                &attributes()
            ),
            WorkerPatchDecode::Ok {
                patch: WorkerPatch::Agitation {
                    action: expected,
                    value: "g1".to_owned()
                }
            },
            "{action}"
        );
    }

    let invalid = WorkerPatchDecode::Invalid {
        message: "Request must include a valid agitation change.".to_owned(),
    };
    for payload in [
        json!({ "field": "agitations", "action": "remove", "value": { "id": "g1" } }),
        json!({ "field": "agitations", "action": "assign", "value": {} }),
        json!({ "field": "agitations", "action": "assign", "value": { "id": "" } }),
        json!({ "field": "agitations", "action": "assign", "value": { "id": 7 } }),
        json!({ "field": "agitations", "action": "assign", "value": { "id": "g1", "text": "x" } }),
        json!({ "field": "agitations", "action": "assign", "value": "g1" }),
        json!({ "field": "agitations", "action": "assign", "value": { "id": "g1" }, "extra": 1 }),
    ] {
        assert_eq!(
            decode_worker_patch(&payload, &attributes()),
            invalid,
            "{payload}"
        );
    }
}

#[test]
fn decode_worker_patch_accepts_a_languages_patch_and_rejects_a_malformed_one() {
    assert_eq!(
        decode_worker_patch(
            &json!({ "field": "languages", "value": ["la1"] }),
            &attributes()
        ),
        WorkerPatchDecode::Ok {
            patch: WorkerPatch::Languages {
                value: vec!["la1".to_owned()]
            }
        }
    );

    let expected = WorkerPatchDecode::Invalid {
        message: "Invalid languages value.".to_owned(),
    };
    assert_eq!(
        decode_worker_patch(
            &json!({ "field": "languages", "value": "la1" }),
            &attributes()
        ),
        expected
    );
    assert_eq!(
        decode_worker_patch(
            &json!({ "field": "languages", "value": ["la1", "la1"] }),
            &attributes()
        ),
        expected
    );
}

#[test]
fn decode_worker_patch_accepts_a_text_field_patch_with_its_value_trimmed() {
    for (field, value, expected) in [
        ("name", "  Ada Lovelace  ", "Ada Lovelace"),
        ("email", " ada@example.test ", "ada@example.test"),
        ("phone", "  (555) 010-0100  ", "(555) 010-0100"),
    ] {
        assert_eq!(
            decode_worker_patch(&json!({ "field": field, "value": value }), &attributes()),
            WorkerPatchDecode::Ok {
                patch: WorkerPatch::Text {
                    field: WorkerTextField::from_field(field).unwrap(),
                    value: expected.to_owned()
                }
            },
            "{field}"
        );
    }

    // An empty Email clears the field.
    assert_eq!(
        decode_worker_patch(&json!({ "field": "email", "value": "   " }), &attributes()),
        WorkerPatchDecode::Ok {
            patch: WorkerPatch::Text {
                field: WorkerTextField::Email,
                value: String::new()
            }
        }
    );
}

#[test]
fn decode_worker_patch_rejects_an_empty_name_and_a_malformed_email() {
    assert_eq!(
        decode_worker_patch(&json!({ "field": "name", "value": "   " }), &attributes()),
        WorkerPatchDecode::Invalid {
            message: "Worker name cannot be empty.".to_owned()
        }
    );

    for email in [
        "ada",
        "ada@",
        "@example.test",
        "ada@example",
        "ada @example.test",
    ] {
        assert_eq!(
            decode_worker_patch(&json!({ "field": "email", "value": email }), &attributes()),
            WorkerPatchDecode::Invalid {
                message: "Worker email must look like an email address.".to_owned()
            },
            "{email}"
        );
    }
}

#[test]
fn decode_worker_patch_rejects_a_text_field_patch_with_extra_keys_or_a_non_string_value() {
    let expected = WorkerPatchDecode::Invalid {
        message: "Request must include a field and value.".to_owned(),
    };

    assert_eq!(
        decode_worker_patch(
            &json!({ "field": "email", "value": "a@b.test", "extra": true }),
            &attributes()
        ),
        expected
    );
    assert_eq!(
        decode_worker_patch(&json!({ "field": "email", "value": 42 }), &attributes()),
        expected
    );
    assert_eq!(
        decode_worker_patch(&json!({ "field": "email" }), &attributes()),
        expected
    );
}

#[test]
fn decode_worker_patch_accepts_a_note_add_with_its_text_trimmed() {
    assert_eq!(
        decode_worker_patch(
            &json!({
                "field": "notes",
                "action": "add",
                "value": { "text": "  Called back  " }
            }),
            &attributes()
        ),
        WorkerPatchDecode::Ok {
            patch: WorkerPatch::Note {
                action: WorkerNoteAction::Add,
                value: json!({ "text": "Called back" })
            }
        }
    );
}

#[test]
fn decode_worker_patch_accepts_a_note_edit_and_its_undo() {
    assert_eq!(
        decode_worker_patch(
            &json!({ "field": "notes", "action": "edit", "value": { "id": "n1", "text": " Fixed " } }),
            &attributes()
        ),
        WorkerPatchDecode::Ok {
            patch: WorkerPatch::Note {
                action: WorkerNoteAction::Edit,
                value: json!({ "id": "n1", "text": "Fixed" })
            }
        }
    );
    assert_eq!(
        decode_worker_patch(
            &json!({ "field": "notes", "action": "edit", "value": { "id": "n1", "text": "x", "editedAt": null } }),
            &attributes()
        ),
        WorkerPatchDecode::Ok {
            patch: WorkerPatch::Note {
                action: WorkerNoteAction::Edit,
                value: json!({ "id": "n1", "text": "x", "editedAt": null })
            }
        }
    );
    for bad in [
        json!({ "id": "", "text": "x" }),
        json!({ "id": "n1", "text": "x", "editedAt": "yesterday" }),
        json!({ "id": "n1", "text": "x", "timestamp": "2026-10-07T00:00:00Z" }),
    ] {
        assert!(matches!(
            decode_worker_patch(
                &json!({ "field": "notes", "action": "edit", "value": bad }),
                &attributes()
            ),
            WorkerPatchDecode::Invalid { .. }
        ));
    }
    assert_eq!(
        decode_worker_patch(
            &json!({ "field": "notes", "action": "edit", "value": { "id": "n1", "text": "  " } }),
            &attributes()
        ),
        WorkerPatchDecode::Invalid {
            message: "A note needs text.".to_owned()
        }
    );
}

#[test]
fn decode_worker_patch_accepts_a_note_delete_and_rejects_an_empty_id() {
    assert_eq!(
        decode_worker_patch(
            &json!({ "field": "notes", "action": "delete", "value": { "id": "n1" } }),
            &attributes()
        ),
        WorkerPatchDecode::Ok {
            patch: WorkerPatch::Note {
                action: WorkerNoteAction::Delete,
                value: json!({ "id": "n1" })
            }
        }
    );
    assert_eq!(
        decode_worker_patch(
            &json!({ "field": "notes", "action": "delete", "value": { "id": "" } }),
            &attributes()
        ),
        WorkerPatchDecode::Invalid {
            message: "Request must include a valid note change.".to_owned()
        }
    );
}

#[test]
fn decode_worker_patch_accepts_a_note_restore_with_its_written_time() {
    assert_eq!(
        decode_worker_patch(
            &json!({
                "field": "notes",
                "action": "restore",
                "value": {
                    "id": "n1",
                    "text": "  Back  ",
                    "timestamp": "2026-10-07T09:15:00.000Z",
                    "editedAt": "2026-10-08T09:15:00.000Z"
                }
            }),
            &attributes()
        ),
        WorkerPatchDecode::Ok {
            patch: WorkerPatch::Note {
                action: WorkerNoteAction::Restore,
                value: json!({
                    "id": "n1",
                    "text": "Back",
                    "timestamp": "2026-10-07T09:15:00.000Z",
                    "editedAt": "2026-10-08T09:15:00.000Z"
                })
            }
        }
    );

    // A Note that was never edited comes back without an edit time, not a null one.
    assert_eq!(
        decode_worker_patch(
            &json!({
                "field": "notes",
                "action": "restore",
                "value": {
                    "id": "n1",
                    "text": "Back",
                    "timestamp": "2026-10-07T09:15:00.000Z",
                    "editedAt": null
                }
            }),
            &attributes()
        ),
        WorkerPatchDecode::Ok {
            patch: WorkerPatch::Note {
                action: WorkerNoteAction::Restore,
                value: json!({
                    "id": "n1",
                    "text": "Back",
                    "timestamp": "2026-10-07T09:15:00.000Z"
                })
            }
        }
    );
}

#[test]
fn decode_worker_patch_refuses_a_note_restore_it_cannot_trust() {
    let invalid = WorkerPatchDecode::Invalid {
        message: "Request must include a valid note change.".to_owned(),
    };
    let note = |value: Value| json!({ "field": "notes", "action": "restore", "value": value });

    for value in [
        // No id, an empty id.
        json!({ "text": "Back", "timestamp": "2026-10-07T09:15:00.000Z" }),
        json!({ "id": "", "text": "Back", "timestamp": "2026-10-07T09:15:00.000Z" }),
        // A written time that is not an instant.
        json!({ "id": "n1", "text": "Back", "timestamp": "yesterday" }),
        json!({ "id": "n1", "text": "Back" }),
        // An edit time that is neither absent nor an instant.
        json!({ "id": "n1", "text": "Back", "timestamp": "2026-10-07T09:15:00.000Z", "editedAt": 3 }),
        // A key the action does not take.
        json!({ "id": "n1", "text": "Back", "timestamp": "2026-10-07T09:15:00.000Z", "author": "Ada" }),
    ] {
        assert_eq!(
            decode_worker_patch(&note(value.clone()), &attributes()),
            invalid,
            "{value}"
        );
    }

    // Text and date keep the action's own refusals.
    assert_eq!(
        decode_worker_patch(
            &note(json!({ "id": "n1", "text": "  ", "timestamp": "2026-10-07T09:15:00.000Z" })),
            &attributes()
        ),
        WorkerPatchDecode::Invalid {
            message: "A note needs text.".to_owned()
        }
    );
}

#[test]
fn decode_worker_patch_rejects_a_note_patch_that_is_not_one() {
    let expected = WorkerPatchDecode::Invalid {
        message: "Request must include a valid note change.".to_owned(),
    };

    for payload in [
        // An action nobody knows yet.
        json!({ "field": "notes", "action": "rename", "value": { "id": "n1" } }),
        // Extra keys at the patch's own level.
        json!({ "field": "notes", "action": "add", "value": { "text": "x" }, "extra": true }),
        // A key the action does not take.
        json!({ "field": "notes", "action": "delete", "value": { "id": "n1", "text": "x" } }),
        // A value that is not an object.
        json!({ "field": "notes", "action": "add", "value": "x" }),
    ] {
        assert_eq!(
            decode_worker_patch(&payload, &attributes()),
            expected,
            "{payload}"
        );
    }

    // Text and date are the action's own refusals, not the shape's.
    assert_eq!(
        decode_worker_patch(
            &json!({ "field": "notes", "action": "add", "value": { "text": "  " } }),
            &attributes()
        ),
        WorkerPatchDecode::Invalid {
            message: "A note needs text.".to_owned()
        }
    );
}

#[test]
fn decode_worker_patch_accepts_an_attribute_patch_inside_the_worksite_vocabulary() {
    assert_eq!(
        decode_worker_patch(
            &json!({ "attributeId": "a1", "value": "d-foh" }),
            &attributes()
        ),
        WorkerPatchDecode::Ok {
            patch: WorkerPatch::Attribute {
                attribute_id: "a1".to_owned(),
                value: json!("d-foh")
            }
        }
    );
    assert_eq!(
        decode_worker_patch(
            &json!({ "attributeId": "a2", "value": ["s-dinner"] }),
            &attributes()
        ),
        WorkerPatchDecode::Ok {
            patch: WorkerPatch::Attribute {
                attribute_id: "a2".to_owned(),
                value: json!(["s-dinner"])
            }
        }
    );
}

#[test]
fn decode_worker_patch_accepts_a_relationship_change_and_rejects_a_malformed_one() {
    for (action, expected) in [
        ("add", WorkerRelationshipAction::Add),
        ("remove", WorkerRelationshipAction::Remove),
    ] {
        assert_eq!(
            decode_worker_patch(
                &json!({ "field": "relationships", "action": action, "value": { "id": "w2" } }),
                &attributes()
            ),
            WorkerPatchDecode::Ok {
                patch: WorkerPatch::Relationship {
                    action: expected,
                    value: "w2".to_owned()
                }
            },
            "{action}"
        );
    }

    let invalid = WorkerPatchDecode::Invalid {
        message: "Request must include a valid relationship change.".to_owned(),
    };
    for payload in [
        // An action nobody knows.
        json!({ "field": "relationships", "action": "relate", "value": { "id": "w2" } }),
        // No action at all.
        json!({ "field": "relationships", "value": { "id": "w2" } }),
        // An id that is missing or empty.
        json!({ "field": "relationships", "action": "add", "value": {} }),
        json!({ "field": "relationships", "action": "add", "value": { "id": "" } }),
        json!({ "field": "relationships", "action": "add", "value": { "id": 7 } }),
        // A key the change does not take, at either level.
        json!({ "field": "relationships", "action": "add", "value": { "id": "w2", "name": "Grace" } }),
        json!({ "field": "relationships", "action": "add", "value": { "id": "w2" }, "extra": true }),
        // A value that is not an object.
        json!({ "field": "relationships", "action": "add", "value": "w2" }),
    ] {
        assert_eq!(
            decode_worker_patch(&payload, &attributes()),
            invalid,
            "{payload}"
        );
    }
}

#[test]
fn decode_worker_patch_rejects_an_unknown_attribute_or_an_out_of_vocabulary_value() {
    assert_eq!(
        decode_worker_patch(
            &json!({ "attributeId": "missing", "value": "x" }),
            &attributes()
        ),
        WorkerPatchDecode::Invalid {
            message: "Invalid value for worker attribute \"missing\".".to_owned()
        }
    );
    assert_eq!(
        decode_worker_patch(
            &json!({ "attributeId": "a1", "value": "d-nope" }),
            &attributes()
        ),
        WorkerPatchDecode::Invalid {
            message: "Invalid value for worker attribute \"a1\".".to_owned()
        }
    );
}

#[test]
fn decode_worker_patch_rejects_a_payload_that_is_not_an_attribute_patch_or_a_patch_object() {
    assert_eq!(
        decode_worker_patch(&json!({ "value": "x" }), &attributes()),
        WorkerPatchDecode::Invalid {
            message: "Request must include an attribute ID and value.".to_owned()
        }
    );
    assert_eq!(
        decode_worker_patch(&Value::Null, &attributes()),
        WorkerPatchDecode::Invalid {
            message: "Request must include a patch object.".to_owned()
        }
    );
}

#[test]
fn decode_worker_patch_falls_through_arrays_to_the_attribute_branch() {
    // JS `typeof [] === 'object'`, so an array passes the top check and then
    // fails on the missing attributeId, not on the patch-object check.
    assert_eq!(
        decode_worker_patch(&json!([]), &attributes()),
        WorkerPatchDecode::Invalid {
            message: "Request must include an attribute ID and value.".to_owned()
        }
    );
    assert_eq!(
        decode_worker_patch(&json!(["x"]), &attributes()),
        WorkerPatchDecode::Invalid {
            message: "Request must include an attribute ID and value.".to_owned()
        }
    );
}

#[test]
fn decode_worker_patch_falls_through_a_non_string_field_to_the_attribute_branch() {
    assert_eq!(
        decode_worker_patch(&json!({ "field": 42 }), &attributes()),
        WorkerPatchDecode::Invalid {
            message: "Request must include an attribute ID and value.".to_owned()
        }
    );
}

#[test]
fn decode_worker_patch_reads_the_expected_assessment_and_refuses_an_unknown_one() {
    let patch = |expected: Value| {
        decode_worker_patch(
            &json!({ "field": "assessment", "value": "Supporter", "expected": expected }),
            &attributes(),
        )
    };
    assert_eq!(
        patch(json!("Leader")),
        WorkerPatchDecode::Ok {
            patch: WorkerPatch::Assessment {
                value: AssessmentOption::Supporter,
                expected: Some(AssessmentOption::Leader)
            }
        }
    );
    for unknown in [json!("leader"), json!(null), json!(["Leader"])] {
        assert_eq!(
            patch(unknown),
            WorkerPatchDecode::Invalid {
                message: "Invalid expected assessment.".to_owned()
            }
        );
    }
}
