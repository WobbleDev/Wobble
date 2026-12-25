//! The Configuration preview actions: the read-only impact of a proposed Save all, and
//! the light Abbreviation suggestions behind the Configuration editor.

use serde::Deserialize;
use serde_json::Value;

use crate::actions::{Answer, Ctx, Failure};
use crate::configuration_preview::{
    preview_configuration, suggest_abbreviations, ConfigurationPreview,
    ConfigurationPreviewProposal, ProposedSharedValue, SuggestedAbbreviation,
};
use crate::handlers::attributes::{coded_configuration_failure, decode_attribute_definitions};
use crate::schema::Worksite;
use crate::serialization::{
    diagnose_attribute_hierarchy, is_agitation_list, is_language_list,
    is_worker_attribute_configuration,
};

/// Every refused body answers this one structured validation error. The code is the
/// stable handle the client maps to its own copy (ADR-0024); the message is diagnostic.
const INVALID_PREVIEW_CODE: &str = "invalid_configuration_preview";
const INVALID_PREVIEW_MESSAGE: &str =
    "Request must contain valid proposed attributes, agitations, and languages.";

/// The three proposed sets the Configuration preview and Abbreviation suggestions take.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct ConfigurationProposal {
    #[cfg_attr(
        feature = "ts",
        ts(as = "Vec<crate::attribute_migration::WorkerAttributeDefinition>")
    )]
    pub attributes: Value,
    #[cfg_attr(
        feature = "ts",
        ts(as = "Vec<crate::handlers::vocabulary::AgitationWrite>")
    )]
    pub agitations: Value,
    #[cfg_attr(
        feature = "ts",
        ts(as = "Vec<crate::handlers::vocabulary::LanguageWrite>")
    )]
    pub languages: Value,
}

fn active<'a>(ctx: &'a Ctx) -> Answer<&'a Worksite> {
    ctx.worksite
        .as_ref()
        .ok_or_else(|| Failure::new("no_active_worksite", "There is no Active Worksite."))
}

/// Validates all three proposed sets, reconciles the Attributes through the same planner
/// and the shared sets through the same assignment rules the save uses, and writes nothing.
/// Runs as a `change` action so a stale/gone Worksite is refused instead of falling back.
pub(crate) fn preview_configuration_action(
    ctx: &Ctx,
    input: ConfigurationProposal,
) -> Answer<ConfigurationPreview> {
    let active = active(ctx)?;
    let proposal = parse_proposal(&input)?;
    match preview_configuration(&ctx.locale, ctx.db.conn(), active, &proposal) {
        Ok(preview) => Ok(preview),
        Err(error) => match coded_configuration_failure(&error) {
            Some(failure) => Err(failure),
            None => Err(error.into()),
        },
    }
}

/// The same proposed Save as the preview, answered with only the Abbreviation each surviving
/// value would be stored with (ADR 0046). Writes nothing. Runs as a `change` action so a
/// stale/gone Worksite is refused instead of falling back.
pub(crate) fn suggest_abbreviations_action(
    ctx: &Ctx,
    input: ConfigurationProposal,
) -> Answer<Vec<SuggestedAbbreviation>> {
    let active = active(ctx)?;
    let proposal = parse_proposal(&input)?;
    Ok(suggest_abbreviations(
        &ctx.locale,
        ctx.db.conn(),
        active,
        &proposal,
    )?)
}

fn parse_proposal(input: &ConfigurationProposal) -> Answer<ConfigurationPreviewProposal> {
    if !is_worker_attribute_configuration(&input.attributes) {
        return Err(match diagnose_attribute_hierarchy(&input.attributes) {
            Some(diagnosis) => Failure::new(diagnosis.code, &diagnosis.message),
            None => Failure::new(INVALID_PREVIEW_CODE, INVALID_PREVIEW_MESSAGE),
        });
    }
    if !is_agitation_list(&input.agitations) || !is_language_list(&input.languages) {
        return Err(Failure::new(INVALID_PREVIEW_CODE, INVALID_PREVIEW_MESSAGE));
    }

    Ok(ConfigurationPreviewProposal {
        attributes: decode_attribute_definitions(&input.attributes),
        agitations: proposed_shared_values(&input.agitations, "text"),
        languages: proposed_shared_values(&input.languages, "name"),
    })
}

/// The proposed shared values with their merge markers. The shape guard already proved
/// every field; the fallbacks only keep this total.
fn proposed_shared_values(payload: &Value, label_key: &str) -> Vec<ProposedSharedValue> {
    payload
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|entry| ProposedSharedValue {
            id: entry
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            label: entry
                .get(label_key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_owned(),
            merged_into: entry
                .get("mergedInto")
                .and_then(Value::as_str)
                .map(str::to_owned),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::actions::{call, Call, Reply};
    use crate::attribute_persistence::get_worker_attributes;
    use crate::test_support::{first_worksite, seeded};
    use crate::worksite_persistence::{create_worksite, delete_worksite, resolve_active_worksite};
    use serde_json::{json, Value};

    fn run(
        db: &crate::db::Db,
        ids: &dyn crate::id::IdSource,
        action: &str,
        worksite: Option<&str>,
        locale: Option<&str>,
        input: Value,
    ) -> Reply {
        call(
            db,
            Call {
                action: action.to_owned(),
                input,
                worksite: worksite.map(str::to_owned),
                locale: locale.map(str::to_owned),
            },
            ids,
        )
    }

    #[test]
    fn a_preview_refuses_when_there_is_no_active_worksite() {
        let (db, ids) = seeded();
        delete_worksite(db.conn(), &first_worksite(&db)).unwrap();

        let reply = run(
            &db,
            &ids,
            "previewConfiguration",
            None,
            None,
            json!({
                "attributes": [],
                "agitations": [],
                "languages": []
            }),
        );
        match reply {
            Reply::Failed(failure) => {
                assert_eq!(failure.code, "no_active_worksite");
                assert_eq!(failure.message, "There is no Active Worksite.");
            }
            Reply::Done { value, .. } => panic!("expected failure, got {value}"),
        }
    }

    #[test]
    fn preview_and_suggestions_refuse_a_gone_worksite_instead_of_falling_back() {
        let (db, ids) = seeded();
        let second = create_worksite(db.conn(), &ids).unwrap();
        delete_worksite(db.conn(), &second.id).unwrap();

        for action in ["previewConfiguration", "suggestAbbreviations"] {
            let reply = run(
                &db,
                &ids,
                action,
                Some(&second.id),
                None,
                json!({
                    "attributes": [],
                    "agitations": [],
                    "languages": []
                }),
            );
            match reply {
                Reply::Failed(failure) => {
                    assert_eq!(failure.code, "no_active_worksite", "{action}");
                    assert_eq!(failure.message, "There is no Active Worksite.", "{action}");
                }
                Reply::Done { value, .. } => panic!("{action} expected failure, got {value}"),
            }
        }
    }

    #[test]
    fn a_malformed_proposal_is_refused_with_invalid_input() {
        let (db, ids) = seeded();
        let reply = run(
            &db,
            &ids,
            "previewConfiguration",
            None,
            None,
            json!({ "attributes": [] }),
        );
        match reply {
            Reply::Failed(failure) => assert_eq!(failure.code, "invalid_input"),
            Reply::Done { value, .. } => panic!("expected failure, got {value}"),
        }
    }

    #[test]
    fn the_preview_action_writes_nothing_for_an_unchanged_proposal() {
        let (db, ids) = seeded();
        let worksite = resolve_active_worksite(db.conn(), None).unwrap();
        let attributes = get_worker_attributes(db.conn(), &worksite).unwrap();
        let before = db.conn().total_changes();

        let reply = run(
            &db,
            &ids,
            "previewConfiguration",
            worksite.as_ref().map(|w| w.id.as_str()),
            None,
            json!({
                "attributes": serde_json::to_value(&attributes).unwrap(),
                "agitations": [],
                "languages": []
            }),
        );

        match reply {
            Reply::Done { value, edit } => {
                assert_eq!(edit, None);
                assert_eq!(value["changes"], json!([]));
                assert_eq!(value["totals"]["affectedWorkers"], json!(0));
            }
            Reply::Failed(failure) => panic!("unexpected failure: {failure:?}"),
        }
        assert_eq!(db.conn().total_changes(), before);
    }

    #[test]
    fn a_preview_never_consumes_an_id() {
        struct PanicIds;
        impl crate::id::IdSource for PanicIds {
            fn next_id(&self) -> String {
                panic!("the preview consumed an id");
            }
        }

        let (db, _ids) = seeded();
        let worksite = resolve_active_worksite(db.conn(), None).unwrap();
        let attributes = get_worker_attributes(db.conn(), &worksite).unwrap();

        let reply = run(
            &db,
            &PanicIds,
            "previewConfiguration",
            worksite.as_ref().map(|w| w.id.as_str()),
            None,
            json!({
                "attributes": serde_json::to_value(&attributes).unwrap(),
                "agitations": [],
                "languages": []
            }),
        );

        assert!(matches!(reply, Reply::Done { edit: None, .. }));
    }

    #[test]
    fn suggest_abbreviations_follows_the_call_locale() {
        let (db, ids) = seeded();
        let worksite = resolve_active_worksite(db.conn(), None).unwrap();
        let proposal = json!({
            "attributes": [{
                "id": "dept",
                "name": "Department",
                "kind": "category",
                "options": [{ "id": "a", "value": "Departamento" }]
            }],
            "agitations": [],
            "languages": []
        });

        let en = run(
            &db,
            &ids,
            "suggestAbbreviations",
            worksite.as_ref().map(|w| w.id.as_str()),
            Some("en"),
            proposal.clone(),
        );
        let es = run(
            &db,
            &ids,
            "suggestAbbreviations",
            worksite.as_ref().map(|w| w.id.as_str()),
            Some("es"),
            proposal,
        );

        let en_form = match en {
            Reply::Done { value, edit } => {
                assert_eq!(edit, None);
                value[0]["abbreviation"].as_str().unwrap().to_owned()
            }
            Reply::Failed(failure) => panic!("unexpected en failure: {failure:?}"),
        };
        let es_form = match es {
            Reply::Done { value, edit } => {
                assert_eq!(edit, None);
                value[0]["abbreviation"].as_str().unwrap().to_owned()
            }
            Reply::Failed(failure) => panic!("unexpected es failure: {failure:?}"),
        };
        assert_ne!(en_form, es_form);
    }
}
