//! For tests that build their data through `router::dispatch`: the same request, with the
//! moved Agitation, Language, Worker and Undo addresses answered by their actions.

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

fn worker_failure(code: &'static str, message: String) -> Response {
    Response {
        status: match code {
            "worker_not_found" => 404,
            "no_active_worksite" | "undo_expired" | "import_stale_vocabulary" => 409,
            "database" | "stored_data_invalid" | "unexpected" => 500,
            _ => 400,
        },
        headers: Vec::new(),
        body: json!({ "message": message, "code": code }),
    }
}

fn translate_patch(patch: &Value) -> Result<Value, Response> {
    let invalid = |message: &str| {
        Err(Response {
            status: 400,
            headers: Vec::new(),
            body: json!({ "message": message, "code": "invalid_worker" }),
        })
    };
    let Some(obj) = patch.as_object() else {
        return invalid("Request must include a patch object.");
    };
    let field = obj.get("field").and_then(Value::as_str);
    let action = obj.get("action").and_then(Value::as_str);
    let value = obj.get("value");

    match field {
        Some("name" | "email" | "phone") => {
            if obj.keys().any(|k| k != "field" && k != "value") {
                return invalid("Request must include a field and value.");
            }
            let Some(text) = value.and_then(Value::as_str) else {
                return invalid("Request must include a field and value.");
            };
            Ok(json!({ "kind": "text", "field": field, "value": text }))
        }
        Some("assessment") => {
            if obj.keys().any(|k| k != "field" && k != "value") {
                return invalid("Assessment patch must contain only the field and value.");
            }
            let Some(v) = value else {
                return invalid("Invalid assessment value.");
            };
            Ok(json!({ "kind": "assessment", "value": v }))
        }
        Some("languages") => {
            if obj.keys().any(|k| k != "field" && k != "value") {
                return invalid("Invalid languages value.");
            }
            let Some(v) = value else {
                return invalid("Invalid languages value.");
            };
            Ok(json!({ "kind": "languages", "value": v }))
        }
        Some("agitations") if action.is_some() => {
            let Some(id) = value.and_then(|v| v.get("id")).and_then(Value::as_str) else {
                return invalid("Request must include a valid agitation change.");
            };
            match action {
                Some("assign") => Ok(json!({ "kind": "assignAgitation", "agitationId": id })),
                Some("unassign") => Ok(json!({ "kind": "unassignAgitation", "agitationId": id })),
                _ => invalid("Request must include a valid agitation change."),
            }
        }
        Some("agitations") => {
            if obj.keys().any(|k| k != "field" && k != "value") {
                return invalid("Invalid agitations value.");
            }
            let Some(v) = value else {
                return invalid("Invalid agitations value.");
            };
            Ok(json!({ "kind": "agitations", "value": v }))
        }
        Some("notes") => {
            let Some(note) = value.and_then(Value::as_object) else {
                return invalid("Request must include a valid note change.");
            };
            match action {
                Some("add") => {
                    let Some(text) = note.get("text").and_then(Value::as_str) else {
                        return invalid("Request must include a valid note change.");
                    };
                    Ok(json!({ "kind": "addNote", "text": text }))
                }
                Some("edit") => {
                    let (Some(id), Some(text)) = (
                        note.get("id").and_then(Value::as_str),
                        note.get("text").and_then(Value::as_str),
                    ) else {
                        return invalid("Request must include a valid note change.");
                    };
                    Ok(json!({ "kind": "editNote", "noteId": id, "text": text }))
                }
                Some("delete") => {
                    let Some(id) = note.get("id").and_then(Value::as_str) else {
                        return invalid("Request must include a valid note change.");
                    };
                    Ok(json!({ "kind": "deleteNote", "noteId": id }))
                }
                _ => invalid("Request must include a valid note change."),
            }
        }
        Some("relationships") => {
            let Some(id) = value.and_then(|v| v.get("id")).and_then(Value::as_str) else {
                return invalid("Request must include a valid relationship change.");
            };
            match action {
                Some("add") => Ok(json!({ "kind": "addRelationship", "otherWorkerId": id })),
                Some("remove") => Ok(json!({ "kind": "removeRelationship", "otherWorkerId": id })),
                _ => invalid("Request must include a valid relationship change."),
            }
        }
        _ => {
            if obj.keys().any(|k| k != "attributeId" && k != "value") {
                return invalid("Request must include an attribute ID and value.");
            }
            let (Some(attribute_id), Some(v)) =
                (obj.get("attributeId").and_then(Value::as_str), value)
            else {
                return invalid("Request must include an attribute ID and value.");
            };
            Ok(json!({ "kind": "attribute", "attributeId": attribute_id, "value": v }))
        }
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
    let parsed_body = || -> Option<Value> {
        request
            .body
            .as_deref()
            .and_then(|body| serde_json::from_str(body).ok())
    };

    if request.path == "/api/undo" && request.method == "POST" {
        let Some(body) = parsed_body() else {
            return Response {
                status: 400,
                headers: Vec::new(),
                body: json!({ "message": "Request body must contain valid JSON." }),
            };
        };
        let Some(edit) = body.get("edit").and_then(Value::as_u64) else {
            return Response {
                status: 400,
                headers: Vec::new(),
                body: json!({ "message": "Request must include an edit number." }),
            };
        };
        return match run("undo", json!({ "edit": edit })) {
            Reply::Done { value, .. } => Response {
                status: 200,
                headers: Vec::new(),
                body: value,
            },
            Reply::Failed(failure) => worker_failure(failure.code, failure.message),
        };
    }

    if request.path == "/api/workers" && request.method == "POST" {
        let Some(body) = parsed_body() else {
            return Response {
                status: 400,
                headers: Vec::new(),
                body: json!({ "message": "Request body must contain valid JSON." }),
            };
        };
        let is_import = body.is_array() || body.get("contacts").is_some_and(Value::is_array);
        if is_import {
            let input = if body.is_array() {
                json!({ "contacts": body })
            } else {
                body
            };
            return match run("importWorkers", input) {
                Reply::Done { value, edit } => Response {
                    status: 200,
                    headers: edit_headers(edit),
                    body: value,
                },
                Reply::Failed(failure) => worker_failure(failure.code, failure.message),
            };
        }
        return match run("createWorker", body) {
            Reply::Done { value, edit } => Response {
                status: 201,
                headers: edit_headers(edit),
                body: json!({ "worker": value }),
            },
            Reply::Failed(failure) => worker_failure(failure.code, failure.message),
        };
    }

    if request.path == "/api/workers/batch" && request.method == "POST" {
        let Some(mut body) = parsed_body() else {
            return Response {
                status: 400,
                headers: Vec::new(),
                body: json!({ "message": "Request body must contain valid JSON." }),
            };
        };
        let Some(entries) = body.get_mut("patches").and_then(Value::as_array_mut) else {
            return worker_failure(
                "invalid_worker",
                "Request must include patches, each with a Worker id.".to_owned(),
            );
        };
        let mut changes = Vec::with_capacity(entries.len());
        for entry in entries {
            let Some(Value::String(id)) = entry.as_object_mut().and_then(|e| e.remove("id")) else {
                return worker_failure(
                    "invalid_worker",
                    "Request must include patches, each with a Worker id.".to_owned(),
                );
            };
            if entry.get("delete") == Some(&Value::Bool(true)) {
                changes.push(json!({ "kind": "delete", "id": id }));
            } else {
                let change = match translate_patch(entry) {
                    Ok(change) => change,
                    Err(response) => return response,
                };
                changes.push(json!({ "kind": "edit", "id": id, "change": change }));
            }
        }
        return match run("changeWorkers", json!({ "changes": changes })) {
            Reply::Done { edit, .. } => Response {
                status: 200,
                headers: edit_headers(edit),
                body: json!({}),
            },
            Reply::Failed(failure) => worker_failure(failure.code, failure.message),
        };
    }

    if let Some(worker_id) = request
        .path
        .strip_prefix("/api/workers/")
        .filter(|worker_id| !worker_id.is_empty())
    {
        return match request.method.as_str() {
            "PUT" => {
                let Some(mut body) = parsed_body() else {
                    return Response {
                        status: 400,
                        headers: Vec::new(),
                        body: json!({ "message": "Request body must contain valid JSON." }),
                    };
                };
                if let Some(obj) = body.as_object_mut() {
                    obj.insert("id".to_owned(), Value::String(worker_id.to_owned()));
                }
                match run("saveWorker", body) {
                    Reply::Done { value, edit } => Response {
                        status: 200,
                        headers: edit_headers(edit),
                        body: json!({ "worker": value }),
                    },
                    Reply::Failed(failure) => worker_failure(failure.code, failure.message),
                }
            }
            "PATCH" => {
                let Some(body) = parsed_body() else {
                    return Response {
                        status: 400,
                        headers: Vec::new(),
                        body: json!({ "message": "Request body must contain valid JSON." }),
                    };
                };
                let change = match translate_patch(&body) {
                    Ok(change) => change,
                    Err(response) => return response,
                };
                match run("editWorker", json!({ "id": worker_id, "change": change })) {
                    Reply::Done { value, edit } => Response {
                        status: 200,
                        headers: edit_headers(edit),
                        body: json!({ "worker": value }),
                    },
                    Reply::Failed(failure) => worker_failure(failure.code, failure.message),
                }
            }
            "DELETE" => match run("deleteWorker", json!({ "id": worker_id })) {
                Reply::Done { value, edit } => Response {
                    status: 200,
                    headers: edit_headers(edit),
                    body: json!({ "workerId": value }),
                },
                Reply::Failed(failure) => worker_failure(failure.code, failure.message),
            },
            _ => router::dispatch(db, request, ids),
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
    let body: Value = parsed_body().unwrap_or_default();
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
    match reply {
        Reply::Done { value, edit } => {
            let mut body = json!({ key: value });
            if key == one {
                body["created"] = json!(count() > before);
            }
            Response {
                status: 200,
                headers: edit_headers(edit),
                body,
            }
        }
        Reply::Failed(failure) => Response {
            status: match failure.code {
                "no_active_worksite" => 409,
                "database" | "stored_data_invalid" | "unexpected" => 500,
                "vocabulary_other_worksite" => 500,
                _ => 400,
            },
            headers: Vec::new(),
            body: json!({ "message": failure.message, "code": failure.code }),
        },
    }
}
