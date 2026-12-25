use super::*;
use crate::actions::fixtures::dispatch;
use crate::test_support::{first_worksite, request, request_for, seeded};
use crate::worksite_persistence::{find_worksite, list_worksites};
use serde_json::json;

#[test]
fn counts_agree_with_each_worksites_workers() {
    let (db, ids) = seeded();
    let first = first_worksite(&db);
    let second = create_worksite_with_template(db.conn(), &ids, WorksiteTemplateLocale::En)
        .unwrap()
        .id;
    let empty = create_worksite_with_template(db.conn(), &ids, WorksiteTemplateLocale::En)
        .unwrap()
        .id;
    for (worksite, names) in [
        (&first, vec!["Worker 01"]),
        (&second, vec!["Worker 02", "Worker 03", "Worker 04"]),
    ] {
        for name in names {
            let response = dispatch(
                &db,
                &request_for(
                    "POST",
                    "/api/workers",
                    worksite,
                    Some(json!({ "name": name })),
                ),
                &ids,
            );
            assert_eq!(response.status, 201);
        }
    }

    let response = dispatch(&db, &request("GET", "/api/worksite/counts", None), &ids);
    assert_eq!(response.status, 200);
    let counts = response.body["counts"].as_array().unwrap();
    let listed: Vec<String> = list_worksites(db.conn())
        .unwrap()
        .into_iter()
        .map(|worksite| worksite.id)
        .collect();
    assert_eq!(counts.len(), 3);
    for (count, id) in counts.iter().zip(&listed) {
        assert_eq!(count["worksiteId"], json!(id));
        let dataset = dispatch(&db, &request_for("GET", "/api/dataset", id, None), &ids);
        let workers = dataset.body["workers"].as_array().unwrap().len();
        assert_eq!(count["workers"], json!(workers), "worksite {id}");
    }
    assert_eq!(counts[0]["workers"], json!(1));
    assert_eq!(counts[1]["workers"], json!(3));
    assert_eq!(counts[2]["workers"], json!(0));
    assert_eq!(counts[2]["worksiteId"], json!(empty));
}

#[test]
fn get_worksite_answers_the_active_or_null_worksite() {
    let (db, ids) = seeded();
    let id = first_worksite(&db);

    let response = dispatch(&db, &request("GET", "/api/worksite", None), &ids);
    assert_eq!(response.status, 200);
    assert_eq!(response.body["worksite"]["id"], json!(id));

    delete_worksite(db.conn(), &id).unwrap();
    let response = dispatch(&db, &request("GET", "/api/worksite", None), &ids);
    assert_eq!(response.status, 200);
    assert_eq!(response.body, json!({ "worksite": null }));
}

fn attribute_names(db: &Db, worksite_id: &str) -> Vec<String> {
    let mut statement = db
        .conn()
        .prepare("SELECT name FROM worker_attributes WHERE worksite_id = ?1 ORDER BY position")
        .unwrap();
    statement
        .query_map([worksite_id], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<String>>>()
        .unwrap()
}

#[test]
fn post_worksite_keeps_the_english_template_for_legacy_and_empty_bodies() {
    let (db, ids) = seeded();

    for (body, expected_name) in [(None, "My Worksite 2"), (Some(json!({})), "My Worksite 3")] {
        let response = dispatch(&db, &request("POST", "/api/worksite", body), &ids);
        assert_eq!(response.status, 201);
        assert_eq!(response.body["worksite"]["name"], json!(expected_name));
        let id = response.body["worksite"]["id"].as_str().unwrap();
        assert_eq!(
            attribute_names(&db, id),
            vec!["Department", "Role", "Shifts"]
        );
    }
}

#[test]
fn post_worksite_uses_the_spanish_template_and_its_unique_name_suffix() {
    let (db, ids) = seeded();

    let first = dispatch(
        &db,
        &request(
            "POST",
            "/api/worksite",
            Some(json!({ "templateLocale": "es-419" })),
        ),
        &ids,
    );
    assert_eq!(first.status, 201);
    assert_eq!(first.body["worksite"]["name"], json!("Mi lugar de trabajo"));
    assert_eq!(first.body["worksite"]["committeeGoal"], json!(5));
    assert!(first.body["worksite"].get("committeeTarget").is_none());
    let id = first.body["worksite"]["id"].as_str().unwrap();
    assert_eq!(
        attribute_names(&db, id),
        vec!["Departamento", "Puesto", "Turnos"]
    );

    let second = dispatch(
        &db,
        &request(
            "POST",
            "/api/worksite",
            Some(json!({ "templateLocale": "es-419" })),
        ),
        &ids,
    );
    assert_eq!(second.status, 201);
    assert_eq!(
        second.body["worksite"]["name"],
        json!("Mi lugar de trabajo 2")
    );
}

#[test]
fn post_worksite_rejects_bad_template_payloads_without_creating_a_worksite() {
    let (db, ids) = seeded();
    let before = list_worksites(db.conn()).unwrap().len();

    for body in [
        Some(json!({ "templateLocale": "es" })),
        Some(json!({ "templateLocale": "en-US" })),
        Some(json!({ "templateLocale": 1 })),
        Some(json!({ "templateLocale": null })),
        Some(json!({ "templateLocale": "en", "name": "Extra" })),
        Some(json!([])),
        Some(json!("es-419")),
        Some(json!(null)),
        Some(json!(42)),
    ] {
        let response = dispatch(&db, &request("POST", "/api/worksite", body.clone()), &ids);
        assert_eq!(response.status, 400, "{body:?}");
    }

    let mut malformed = request("POST", "/api/worksite", None);
    malformed.body = Some("{".to_owned());
    let response = dispatch(&db, &malformed, &ids);
    assert_eq!(response.status, 400);
    assert_eq!(
        response.body,
        json!({ "message": "Request body must contain valid JSON." })
    );

    assert_eq!(list_worksites(db.conn()).unwrap().len(), before);
}

#[test]
fn post_worksite_mints_the_next_name_and_seeds_its_attributes() {
    let (db, ids) = seeded();

    let response = dispatch(&db, &request("POST", "/api/worksite", None), &ids);
    assert_eq!(response.status, 201);
    assert_eq!(response.body["worksite"]["name"], json!("My Worksite 2"));
    assert!(response.body["worksite"].get("committeeTarget").is_none());
    assert_eq!(
        response.body["worksite"]["id"],
        json!("00000000-0000-4000-8000-000000000005")
    );
}

#[test]
fn delete_worksite_answers_the_survivor_then_409_once_none_remain() {
    let (db, ids) = seeded();
    let first = first_worksite(&db);
    dispatch(&db, &request("POST", "/api/worksite", None), &ids);
    let second = list_worksites(db.conn()).unwrap().remove(1).id;

    let response = dispatch(
        &db,
        &request_for("DELETE", "/api/worksite", &second, None),
        &ids,
    );
    assert_eq!(response.status, 200);
    assert_eq!(response.body["worksite"]["id"], json!(first));

    let response = dispatch(
        &db,
        &request_for("DELETE", "/api/worksite", &first, None),
        &ids,
    );
    assert_eq!(response.status, 200);
    assert_eq!(response.body, json!({ "worksite": null }));

    let response = dispatch(&db, &request("DELETE", "/api/worksite", None), &ids);
    assert_eq!(response.status, 409);
    assert_eq!(
        response.body,
        json!({ "message": "There is no Active Worksite." })
    );
}

#[test]
fn put_worksite_renames_and_retargets_and_keeps_both() {
    let (db, ids) = seeded();
    let id = first_worksite(&db);

    let response = dispatch(
        &db,
        &request_for(
            "PUT",
            "/api/worksite",
            &id,
            Some(json!({ "name": "  Renamed  ", "committeeGoal": 12 })),
        ),
        &ids,
    );
    assert_eq!(response.status, 200);
    assert_eq!(response.body["worksite"]["name"], json!("Renamed"));
    assert_eq!(response.body["worksite"]["committeeGoal"], json!(12));
    assert_eq!(
        find_worksite(db.conn(), &id).unwrap().unwrap().name,
        "Renamed"
    );
}

#[test]
fn put_worksite_saves_the_goal_and_answers_without_the_old_target_name() {
    let (db, ids) = seeded();
    let id = first_worksite(&db);

    let response = dispatch(
        &db,
        &request_for(
            "PUT",
            "/api/worksite",
            &id,
            Some(json!({ "committeeGoal": 9 })),
        ),
        &ids,
    );
    assert_eq!(response.status, 200);
    assert_eq!(response.body["worksite"]["committeeGoal"], json!(9));
    assert!(response.body["worksite"].get("committeeTarget").is_none());
    let stored: i64 = db
        .conn()
        .query_row(
            "SELECT committee_goal FROM worksites WHERE id = ?1",
            [&id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored, 9);
}

#[test]
fn put_worksite_refuses_the_retired_target_name_without_writing() {
    let (db, ids) = seeded();
    let id = first_worksite(&db);

    for body in [
        json!({ "committeeTarget": 7 }),
        json!({ "committeeGoal": 7, "committeeTarget": 7 }),
        json!({ "name": "Renamed", "committeeTarget": 7 }),
    ] {
        let response = dispatch(
            &db,
            &request_for("PUT", "/api/worksite", &id, Some(body)),
            &ids,
        );
        assert_eq!(response.status, 400);
        assert_eq!(
            response.body,
            json!({ "message": COMMITTEE_TARGET_RETIRED_MESSAGE })
        );
    }
    let stored: i64 = db
        .conn()
        .query_row(
            "SELECT committee_goal FROM worksites WHERE id = ?1",
            [&id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored, 5);
    assert_eq!(
        find_worksite(db.conn(), &id).unwrap().unwrap().name,
        "My Worksite"
    );
}

#[test]
fn put_worksite_keeps_the_name_when_the_goal_write_fails() {
    let (db, ids) = seeded();
    let id = first_worksite(&db);
    // Stands in for an I/O error on the second write.
    db.conn()
        .execute_batch(
            "CREATE TRIGGER fail_goal BEFORE UPDATE OF committee_goal ON worksites \
                 BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
        )
        .unwrap();

    let response = dispatch(
        &db,
        &request_for(
            "PUT",
            "/api/worksite",
            &id,
            Some(json!({ "name": "Renamed", "committeeGoal": 12 })),
        ),
        &ids,
    );

    assert_eq!(response.status, 500);
    assert_eq!(
        find_worksite(db.conn(), &id).unwrap().unwrap().name,
        "My Worksite"
    );
}

#[test]
fn put_worksite_validates_every_field_before_writing_any_of_them() {
    let (db, ids) = seeded();
    let id = first_worksite(&db);

    // The name is valid but the target is not: nothing may be written.
    let response = dispatch(
        &db,
        &request_for(
            "PUT",
            "/api/worksite",
            &id,
            Some(json!({ "name": "Renamed", "committeeGoal": 0 })),
        ),
        &ids,
    );
    assert_eq!(response.status, 400);
    assert_eq!(
        response.body,
        json!({ "message": "Committee coverage target must be a whole number from 1 to 100." })
    );
    assert_eq!(
        find_worksite(db.conn(), &id).unwrap().unwrap().name,
        "My Worksite"
    );
}

#[test]
fn put_worksite_rejects_a_blank_name_before_the_target_and_accepts_arrays_into_the_field_checks() {
    let (db, ids) = seeded();
    let id = first_worksite(&db);

    let response = dispatch(
        &db,
        &request_for(
            "PUT",
            "/api/worksite",
            &id,
            Some(json!({ "name": "   ", "committeeGoal": 0 })),
        ),
        &ids,
    );
    assert_eq!(response.status, 400);
    assert_eq!(
        response.body,
        json!({ "message": "Worksite name is required." })
    );

    // An array passes the worksite object check but carries no keys, so it gets
    // the "provide a name or target" message — not a dedicated array error.
    let response = dispatch(
        &db,
        &request_for("PUT", "/api/worksite", &id, Some(json!([]))),
        &ids,
    );
    assert_eq!(response.status, 400);
    assert_eq!(
        response.body,
        json!({ "message": "Provide a worksite name or a committee coverage target." })
    );
}

#[test]
fn put_worksite_reports_a_missing_body_primitive_or_missing_fields() {
    let (db, ids) = seeded();
    let id = first_worksite(&db);

    let response = dispatch(&db, &request_for("PUT", "/api/worksite", &id, None), &ids);
    assert_eq!(response.status, 400);
    assert_eq!(
        response.body,
        json!({ "message": "Request body must contain valid JSON." })
    );

    for body in [json!(42), json!(null), json!({}), json!([])] {
        let response = dispatch(
            &db,
            &request_for("PUT", "/api/worksite", &id, Some(body)),
            &ids,
        );
        assert_eq!(response.status, 400);
        assert_eq!(
            response.body,
            json!({ "message": "Provide a worksite name or a committee coverage target." })
        );
    }
}

#[test]
fn put_worksite_without_an_active_worksite_is_409() {
    let (db, ids) = seeded();
    let id = first_worksite(&db);
    delete_worksite(db.conn(), &id).unwrap();

    let response = dispatch(
        &db,
        &request_for("PUT", "/api/worksite", &id, Some(json!({ "name": "X" }))),
        &ids,
    );
    assert_eq!(response.status, 409);
    assert_eq!(
        response.body,
        json!({ "message": "There is no Active Worksite." })
    );
}

#[test]
fn active_put_validates_and_looks_up_the_requested_id() {
    let (db, ids) = seeded();
    let first = first_worksite(&db);
    dispatch(&db, &request("POST", "/api/worksite", None), &ids);
    let second = list_worksites(db.conn()).unwrap().remove(1).id;

    let response = dispatch(
        &db,
        &request(
            "PUT",
            "/api/worksite/active",
            Some(json!({ "id": second.clone() })),
        ),
        &ids,
    );
    assert_eq!(response.status, 200);
    assert_eq!(response.body["worksite"]["id"], json!(second));

    for body in [
        json!({}),
        json!({ "id": "   " }),
        json!({ "id": 42 }),
        json!([]),
        json!("ghost"),
    ] {
        let response = dispatch(
            &db,
            &request("PUT", "/api/worksite/active", Some(body)),
            &ids,
        );
        assert_eq!(response.status, 400);
        assert_eq!(
            response.body,
            json!({ "message": "Worksite ID is required." })
        );
    }

    let response = dispatch(
        &db,
        &request(
            "PUT",
            "/api/worksite/active",
            Some(json!({ "id": "ghost" })),
        ),
        &ids,
    );
    assert_eq!(response.status, 404);
    assert_eq!(
        response.body,
        json!({ "message": "Worksite \"ghost\" does not exist." })
    );
    assert!(find_worksite(db.conn(), &first).unwrap().is_some());
}
