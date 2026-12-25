//! For tests that build their data through `router::dispatch`: the same request, with the
//! moved routes answered by their actions.

use serde_json::{json, Value};

use super::{call, Call, Reply};
use crate::db::Db;
use crate::handle::{Request, Response};
use crate::id::IdSource;
use crate::request_worksite::{request_locale, ACTIVE_WORKSITE_HEADER_NAME};
use crate::router;

pub fn dispatch(db: &Db, request: &Request, ids: &impl IdSource) -> Response {
    let body: Value = request
        .body
        .as_deref()
        .and_then(|body| serde_json::from_str(body).ok())
        .unwrap_or_default();
    let worksite = request
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(ACTIVE_WORKSITE_HEADER_NAME))
        .map(|(_, value)| value.clone());
    let locale = Some(request_locale(request).to_owned());
    let run = |action: &str, input: Value| {
        let call_it = Call {
            action: action.to_owned(),
            input,
            worksite: worksite.clone(),
            locale: locale.clone(),
        };
        call(db, call_it, ids)
    };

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
    let draft_id = id_after("/api/worker-drafts/");
    let view_id = id_after("/api/views/");
    let creates_view = (request.method.as_str(), request.path.as_str()) == ("POST", "/api/views");

    let (wrap, reply): (Option<&str>, Reply) =
        match (request.method.as_str(), request.path.as_str()) {
            (_, "/api/agitations" | "/api/languages") => {
                let (list, one, add, save, get) = if request.path == "/api/agitations" {
                    (
                        "agitations",
                        "agitation",
                        "addAgitation",
                        "saveAgitations",
                        "listAgitations",
                    )
                } else {
                    (
                        "languages",
                        "language",
                        "addLanguage",
                        "saveLanguages",
                        "listLanguages",
                    )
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
                return match reply {
                    Reply::Done { value, edit } => {
                        let mut body = json!({ key: value });
                        if key == one {
                            body["created"] = json!(count() > before);
                        }
                        Response {
                            status: 200,
                            headers: edit
                                .map(|edit| ("x-wobble-edit".to_owned(), edit.to_string()))
                                .into_iter()
                                .collect(),
                            body,
                        }
                    }
                    Reply::Failed(failure) => error_response(failure),
                };
            }
            ("PUT", "/api/attributes") => {
                if body.is_array() {
                    (
                        Some("attributes"),
                        run("saveAttributes", json!({ "attributes": body })),
                    )
                } else {
                    (Some("attributes"), run("saveConfiguration", body))
                }
            }
            ("POST", "/api/configuration/preview") => (None, run("previewConfiguration", body)),
            ("POST", "/api/configuration/abbreviations") => {
                (Some("abbreviations"), run("suggestAbbreviations", body))
            }
            ("POST", "/api/worker-merge/preview") => (None, run("previewMerge", body)),
            ("POST", "/api/worker-merge") => (None, run("mergeWorkers", body)),
            ("GET", "/api/views") => (Some("views"), run("listViews", Value::Null)),
            ("POST", "/api/views") => (Some("view"), run("createView", body)),
            (method, _) => match (method, draft_id, view_id) {
                ("GET", Some(id), _) => (Some("draft"), run("readDraft", json!({ "id": id }))),
                ("PUT", Some(id), _) => (Some("draft"), run("saveDraft", with_id(body, id))),
                ("DELETE", Some(id), _) => {
                    (Some("workerId"), run("deleteDraft", json!({ "id": id })))
                }
                ("PUT", _, Some(id)) => (Some("view"), run("changeView", with_id(body, id))),
                ("DELETE", _, Some(id)) => (Some("viewId"), run("deleteView", json!({ "id": id }))),
                _ => return router::dispatch(db, request, ids),
            },
        };

    match reply {
        Reply::Done { value, edit } => Response {
            status: if creates_view { 201 } else { 200 },
            headers: edit
                .map(|edit| ("x-wobble-edit".to_owned(), edit.to_string()))
                .into_iter()
                .collect(),
            body: match wrap {
                Some(key) => json!({ key: value }),
                None => value,
            },
        },
        Reply::Failed(failure) => error_response(failure),
    }
}

fn error_response(failure: super::Failure) -> Response {
    let mut body = json!({ "message": failure.message, "code": failure.code });
    if let (Some(Value::Object(details)), Some(map)) = (failure.details, body.as_object_mut()) {
        for (key, value) in details {
            map.insert(key, value);
        }
    }
    Response {
        status: match failure.code {
            "worker_not_found" | "view_not_found" => 404,
            "no_active_worksite"
            | "view_name_taken"
            | "stale_configuration_preview"
            | "configuration_resolution_required"
            | "merge_drafts_unresolved"
            | "merge_stale" => 409,
            "database" | "stored_data_invalid" | "unexpected" | "vocabulary_other_worksite" => 500,
            _ => 400,
        },
        headers: Vec::new(),
        body,
    }
}
