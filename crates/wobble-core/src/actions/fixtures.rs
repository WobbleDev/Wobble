//! For tests that build their data through `router::dispatch`: the same request, with the
//! moved addresses answered by their actions. It only translates: every refusal is an action's.

use serde_json::{json, Value};

use super::{call, Call, Reply};
use crate::db::Db;
use crate::handle::{Request, Response};
use crate::id::IdSource;
use crate::request_worksite::{request_locale, ACTIVE_WORKSITE_HEADER_NAME};
use crate::router;

fn worksite_header(request: &Request) -> Option<String> {
    request
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(ACTIVE_WORKSITE_HEADER_NAME))
        .map(|(_, value)| value.clone())
}

fn edit_headers(edit: Option<u64>) -> Vec<(String, String)> {
    edit.map(|edit| ("x-wobble-edit".to_owned(), edit.to_string()))
        .into_iter()
        .collect()
}

/// An action's Reply as the old route answered it: `success` and `body` on success, otherwise
/// the failure's status and words.
fn respond(reply: Reply, success: u16, body: impl FnOnce(Value) -> Value) -> Response {
    match reply {
        Reply::Done { value, edit } => Response {
            status: success,
            headers: edit_headers(edit),
            body: body(value),
        },
        Reply::Failed(failure) => {
            let mut body = json!({ "message": failure.message, "code": failure.code });
            if let (Some(Value::Object(details)), Some(map)) =
                (failure.details, body.as_object_mut())
            {
                map.extend(details);
            }
            Response {
                status: match failure.code {
                    "worker_not_found" | "view_not_found" | "worksite_not_found" => 404,
                    "no_active_worksite"
                    | "undo_expired"
                    | "view_name_taken"
                    | "import_stale_vocabulary"
                    | "stale_configuration_preview"
                    | "configuration_resolution_required"
                    | "merge_drafts_unresolved"
                    | "merge_stale" => 409,
                    "database" | "stored_data_invalid" | "unexpected" => 500,
                    _ => 400,
                },
                headers: Vec::new(),
                body,
            }
        }
    }
}

/// An old Worker patch as a `WorkerChange`. It refuses nothing: what has no translation, and
/// whatever is missing, goes to the action as it is, for the core to refuse.
fn translate_patch(patch: &Value) -> Value {
    let value = &patch["value"];
    let id = &value["id"];
    let text = &value["text"];
    match (patch["field"].as_str(), patch["action"].as_str()) {
        (Some(field @ ("name" | "email" | "phone")), _) => {
            json!({ "kind": "text", "field": field, "value": value })
        }
        (Some(field @ ("assessment" | "languages")), _) => {
            json!({ "kind": field, "value": value })
        }
        (Some("agitations"), None) => json!({ "kind": "agitations", "value": value }),
        (Some("agitations"), Some("assign")) => {
            json!({ "kind": "assignAgitation", "agitationId": id })
        }
        (Some("agitations"), Some("unassign")) => {
            json!({ "kind": "unassignAgitation", "agitationId": id })
        }
        (Some("notes"), Some("add")) => json!({ "kind": "addNote", "text": text }),
        (Some("notes"), Some("edit")) => {
            json!({ "kind": "editNote", "noteId": id, "text": text })
        }
        (Some("notes"), Some("delete")) => json!({ "kind": "deleteNote", "noteId": id }),
        (Some("relationships"), Some("add")) => {
            json!({ "kind": "addRelationship", "otherWorkerId": id })
        }
        (Some("relationships"), Some("remove")) => {
            json!({ "kind": "removeRelationship", "otherWorkerId": id })
        }
        (Some("agitations" | "notes" | "relationships"), _) => patch.clone(),
        _ => json!({ "kind": "attribute", "attributeId": patch["attributeId"], "value": value }),
    }
}

pub fn dispatch(db: &Db, request: &Request, ids: &impl IdSource) -> Response {
    let worksite = worksite_header(request);
    let locale = Some(request_locale(request).to_owned());
    let run = |action: &str, input: Value| {
        call(
            db,
            Call {
                action: action.to_owned(),
                input,
                worksite: worksite.clone(),
                locale: locale.clone(),
            },
            ids,
        )
    };
    // Text that is not JSON goes on as text, for the action to refuse.
    let mut body = match request.body.as_deref().map(str::trim) {
        None | Some("") => Value::Null,
        Some(text) => serde_json::from_str(text).unwrap_or_else(|_| text.into()),
    };
    // An address with an id at its end, as the part before it and the id.
    let (of, id) = match request.path.rsplit_once('/') {
        Some((of, id)) if !id.is_empty() => (of, id),
        _ => ("", ""),
    };
    let with_id = |mut body: Value| {
        if let Some(fields) = body.as_object_mut() {
            fields.insert("id".to_owned(), id.into());
        }
        body
    };
    let wrap = |key: &'static str| move |value: Value| json!({ key: value });

    match (request.method.as_str(), request.path.as_str(), of) {
        ("POST", "/api/undo", _) => return respond(run("undo", body), 200, |value| value),
        ("POST", "/api/workers", _) => {
            if body.is_array() {
                body = json!({ "contacts": body });
            }
            return if body["contacts"].is_array() {
                respond(run("importWorkers", body), 200, |value| value)
            } else {
                respond(run("createWorker", body), 201, wrap("worker"))
            };
        }
        ("POST", "/api/workers/batch", _) => {
            if let Some(patches) = body["patches"].as_array() {
                let changes: Vec<Value> = patches
                    .iter()
                    .map(|patch| {
                        let id = &patch["id"];
                        if patch["delete"] == true {
                            json!({ "kind": "delete", "id": id })
                        } else {
                            let change = translate_patch(patch);
                            json!({ "kind": "edit", "id": id, "change": change })
                        }
                    })
                    .collect();
                body = json!({ "changes": changes });
            }
            return respond(run("changeWorkers", body), 200, |_| json!({}));
        }
        ("PUT", "/api/attributes", _) => {
            let reply = if body.is_array() {
                run("saveAttributes", json!({ "attributes": body }))
            } else {
                run("saveConfiguration", body)
            };
            return respond(reply, 200, wrap("attributes"));
        }
        ("POST", "/api/configuration/preview", _) => {
            return respond(run("previewConfiguration", body), 200, |value| value);
        }
        ("POST", "/api/configuration/abbreviations", _) => {
            let reply = run("suggestAbbreviations", body);
            return respond(reply, 200, wrap("abbreviations"));
        }
        ("POST", "/api/worker-merge/preview", _) => {
            return respond(run("previewMerge", body), 200, |value| value);
        }
        ("POST", "/api/worker-merge", _) => {
            return respond(run("mergeWorkers", body), 200, |value| value);
        }
        ("PUT", _, "/api/workers") => {
            return respond(run("saveWorker", with_id(body)), 200, wrap("worker"));
        }
        ("PATCH", _, "/api/workers") => {
            let input = json!({ "id": id, "change": translate_patch(&body) });
            return respond(run("editWorker", input), 200, wrap("worker"));
        }
        ("DELETE", _, "/api/workers") => {
            let reply = run("deleteWorker", json!({ "id": id }));
            return respond(reply, 200, wrap("workerId"));
        }
        ("GET", _, "/api/worker-drafts") => {
            return respond(run("readDraft", json!({ "id": id })), 200, wrap("draft"));
        }
        ("PUT", _, "/api/worker-drafts") => {
            return respond(run("saveDraft", with_id(body)), 200, wrap("draft"));
        }
        ("DELETE", _, "/api/worker-drafts") => {
            let reply = run("deleteDraft", json!({ "id": id }));
            return respond(reply, 200, wrap("workerId"));
        }
        ("GET", "/api/views", _) => {
            return respond(run("listViews", Value::Null), 200, wrap("views"));
        }
        ("POST", "/api/views", _) => {
            return respond(run("createView", body), 201, wrap("view"));
        }
        ("PUT", _, "/api/views") => {
            return respond(run("changeView", with_id(body)), 200, wrap("view"));
        }
        ("DELETE", _, "/api/views") => {
            let reply = run("deleteView", json!({ "id": id }));
            return respond(reply, 200, wrap("viewId"));
        }
        ("GET", "/api/worksite/counts", _) => {
            return respond(run("countWorkers", body), 200, wrap("counts"));
        }
        ("GET", "/api/worksite", _) => {
            return respond(
                run("loadDataset", body),
                200,
                |mut value| json!({ "worksite": value["worksite"].take() }),
            );
        }
        ("POST", "/api/worksite", _) => {
            return respond(run("createWorksite", body), 201, wrap("worksite"));
        }
        ("PUT", "/api/worksite", _) => {
            return respond(run("changeWorksite", body), 200, wrap("worksite"));
        }
        ("DELETE", "/api/worksite", _) => {
            return respond(run("deleteWorksite", body), 200, wrap("worksite"));
        }
        ("PUT", "/api/worksite/active", _) => {
            return respond(run("chooseWorksite", body), 200, wrap("worksite"));
        }
        ("GET", "/api/dataset", _) => return respond(run("loadDataset", body), 200, |value| value),
        ("GET", "/api/runtime", _) => return respond(run("readRuntime", body), 200, |value| value),
        _ => {}
    }

    let (list, one, add, save, get) = match request.path.as_str() {
        "/api/agitations" => (
            "agitations",
            "agitation",
            "addAgitation",
            "saveAgitations",
            "listAgitations",
        ),
        "/api/languages" => (
            "languages",
            "language",
            "addLanguage",
            "saveLanguages",
            "listLanguages",
        ),
        _ => return router::dispatch(db, request, ids),
    };
    let count = || match run(get, Value::Null) {
        Reply::Done { value, .. } => value.as_array().map_or(0, Vec::len),
        Reply::Failed(_) => 0,
    };
    let before = count();
    let (key, reply) = match request.method.as_str() {
        "POST" => (one, run(add, body)),
        "PUT" => (list, run(save, json!({ list: body }))),
        _ => (list, run(get, Value::Null)),
    };
    let mut response = respond(reply, 200, |value| {
        let mut body = json!({ key: value });
        if key == one {
            body["created"] = json!(count() > before);
        }
        body
    });
    if response.body["code"] == "vocabulary_other_worksite" {
        response.status = 500;
    }
    response
}
