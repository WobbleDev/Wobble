use super::*;
use crate::actions::fixtures::dispatch;
use crate::db::Db;
use crate::id::CounterId;
use crate::test_support::{first_worksite, request_for, seeded};
use serde_json::json;

struct Fixture {
    db: Db,
    ids: CounterId,
    worksite: String,
    department: String,
    shifts: String,
    agitations: Vec<String>,
    languages: Vec<String>,
}

impl Fixture {
    fn call(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let request = request_for(method, path, &self.worksite, body);
        let response = dispatch(&self.db, &request, &self.ids);
        (response.status, response.body)
    }

    fn worker(&self, body: Value) -> String {
        let mut worker = json!({
            "name": "", "email": "", "phone": "", "assessment": "Unassessed",
            "attributes": {}, "agitations": [], "languages": [],
            "relationships": [], "notes": []
        });
        for (key, value) in body.as_object().unwrap() {
            worker[key] = value.clone();
        }
        let attributes = worker["attributes"].as_object().unwrap().clone();
        let mut all = serde_json::Map::new();
        for attribute in self.dataset()["attributes"].as_array().unwrap() {
            let id = attribute["id"].as_str().unwrap();
            let empty = if attribute["kind"] == "category" {
                json!("")
            } else {
                json!([])
            };
            all.insert(id.to_owned(), attributes.get(id).cloned().unwrap_or(empty));
        }
        worker["attributes"] = Value::Object(all);
        let (status, reply) = self.call("POST", "/api/workers", Some(worker));
        assert_eq!(status, 201, "{reply}");
        reply["worker"]["id"].as_str().unwrap().to_owned()
    }

    fn dataset(&self) -> Value {
        self.call("GET", "/api/dataset", None).1
    }

    fn workers(&self) -> Vec<Value> {
        let mut workers = self.dataset()["workers"].as_array().unwrap().clone();
        workers.sort_by_key(|worker| worker["id"].as_str().unwrap().to_owned());
        workers
    }

    fn find(&self, id: &str) -> Option<Value> {
        self.workers().into_iter().find(|worker| worker["id"] == id)
    }

    fn preview(&self, a: &str, b: &str) -> (u16, Value) {
        self.call(
            "POST",
            "/api/worker-merge/preview",
            Some(json!({ "survivorId": a, "absorbedId": b })),
        )
    }

    fn merge(&self, a: &str, b: &str, decisions: Value) -> (u16, Value) {
        let (status, preview) = self.preview(a, b);
        assert_eq!(status, 200, "{preview}");
        self.merge_with(a, b, &preview["readSet"], decisions)
    }

    fn merge_with(&self, a: &str, b: &str, read_set: &Value, decisions: Value) -> (u16, Value) {
        self.call(
            "POST",
            "/api/worker-merge",
            Some(json!({
                "survivorId": a, "absorbedId": b,
                "readSet": read_set, "decisions": decisions
            })),
        )
    }

    fn undo(&self, token: &Value) -> (u16, Value) {
        self.call(
            "POST",
            "/api/worker-merge/undo",
            Some(json!({ "token": token })),
        )
    }
}

const NONE: fn() -> Value = || json!({ "scalars": {}, "attributes": {} });

fn fixture() -> Fixture {
    let (db, ids) = seeded();
    let worksite = first_worksite(&db);
    let mut fixture = Fixture {
        db,
        ids,
        worksite,
        department: String::new(),
        shifts: String::new(),
        agitations: Vec::new(),
        languages: Vec::new(),
    };
    let mut attributes = fixture.dataset()["attributes"].as_array().unwrap().clone();
    for attribute in &mut attributes {
        match attribute["name"].as_str().unwrap() {
            "Department" => {
                fixture.department = attribute["id"].as_str().unwrap().to_owned();
                attribute["options"] = json!([
                    { "id": "cooks", "value": "Cooks" },
                    { "id": "servers", "value": "Servers" }
                ]);
            }
            "Shifts" => {
                fixture.shifts = attribute["id"].as_str().unwrap().to_owned();
                attribute["options"] = json!([
                    { "id": "day", "value": "Day" },
                    { "id": "night", "value": "Night" }
                ]);
            }
            _ => {}
        }
    }
    let (status, body) = fixture.call("PUT", "/api/attributes", Some(json!(attributes)));
    assert_eq!(status, 200, "{body}");
    for text in ["Pay", "Safety"] {
        let (_, body) = fixture.call("POST", "/api/agitations", Some(json!({ "text": text })));
        fixture
            .agitations
            .push(body["agitation"]["id"].as_str().unwrap().to_owned());
    }
    for name in ["English", "Spanish"] {
        let (_, body) = fixture.call("POST", "/api/languages", Some(json!({ "name": name })));
        fixture
            .languages
            .push(body["language"]["id"].as_str().unwrap().to_owned());
    }
    fixture
}

fn note(id: &str, text: &str) -> Value {
    json!({ "id": id, "text": text, "timestamp": "2026-01-01T00:00:00.000Z" })
}

/// Two overlapping Workers, one third party tied to both, one only to the absorbed.
fn pair(f: &Fixture) -> (String, String, String, String) {
    let c = f.worker(json!({ "name": "Cy" }));
    let d = f.worker(json!({ "name": "Di" }));
    let a = f.worker(json!({
        "name": "Ana", "email": "ana@example.org",
        "attributes": { f.department.clone(): "cooks", f.shifts.clone(): ["day"] },
        "agitations": [f.agitations[0]], "languages": [f.languages[0]],
        "relationships": [c], "notes": [note("n1", "first")]
    }));
    let b = f.worker(json!({
        "name": "Ana", "phone": "(555) 123-4567",
        "attributes": { f.department.clone(): "cooks", f.shifts.clone(): ["night"] },
        "agitations": [f.agitations[1]], "languages": [f.languages[1]],
        "relationships": [c, d, a], "notes": [note("n1", "second"), note("n2", "third")]
    }));
    (a, b, c, d)
}

#[test]
fn merge_unions_children_and_remaps_colliding_note_ids() {
    let f = fixture();
    let (a, b, c, d) = pair(&f);
    let (status, preview) = f.preview(&a, &b);
    assert_eq!(status, 200);
    assert_eq!(preview["scalarConflicts"], json!([]));
    assert_eq!(preview["attributeConflicts"], json!([]));
    assert_eq!(preview["noteCollisions"], 1);
    assert_eq!(preview["noteCount"], 3);
    let mut expected = vec![c.clone(), d.clone()];
    expected.sort();
    assert_eq!(preview["relationshipIds"], json!(expected));

    let (status, done) = f.merge(&a, &b, NONE());
    assert_eq!(status, 200, "{done}");
    assert_eq!(done["remappedNotes"], 1);
    assert!(f.find(&b).is_none());
    let merged = f.find(&a).unwrap();
    assert_eq!(merged["phone"], "(555) 123-4567");
    assert_eq!(merged["email"], "ana@example.org");
    assert_eq!(merged["attributes"][&f.shifts].as_array().unwrap().len(), 2);
    assert_eq!(merged["agitations"].as_array().unwrap().len(), 2);
    assert_eq!(merged["languages"].as_array().unwrap().len(), 2);
    assert_eq!(merged["relationships"].as_array().unwrap().len(), 2);
    let notes = merged["notes"].as_array().unwrap();
    let note_ids: BTreeSet<&str> = notes.iter().map(|n| n["id"].as_str().unwrap()).collect();
    assert_eq!(notes.len(), 3);
    assert_eq!(note_ids.len(), 3);
    assert!(notes
        .iter()
        .all(|n| n["timestamp"] == "2026-01-01T00:00:00.000Z"));
    // The removed Worker is not a self-edge anywhere.
    assert!(!f.find(&c).unwrap()["relationships"]
        .to_string()
        .contains(&b));
}

#[test]
fn every_conflict_needs_a_decision_and_the_choice_is_kept() {
    let f = fixture();
    let a = f.worker(json!({
        "name": "Ana", "assessment": "Leader",
        "attributes": { f.department.clone(): "cooks" }
    }));
    let b = f.worker(json!({
        "name": "Anna", "assessment": "Unassessed",
        "attributes": { f.department.clone(): "servers" }
    }));
    let (_, preview) = f.preview(&a, &b);
    assert_eq!(preview["scalarConflicts"].as_array().unwrap().len(), 1);
    assert_eq!(preview["attributeConflicts"].as_array().unwrap().len(), 1);

    let (status, body) = f.merge_with(&a, &b, &preview["readSet"], NONE());
    assert_eq!(
        (status, body["code"].as_str()),
        (400, Some("merge_decisions_required"))
    );
    let partial = json!({ "scalars": { "name": "absorbed" }, "attributes": {} });
    assert_eq!(f.merge_with(&a, &b, &preview["readSet"], partial).0, 400);
    let extra = json!({
        "scalars": { "name": "absorbed", "email": "absorbed" },
        "attributes": { f.department.clone(): "survivor" }
    });
    assert_eq!(f.merge_with(&a, &b, &preview["readSet"], extra).0, 400);
    assert!(f.find(&b).is_some());

    let decisions = json!({
        "scalars": { "name": "absorbed" },
        "attributes": { f.department.clone(): "absorbed" }
    });
    let (status, body) = f.merge_with(&a, &b, &preview["readSet"], decisions);
    assert_eq!(status, 200, "{body}");
    let merged = f.find(&a).unwrap();
    assert_eq!(merged["name"], "Anna");
    assert_eq!(merged["attributes"][&f.department], "servers");
    assert_eq!(merged["assessment"], "Leader");
}

#[test]
fn an_unresolved_draft_blocks_the_merge() {
    let f = fixture();
    let (a, b, ..) = pair(&f);
    let worker = f.find(&b).unwrap();
    let update = json!({
        "name": worker["name"], "email": "", "phone": "", "assessment": "Unassessed",
        "attributes": worker["attributes"], "agitations": [], "languages": [],
        "relationships": [], "notes": []
    });
    let (status, _) = f.call(
        "PUT",
        &format!("/api/worker-drafts/{b}"),
        Some(json!({ "update": update, "pendingNote": { "text": "x" }, "base": null })),
    );
    assert_eq!(status, 200);
    let (_, preview) = f.preview(&a, &b);
    assert_eq!(preview["blockedDrafts"], json!([b]));
    let (status, body) = f.merge_with(&a, &b, &preview["readSet"], NONE());
    assert_eq!(
        (status, body["code"].as_str()),
        (409, Some("merge_drafts_unresolved"))
    );
    assert!(f.find(&b).is_some());
}

#[test]
fn commit_refuses_when_the_read_set_changed_after_the_preview() {
    let f = fixture();
    let (a, b, c, _) = pair(&f);
    for change in 0..4 {
        let (_, preview) = f.preview(&a, &b);
        match change {
            0 => assert_eq!(
                f.call(
                    "PATCH",
                    &format!("/api/workers/{a}"),
                    Some(json!({"field":"email","value":"new@example.org"}))
                )
                .0,
                200
            ),
            1 => assert_eq!(
                f.call(
                    "PATCH",
                    &format!("/api/workers/{c}"),
                    Some(json!({"field":"name","value":"Cyrus"}))
                )
                .0,
                200
            ),
            2 => {
                f.call("POST", "/api/agitations", Some(json!({ "text": "New" })));
                f.call("PATCH", &format!("/api/workers/{b}"), Some(json!({"field":"agitations","action":"unassign","value":{"id": f.agitations[1]}})));
            }
            _ => {
                f.call(
                    "PATCH",
                    &format!("/api/workers/{a}"),
                    Some(json!({"field":"relationships","action":"add","value":{"id": b}})),
                );
            }
        }
        let (status, body) = f.merge_with(&a, &b, &preview["readSet"], NONE());
        // A third party's own fields are outside the read-set; the rest are inside.
        if change == 1 {
            assert_eq!(status, 200, "{body}");
            return;
        }
        assert_eq!(
            (status, body["code"].as_str()),
            (409, Some("merge_stale")),
            "{change}"
        );
        assert!(f.find(&b).is_some());
    }
}

#[test]
fn a_failure_inside_the_commit_rolls_everything_back() {
    let f = fixture();
    let (a, b, ..) = pair(&f);
    let before = f.workers();
    f.db.conn()
        .execute_batch(
            "CREATE TRIGGER boom BEFORE DELETE ON workers \
                 BEGIN SELECT RAISE(ABORT, 'boom'); END;",
        )
        .unwrap();
    let (status, _) = f.merge(&a, &b, NONE());
    assert_eq!(status, 500);
    assert_eq!(f.workers(), before);
    assert!(f.db.merge_snapshot().is_none());
}

#[test]
fn workers_of_another_worksite_or_the_same_worker_are_not_found() {
    let f = fixture();
    let (a, b, ..) = pair(&f);
    assert_eq!(f.preview(&a, &a).0, 404);
    assert_eq!(f.preview(&a, "nobody").0, 404);
    let (_, second) = f.call("POST", "/api/worksite", None);
    let other = second["worksite"]["id"].as_str().unwrap().to_owned();
    let request = request_for(
        "POST",
        "/api/worker-merge/preview",
        &other,
        Some(json!({ "survivorId": a, "absorbedId": b })),
    );
    assert_eq!(dispatch(&f.db, &request, &f.ids).status, 404);
}

#[test]
fn undo_restores_the_exact_pre_image_and_survives_unrelated_edits() {
    let f = fixture();
    let (a, b, c, _) = pair(&f);
    let before = f.workers();
    let (_, done) = f.merge(&a, &b, NONE());
    let token = done["undoToken"].clone();
    // An unrelated Worker's own edit does not invalidate the token.
    f.call(
        "PATCH",
        &format!("/api/workers/{c}"),
        Some(json!({"field":"name","value":"Cyrus"})),
    );
    let (status, body) = f.undo(&token);
    assert_eq!(status, 200, "{body}");
    let mut expected = before;
    for worker in &mut expected {
        if worker["id"] == c.as_str() {
            worker["name"] = json!("Cyrus");
        }
    }
    assert_eq!(f.workers(), expected);
    // The token is spent.
    assert_eq!(f.undo(&token).0, 409);
}

#[test]
fn an_edit_to_an_affected_row_expires_the_token_and_leaves_the_data() {
    let f = fixture();
    for edit in 0..3 {
        let (a, b, c, _) = pair(&f);
        let (_, done) = f.merge(&a, &b, NONE());
        match edit {
            0 => assert_eq!(
                f.call(
                    "PATCH",
                    &format!("/api/workers/{a}"),
                    Some(json!({"field":"name","value":"Edited"}))
                )
                .0,
                200
            ),
            1 => assert_eq!(
                f.call(
                    "PATCH",
                    &format!("/api/workers/{a}"),
                    Some(json!({"field":"relationships","action":"remove","value":{"id": c}}))
                )
                .0,
                200
            ),
            _ => assert_eq!(f.call("DELETE", &format!("/api/workers/{c}"), None).0, 200),
        }
        let after = f.workers();
        let (status, body) = f.undo(&done["undoToken"]);
        assert_eq!(
            (status, body["code"].as_str()),
            (409, Some("merge_undo_expired")),
            "{edit}"
        );
        assert_eq!(f.workers(), after);
        assert!(f.db.merge_snapshot().is_none());
    }
}

#[test]
fn only_the_latest_merge_can_be_undone() {
    let f = fixture();
    let (a, b, ..) = pair(&f);
    let (_, first) = f.merge(&a, &b, NONE());
    let x = f.worker(json!({ "name": "Xi" }));
    let y = f.worker(json!({ "name": "Xi" }));
    let (_, second) = f.merge(&x, &y, NONE());
    assert_eq!(f.undo(&first["undoToken"]).0, 409);
    // A wrong token does not end the remembered merge.
    assert_eq!(f.undo(&second["undoToken"]).0, 200);
}

#[test]
fn dismissal_switch_and_worksite_delete_end_the_token() {
    let f = fixture();
    let (a, b, ..) = pair(&f);
    let (_, done) = f.merge(&a, &b, NONE());
    let token = done["undoToken"].clone();
    assert_eq!(
        f.call(
            "POST",
            "/api/worker-merge/dismiss",
            Some(json!({ "token": token }))
        )
        .0,
        200
    );
    assert_eq!(f.undo(&token).0, 409);

    let (a, b) = (
        f.worker(json!({ "name": "P" })),
        f.worker(json!({ "name": "P" })),
    );
    let (_, second) = f.call("POST", "/api/worksite", None);
    let other = second["worksite"]["id"].as_str().unwrap().to_owned();
    let (_, done) = f.merge(&a, &b, NONE());
    // Naming the same Worksite keeps it; switching away ends it, even if switched back.
    f.call(
        "PUT",
        "/api/worksite/active",
        Some(json!({ "id": f.worksite })),
    );
    assert!(f.db.merge_snapshot().is_some());
    f.call("PUT", "/api/worksite/active", Some(json!({ "id": other })));
    assert_eq!(f.undo(&done["undoToken"]).0, 409);

    let (a, b) = (
        f.worker(json!({ "name": "R" })),
        f.worker(json!({ "name": "R" })),
    );
    let (_, done) = f.merge(&a, &b, NONE());
    let request = request_for("DELETE", "/api/worksite", &other, None);
    assert_eq!(dispatch(&f.db, &request, &f.ids).status, 200);
    assert_eq!(f.undo(&done["undoToken"]).0, 409);
}

#[test]
fn erase_and_restore_end_the_token() {
    for (path, body) in [
        ("/api/erase", json!({ "confirm": "erase" })),
        ("/api/restore", json!({ "path": "/nowhere" })),
    ] {
        let f = fixture();
        let (a, b, ..) = pair(&f);
        f.merge(&a, &b, NONE());
        assert!(f.db.merge_snapshot().is_some());
        // The in-memory database refuses both, but the token is gone before it answers.
        f.call("POST", path, Some(body));
        assert!(f.db.merge_snapshot().is_none(), "{path}");
    }
}
