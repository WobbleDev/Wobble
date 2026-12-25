//! The Configuration preview actions: what a proposed Save all would change, and the light
//! Abbreviation suggestions behind the Configuration editor. Both are a `change`, though they
//! write nothing, so that a Worksite that is gone is refused; a `read` would fall back to the
//! first one.

use serde::Deserialize;

use crate::actions::{Answer, Ctx, Failure};
use crate::attribute_migration::WorkerAttributeDefinition;
use crate::configuration_preview::{
    preview_configuration, suggest_abbreviations, ConfigurationPreview,
    ConfigurationPreviewProposal, ProposedSharedValue, SuggestedAbbreviation,
};
use crate::handlers::attributes::checked_definitions;
use crate::handlers::vocabulary::{AgitationWrite, LanguageWrite};
use crate::serialization::{is_agitation_list, is_language_list};

/// The three proposed sets, as the saves would send them.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct ConfigurationProposal {
    attributes: Vec<WorkerAttributeDefinition>,
    agitations: Vec<AgitationWrite>,
    languages: Vec<LanguageWrite>,
}

/// Validates all three proposed sets, reconciles the Attributes through the same planner
/// and the shared sets through the same assignment rules the save uses, and writes nothing.
pub(crate) fn preview_configuration_action(
    ctx: &Ctx,
    input: ConfigurationProposal,
) -> Answer<ConfigurationPreview> {
    let (conn, worksite) = (ctx.db.conn(), ctx.active()?);
    let proposal = checked_proposal(input)?;
    Ok(preview_configuration(
        &ctx.locale,
        conn,
        worksite,
        &proposal,
    )?)
}

/// The same proposed Save as the preview, answered with only the Abbreviation each surviving
/// value would be stored with (ADR 0046), so editing never computes impacts.
pub(crate) fn suggest_abbreviations_action(
    ctx: &Ctx,
    input: ConfigurationProposal,
) -> Answer<Vec<SuggestedAbbreviation>> {
    let (conn, worksite) = (ctx.db.conn(), ctx.active()?);
    let proposal = checked_proposal(input)?;
    Ok(suggest_abbreviations(
        &ctx.locale,
        conn,
        worksite,
        &proposal,
    )?)
}

fn invalid_preview() -> Failure {
    Failure::new(
        "invalid_configuration_preview",
        "Request must contain valid proposed attributes, agitations, and languages.",
    )
}

fn checked_proposal(input: ConfigurationProposal) -> Answer<ConfigurationPreviewProposal> {
    let attributes = checked_definitions(input.attributes, invalid_preview)?;
    let agitations = serde_json::to_value(&input.agitations).map_err(crate::Error::from)?;
    let languages = serde_json::to_value(&input.languages).map_err(crate::Error::from)?;
    if !is_agitation_list(&agitations) || !is_language_list(&languages) {
        return Err(invalid_preview());
    }
    let shared = |id, label: String, merged_into| ProposedSharedValue {
        id,
        label: label.trim().to_owned(),
        merged_into,
    };
    Ok(ConfigurationPreviewProposal {
        attributes,
        agitations: input
            .agitations
            .into_iter()
            .map(|write| shared(write.id, write.text, write.merged_into))
            .collect(),
        languages: input
            .languages
            .into_iter()
            .map(|write| shared(write.id, write.name, write.merged_into))
            .collect(),
    })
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
