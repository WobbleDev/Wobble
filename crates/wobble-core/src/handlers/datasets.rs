//! The dataset action: the whole worksite for the Active Worksite in one reply.

use serde::Serialize;

use crate::actions::{Answer, Ctx};
use crate::agitation_persistence::{get_agitations, Agitation};
use crate::app_settings::{get_app_settings, AppSettings};
use crate::assembly::Worker;
use crate::attribute_migration::WorkerAttributeDefinition;
use crate::attribute_persistence::get_worker_attributes;
use crate::language_persistence::{get_languages, Language};
use crate::schema::Worksite;
use crate::service::get_workers;
use crate::worksite_persistence::list_worksites;

/// Success body for `loadDataset`: the whole worksite in one reply.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct DatasetReply {
    workers: Vec<Worker>,
    attributes: Vec<WorkerAttributeDefinition>,
    agitations: Vec<Agitation>,
    languages: Vec<Language>,
    worksite: Option<Worksite>,
    worksites: Vec<Worksite>,
    #[cfg_attr(feature = "ts", ts(type = "unknown"))]
    settings: AppSettings,
}

/// The whole worksite in one reply: the read order is workers → attributes → agitations →
/// languages, so a corrupt store surfaces the same error as before, and `attributes` is the
/// Worksite's *definitions*. Without an Active Worksite the four Worksite-scoped collections are
/// empty and `worksite` is null, while `worksites` and `settings` stay populated.
pub(crate) fn load_dataset(ctx: &Ctx, _: ()) -> Answer<DatasetReply> {
    let conn = ctx.db.conn();
    let worksite = ctx.worksite.clone();
    let worksites = list_worksites(conn)?;
    let settings = get_app_settings(conn)?;

    let (workers, attributes, agitations, languages) = match &worksite {
        Some(worksite) => (
            get_workers(conn, Some(worksite))?,
            get_worker_attributes(conn, &Some(worksite.clone()))?,
            get_agitations(conn, &Some(worksite.clone()))?,
            get_languages(conn, &Some(worksite.clone()))?,
        ),
        None => (Vec::new(), Vec::new(), Vec::new(), Vec::new()),
    };

    Ok(DatasetReply {
        workers,
        attributes,
        agitations,
        languages,
        worksite,
        worksites,
        settings,
    })
}
