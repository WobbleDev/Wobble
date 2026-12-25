//! The Worker draft actions: read, write and forget the draft a Worker form is holding
//! (ADR-0023).

use serde::Deserialize;
use serde_json::Value;

use crate::actions::{Answer, Ctx, Failure};
use crate::error::Error;
use crate::serialization::is_worker_update;
use crate::service::WorkerUpdate;
use crate::worker_draft_persistence::{
    delete_worker_draft, get_worker_draft, save_worker_draft, PendingNote, WorkerDraft,
    WorkerDraftInput,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct ReadDraft {
    pub id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PendingNoteInput {
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct SaveDraft {
    pub id: String,
    #[cfg_attr(feature = "ts", ts(as = "crate::service::WorkerUpdate"))]
    pub update: Value,
    #[cfg_attr(feature = "ts", ts(as = "PendingNote"))]
    pending_note: PendingNoteInput,
    #[cfg_attr(feature = "ts", ts(as = "Option<crate::service::WorkerUpdate>"))]
    pub base: Option<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct DeleteDraft {
    pub id: String,
}

/// The Worksite's stored draft for that Worker, or None (ADR-0023).
pub(crate) fn read_draft(ctx: &Ctx, input: ReadDraft) -> Answer<Option<WorkerDraft>> {
    Ok(match &ctx.worksite {
        Some(worksite) => get_worker_draft(ctx.db.conn(), &worksite.id, &input.id)?,
        None => None,
    })
}

/// Writes the draft the form is holding.
pub(crate) fn save_draft(ctx: &Ctx, input: SaveDraft) -> Answer<WorkerDraft> {
    let worksite = ctx
        .worksite
        .as_ref()
        .ok_or_else(|| Failure::new("no_active_worksite", "There is no Active Worksite."))?;

    let attributes =
        crate::attribute_persistence::get_worker_attributes(ctx.db.conn(), &ctx.worksite)?
            .iter()
            .map(serde_json::to_value)
            .collect::<serde_json::Result<Vec<Value>>>()
            .map_err(Error::from)?;
    let invalid = || {
        Failure::new(
            "invalid_worker",
            "Request must contain a valid Worker draft.",
        )
    };
    if !is_worker_update(&input.update, &attributes)
        || input
            .base
            .as_ref()
            .is_some_and(|base| !is_worker_update(base, &attributes))
    {
        return Err(invalid());
    }

    let update: WorkerUpdate = serde_json::from_value(input.update).map_err(|_| invalid())?;
    let base: Option<WorkerUpdate> = input
        .base
        .map(serde_json::from_value)
        .transpose()
        .map_err(|_| invalid())?;
    let draft_input = WorkerDraftInput {
        update,
        pending_note: PendingNote {
            text: input.pending_note.text,
        },
        base,
    };

    Ok(save_worker_draft(
        ctx.db.conn(),
        &worksite.id,
        &input.id,
        &draft_input,
    )?)
}

/// Forgets the draft; idempotent and a silent no-op without an Active Worksite.
pub(crate) fn delete_draft(ctx: &Ctx, input: DeleteDraft) -> Answer<String> {
    if let Some(worksite) = &ctx.worksite {
        delete_worker_draft(ctx.db.conn(), &worksite.id, &input.id)?;
    }
    Ok(input.id)
}

#[cfg(test)]
mod tests {
    use crate::actions::{call, Call};
    use crate::db::Db;
    use crate::id::CounterId;
    use crate::router::dispatch;
    use crate::test_support::{first_worksite, request_for, seeded};
    use crate::worksite_persistence::delete_worksite;
    use serde_json::{json, Value};

    fn send(db: &Db, ids: &CounterId, worksite: Option<&str>, action: &str, input: Value) -> Value {
        serde_json::to_value(call(
            db,
            Call {
                action: action.to_owned(),
                input,
                worksite: worksite.map(str::to_owned),
                locale: None,
            },
            ids,
        ))
        .unwrap()
    }

    fn valid_update(db: &Db, worksite_id: &str) -> Value {
        let worksite = crate::schema::Worksite {
            id: worksite_id.to_owned(),
            name: String::new(),
            committee_goal: 5,
        };
        let definitions =
            crate::attribute_persistence::get_worker_attributes(db.conn(), &Some(worksite))
                .unwrap();
        let attributes = crate::attribute_persistence::default_attribute_values(&definitions);
        json!({
            "name": "Ada",
            "email": "",
            "phone": "",
            "assessment": "Unassessed",
            "attributes": attributes,
            "agitations": [],
            "languages": [],
            "relationships": [],
            "notes": []
        })
    }

    fn draft(id: &str, update: Value) -> Value {
        json!({ "id": id, "update": update, "pendingNote": { "text": "half a note" }, "base": null })
    }

    #[test]
    fn save_rejects_assessment_outside_the_scale_with_existing_error() {
        let (db, ids) = seeded();
        let worksite = first_worksite(&db);
        let mut update = valid_update(&db, &worksite);
        update["assessment"] = json!("Nonsense");

        let reply = send(
            &db,
            &ids,
            Some(&worksite),
            "saveDraft",
            draft("new", update),
        );

        assert_eq!(
            reply,
            json!({
                "message": "Request must contain a valid Worker draft.",
                "code": "invalid_worker"
            })
        );
    }

    #[test]
    fn save_rejects_invalid_attribute_values_empty_notes_unknown_keys_and_missing_update() {
        let (db, ids) = seeded();
        let worksite = first_worksite(&db);
        let configured = dispatch(
            &db,
            &request_for(
                "PUT",
                "/api/attributes",
                &worksite,
                Some(json!([{
                    "id": "attr-role",
                    "name": "Role",
                    "kind": "category",
                    "options": [{ "id": "answer-organizer", "value": "Organizer" }]
                }])),
            ),
            &ids,
        );
        assert_eq!(configured.status, 200);

        let mut invalid_attribute = valid_update(&db, &worksite);
        invalid_attribute["attributes"] = json!({ "attr-role": "missing-answer" });
        let mut malformed_note = valid_update(&db, &worksite);
        malformed_note["notes"] = json!([{
            "id": "note-1",
            "text": "",
            "timestamp": "2026-10-20T00:00:00Z"
        }]);
        let mut unknown_key = valid_update(&db, &worksite);
        unknown_key["unexpected"] = json!(true);

        for body in [
            draft("new", invalid_attribute),
            draft("new", malformed_note),
            draft("new", unknown_key),
        ] {
            let reply = send(&db, &ids, Some(&worksite), "saveDraft", body);
            assert_eq!(
                reply,
                json!({
                    "message": "Request must contain a valid Worker draft.",
                    "code": "invalid_worker"
                })
            );
        }

        let mut missing_update = draft("new", valid_update(&db, &worksite));
        missing_update.as_object_mut().unwrap().remove("update");
        let reply = send(&db, &ids, Some(&worksite), "saveDraft", missing_update);
        assert_eq!(reply["code"], json!("invalid_input"));
    }

    #[test]
    fn save_accepts_half_typed_text_preserves_it_on_read_and_rejects_bad_base_without_overwrite() {
        let (db, ids) = seeded();
        let worksite = first_worksite(&db);
        let mut update = valid_update(&db, &worksite);
        update["name"] = json!("");
        update["email"] = json!("half@typ");
        update["phone"] = json!(" 12 ");
        let mut body = draft("new", update.clone());
        body["pendingNote"]["text"] = json!(" half a note ");

        let saved = send(&db, &ids, Some(&worksite), "saveDraft", body);
        assert_eq!(saved["value"]["update"], update);
        assert_eq!(saved["edit"], Value::Null);

        let read = send(
            &db,
            &ids,
            Some(&worksite),
            "readDraft",
            json!({ "id": "new" }),
        );
        assert_eq!(read["value"]["update"], update);
        assert_eq!(read["value"]["pendingNote"]["text"], " half a note ");

        let mut invalid_base = valid_update(&db, &worksite);
        invalid_base["assessment"] = json!("Nonsense");
        let mut bad_body = draft("new", valid_update(&db, &worksite));
        bad_body["base"] = invalid_base;
        let rejected = send(&db, &ids, Some(&worksite), "saveDraft", bad_body);
        assert_eq!(
            rejected,
            json!({
                "message": "Request must contain a valid Worker draft.",
                "code": "invalid_worker"
            })
        );

        let after = send(
            &db,
            &ids,
            Some(&worksite),
            "readDraft",
            json!({ "id": "new" }),
        );
        assert_eq!(after["value"]["update"], update);
    }

    #[test]
    fn save_accepts_a_valid_base_and_null_base_and_rejects_malformed_pending_note() {
        let (db, ids) = seeded();
        let worksite = first_worksite(&db);
        for base in [Value::Null, valid_update(&db, &worksite)] {
            let mut body = draft("new", valid_update(&db, &worksite));
            body["base"] = base.clone();
            let reply = send(&db, &ids, Some(&worksite), "saveDraft", body);
            assert_eq!(reply["value"]["base"], base, "{reply}");
        }

        let mut empty_pending_note = draft("new", valid_update(&db, &worksite));
        empty_pending_note["pendingNote"] = json!({});
        let mut extra_pending_note = draft("new", valid_update(&db, &worksite));
        extra_pending_note["pendingNote"] = json!({ "text": "half", "extra": true });
        for body in [empty_pending_note, extra_pending_note] {
            let reply = send(&db, &ids, Some(&worksite), "saveDraft", body);
            assert_eq!(reply["code"], json!("invalid_input"), "{reply}");
        }
    }

    #[test]
    fn delete_forgets_only_that_workers_draft() {
        let (db, ids) = seeded();
        let worksite = first_worksite(&db);
        let send = |action, input| send(&db, &ids, Some(&worksite), action, input);
        for id in ["new", "other"] {
            send("saveDraft", draft(id, valid_update(&db, &worksite)));
        }

        let deleted = send("deleteDraft", json!({ "id": "new" }));

        assert_eq!(deleted, json!({ "value": "new", "edit": null }));
        assert!(send("readDraft", json!({ "id": "new" }))["value"].is_null());
        assert!(send("readDraft", json!({ "id": "other" }))["value"].is_object());
    }

    #[test]
    fn save_refuses_and_delete_no_ops_without_or_with_a_stale_worksite() {
        let (db, ids) = seeded();
        let worksite = first_worksite(&db);
        let stale = "missing-worksite";

        let refused = send(
            &db,
            &ids,
            Some(stale),
            "saveDraft",
            draft("new", valid_update(&db, &worksite)),
        );
        assert_eq!(
            refused,
            json!({
                "code": "no_active_worksite",
                "message": "There is no Active Worksite."
            })
        );

        let deleted_stale = send(
            &db,
            &ids,
            Some(stale),
            "deleteDraft",
            json!({ "id": "new" }),
        );
        assert_eq!(deleted_stale, json!({ "value": "new", "edit": null }));

        delete_worksite(db.conn(), &worksite).unwrap();

        let refused_none = send(
            &db,
            &ids,
            None,
            "saveDraft",
            draft("new", valid_update(&db, &worksite)),
        );
        assert_eq!(
            refused_none,
            json!({
                "code": "no_active_worksite",
                "message": "There is no Active Worksite."
            })
        );

        let deleted_none = send(&db, &ids, None, "deleteDraft", json!({ "id": "new" }));
        assert_eq!(deleted_none, json!({ "value": "new", "edit": null }));

        let read_none = send(&db, &ids, None, "readDraft", json!({ "id": "new" }));
        assert_eq!(read_none, json!({ "value": null, "edit": null }));
    }
}
