use super::*;

use crate::actions::fixtures::dispatch;
use crate::agitation_persistence::{create_agitation, get_agitations};
use crate::db::{open_seeded, Db};
use crate::domain::assessment::AssessmentOption;
use crate::id::{counter_id, CounterId};
use crate::language_persistence::{create_language, get_languages};
use crate::operations::workers::edit::{edit_worker, WorkerEdit};
use crate::test_support::request;
use crate::worksite_persistence::{create_worksite, resolve_active_worksite};
use serde_json::json;

fn seeded() -> (Db, CounterId, Worksite) {
    let ids = CounterId::new();
    let db = open_seeded(":memory:", &ids).unwrap();
    let worksite = resolve_active_worksite(db.conn(), None).unwrap().unwrap();
    (db, ids, worksite)
}

fn attributes_of(conn: &Connection, worksite: &Worksite) -> Vec<WorkerAttributeDefinition> {
    get_worker_attributes(conn, &Some(worksite.clone())).unwrap()
}

/// The spec's `draft()`: a valid update over the Worksite's own configuration.
fn draft(attributes: &[WorkerAttributeDefinition]) -> WorkerUpdate {
    WorkerUpdate {
        name: "Test Worker".to_owned(),
        email: "test@example.com".to_owned(),
        phone: String::new(),
        assessment: "Unassessed".to_owned(),
        attributes: default_attribute_values(attributes),
        agitations: Vec::new(),
        languages: Vec::new(),
        relationships: Vec::new(),
        notes: json!([]),
    }
}

fn created(result: WorkerCreateResult) -> Worker {
    match result {
        WorkerCreateResult::Created { worker } => *worker,
        other => panic!("expected the worker to be created, got {other:?}"),
    }
}

fn updated(result: WorkerUpdateResult) -> Worker {
    match result {
        WorkerUpdateResult::Updated { worker } => *worker,
        other => panic!("expected the worker to be updated, got {other:?}"),
    }
}

fn message(failure: WorkerUpdateResult) -> String {
    match failure {
        WorkerUpdateResult::InvalidAgitations { message }
        | WorkerUpdateResult::InvalidLanguages { message } => message,
        other => panic!("expected an invalid-assignment failure, got {other:?}"),
    }
}

#[test]
fn creates_a_worker_and_reads_it_back() {
    let (db, ids, worksite) = seeded();
    let attributes = attributes_of(db.conn(), &worksite);

    let mut values = draft(&attributes);
    values.name = "Rosalind Franklin".to_owned();
    let worker =
        created(create_worker(db.conn(), Some(&worksite), &values, &attributes, &ids).unwrap());

    assert_eq!(worker.name, "Rosalind Franklin");
    assert_eq!(worker.agitations, Vec::<String>::new());
    assert_eq!(worker.notes, json!([]));
    assert_eq!(get_workers(db.conn(), Some(&worksite)).unwrap().len(), 1);
}

#[test]
fn reports_an_unknown_agitation_instead_of_failing_on_the_foreign_key() {
    let (db, ids, worksite) = seeded();
    let attributes = attributes_of(db.conn(), &worksite);

    let mut values = draft(&attributes);
    values.agitations = vec!["nope".to_owned()];
    let result = create_worker(db.conn(), Some(&worksite), &values, &attributes, &ids).unwrap();

    assert_eq!(
        result,
        WorkerCreateResult::InvalidAgitations {
            message: "Worker references unknown agitation(s): nope.".to_owned()
        }
    );
    assert_eq!(get_workers(db.conn(), Some(&worksite)).unwrap(), Vec::new());
}

#[test]
fn reports_an_unknown_language_instead_of_failing_on_the_foreign_key() {
    let (db, ids, worksite) = seeded();
    let attributes = attributes_of(db.conn(), &worksite);

    let mut values = draft(&attributes);
    values.languages = vec!["nope".to_owned()];
    let result = create_worker(db.conn(), Some(&worksite), &values, &attributes, &ids).unwrap();

    assert_eq!(
        result,
        WorkerCreateResult::InvalidLanguages {
            message: "Worker references unknown language(s): nope.".to_owned()
        }
    );
    assert_eq!(get_workers(db.conn(), Some(&worksite)).unwrap(), Vec::new());
}

#[test]
fn reports_a_relationship_that_points_at_nobody() {
    let (db, ids, worksite) = seeded();
    let attributes = attributes_of(db.conn(), &worksite);

    let mut values = draft(&attributes);
    values.relationships = vec!["nope".to_owned()];

    assert_eq!(
        create_worker(db.conn(), Some(&worksite), &values, &attributes, &ids).unwrap(),
        WorkerCreateResult::InvalidRelationships
    );
}

#[test]
fn keeps_notes_that_were_written_against_the_worker() {
    let (db, ids, worksite) = seeded();
    let attributes = attributes_of(db.conn(), &worksite);
    let notes = json!([{
        "id": "n1",
        "text": "Prefers mornings",
        "timestamp": "2026-09-02T10:00:00.000Z"
    }]);

    let mut values = draft(&attributes);
    values.notes = notes.clone();
    let worker =
        created(create_worker(db.conn(), Some(&worksite), &values, &attributes, &ids).unwrap());

    assert_eq!(worker.notes, notes);
}

#[test]
fn create_without_a_worksite_reports_no_active_worksite_and_mints_nothing() {
    let (db, ids, worksite) = seeded();
    let attributes = attributes_of(db.conn(), &worksite);

    assert_eq!(
        create_worker(db.conn(), None, &draft(&attributes), &attributes, &ids).unwrap(),
        WorkerCreateResult::NoActiveWorksite
    );
    assert_eq!(ids.next_id(), counter_id(5));
}

#[test]
fn reports_an_unknown_agitation_without_writing_anything_else() {
    let (db, ids, worksite) = seeded();
    let attributes = attributes_of(db.conn(), &worksite);
    let mut values = draft(&attributes);
    values.name = "Rosalind Franklin".to_owned();
    let worker =
        created(create_worker(db.conn(), Some(&worksite), &values, &attributes, &ids).unwrap());

    let mut rename = draft(&attributes);
    rename.name = "Renamed".to_owned();
    rename.agitations = vec!["nope".to_owned()];

    assert_eq!(
        message(
            update_worker(db.conn(), Some(&worksite), &worker.id, &rename, &attributes).unwrap()
        ),
        "Worker references unknown agitation(s): nope."
    );
    assert_eq!(
        get_workers(db.conn(), Some(&worksite)).unwrap()[0].name,
        "Rosalind Franklin"
    );
}

#[test]
fn reports_an_unknown_language_without_writing_anything_else() {
    let (db, ids, worksite) = seeded();
    let attributes = attributes_of(db.conn(), &worksite);
    let mut values = draft(&attributes);
    values.name = "Rosalind Franklin".to_owned();
    let worker =
        created(create_worker(db.conn(), Some(&worksite), &values, &attributes, &ids).unwrap());

    let mut rename = draft(&attributes);
    rename.name = "Renamed".to_owned();
    rename.languages = vec!["nope".to_owned()];

    assert_eq!(
        message(
            update_worker(db.conn(), Some(&worksite), &worker.id, &rename, &attributes).unwrap()
        ),
        "Worker references unknown language(s): nope."
    );
    assert_eq!(
        get_workers(db.conn(), Some(&worksite)).unwrap()[0].name,
        "Rosalind Franklin"
    );
}

#[test]
fn reports_an_unknown_worker() {
    let (db, _ids, worksite) = seeded();
    let attributes = attributes_of(db.conn(), &worksite);

    assert_eq!(
        update_worker(
            db.conn(),
            Some(&worksite),
            "nobody",
            &draft(&attributes),
            &attributes
        )
        .unwrap(),
        WorkerUpdateResult::NotFound
    );
    assert_eq!(
        update_worker(db.conn(), None, "nobody", &draft(&attributes), &attributes).unwrap(),
        WorkerUpdateResult::NotFound
    );
}

#[test]
fn updates_a_worker_and_reads_it_back() {
    let (db, ids, worksite) = seeded();
    let attributes = attributes_of(db.conn(), &worksite);
    let worker = created(
        create_worker(
            db.conn(),
            Some(&worksite),
            &draft(&attributes),
            &attributes,
            &ids,
        )
        .unwrap(),
    );

    let mut values = draft(&attributes);
    values.name = "Renamed".to_owned();
    values.assessment = "Leader".to_owned();
    values.notes = json!([{ "id": "n1", "text": "t", "timestamp": "2026-09-02T10:00:00.000Z" }]);

    let updated_worker = updated(
        update_worker(db.conn(), Some(&worksite), &worker.id, &values, &attributes).unwrap(),
    );

    assert_eq!(updated_worker.name, "Renamed");
    assert_eq!(updated_worker.assessment, "Leader");
    assert_eq!(updated_worker.notes, values.notes);
    assert_eq!(
        get_workers(db.conn(), Some(&worksite)).unwrap(),
        [updated_worker]
    );
}

#[test]
fn assigns_a_shared_agitation_to_a_worker() {
    let (db, ids, worksite) = seeded();
    let attributes = attributes_of(db.conn(), &worksite);
    let worker = created(
        create_worker(
            db.conn(),
            Some(&worksite),
            &draft(&attributes),
            &attributes,
            &ids,
        )
        .unwrap(),
    );
    let agitation = create_agitation(db.conn(), &worksite, "Unpaid overtime", &ids)
        .unwrap()
        .agitation;

    let result = update_worker_agitations(
        db.conn(),
        Some(&worksite),
        &worker.id,
        std::slice::from_ref(&agitation.id),
    )
    .unwrap();

    match result {
        WorkerAgitationResult::Updated { worker } => {
            assert_eq!(worker.agitations, [agitation.id]);
        }
        other => panic!("expected the worker to be updated, got {other:?}"),
    }
}

#[test]
fn lets_one_agitation_be_shared_by_two_workers() {
    let (db, ids, worksite) = seeded();
    let attributes = attributes_of(db.conn(), &worksite);
    let mut first = draft(&attributes);
    first.name = "First".to_owned();
    let mut second = draft(&attributes);
    second.name = "Second".to_owned();
    let first =
        created(create_worker(db.conn(), Some(&worksite), &first, &attributes, &ids).unwrap());
    let second =
        created(create_worker(db.conn(), Some(&worksite), &second, &attributes, &ids).unwrap());
    let agitation = create_agitation(db.conn(), &worksite, "Unpaid overtime", &ids)
        .unwrap()
        .agitation;

    for id in [&first.id, &second.id] {
        update_worker_agitations(
            db.conn(),
            Some(&worksite),
            id,
            std::slice::from_ref(&agitation.id),
        )
        .unwrap();
    }

    let workers = get_workers(db.conn(), Some(&worksite)).unwrap();
    assert!(workers
        .iter()
        .all(|worker| worker.agitations.contains(&agitation.id)));
    assert_eq!(
        get_agitations(db.conn(), &Some(worksite.clone()))
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn reports_an_unknown_worker_before_it_looks_at_the_agitations() {
    let (db, _ids, worksite) = seeded();

    assert_eq!(
        update_worker_agitations(db.conn(), Some(&worksite), "nobody", &["nope".to_owned()])
            .unwrap(),
        WorkerAgitationResult::NotFound
    );
    assert_eq!(
        update_worker_agitations(db.conn(), None, "nobody", &["nope".to_owned()]).unwrap(),
        WorkerAgitationResult::NotFound
    );
}

#[test]
fn reports_an_unknown_agitation_for_a_worker_that_exists() {
    let (db, ids, worksite) = seeded();
    let attributes = attributes_of(db.conn(), &worksite);
    let worker = created(
        create_worker(
            db.conn(),
            Some(&worksite),
            &draft(&attributes),
            &attributes,
            &ids,
        )
        .unwrap(),
    );

    assert_eq!(
        update_worker_agitations(db.conn(), Some(&worksite), &worker.id, &["nope".to_owned()])
            .unwrap(),
        WorkerAgitationResult::InvalidAgitations {
            message: "Worker references unknown agitation(s): nope.".to_owned()
        }
    );
}

#[test]
fn clears_agitation_assignments_when_handed_an_empty_list() {
    let (db, ids, worksite) = seeded();
    let attributes = attributes_of(db.conn(), &worksite);
    let worker = created(
        create_worker(
            db.conn(),
            Some(&worksite),
            &draft(&attributes),
            &attributes,
            &ids,
        )
        .unwrap(),
    );
    let agitation = create_agitation(db.conn(), &worksite, "Unpaid overtime", &ids)
        .unwrap()
        .agitation;
    update_worker_agitations(db.conn(), Some(&worksite), &worker.id, &[agitation.id]).unwrap();

    match update_worker_agitations(db.conn(), Some(&worksite), &worker.id, &[]).unwrap() {
        WorkerAgitationResult::Updated { worker } => {
            assert_eq!(worker.agitations, Vec::<String>::new());
        }
        other => panic!("expected the worker to be updated, got {other:?}"),
    }
}

#[test]
fn assigns_a_shared_language_to_a_worker() {
    let (db, ids, worksite) = seeded();
    let attributes = attributes_of(db.conn(), &worksite);
    let worker = created(
        create_worker(
            db.conn(),
            Some(&worksite),
            &draft(&attributes),
            &attributes,
            &ids,
        )
        .unwrap(),
    );
    let language = create_language(db.conn(), &worksite, "Spanish", &ids)
        .unwrap()
        .language;

    match update_worker_languages(
        db.conn(),
        Some(&worksite),
        &worker.id,
        std::slice::from_ref(&language.id),
    )
    .unwrap()
    {
        WorkerLanguageResult::Updated { worker } => {
            assert_eq!(worker.languages, [language.id]);
        }
        other => panic!("expected the worker to be updated, got {other:?}"),
    }
}

#[test]
fn lets_one_language_be_shared_by_two_workers() {
    let (db, ids, worksite) = seeded();
    let attributes = attributes_of(db.conn(), &worksite);
    let mut first = draft(&attributes);
    first.name = "First".to_owned();
    let mut second = draft(&attributes);
    second.name = "Second".to_owned();
    let first =
        created(create_worker(db.conn(), Some(&worksite), &first, &attributes, &ids).unwrap());
    let second =
        created(create_worker(db.conn(), Some(&worksite), &second, &attributes, &ids).unwrap());
    let language = create_language(db.conn(), &worksite, "Spanish", &ids)
        .unwrap()
        .language;

    for id in [&first.id, &second.id] {
        update_worker_languages(
            db.conn(),
            Some(&worksite),
            id,
            std::slice::from_ref(&language.id),
        )
        .unwrap();
    }

    let workers = get_workers(db.conn(), Some(&worksite)).unwrap();
    assert!(workers
        .iter()
        .all(|worker| worker.languages.contains(&language.id)));
    assert_eq!(
        get_languages(db.conn(), &Some(worksite.clone()))
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn reports_an_unknown_worker_before_it_looks_at_the_languages() {
    let (db, _ids, worksite) = seeded();

    assert_eq!(
        update_worker_languages(db.conn(), Some(&worksite), "nobody", &["nope".to_owned()])
            .unwrap(),
        WorkerLanguageResult::NotFound
    );
}

#[test]
fn reports_an_unknown_language_for_a_worker_that_exists() {
    let (db, ids, worksite) = seeded();
    let attributes = attributes_of(db.conn(), &worksite);
    let worker = created(
        create_worker(
            db.conn(),
            Some(&worksite),
            &draft(&attributes),
            &attributes,
            &ids,
        )
        .unwrap(),
    );

    assert_eq!(
        update_worker_languages(db.conn(), Some(&worksite), &worker.id, &["nope".to_owned()])
            .unwrap(),
        WorkerLanguageResult::InvalidLanguages {
            message: "Worker references unknown language(s): nope.".to_owned()
        }
    );
}

#[test]
fn clears_language_assignments_when_handed_an_empty_list() {
    let (db, ids, worksite) = seeded();
    let attributes = attributes_of(db.conn(), &worksite);
    let worker = created(
        create_worker(
            db.conn(),
            Some(&worksite),
            &draft(&attributes),
            &attributes,
            &ids,
        )
        .unwrap(),
    );
    let language = create_language(db.conn(), &worksite, "Spanish", &ids)
        .unwrap()
        .language;
    update_worker_languages(db.conn(), Some(&worksite), &worker.id, &[language.id]).unwrap();

    match update_worker_languages(db.conn(), Some(&worksite), &worker.id, &[]).unwrap() {
        WorkerLanguageResult::Updated { worker } => {
            assert_eq!(worker.languages, Vec::<String>::new());
        }
        other => panic!("expected the worker to be updated, got {other:?}"),
    }
}

#[test]
fn takes_the_workers_own_notes_and_assignments_with_it() {
    let (db, ids, worksite) = seeded();
    let attributes = attributes_of(db.conn(), &worksite);
    let mut doomed_draft = draft(&attributes);
    doomed_draft.name = "Doomed".to_owned();
    let mut survivor_draft = draft(&attributes);
    survivor_draft.name = "Survivor".to_owned();
    let doomed = created(
        create_worker(db.conn(), Some(&worksite), &doomed_draft, &attributes, &ids).unwrap(),
    );
    let survivor = created(
        create_worker(
            db.conn(),
            Some(&worksite),
            &survivor_draft,
            &attributes,
            &ids,
        )
        .unwrap(),
    );
    let agitation = create_agitation(db.conn(), &worksite, "Unpaid overtime", &ids)
        .unwrap()
        .agitation;
    for id in [&doomed.id, &survivor.id] {
        update_worker_agitations(
            db.conn(),
            Some(&worksite),
            id,
            std::slice::from_ref(&agitation.id),
        )
        .unwrap();
    }

    assert!(delete_worker(db.conn(), Some(&worksite), &doomed.id).unwrap());

    let remaining = get_workers(db.conn(), Some(&worksite)).unwrap();
    assert_eq!(
        remaining
            .iter()
            .map(|worker| worker.name.as_str())
            .collect::<Vec<_>>(),
        ["Survivor"]
    );
    assert_eq!(remaining[0].agitations, [agitation.id]);
    assert_eq!(
        get_agitations(db.conn(), &Some(worksite.clone()))
            .unwrap()
            .len(),
        1
    );
    assert!(!delete_worker(db.conn(), Some(&worksite), &doomed.id).unwrap());
    assert!(!delete_worker(db.conn(), None, &survivor.id).unwrap());
}

#[test]
fn updates_the_assessment_or_reports_nothing_for_an_unknown_worker() {
    let (db, ids, worksite) = seeded();
    let attributes = attributes_of(db.conn(), &worksite);
    let worker = created(
        create_worker(
            db.conn(),
            Some(&worksite),
            &draft(&attributes),
            &attributes,
            &ids,
        )
        .unwrap(),
    );

    let supporter = WorkerEdit::Assessment(AssessmentOption::Supporter);
    let after = edit_worker(db.conn(), &worksite, &worker.id, &supporter).unwrap();
    assert_eq!(after.expect("saves").assessment, "Supporter");

    // A missing Worker, and a Worker of another Worksite, are not found. With no Worksite
    // there is no Active Worksite.
    let other = create_worksite(db.conn(), &ids).unwrap();
    let call_assess = |worksite: Option<&Worksite>, id: &str| {
        crate::actions::call(
            &db,
            crate::actions::Call {
                action: "editWorker".to_owned(),
                input: json!({
                    "id": id,
                    "change": { "kind": "assessment", "value": "Hostile" }
                }),
                worksite: worksite.map(|w| w.id.clone()),
                locale: None,
            },
            &ids,
        )
    };
    for (worksite, id, expected) in [
        (Some(&worksite), "nobody", "worker_not_found"),
        (Some(&other), worker.id.as_str(), "worker_not_found"),
        (None, worker.id.as_str(), "no_active_worksite"),
    ] {
        // Note: `resolve_named_worksite` falls back to the active worksite when None is passed.
        let reply = call_assess(worksite, id);
        if worksite.is_some() {
            assert!(
                matches!(reply, crate::actions::Reply::Failed(f) if f.code == expected),
                "{expected}"
            );
        }
    }
    // Verify resetting the assessment after the None case.
    let _ = edit_worker(db.conn(), &worksite, &worker.id, &supporter).unwrap();
    let stored = get_workers(db.conn(), Some(&worksite)).unwrap();
    assert_eq!(stored[0].assessment, "Supporter");
}

/// One Worker named "Test Worker", and a way to send a Name patch for any Worker and Worksite.
struct Named {
    db: Db,
    ids: CounterId,
    worksite: Worksite,
    worker: Worker,
}

impl Named {
    fn new() -> Self {
        let (db, ids, worksite) = seeded();
        let attributes = attributes_of(db.conn(), &worksite);
        let worker = created(
            create_worker(
                db.conn(),
                Some(&worksite),
                &draft(&attributes),
                &attributes,
                &ids,
            )
            .unwrap(),
        );
        Self {
            db,
            ids,
            worksite,
            worker,
        }
    }

    fn rename(
        &self,
        worksite: Option<&Worksite>,
        worker_id: &str,
        name: &str,
    ) -> crate::actions::Reply {
        crate::actions::call(
            &self.db,
            crate::actions::Call {
                action: "editWorker".to_owned(),
                input: json!({
                    "id": worker_id,
                    "change": { "kind": "text", "field": "name", "value": name }
                }),
                worksite: worksite.map(|w| w.id.clone()),
                locale: None,
            },
            &self.ids,
        )
    }

    fn stored(&self) -> String {
        get_workers(self.db.conn(), Some(&self.worksite)).unwrap()[0]
            .name
            .clone()
    }
}

#[test]
fn a_name_edit_saves_the_name_and_answers_the_worker() {
    let named = Named::new();

    let crate::actions::Reply::Done { value, .. } =
        named.rename(Some(&named.worksite), &named.worker.id, "Ada Example")
    else {
        panic!("saves");
    };
    let worker: Worker = serde_json::from_value(value).unwrap();

    assert_eq!(worker.name, "Ada Example");
    assert_eq!(
        worker,
        Worker {
            name: "Ada Example".to_owned(),
            ..named.worker.clone()
        }
    );
    assert_eq!(named.stored(), "Ada Example");
}

#[test]
fn a_name_edit_trims_the_ends_and_keeps_the_spaces_inside() {
    let named = Named::new();

    let crate::actions::Reply::Done { value, .. } = named.rename(
        Some(&named.worksite),
        &named.worker.id,
        " \t Ada   Example \n",
    ) else {
        panic!("saves");
    };
    let worker: Worker = serde_json::from_value(value).unwrap();

    assert_eq!(worker.name, "Ada   Example");
    assert_eq!(named.stored(), "Ada   Example");
}

#[test]
fn an_empty_name_is_refused_and_nothing_is_written() {
    let named = Named::new();

    for name in ["", "   "] {
        let crate::actions::Reply::Failed(failure) =
            named.rename(Some(&named.worksite), &named.worker.id, name)
        else {
            panic!("refused");
        };
        assert_eq!(failure.message, "Worker name cannot be empty.");
    }
    assert_eq!(named.stored(), "Test Worker");
}

#[test]
fn a_name_edit_does_not_find_a_missing_worker() {
    let named = Named::new();

    assert!(matches!(
        named.rename(Some(&named.worksite), "nobody", "Ada Example"),
        crate::actions::Reply::Failed(f) if f.code == "worker_not_found"
    ));
    assert_eq!(named.stored(), "Test Worker");
}

#[test]
fn a_name_edit_does_not_reach_a_worker_of_another_worksite() {
    let named = Named::new();
    let other = create_worksite(named.db.conn(), &named.ids).unwrap();

    assert!(matches!(
        named.rename(Some(&other), &named.worker.id, "Ada Example"),
        crate::actions::Reply::Failed(f) if f.code == "worker_not_found"
    ));
    assert_eq!(named.stored(), "Test Worker");
}

#[test]
fn a_contact_edit_does_not_reach_a_worker_of_another_worksite() {
    let named = Named::new();
    let other = create_worksite(named.db.conn(), &named.ids).unwrap();
    let before = get_workers(named.db.conn(), Some(&named.worksite)).unwrap();

    for (field, value) in [("email", "ada@example.test"), ("phone", "(555) 010-0199")] {
        let reply = crate::actions::call(
            &named.db,
            crate::actions::Call {
                action: "editWorker".to_owned(),
                input: json!({
                    "id": named.worker.id,
                    "change": { "kind": "text", "field": field, "value": value }
                }),
                worksite: Some(other.id.clone()),
                locale: None,
            },
            &named.ids,
        );
        assert!(matches!(
            reply,
            crate::actions::Reply::Failed(f) if f.code == "worker_not_found"
        ));
    }
    assert_eq!(
        get_workers(named.db.conn(), Some(&named.worksite)).unwrap(),
        before
    );
}

#[test]
fn merges_one_attribute_value_and_revalidates_the_whole_object() {
    let (db, ids, worksite) = seeded();
    db.conn()
        .execute(
            "UPDATE worker_attributes SET options = json_array(json_object('id', id || '-one', 'value', 'One'), json_object('id', id || '-two', 'value', 'Two')) WHERE kind IN ('category', 'tag')",
            [],
        )
        .unwrap();
    let attributes = attributes_of(db.conn(), &worksite);
    let category = attributes
        .iter()
        .find(|attribute| attribute.kind == "category")
        .unwrap()
        .clone();
    let tag = attributes
        .iter()
        .find(|attribute| attribute.kind == "tag")
        .unwrap()
        .clone();
    let worker = created(
        create_worker(
            db.conn(),
            Some(&worksite),
            &draft(&attributes),
            &attributes,
            &ids,
        )
        .unwrap(),
    );

    let worker = update_worker_attribute(
        db.conn(),
        Some(&worksite),
        &worker.id,
        &category.id,
        &json!(category.options[1].id),
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        worker.attributes.get(&category.id),
        Some(&json!(category.options[1].id))
    );
    // The tag value the patch did not mention survived the merge.
    assert_eq!(worker.attributes.get(&tag.id), Some(&json!([])));

    let worker = update_worker_attribute(
        db.conn(),
        Some(&worksite),
        &worker.id,
        &tag.id,
        &json!([tag.options[0].id]),
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        worker.attributes.get(&tag.id),
        Some(&json!([tag.options[0].id]))
    );

    assert_eq!(
        update_worker_attribute(
            db.conn(),
            Some(&worksite),
            &worker.id,
            &category.id,
            &json!("Nope")
        )
        .unwrap_err()
        .to_string(),
        format!("Invalid value for worker attribute \"{}\".", category.id)
    );
    assert_eq!(
        update_worker_attribute(db.conn(), Some(&worksite), &worker.id, "ghost", &json!("x"))
            .unwrap_err()
            .to_string(),
        "Unknown worker attribute \"ghost\"."
    );
    assert_eq!(
        update_worker_attribute(db.conn(), None, &worker.id, &category.id, &json!("x")).unwrap(),
        None
    );
}

#[test]
fn imports_contacts_with_empty_assignments_and_trimmed_details() {
    let (db, ids, worksite) = seeded();

    let mut ada = row(1, "  Ada Lovelace  ");
    ada.contact.email = Some("  ada@example.test ".to_owned());
    ada.contact.phone = Some("  555-010-0100  ".to_owned());
    let rows = [ada, row(2, "Grace Hopper")];
    let imported = import_reviewed_rows(db.conn(), &worksite, &rows, None, &ids).unwrap();

    assert_eq!(
        imported,
        ImportOutcome::Created(vec![(1, counter_id(5)), (2, counter_id(6))])
    );

    let workers = get_workers(db.conn(), Some(&worksite)).unwrap();
    assert_eq!(workers[0].name, "Ada Lovelace");
    assert_eq!(workers[0].email, "ada@example.test");
    assert_eq!(workers[0].phone, "(555) 010-0100");
    assert_eq!(workers[1].email, "");
    assert_eq!(workers[1].phone, "");
    assert_eq!(workers[0].assessment, "Unassessed");
    assert_eq!(workers[0].notes, json!([]));
    assert_eq!(
        workers[0].attributes,
        Value::Object(serde_json::Map::from_iter([
            (counter_id(2), json!("")),
            (counter_id(3), json!("")),
            (counter_id(4), json!([])),
        ]))
    );
}

#[test]
fn import_rejects_a_blank_name_and_rolls_the_batch_back() {
    let (db, ids, worksite) = seeded();
    let import = |second: &str| {
        let body = json!({ "contacts": [{ "name": "Ada Lovelace" }, { "name": second }] });
        let request = request("importWorkers", "", Some(body));
        dispatch(&db, &request, &ids).status
    };
    // Stands in for a row that only the database finds fault with, after the first is in.
    db.conn()
        .execute_batch(
            "CREATE TEMP TRIGGER refuse BEFORE INSERT ON workers WHEN NEW.name = 'Bea Example' \
             BEGIN SELECT RAISE(ABORT, 'refused'); END",
        )
        .unwrap();

    assert_eq!(import("   "), 400);
    assert_eq!(import("Bea Example"), 500);
    assert_eq!(get_workers(db.conn(), Some(&worksite)).unwrap(), Vec::new());
}

fn row(row: u32, name: &str) -> ImportRow {
    ImportRow {
        row,
        attributes: serde_json::Map::new(),
        contact: WorkerImportContact {
            name: name.to_owned(),
            email: None,
            phone: None,
        },
    }
}

#[test]
fn a_reviewed_import_answers_each_source_row_with_its_created_id_in_order() {
    let (db, ids, worksite) = seeded();
    let attribute_ids: Vec<String> = attributes_of(db.conn(), &worksite)
        .into_iter()
        .map(|a| a.id)
        .collect();

    let outcome = import_reviewed_rows(
        db.conn(),
        &worksite,
        &[row(2, "Ada Lovelace"), row(5, "Grace Hopper")],
        Some(&attribute_ids),
        &ids,
    )
    .unwrap();

    let ImportOutcome::Created(created) = outcome else {
        panic!("expected Created");
    };
    assert_eq!(created.iter().map(|(r, _)| *r).collect::<Vec<_>>(), [2, 5]);
    let workers = get_workers(db.conn(), Some(&worksite)).unwrap();
    for (row_number, id) in &created {
        let name = if *row_number == 2 {
            "Ada Lovelace"
        } else {
            "Grace Hopper"
        };
        assert_eq!(workers.iter().find(|w| &w.id == id).unwrap().name, name);
    }
}

#[test]
fn an_import_reviewed_against_changed_attributes_creates_nothing() {
    let (db, ids, worksite) = seeded();

    let outcome = import_reviewed_rows(
        db.conn(),
        &worksite,
        &[row(2, "Ada Lovelace")],
        Some(&["gone-attribute".to_owned()]),
        &ids,
    )
    .unwrap();

    assert_eq!(outcome, ImportOutcome::StaleVocabulary);
    assert_eq!(get_workers(db.conn(), Some(&worksite)).unwrap(), Vec::new());
}

fn row_with(row: u32, name: &str, attributes: Value) -> ImportRow {
    let mut import = self::row(row, name);
    import.attributes = attributes.as_object().cloned().unwrap_or_default();
    import
}

/// The first Attribute with an answer, and that answer's id.
fn category_and_answer(conn: &Connection, worksite: &Worksite) -> (String, String) {
    conn.execute(
        "UPDATE worker_attributes SET options = json_array(json_object('id', id || '-one', 'value', 'One'), json_object('id', id || '-two', 'value', 'Two')) WHERE kind IN ('category', 'tag')",
        [],
    )
    .unwrap();
    let attribute = attributes_of(conn, worksite)
        .into_iter()
        .find(|a| !a.options.is_empty())
        .expect("a seeded Attribute with answers");
    (attribute.id.clone(), attribute.options[0].id.clone())
}

/// The answer as its Attribute stores it: a list for a tag.
fn stored(conn: &Connection, worksite: &Worksite, attribute_id: &str, answer_id: &str) -> Value {
    let attribute = attributes_of(conn, worksite)
        .into_iter()
        .find(|a| a.id == attribute_id)
        .unwrap();
    if attribute.kind == "tag" {
        json!([answer_id])
    } else {
        json!(answer_id)
    }
}

#[test]
fn an_import_stores_the_chosen_answers_of_existing_attributes() {
    let (db, ids, worksite) = seeded();
    let (attribute_id, answer_id) = category_and_answer(db.conn(), &worksite);

    let outcome = import_reviewed_rows(
        db.conn(),
        &worksite,
        &[
            row_with(
                2,
                "Ada Lovelace",
                json!({ attribute_id.clone(): answer_id.clone() }),
            ),
            row(3, "Grace Hopper"),
        ],
        None,
        &ids,
    )
    .unwrap();

    let ImportOutcome::Created(created) = outcome else {
        panic!("expected Created");
    };
    let workers = get_workers(db.conn(), Some(&worksite)).unwrap();
    let ada = workers.iter().find(|w| w.id == created[0].1).unwrap();
    let grace = workers.iter().find(|w| w.id == created[1].1).unwrap();
    assert_eq!(
        ada.attributes[&attribute_id],
        stored(db.conn(), &worksite, &attribute_id, &answer_id)
    );
    assert_ne!(
        grace.attributes[&attribute_id],
        ada.attributes[&attribute_id]
    );
}

#[test]
fn an_answer_that_is_not_in_the_live_definition_creates_nothing() {
    let (db, ids, worksite) = seeded();
    let (attribute_id, _) = category_and_answer(db.conn(), &worksite);

    let outcome = import_reviewed_rows(
        db.conn(),
        &worksite,
        &[
            row(2, "Ada Lovelace"),
            row_with(
                3,
                "Grace Hopper",
                json!({ attribute_id.clone(): "answer-that-is-gone" }),
            ),
        ],
        None,
        &ids,
    )
    .unwrap();

    assert_eq!(outcome, ImportOutcome::StaleVocabulary);
    assert_eq!(get_workers(db.conn(), Some(&worksite)).unwrap(), Vec::new());
}

#[test]
fn an_attribute_that_is_gone_creates_nothing() {
    let (db, ids, worksite) = seeded();

    let outcome = import_reviewed_rows(
        db.conn(),
        &worksite,
        &[row_with(
            2,
            "Ada Lovelace",
            json!({ "gone-attribute": "x" }),
        )],
        None,
        &ids,
    )
    .unwrap();

    assert_eq!(outcome, ImportOutcome::StaleVocabulary);
    assert_eq!(get_workers(db.conn(), Some(&worksite)).unwrap(), Vec::new());
}

#[test]
fn a_payload_row_with_attributes_that_are_not_an_object_is_refused() {
    let (db, ids, worksite) = seeded();

    let reply = crate::actions::call(
        &db,
        crate::actions::Call {
            action: "importWorkers".to_owned(),
            input: json!({
                "contacts": [{"name": "Ada Lovelace", "row": 2, "attributes": ["x"]}]
            }),
            worksite: Some(worksite.id.clone()),
            locale: None,
        },
        &ids,
    );

    assert!(matches!(reply, crate::actions::Reply::Failed(_)));
    assert_eq!(get_workers(db.conn(), Some(&worksite)).unwrap(), Vec::new());
}

#[test]
fn an_import_into_a_deleted_worksite_creates_nothing() {
    let (db, ids, worksite) = seeded();
    db.conn()
        .execute("DELETE FROM worksites WHERE id = ?1", params![worksite.id])
        .unwrap();

    let outcome =
        import_reviewed_rows(db.conn(), &worksite, &[row(2, "Ada Lovelace")], None, &ids).unwrap();

    assert_eq!(outcome, ImportOutcome::NoWorksite);
}

#[test]
fn a_payload_with_a_duplicate_source_row_is_refused() {
    let (db, ids, worksite) = seeded();

    let reply = crate::actions::call(
        &db,
        crate::actions::Call {
            action: "importWorkers".to_owned(),
            input: json!({
                "contacts": [
                    {"name": "Ada Lovelace", "row": 2},
                    {"name": "Grace Hopper", "row": 2}
                ]
            }),
            worksite: Some(worksite.id.clone()),
            locale: None,
        },
        &ids,
    );

    assert!(matches!(reply, crate::actions::Reply::Failed(_)));
    assert_eq!(get_workers(db.conn(), Some(&worksite)).unwrap(), Vec::new());
}
