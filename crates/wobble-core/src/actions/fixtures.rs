//! For tests that build their data through `router::dispatch`: the same request, with the
//! moved Agitation, Language, Worker, Undo, draft and view addresses answered by their actions.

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
        Reply::Failed(failure) => Response {
            status: match failure.code {
                "worker_not_found" | "view_not_found" => 404,
                "no_active_worksite"
                | "undo_expired"
                | "import_stale_vocabulary"
                | "view_name_taken" => 409,
                "database" | "stored_data_invalid" | "unexpected" => 500,
                _ => 400,
            },
            headers: Vec::new(),
            body: json!({ "message": failure.message, "code": failure.code }),
        },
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
    // A body that is not JSON goes on as null, which the actions refuse.
    let mut body: Value = request
        .body
        .as_deref()
        .and_then(|body| serde_json::from_str(body).ok())
        .unwrap_or_default();
    let worker = |value| json!({ "worker": value });
    let id_after = |prefix| {
        request
            .path
            .strip_prefix(prefix)
            .filter(|id| !id.is_empty())
    };
    let with_id = |mut body: Value, id: &str| {
        if let Some(fields) = body.as_object_mut() {
            fields.insert("id".to_owned(), id.into());
        }
        body
    };

    if let Some(id) = id_after("/api/worker-drafts/") {
        let draft = |value| json!({ "draft": value });
        return match request.method.as_str() {
            "PUT" => respond(run("saveDraft", with_id(body, id)), 200, draft),
            "DELETE" => respond(
                run("deleteDraft", json!({ "id": id })),
                200,
                |value| json!({ "workerId": value }),
            ),
            _ => respond(run("readDraft", json!({ "id": id })), 200, draft),
        };
    }
    let view = |value| json!({ "view": value });
    match (request.method.as_str(), id_after("/api/views/")) {
        ("PUT", Some(id)) => return respond(run("changeView", with_id(body, id)), 200, view),
        ("DELETE", Some(id)) => {
            let reply = run("deleteView", json!({ "id": id }));
            return respond(reply, 200, |value| json!({ "viewId": value }));
        }
        ("POST", _) if request.path == "/api/views" => {
            return respond(run("createView", body), 201, view);
        }
        ("GET", _) if request.path == "/api/views" => {
            return respond(
                run("listViews", Value::Null),
                200,
                |value| json!({ "views": value }),
            );
        }
        _ => {}
    }

    let worker_id = id_after("/api/workers/");

    match (request.method.as_str(), request.path.as_str(), worker_id) {
        ("POST", "/api/undo", _) => return respond(run("undo", body), 200, |value| value),
        ("POST", "/api/workers", _) => {
            if body.is_array() {
                body = json!({ "contacts": body });
            }
            return if body["contacts"].is_array() {
                respond(run("importWorkers", body), 200, |value| value)
            } else {
                respond(run("createWorker", body), 201, worker)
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
        ("PUT", _, Some(id)) => {
            return respond(run("saveWorker", with_id(body, id)), 200, worker);
        }
        ("PATCH", _, Some(id)) => {
            let input = json!({ "id": id, "change": translate_patch(&body) });
            return respond(run("editWorker", input), 200, worker);
        }
        ("DELETE", _, Some(id)) => {
            let reply = run("deleteWorker", json!({ "id": id }));
            return respond(reply, 200, |value| json!({ "workerId": value }));
        }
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
