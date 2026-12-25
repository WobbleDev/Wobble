//! How tests run actions and read what they answered. A test names an action, the record it is
//! about ("" for none) and an input. The answer is the value under the key the tests call it,
//! with a number that tells a refusal's kind. It only translates: every refusal is an action's.

use serde_json::{json, Value};

use super::{call, Call, Reply};
use crate::db::Db;
use crate::id::IdSource;

/// One action as a test asks for it.
pub struct Request {
    pub action: String,
    pub id: String,
    pub worksite: Option<String>,
    pub locale: Option<String>,
    /// JSON text. Text that is not JSON goes on as text, for the action to refuse.
    pub body: Option<String>,
}

/// What it answered.
pub struct Response {
    pub status: u16,
    /// The number Undo takes, if there is an Undo.
    pub edit: Option<u64>,
    pub body: Value,
}

/// A request in `worksite`, or in none.
pub fn request(action: &str, id: &str, worksite: Option<&str>, body: Option<Value>) -> Request {
    Request {
        action: action.to_owned(),
        id: id.to_owned(),
        worksite: worksite.map(str::to_owned),
        locale: None,
        body: body.map(|body| body.to_string()),
    }
}

/// An action's Reply as tests read it: `success` and `body` on success, otherwise
/// the failure's status and words.
fn respond(reply: Reply, success: u16, body: impl FnOnce(Value) -> Value) -> Response {
    match reply {
        Reply::Done { value, edit } => Response {
            status: success,
            edit,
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
                edit: None,
                body,
            }
        }
    }
}

/// A `{ field, action, value }` Worker patch as a `WorkerChange`. It refuses nothing: what has no translation, and
/// whatever is missing, goes to the action as it is, for the core to refuse.
fn translate_patch(patch: &Value) -> Value {
    if patch.get("kind").is_some() {
        return patch.clone();
    }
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
    let run = |action: &str, input: Value| {
        call(
            db,
            Call {
                action: action.to_owned(),
                input,
                worksite: request.worksite.clone(),
                locale: request.locale.clone(),
            },
            ids,
        )
    };
    let mut body = match request.body.as_deref().map(str::trim) {
        None | Some("") => Value::Null,
        Some(text) => serde_json::from_str(text).unwrap_or_else(|_| text.into()),
    };
    let id = request.id.as_str();
    let with_id = |mut body: Value| {
        if let Some(fields) = body.as_object_mut() {
            fields.insert("id".to_owned(), id.into());
        }
        body
    };
    let wrap = |key: &'static str| move |value: Value| json!({ key: value });
    let done =
        |action: &str, input: Value, key: &'static str| respond(run(action, input), 200, wrap(key));
    let whole = |action: &str, input: Value| respond(run(action, input), 200, |value| value);

    let vocabulary = match request.action.as_str() {
        "createWorker" => {
            if body.is_array() {
                body = json!({ "contacts": body });
            }
            return if body["contacts"].is_array() {
                whole("importWorkers", body)
            } else {
                respond(run("createWorker", body), 201, wrap("worker"))
            };
        }
        "changeWorkers" => {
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
        "saveWorker" => return done("saveWorker", with_id(body), "worker"),
        "editWorker" => {
            let input = json!({ "id": id, "change": translate_patch(&body) });
            return done("editWorker", input, "worker");
        }
        "deleteWorker" => return done("deleteWorker", json!({ "id": id }), "workerId"),
        "saveAttributes" => {
            return if body.is_array() {
                done(
                    "saveAttributes",
                    json!({ "attributes": body }),
                    "attributes",
                )
            } else {
                done("saveConfiguration", body, "attributes")
            };
        }
        "suggestAbbreviations" => return done("suggestAbbreviations", body, "abbreviations"),
        "readDraft" => return done("readDraft", json!({ "id": id }), "draft"),
        "saveDraft" => return done("saveDraft", with_id(body), "draft"),
        "deleteDraft" => return done("deleteDraft", json!({ "id": id }), "workerId"),
        "listViews" => return done("listViews", Value::Null, "views"),
        "createView" => return respond(run("createView", body), 201, wrap("view")),
        "changeView" => return done("changeView", with_id(body), "view"),
        "deleteView" => return done("deleteView", json!({ "id": id }), "viewId"),
        "countWorkers" => return done("countWorkers", body, "counts"),
        // The dataset's Worksite on its own.
        "activeWorksite" => {
            return respond(
                run("loadDataset", body),
                200,
                |mut value| json!({ "worksite": value["worksite"].take() }),
            );
        }
        "createWorksite" => return respond(run("createWorksite", body), 201, wrap("worksite")),
        action @ ("changeWorksite" | "deleteWorksite" | "chooseWorksite") => {
            return done(action, body, "worksite");
        }
        "addAgitation" | "saveAgitations" | "listAgitations" => (
            "agitations",
            "agitation",
            "addAgitation",
            "saveAgitations",
            "listAgitations",
        ),
        "addLanguage" | "saveLanguages" | "listLanguages" => (
            "languages",
            "language",
            "addLanguage",
            "saveLanguages",
            "listLanguages",
        ),
        action => return whole(action, body),
    };

    let (list, one, add, save, get) = vocabulary;
    let count = || match run(get, Value::Null) {
        Reply::Done { value, .. } => value.as_array().map_or(0, Vec::len),
        Reply::Failed(_) => 0,
    };
    let before = count();
    let (key, reply) = if request.action == add {
        (one, run(add, body))
    } else if request.action == save {
        (list, run(save, json!({ list: body })))
    } else {
        (list, run(get, Value::Null))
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
