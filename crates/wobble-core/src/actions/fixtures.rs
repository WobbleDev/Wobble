//! For tests that build their data through `router::dispatch`: the same request, with the
//! moved addresses answered by their actions.

use serde_json::{json, Value};

use super::{call, Call, Reply};
use crate::db::Db;
use crate::handle::{Request, Response};
use crate::id::IdSource;
use crate::request_worksite::ACTIVE_WORKSITE_HEADER_NAME;
use crate::router;

/// An action's Reply as the old route answered it: `success` and `body` on success, otherwise
/// the failure's status and words.
fn respond(reply: Reply, success: u16, body: impl FnOnce(Value) -> Value) -> Response {
    match reply {
        Reply::Done { value, edit } => Response {
            status: success,
            headers: edit
                .map(|edit| ("x-wobble-edit".to_owned(), edit.to_string()))
                .into_iter()
                .collect(),
            body: body(value),
        },
        Reply::Failed(failure) => Response {
            status: match failure.code {
                "worksite_not_found" => 404,
                "no_active_worksite" => 409,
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
    // Text that is not JSON goes on as text, for the action to refuse.
    let body = match request.body.as_deref().map(str::trim) {
        None | Some("") => Value::Null,
        Some(text) => serde_json::from_str(text).unwrap_or_else(|_| text.into()),
    };
    let worksite = |value| json!({ "worksite": value });

    let (list, one, add, save, get) = match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/api/worksite/counts") => {
            return respond(
                run("countWorkers", Value::Null),
                200,
                |value| json!({ "counts": value }),
            )
        }
        ("GET", "/api/worksite") => {
            return respond(run("loadDataset", Value::Null), 200, |mut value| {
                worksite(value["worksite"].take())
            })
        }
        ("POST", "/api/worksite") => return respond(run("createWorksite", body), 201, worksite),
        ("PUT", "/api/worksite") => return respond(run("changeWorksite", body), 200, worksite),
        ("DELETE", "/api/worksite") => return respond(run("deleteWorksite", body), 200, worksite),
        ("PUT", "/api/worksite/active") => {
            return respond(run("chooseWorksite", body), 200, worksite)
        }
        ("GET", "/api/dataset") => return respond(run("loadDataset", body), 200, |value| value),
        ("GET", "/api/runtime") => return respond(run("readRuntime", body), 200, |value| value),
        (_, "/api/agitations") => (
            "agitations",
            "agitation",
            "addAgitation",
            "saveAgitations",
            "listAgitations",
        ),
        (_, "/api/languages") => (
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
    respond(reply, 200, |value| {
        let mut body = json!({ key: value });
        if key == one {
            body["created"] = json!(count() > before);
        }
        body
    })
}
