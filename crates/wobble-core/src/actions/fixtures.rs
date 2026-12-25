//! For tests that build their data through `router::dispatch`: the same request, with the
//! moved addresses answered by their actions.

use serde_json::{json, Value};

use super::{call, Call, Reply};
use crate::db::Db;
use crate::handle::{Request, Response};
use crate::id::IdSource;
use crate::request_worksite::ACTIVE_WORKSITE_HEADER_NAME;
use crate::router;

fn failure_response(code: &str, message: String) -> Response {
    Response {
        status: match code {
            "no_active_worksite" => 409,
            "worksite_not_found" => 404,
            "database" | "stored_data_invalid" | "unexpected" | "vocabulary_other_worksite" => 500,
            _ => 400,
        },
        headers: Vec::new(),
        body: json!({ "message": message, "code": code }),
    }
}

fn done_response(status: u16, edit: Option<u64>, body: Value) -> Response {
    Response {
        status,
        headers: edit
            .map(|edit| ("x-wobble-edit".to_owned(), edit.to_string()))
            .into_iter()
            .collect(),
        body,
    }
}

pub fn dispatch(db: &Db, request: &Request, ids: &impl IdSource) -> Response {
    let worksite = request
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(ACTIVE_WORKSITE_HEADER_NAME))
        .map(|(_, value)| value.clone());
    let run = |action: &str, input: Value| {
        call(
            db,
            Call {
                action: action.to_owned(),
                input,
                worksite: worksite.clone(),
                locale: None,
            },
            ids,
        )
    };
    let parsed_body = || -> Value {
        request
            .body
            .as_deref()
            .filter(|body| !body.trim().is_empty())
            .and_then(|body| serde_json::from_str(body).ok())
            .unwrap_or(Value::Null)
    };

    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/api/worksite/counts") => match run("countWorkers", Value::Null) {
            Reply::Done { value, edit } => done_response(200, edit, json!({ "counts": value })),
            Reply::Failed(failure) => failure_response(failure.code, failure.message),
        },
        ("GET", "/api/worksite") => match run("loadDataset", Value::Null) {
            Reply::Done { value, edit } => {
                done_response(200, edit, json!({ "worksite": value["worksite"] }))
            }
            Reply::Failed(failure) => failure_response(failure.code, failure.message),
        },
        ("POST", "/api/worksite") => match run("createWorksite", parsed_body()) {
            Reply::Done { value, edit } => done_response(201, edit, json!({ "worksite": value })),
            Reply::Failed(failure) => failure_response(failure.code, failure.message),
        },
        ("PUT", "/api/worksite") => match run("changeWorksite", parsed_body()) {
            Reply::Done { value, edit } => done_response(200, edit, json!({ "worksite": value })),
            Reply::Failed(failure) => failure_response(failure.code, failure.message),
        },
        ("DELETE", "/api/worksite") => match run("deleteWorksite", Value::Null) {
            Reply::Done { value, edit } => done_response(200, edit, json!({ "worksite": value })),
            Reply::Failed(failure) => failure_response(failure.code, failure.message),
        },
        ("PUT", "/api/worksite/active") => match run("chooseWorksite", parsed_body()) {
            Reply::Done { value, edit } => done_response(200, edit, json!({ "worksite": value })),
            Reply::Failed(failure) => failure_response(failure.code, failure.message),
        },
        ("GET", "/api/dataset") => match run("loadDataset", Value::Null) {
            Reply::Done { value, edit } => done_response(200, edit, value),
            Reply::Failed(failure) => failure_response(failure.code, failure.message),
        },
        ("GET", "/api/runtime") => match run("readRuntime", Value::Null) {
            Reply::Done { value, edit } => done_response(200, edit, value),
            Reply::Failed(failure) => failure_response(failure.code, failure.message),
        },
        (_, path @ ("/api/agitations" | "/api/languages")) => {
            let (list, one, add, save, get) = if path == "/api/agitations" {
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
            let body = parsed_body();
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
                    done_response(200, edit, body)
                }
                Reply::Failed(failure) => failure_response(failure.code, failure.message),
            }
        }
        _ => router::dispatch(db, request, ids),
    }
}
