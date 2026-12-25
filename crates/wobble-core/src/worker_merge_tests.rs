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
    /// A response's edit number, where it has one, is answered as `edit` in its body.
    fn call(&self, action: &str, id: &str, body: Option<Value>) -> (u16, Value) {
        let request = request_for(action, id, &self.worksite, body);
        let response = dispatch(&self.db, &request, &self.ids);
        let mut body = response.body;
        if let Some(edit) = response.edit {
            body["edit"] = json!(edit);
        }
        (response.status, body)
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
        let (status, reply) = self.call("createWorker", "", Some(worker));
        assert_eq!(status, 201, "{reply}");
        reply["worker"]["id"].as_str().unwrap().to_owned()
    }

    fn dataset(&self) -> Value {
        self.call("loadDataset", "", None).1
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
            "previewMerge",
            "",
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
            "mergeWorkers",
            "",
            Some(json!({
                "survivorId": a, "absorbedId": b,
                "readSet": read_set, "decisions": decisions
            })),
        )
    }

    fn undo(&self, edit: &Value) -> (u16, Value) {
        self.call("undo", "", Some(json!({ "edit": edit })))
    }
}

fn restored() -> (u16, Value) {
    (200, json!({ "restored": 1, "kept": 0 }))
}

fn kept() -> (u16, Value) {
    (200, json!({ "restored": 0, "kept": 1 }))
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
    let (status, body) = fixture.call("saveAttributes", "", Some(json!(attributes)));
    assert_eq!(status, 200, "{body}");
    for text in ["Pay", "Safety"] {
        let (_, body) = fixture.call("addAgitation", "", Some(json!({ "text": text })));
        fixture
            .agitations
            .push(body["agitation"]["id"].as_str().unwrap().to_owned());
    }
    for name in ["English", "Spanish"] {
        let (_, body) = fixture.call("addLanguage", "", Some(json!({ "name": name })));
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
        "saveDraft",
        &b,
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
    assert_eq!(body["workerIds"], json!([b]));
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
                    "editWorker",
                    &a,
                    Some(json!({"field":"email","value":"new@example.org"}))
                )
                .0,
                200
            ),
            1 => assert_eq!(
                f.call(
                    "editWorker",
                    &c,
                    Some(json!({"field":"name","value":"Cyrus"}))
                )
                .0,
                200
            ),
            2 => {
                f.call("addAgitation", "", Some(json!({ "text": "New" })));
                f.call("editWorker", &b, Some(json!({"field":"agitations","action":"unassign","value":{"id": f.agitations[1]}})));
            }
            _ => {
                f.call(
                    "editWorker",
                    &a,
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
}

#[test]
fn workers_of_another_worksite_or_the_same_worker_are_not_found() {
    let f = fixture();
    let (a, b, ..) = pair(&f);
    assert_eq!(f.preview(&a, &a).0, 404);
    assert_eq!(f.preview(&a, "nobody").0, 404);
    let (_, second) = f.call("createWorksite", "", None);
    let other = second["worksite"]["id"].as_str().unwrap().to_owned();
    let request = |action, body| request_for(action, "", &other, Some(body));
    let preview = json!({ "survivorId": a, "absorbedId": b });
    let there = request("previewMerge", preview.clone());
    assert_eq!(dispatch(&f.db, &there, &f.ids).status, 404);

    // Once that Worksite is gone neither call falls back to the first one, where the pair is.
    let read_set = f.preview(&a, &b).1["readSet"].clone();
    let delete = request_for("deleteWorksite", "", &other, None);
    assert_eq!(dispatch(&f.db, &delete, &f.ids).status, 200);
    let merge = json!({
        "survivorId": a, "absorbedId": b, "readSet": read_set, "decisions": NONE()
    });
    for gone in [there, request("mergeWorkers", merge)] {
        let refused = dispatch(&f.db, &gone, &f.ids);
        assert_eq!(
            refused.body["code"], "no_active_worksite",
            "{}",
            gone.action
        );
    }
    assert!(f.find(&b).is_some());
}

#[test]
fn undo_restores_the_exact_pre_image_and_survives_unrelated_edits() {
    let f = fixture();
    let (a, b, c, _) = pair(&f);
    let before = f.workers();
    let (_, done) = f.merge(&a, &b, NONE());
    // An unrelated Worker's own edit does not stop the Undo.
    f.call(
        "editWorker",
        &c,
        Some(json!({"field":"name","value":"Cyrus"})),
    );
    assert_eq!(f.undo(&done["edit"]), restored());
    let mut expected = before;
    for worker in &mut expected {
        if worker["id"] == c.as_str() {
            worker["name"] = json!("Cyrus");
        }
    }
    assert_eq!(f.workers(), expected);
    // The number is spent.
    assert_eq!(f.undo(&done["edit"]).0, 409);
}

/// Any change to the kept Worker counts, also to a value the merge did not touch.
#[test]
fn a_change_to_the_kept_worker_stops_undo_and_leaves_the_data() {
    let f = fixture();
    for change in [
        "a name",
        "an email",
        "a note",
        "an answer",
        "an agitation",
        "a language",
        "a relationship",
        "a deleted neighbour",
        "a draft",
    ] {
        let (a, b, c, _) = pair(&f);
        let (_, done) = f.merge(&a, &b, NONE());
        let patch = |body: Value| f.call("editWorker", &a, Some(body));
        let (status, body) = match change {
            "a name" => patch(json!({"field":"name","value":"Edited"})),
            "an email" => patch(json!({"field":"email","value":"edited@example.org"})),
            "a note" => patch(json!({"field":"notes","action":"add","value":{"text":"Later"}})),
            "an answer" => patch(json!({"attributeId": f.department, "value": "servers"})),
            "an agitation" => patch(
                json!({"field":"agitations","action":"unassign","value":{"id": f.agitations[1]}}),
            ),
            "a language" => patch(json!({"field":"languages","value":[f.languages[0]]})),
            "a relationship" => {
                patch(json!({"field":"relationships","action":"remove","value":{"id": c}}))
            }
            "a deleted neighbour" => f.call("deleteWorker", &c, None),
            _ => {
                let update = json!({
                    "name": "Ana", "email": "", "phone": "", "assessment": "Unassessed",
                    "attributes": f.find(&a).unwrap()["attributes"], "agitations": [],
                    "languages": [], "relationships": [], "notes": []
                });
                f.call(
                    "saveDraft",
                    &a,
                    Some(json!({ "update": update, "pendingNote": { "text": "x" }, "base": null })),
                )
            }
        };
        assert_eq!(status, 200, "{change}: {body}");
        let after = f.workers();
        assert_eq!(f.undo(&done["edit"]), kept(), "{change}");
        assert_eq!(f.workers(), after, "{change}");
    }
}

#[test]
fn an_earlier_merge_can_still_be_undone() {
    let f = fixture();
    let (a, b, ..) = pair(&f);
    let (_, first) = f.merge(&a, &b, NONE());
    let x = f.worker(json!({ "name": "Xi" }));
    let y = f.worker(json!({ "name": "Xi" }));
    let (_, second) = f.merge(&x, &y, NONE());
    assert_eq!(f.undo(&first["edit"]), restored());
    assert_eq!(f.undo(&second["edit"]), restored());
    assert!(f.find(&b).is_some() && f.find(&y).is_some());
}

/// The older Worker had only a name, so the new one is stored just as they were added, and with
/// Sync off only the remembered merge says that someone went into them.
#[test]
fn a_new_worker_who_took_someone_over_cannot_be_undone_until_the_merge_is() {
    let f = fixture();
    let add = |f: &Fixture| {
        let attributes: serde_json::Map<String, Value> = f.dataset()["attributes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|attribute| {
                let empty = if attribute["kind"] == "category" {
                    json!("")
                } else {
                    json!([])
                };
                (attribute["id"].as_str().unwrap().to_owned(), empty)
            })
            .collect();
        let body = json!({
            "name": "Ada", "email": "", "phone": "", "assessment": "Unassessed",
            "attributes": attributes, "agitations": [], "languages": [],
            "relationships": [], "notes": []
        });
        let (status, reply) = f.call("createWorker", "", Some(body));
        assert_eq!(status, 201, "{reply}");
        let id = reply["worker"]["id"].as_str().unwrap().to_owned();
        (id, reply["edit"].clone())
    };

    let older = f.worker(json!({ "name": "Ada" }));
    let (newer, added) = add(&f);
    let stored = f.find(&newer);
    f.merge(&newer, &older, NONE());
    assert_eq!(f.find(&newer), stored, "the merge changed the kept Worker");
    assert_eq!(f.undo(&added), kept());
    assert!(f.find(&newer).is_some());

    let older = f.worker(json!({ "name": "Ada" }));
    let (newer, added) = add(&f);
    let (_, merged) = f.merge(&newer, &older, NONE());
    assert_eq!(f.undo(&merged["edit"]), restored());
    assert_eq!(f.undo(&added), restored());
    assert!(f.find(&newer).is_none() && f.find(&older).is_some());
}

#[test]
fn switching_worksites_keeps_the_undo_and_deleting_a_worksite_ends_it() {
    let f = fixture();
    let (a, b, ..) = pair(&f);
    let (_, done) = f.merge(&a, &b, NONE());
    let (_, second) = f.call("createWorksite", "", None);
    let other = second["worksite"]["id"].as_str().unwrap().to_owned();
    f.call("chooseWorksite", "", Some(json!({ "id": other })));
    assert_eq!(f.undo(&done["edit"]), restored());

    let (_, done) = f.merge(&a, &b, NONE());
    let request = request_for("deleteWorksite", "", &other, None);
    assert_eq!(dispatch(&f.db, &request, &f.ids).status, 200);
    assert_eq!(f.undo(&done["edit"]).1["code"], "undo_expired");
}

#[test]
fn erase_ends_the_undo() {
    let f = fixture();
    let (a, b, ..) = pair(&f);
    let (_, done) = f.merge(&a, &b, NONE());
    // The in-memory database refuses erase, but the number is gone before it answers.
    crate::actions::call(
        &f.db,
        crate::actions::Call {
            action: "erase".to_owned(),
            input: json!({ "confirm": "erase" }),
            worksite: None,
            locale: None,
        },
        &f.ids,
    );
    assert_eq!(f.undo(&done["edit"]).1["code"], "undo_expired");
}

#[test]
fn undo_of_a_merge_with_sync_does_not_rewrite_unrelated_workers() {
    use crate::sync::capture::enable_worksite_sync_on_db;
    use crate::sync::SyncMode;

    let f = fixture();
    let a = f.worker(json!({ "name": "Ana Example", "email": "ana@example.test" }));
    let b = f.worker(json!({ "name": "Ana Example", "phone": "(555) 123-4567" }));
    // Known to the one who comes back, so read but not written.
    let unrelated = f.worker(json!({ "name": "Una Example", "relationships": [b] }));

    enable_worksite_sync_on_db(&f.db, &f.worksite, SyncMode::AlwaysAvailableDropbox, None).unwrap();

    let (status, done) = f.merge(&a, &b, NONE());
    assert_eq!(status, 200, "{done}");

    f.db.conn()
        .execute_batch(
            "CREATE TEMP TABLE test_worker_writes (id TEXT NOT NULL);
             CREATE TEMP TRIGGER test_worker_insert AFTER INSERT ON main.workers
             BEGIN INSERT INTO test_worker_writes (id) VALUES (NEW.id); END;
             CREATE TEMP TRIGGER test_worker_update AFTER UPDATE ON main.workers
             BEGIN INSERT INTO test_worker_writes (id) VALUES (NEW.id); END;
             CREATE TEMP TRIGGER test_worker_delete AFTER DELETE ON main.workers
             BEGIN INSERT INTO test_worker_writes (id) VALUES (OLD.id); END;",
        )
        .unwrap();

    assert_eq!(f.undo(&done["edit"]), restored());

    let written: BTreeSet<String> =
        f.db.conn()
            .prepare("SELECT id FROM temp.test_worker_writes")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<BTreeSet<_>>>()
            .unwrap();

    assert_eq!(
        written,
        BTreeSet::from([a, b]),
        "Undo of a merge with Sync on rewrote unrelated Worker {unrelated}"
    );
}
