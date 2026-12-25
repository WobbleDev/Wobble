use crate::actions::fixtures::dispatch;
use crate::actions::fixtures::Response;
use crate::actions::{Call, Reply};
use crate::db::Db;
use crate::id::CounterId;
use crate::test_support::{first_worksite, request, seeded};
use crate::worker_persistence::insert_bare_worker;
use crate::worksite_persistence::delete_worksite;
use rusqlite::params;
use serde_json::{json, Value};

#[test]
fn agitation_and_language_posts_resolve_the_active_worksite_before_the_body() {
    let (db, ids) = seeded();
    let id = first_worksite(&db);
    delete_worksite(db.conn(), &id).unwrap();

    for action in ["addAgitation", "addLanguage"] {
        let mut malformed = request(action, "", None);
        malformed.body = Some("{not json".to_owned());

        // No Active Worksite wins over the malformed body: the resolve comes first.
        let response = dispatch(&db, &malformed, &ids);
        assert_eq!(response.status, 409, "{action}");
        assert_eq!(
            response.body,
            json!({ "code": "no_active_worksite", "message": "There is no Active Worksite." })
        );
    }
}

#[test]
fn agitation_and_language_writes_trim_and_match_case_insensitively() {
    let (db, ids) = seeded();

    let response = dispatch(
        &db,
        &request("addAgitation", "", Some(json!({ "text": "  Pay  " }))),
        &ids,
    );
    assert_eq!(response.status, 200);
    assert_eq!(response.body["created"], json!(true));
    assert_eq!(response.body["agitation"]["text"], json!("Pay"));

    // The next create matches on the trimmed, case-folded text and keeps the
    // stored spelling, reporting `created: false` — still a 200.
    let response = dispatch(
        &db,
        &request("addAgitation", "", Some(json!({ "text": "PAY" }))),
        &ids,
    );
    assert_eq!(response.status, 200);
    assert_eq!(response.body["created"], json!(false));
    assert_eq!(response.body["agitation"]["text"], json!("Pay"));

    let response = dispatch(
        &db,
        &request(
            "saveLanguages",
            "",
            Some(json!([{ "id": "l", "name": "  Polish  " }])),
        ),
        &ids,
    );
    assert_eq!(response.status, 200);
    assert_eq!(
        response.body["languages"],
        json!([{ "id": "l", "name": "Polish" }])
    );
}

/// The ids a Worker holds in one assignment table, sorted, for the edit tests.
fn held(db: &Db, table: &str, column: &str, worker: &str) -> Vec<String> {
    let mut statement = db
        .conn()
        .prepare(&format!(
            "SELECT {column} FROM {table} WHERE worker_id = ?1 ORDER BY {column}"
        ))
        .unwrap();
    statement
        .query_map([worker], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<String>>>()
        .unwrap()
}

fn seed_worker(db: &Db, worksite: &str, worker: &str) {
    insert_bare_worker(db.conn(), worksite, worker, "Test Worker", "");
}

fn assign(db: &Db, table: &str, column: &str, worker: &str, value: &str) {
    db.conn()
        .execute(
            &format!("INSERT INTO {table} (worker_id, {column}) VALUES (?1, ?2)"),
            params![worker, value],
        )
        .unwrap();
}

fn create_value(db: &Db, ids: &CounterId, action: &str, key: &str, text: &str) -> String {
    let response = dispatch(db, &request(action, "", Some(json!({ key: text }))), ids);
    assert_eq!(response.status, 200);
    let value = if action == "addAgitation" {
        &response.body["agitation"]
    } else {
        &response.body["language"]
    };
    value["id"].as_str().unwrap().to_owned()
}

fn put_list(db: &Db, ids: &CounterId, action: &str, body: Value) -> Response {
    dispatch(db, &request(action, "", Some(body)), ids)
}

#[test]
fn a_save_from_an_outdated_list_is_refused_and_undoes_nothing() {
    let (db, ids) = seeded();
    for (action, list, field) in [
        ("saveAgitations", "agitations", "text"),
        ("saveLanguages", "languages", "name"),
    ] {
        let entry = |id: &str, label: &str| json!({ "id": format!("{list}-{id}"), field: label });
        let save = |entries: &Value, known: Option<&Value>| {
            let mut input = json!({ list: entries });
            if let Some(known) = known {
                input["known"] = known.clone();
            }
            let call = Call {
                action: action.to_owned(),
                input,
                worksite: None,
                locale: None,
            };
            match crate::actions::call(&db, call, &ids) {
                Reply::Done { value, .. } => Ok(value),
                Reply::Failed(failure) => Err(failure.code),
            }
        };
        let first = json!([entry("b", "Beta"), entry("a", "Alpha")]);
        for changed in [
            json!([entry("a", "Alpha")]),
            json!([entry("a", "Alpha"), entry("b", "Beta"), entry("c", "Gamma")]),
            json!([entry("a", "Alpha"), entry("b", "Bee")]),
        ] {
            // What a save answers is what the page knows, whatever order it sent.
            let known = save(&first, None).unwrap();
            assert_eq!(save(&first, Some(&known)).unwrap(), known);

            let after = save(&changed, None).unwrap();
            let refused = save(&first, Some(&known)).unwrap_err();
            assert_eq!(refused, "stale_configuration_preview");
            let stored = dispatch(&db, &request("loadDataset", "", None), &ids).body[list].clone();
            assert_eq!(stored, after);
            save(&first, Some(&stored)).unwrap();
        }
    }
}

#[test]
fn agitation_rename_keeps_its_id_and_holders() {
    let (db, ids) = seeded();
    let worksite = first_worksite(&db);
    let pay = create_value(&db, &ids, "addAgitation", "text", "Unpaid overtime");
    seed_worker(&db, &worksite, "w1");
    assign(&db, "worker_agitations", "agitation_id", "w1", &pay);

    let response = put_list(
        &db,
        &ids,
        "saveAgitations",
        json!([{ "id": pay, "text": "Overtime is unpaid" }]),
    );

    assert_eq!(response.status, 200);
    assert_eq!(
        response.body["agitations"],
        json!([{ "id": pay, "text": "Overtime is unpaid" }])
    );
    assert_eq!(held(&db, "worker_agitations", "agitation_id", "w1"), [pay]);
}

#[test]
fn agitation_merge_remaps_holders_and_holds_a_shared_worker_once() {
    let (db, ids) = seeded();
    let worksite = first_worksite(&db);
    let pay = create_value(&db, &ids, "addAgitation", "text", "Pay");
    let wages = create_value(&db, &ids, "addAgitation", "text", "Wages");
    for worker in ["w1", "w2", "w3"] {
        seed_worker(&db, &worksite, worker);
    }
    assign(&db, "worker_agitations", "agitation_id", "w1", &wages);
    assign(&db, "worker_agitations", "agitation_id", "w2", &wages);
    assign(&db, "worker_agitations", "agitation_id", "w2", &pay);
    assign(&db, "worker_agitations", "agitation_id", "w3", &pay);

    let response = put_list(
        &db,
        &ids,
        "saveAgitations",
        json!([
            { "id": pay, "text": "Pay" },
            { "id": wages, "text": "Wages", "mergedInto": pay }
        ]),
    );

    assert_eq!(response.status, 200);
    assert_eq!(
        response.body["agitations"],
        json!([{ "id": pay, "text": "Pay" }])
    );
    assert_eq!(
        held(&db, "worker_agitations", "agitation_id", "w1"),
        std::slice::from_ref(&pay)
    );
    assert_eq!(
        held(&db, "worker_agitations", "agitation_id", "w2"),
        std::slice::from_ref(&pay)
    );
    assert_eq!(held(&db, "worker_agitations", "agitation_id", "w3"), [pay]);
}

#[test]
fn agitation_swap_and_chained_rename_resolve_by_id() {
    let (db, ids) = seeded();
    let worksite = first_worksite(&db);
    let alpha = create_value(&db, &ids, "addAgitation", "text", "Alpha");
    let beta = create_value(&db, &ids, "addAgitation", "text", "Beta");
    seed_worker(&db, &worksite, "w1");
    assign(&db, "worker_agitations", "agitation_id", "w1", &alpha);

    let swapped = put_list(
        &db,
        &ids,
        "saveAgitations",
        json!([
            { "id": alpha, "text": "Beta" },
            { "id": beta, "text": "Alpha" }
        ]),
    );
    assert_eq!(swapped.status, 200);
    assert_eq!(
        held(&db, "worker_agitations", "agitation_id", "w1"),
        std::slice::from_ref(&alpha)
    );
    let listed = dispatch(&db, &request("listAgitations", "", None), &ids);
    assert_eq!(
        listed.body["agitations"],
        json!([
            { "id": beta, "text": "Alpha" },
            { "id": alpha, "text": "Beta" }
        ])
    );

    let chained = put_list(
        &db,
        &ids,
        "saveAgitations",
        json!([
            { "id": alpha, "text": "Gamma" },
            { "id": beta, "text": "Alpha" }
        ]),
    );
    assert_eq!(chained.status, 200);
    assert_eq!(chained.body["agitations"].as_array().unwrap().len(), 2);
}

#[test]
fn agitation_merge_into_a_missing_survivor_is_refused_and_changes_nothing() {
    let (db, ids) = seeded();
    let worksite = first_worksite(&db);
    let pay = create_value(&db, &ids, "addAgitation", "text", "Pay");
    let wages = create_value(&db, &ids, "addAgitation", "text", "Wages");
    seed_worker(&db, &worksite, "w1");
    assign(&db, "worker_agitations", "agitation_id", "w1", &wages);

    let response = put_list(
        &db,
        &ids,
        "saveAgitations",
        json!([
            { "id": pay, "text": "Pay" },
            { "id": wages, "text": "Wages", "mergedInto": "ghost" }
        ]),
    );

    assert_eq!(response.status, 400);
    assert_eq!(
        held(&db, "worker_agitations", "agitation_id", "w1"),
        [wages]
    );
}

#[test]
fn agitation_merge_with_a_foreign_folded_row_rolls_back_the_whole_save() {
    let (db, ids) = seeded();
    let worksite = first_worksite(&db);
    let pay = create_value(&db, &ids, "addAgitation", "text", "Pay");
    let wages = create_value(&db, &ids, "addAgitation", "text", "Wages");
    seed_worker(&db, &worksite, "w1");
    assign(&db, "worker_agitations", "agitation_id", "w1", &wages);
    db.conn()
        .execute(
            "INSERT INTO worksites (id, name, committee_goal) VALUES ('other', 'Other', 5)",
            [],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO agitations (id, worksite_id, text) VALUES ('foreign', 'other', 'Foreign')",
            [],
        )
        .unwrap();

    let response = put_list(
        &db,
        &ids,
        "saveAgitations",
        json!([
            { "id": pay, "text": "Renamed pay" },
            { "id": wages, "text": "Wages", "mergedInto": pay },
            { "id": "foreign", "text": "Foreign", "mergedInto": pay }
        ]),
    );

    assert_eq!(response.status, 500);
    assert_eq!(
        held(&db, "worker_agitations", "agitation_id", "w1"),
        std::slice::from_ref(&wages)
    );
    assert_eq!(create_value(&db, &ids, "addAgitation", "text", "Pay"), pay);
    let stored: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM agitations WHERE worksite_id = ?1 AND id = ?2",
            params![worksite, wages],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored, 1);
}

#[test]
fn language_rename_swap_and_merge_follow_the_same_rules() {
    let (db, ids) = seeded();
    let worksite = first_worksite(&db);
    let polish = create_value(&db, &ids, "addLanguage", "name", "Polish");
    let urdu = create_value(&db, &ids, "addLanguage", "name", "Urdu");
    seed_worker(&db, &worksite, "w1");
    seed_worker(&db, &worksite, "w2");
    assign(&db, "worker_languages", "language_id", "w1", &urdu);
    assign(&db, "worker_languages", "language_id", "w2", &urdu);
    assign(&db, "worker_languages", "language_id", "w2", &polish);

    let merged = put_list(
        &db,
        &ids,
        "saveLanguages",
        json!([
            { "id": polish, "name": "Polski" },
            { "id": urdu, "name": "polski", "mergedInto": polish }
        ]),
    );

    assert_eq!(merged.status, 200);
    assert_eq!(
        merged.body["languages"],
        json!([{ "id": polish, "name": "Polski" }])
    );
    assert_eq!(
        held(&db, "worker_languages", "language_id", "w1"),
        std::slice::from_ref(&polish)
    );
    assert_eq!(held(&db, "worker_languages", "language_id", "w2"), [polish]);
}
