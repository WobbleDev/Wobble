//! The saved view actions: list, create ("Save as"), update (the explicit Update and Rename)
//! and delete a Worksite's named views. Every snapshot is validated strictly on the way in.

use serde::Deserialize;
use serde_json::Value;

use crate::actions::{Answer, Ctx, Failure};
use crate::saved_view_persistence::{self, parse_snapshot, Refusal, StoredView};
use crate::schema::Worksite;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct CreateView {
    pub name: String,
    #[cfg_attr(feature = "ts", ts(as = "crate::saved_view_persistence::Snapshot"))]
    pub snapshot: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct ChangeView {
    pub id: String,
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub name: Option<String>,
    #[serde(default)]
    #[cfg_attr(
        feature = "ts",
        ts(optional, as = "Option<crate::saved_view_persistence::Snapshot>")
    )]
    pub snapshot: Option<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct DeleteView {
    pub id: String,
}

fn active<'a>(ctx: &'a Ctx) -> Answer<&'a Worksite> {
    ctx.worksite
        .as_ref()
        .ok_or_else(|| Failure::new("no_active_worksite", "There is no Active Worksite."))
}

fn refusal_failure(refusal: Refusal) -> Failure {
    match refusal {
        Refusal::InvalidName => Failure::new(
            "invalid_view_name",
            "A view name must be 1 to 80 characters.",
        ),
        Refusal::NameTaken => Failure::new(
            "view_name_taken",
            "Another view in this Worksite has that name.",
        ),
        Refusal::InvalidSnapshot(message) => Failure::new("invalid_view", &message),
        Refusal::KindChanged => Failure::new(
            "invalid_view",
            "A saved view cannot change between Workers and Mapping.",
        ),
        Refusal::NotFound => Failure::new("view_not_found", "View not found."),
    }
}

/// The Active Worksite's saved views (empty with no Active Worksite).
pub(crate) fn list_views(ctx: &Ctx, _: ()) -> Answer<Vec<StoredView>> {
    Ok(match &ctx.worksite {
        Some(worksite) => saved_view_persistence::list_views(ctx.db.conn(), &worksite.id)?,
        None => Vec::new(),
    })
}

/// Saves a new view.
pub(crate) fn create_view(ctx: &Ctx, input: CreateView) -> Answer<StoredView> {
    let worksite = active(ctx)?;
    let snapshot = parse_snapshot(&input.snapshot)
        .map_err(|message| refusal_failure(Refusal::InvalidSnapshot(message)))?;
    saved_view_persistence::create_view(
        ctx.db.conn(),
        &worksite.id,
        &input.name,
        &snapshot,
        &ctx.ids,
    )?
    .map_err(refusal_failure)
}

/// Updates a view's snapshot, renames it, or both.
pub(crate) fn change_view(ctx: &Ctx, input: ChangeView) -> Answer<StoredView> {
    let worksite = active(ctx)?;
    let snapshot = input
        .snapshot
        .as_ref()
        .map(parse_snapshot)
        .transpose()
        .map_err(|message| refusal_failure(Refusal::InvalidSnapshot(message)))?;
    if input.name.is_none() && snapshot.is_none() {
        return Err(Failure::new(
            "invalid_view",
            "Send a name, a snapshot, or both.",
        ));
    }
    saved_view_persistence::update_view(
        ctx.db.conn(),
        &worksite.id,
        &input.id,
        input.name.as_deref(),
        snapshot.as_ref(),
    )?
    .map_err(refusal_failure)
}

/// Deletes the view; refuses with `view_not_found` when it is not in the Worksite.
pub(crate) fn delete_view(ctx: &Ctx, input: DeleteView) -> Answer<String> {
    let worksite = active(ctx)?;
    if !saved_view_persistence::delete_view(ctx.db.conn(), &worksite.id, &input.id)? {
        return Err(refusal_failure(Refusal::NotFound));
    }
    Ok(input.id)
}

#[cfg(test)]
mod tests {
    use crate::actions::{call, Call};
    use crate::db::Db;
    use crate::id::CounterId;
    use crate::router::dispatch;
    use crate::test_support::{first_worksite, request, request_for, seeded};
    use serde_json::{json, Value};

    fn send(db: &Db, ids: &CounterId, worksite: &str, action: &str, input: Value) -> Value {
        serde_json::to_value(call(
            db,
            Call {
                action: action.to_owned(),
                input,
                worksite: Some(worksite.to_owned()),
                locale: None,
            },
            ids,
        ))
        .unwrap()
    }

    fn workers_snapshot() -> Value {
        json!({
            "version": 1,
            "kind": "workers",
            "workers": {
                "filters": {
                    "population": { "answers": {}, "exactAnswers": {}, "missing": [] },
                    "agitations": [],
                    "languages": [],
                    "assessments": []
                },
                "sort": [{ "column": "name", "descending": true }],
                "hiddenColumns": ["email"],
                "order": []
            }
        })
    }

    #[test]
    fn saves_lists_renames_updates_and_deletes_a_view() {
        let (db, ids) = seeded();
        let worksite = first_worksite(&db);

        let created = send(
            &db,
            &ids,
            &worksite,
            "createView",
            json!({ "name": "Worker 07's shift", "snapshot": workers_snapshot() }),
        );
        let id = created["value"]["id"].as_str().unwrap().to_owned();
        assert_eq!(created["value"]["kind"], "workers");
        assert!(created["edit"].is_u64());

        let listed = send(&db, &ids, &worksite, "listViews", Value::Null);
        assert_eq!(listed["value"].as_array().unwrap().len(), 1);

        let renamed = send(
            &db,
            &ids,
            &worksite,
            "changeView",
            json!({ "id": id, "name": "Renamed" }),
        );
        assert_eq!(renamed["value"]["name"], "Renamed");
        assert_eq!(renamed["value"]["id"], id.as_str());
        assert!(renamed["edit"].is_u64());

        let mut changed = workers_snapshot();
        changed["workers"]["hiddenColumns"] = json!(["email", "phone"]);
        let updated = send(
            &db,
            &ids,
            &worksite,
            "changeView",
            json!({ "id": id, "snapshot": changed }),
        );
        assert_eq!(
            updated["value"]["snapshot"]["workers"]["hiddenColumns"],
            json!(["email", "phone"])
        );

        let deleted = send(&db, &ids, &worksite, "deleteView", json!({ "id": id }));
        assert_eq!(deleted["value"], id.as_str());
        assert!(deleted["edit"].is_u64());
        let again = send(&db, &ids, &worksite, "deleteView", json!({ "id": id }));
        assert_eq!(again["code"], "view_not_found");
    }

    #[test]
    fn refuses_bad_names_duplicates_and_every_invalid_snapshot_without_writing() {
        let (db, ids) = seeded();
        let worksite = first_worksite(&db);
        let create = |body: Value| send(&db, &ids, &worksite, "createView", body);

        assert_eq!(
            create(json!({ "name": "", "snapshot": workers_snapshot() }))["code"],
            "invalid_view_name"
        );
        assert_eq!(create(json!({ "name": "A" }))["code"], "invalid_input");

        let mut bad_version = workers_snapshot();
        bad_version["version"] = json!(9);
        let mut unknown_kind = workers_snapshot();
        unknown_kind["kind"] = json!("overview");
        let mut unknown_field = workers_snapshot();
        unknown_field["workers"]["query"] = json!("ada");
        let mut person_state = workers_snapshot();
        person_state["selectedId"] = json!("w1");
        for snapshot in [bad_version, unknown_kind, unknown_field, person_state] {
            let reply = create(json!({ "name": "Bad", "snapshot": snapshot }));
            assert_eq!(reply["code"], "invalid_view");
        }

        assert!(
            create(json!({ "name": "Same", "snapshot": workers_snapshot() }))
                .get("value")
                .is_some()
        );
        let duplicate = create(json!({ "name": "same", "snapshot": workers_snapshot() }));
        assert_eq!(duplicate["code"], "view_name_taken");

        let listed = send(&db, &ids, &worksite, "listViews", Value::Null);
        assert_eq!(listed["value"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_change_that_says_nothing_or_turns_the_view_into_the_other_kind_is_refused() {
        let (db, ids) = seeded();
        let worksite = first_worksite(&db);
        let send = |action, input| send(&db, &ids, &worksite, action, input);
        let view = json!({ "name": "Mine", "snapshot": workers_snapshot() });
        let id = send("createView", view)["value"]["id"].clone();
        let mapping = json!({
            "version": 1,
            "kind": "mapping",
            "mapping": {
                "grouping": { "group": "", "subGroup": "" },
                "detail": { "expanded": [], "expandedSub": [] },
                "layout": "grouped",
                "population": { "answers": {}, "exactAnswers": {}, "missing": [] },
                "visibility": { "assessments": [], "values": {}, "languages": [] },
                "highlight": { "query": "" }
            }
        });

        let nothing = send("changeView", json!({ "id": id }));
        let other_kind = send("changeView", json!({ "id": id, "snapshot": mapping }));

        assert_eq!(nothing["message"], "Send a name, a snapshot, or both.");
        assert_eq!(
            other_kind["message"],
            "A saved view cannot change between Workers and Mapping."
        );
        for reply in [nothing, other_kind] {
            assert_eq!(reply["code"], "invalid_view");
        }
        let listed = send("listViews", Value::Null);
        assert_eq!(listed["value"][0]["kind"], "workers");
    }

    #[test]
    fn views_belong_to_their_worksite() {
        let (db, ids) = seeded();
        let first = first_worksite(&db);
        let created = dispatch(&db, &request("POST", "/api/worksite", None), &ids);
        let second = created.body["worksite"]["id"].as_str().unwrap().to_owned();

        let saved = send(
            &db,
            &ids,
            &first,
            "createView",
            json!({ "name": "Mine", "snapshot": workers_snapshot() }),
        );
        let id = saved["value"]["id"].as_str().unwrap().to_owned();

        let other = send(&db, &ids, &second, "listViews", Value::Null);
        assert!(other["value"].as_array().unwrap().is_empty());
        let foreign = send(&db, &ids, &second, "deleteView", json!({ "id": id }));
        assert_eq!(foreign["code"], "view_not_found");

        let removed = dispatch(
            &db,
            &request_for("DELETE", "/api/worksite", &first, None),
            &ids,
        );
        assert_eq!(removed.status, 200);
        let rows: i64 = db
            .conn()
            .query_row("SELECT COUNT(*) FROM saved_views", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 0, "deleting the Worksite takes its views with it");
    }
}
