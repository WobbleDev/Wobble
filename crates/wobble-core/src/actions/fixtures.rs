//! For tests that build their data through `router::dispatch`: the same request, with the
//! Agitation, Language, Worker draft and saved view addresses answered by their actions.

use serde_json::{json, Value};

use super::{call, Call, Reply};
use crate::db::Db;
use crate::handle::{Request, Response};
use crate::id::IdSource;
use crate::request_worksite::{ACTIVE_WORKSITE_HEADER_NAME, LOCALE_HEADER_NAME};
use crate::router;

fn header(request: &Request, name: &str) -> Option<String> {
    request
        .headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.clone())
}

fn with_id(mut body: Value, id: &str) -> Value {
    if let Some(object) = body.as_object_mut() {
        object.insert("id".to_owned(), json!(id));
        body
    } else {
        json!({ "id": id })
    }
}

fn respond(status: u16, key: &str, reply: Reply, created: Option<bool>) -> Response {
    match reply {
        Reply::Done { value, edit } => {
            let mut body = json!({ key: value });
            if let Some(created) = created {
                body["created"] = json!(created);
            }
            Response {
                status,
                headers: edit
                    .map(|edit| ("x-wobble-edit".to_owned(), edit.to_string()))
                    .into_iter()
                    .collect(),
                body,
            }
        }
        Reply::Failed(failure) => Response {
            status: match failure.code {
                "view_name_taken" | "no_active_worksite" => 409,
                "view_not_found" => 404,
                "database" | "stored_data_invalid" | "unexpected" | "vocabulary_other_worksite" => {
                    500
                }
                _ => 400,
            },
            headers: Vec::new(),
            body: json!({ "message": failure.message, "code": failure.code }),
        },
    }
}

pub fn dispatch(db: &Db, request: &Request, ids: &impl IdSource) -> Response {
    let body: Value = request
        .body
        .as_deref()
        .and_then(|body| serde_json::from_str(body).ok())
        .unwrap_or_default();
    let worksite = header(request, ACTIVE_WORKSITE_HEADER_NAME);
    let locale = header(request, LOCALE_HEADER_NAME);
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

    if let Some(worker_id) = request
        .path
        .strip_prefix("/api/worker-drafts/")
        .filter(|id| !id.is_empty())
    {
        return match request.method.as_str() {
            "GET" => respond(
                200,
                "draft",
                run("readDraft", json!({ "id": worker_id })),
                None,
            ),
            "PUT" => respond(
                200,
                "draft",
                run("saveDraft", with_id(body, worker_id)),
                None,
            ),
            "DELETE" => respond(
                200,
                "workerId",
                run("deleteDraft", json!({ "id": worker_id })),
                None,
            ),
            _ => Response {
                status: 501,
                headers: Vec::new(),
                body: json!({ "message": "Not implemented." }),
            },
        };
    }

    if request.path == "/api/views" {
        return match request.method.as_str() {
            "GET" => respond(200, "views", run("listViews", Value::Null), None),
            "POST" => respond(201, "view", run("createView", body), None),
            _ => router::dispatch(db, request, ids),
        };
    }

    if let Some(view_id) = request
        .path
        .strip_prefix("/api/views/")
        .filter(|id| !id.is_empty())
    {
        return match request.method.as_str() {
            "PUT" => respond(200, "view", run("changeView", with_id(body, view_id)), None),
            "DELETE" => respond(
                200,
                "viewId",
                run("deleteView", json!({ "id": view_id })),
                None,
            ),
            _ => Response {
                status: 501,
                headers: Vec::new(),
                body: json!({ "message": "Not implemented." }),
            },
        };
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
    let created = (key == one).then(|| count() > before);
    respond(200, key, reply, created)
}
