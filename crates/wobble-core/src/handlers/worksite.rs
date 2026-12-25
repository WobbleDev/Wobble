//! The worksite actions: count workers, create, switch, rename or retarget, and delete a Worksite.

use serde::{Deserialize, Serialize};

use crate::actions::{Answer, Ctx, Failure};
use crate::schema::{Worksite, WorksiteTemplateLocale};
use crate::serialization::{COMMITTEE_GOAL_MAXIMUM, COMMITTEE_GOAL_MINIMUM};
use crate::worksite_persistence::{
    self, count_worksite_workers, create_worksite_with_template, resolve_active_worksite,
    save_worksite_committee_goal, save_worksite_name, select_worksite,
};

const PROVIDE_WORKSITE_FIELD_MESSAGE: &str =
    "Provide a worksite name or a committee coverage target.";
const WORKSITE_NAME_REQUIRED_MESSAGE: &str = "Worksite name is required.";
const COMMITTEE_GOAL_MESSAGE: &str =
    "Committee coverage target must be a whole number from 1 to 100.";
const WORKSITE_ID_REQUIRED_MESSAGE: &str = "Worksite ID is required.";
const NO_ACTIVE_WORKSITE_MESSAGE: &str = "There is no Active Worksite.";

/// One Worksite's Worker count.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct WorksiteCount {
    worksite_id: String,
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    workers: i64,
}

/// Optional creation template for `createWorksite`.
#[derive(Default, Deserialize)]
#[serde(try_from = "serde_json::Map<String, serde_json::Value>")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, rename_all = "camelCase")
)]
pub(crate) struct CreateWorksite {
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<WorksiteTemplateLocale>"))]
    pub template_locale: WorksiteTemplateLocale,
}

impl TryFrom<serde_json::Map<String, serde_json::Value>> for CreateWorksite {
    type Error = &'static str;

    fn try_from(mut map: serde_json::Map<String, serde_json::Value>) -> Result<Self, Self::Error> {
        let template_locale = match map.remove("templateLocale") {
            None => WorksiteTemplateLocale::default(),
            Some(value) => serde_json::from_value(value).map_err(|_| "invalid templateLocale")?,
        };
        if !map.is_empty() {
            return Err("unknown field");
        }
        Ok(Self { template_locale })
    }
}

/// Input for `chooseWorksite`: the Worksite id to switch to.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct ChooseWorksite {
    pub id: String,
}

/// Input for `changeWorksite`: rename, retarget, or both.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct ChangeWorksite {
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub name: Option<String>,
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    pub committee_goal: Option<i64>,
}

/// Every Worksite's Worker count from one grouped query.
pub(crate) fn count_workers(ctx: &Ctx, _: ()) -> Answer<Vec<WorksiteCount>> {
    let counts = count_worksite_workers(ctx.db.conn())?
        .into_iter()
        .map(|count| WorksiteCount {
            worksite_id: count.worksite_id,
            workers: count.workers,
        })
        .collect();
    Ok(counts)
}

/// Creates a new Worksite using the requested creation template (English when omitted).
pub(crate) fn create_worksite(ctx: &Ctx, input: Option<CreateWorksite>) -> Answer<Worksite> {
    let locale = input.unwrap_or_default().template_locale;
    Ok(create_worksite_with_template(
        ctx.db.conn(),
        &ctx.ids,
        locale,
    )?)
}

/// Switches to the named Worksite, refusing blank or unknown ids.
pub(crate) fn choose_worksite(ctx: &Ctx, input: ChooseWorksite) -> Answer<Worksite> {
    if input.id.trim().is_empty() {
        return Err(Failure::new("invalid_input", WORKSITE_ID_REQUIRED_MESSAGE));
    }
    select_worksite(ctx.db.conn(), &input.id)?.ok_or_else(|| {
        Failure::new(
            "worksite_not_found",
            &format!("Worksite \"{}\" does not exist.", input.id),
        )
    })
}

/// Renames or retargets the Active Worksite. Both fields are validated before either is written,
/// and `save`'s transaction rolls back both if the second write fails.
pub(crate) fn change_worksite(ctx: &Ctx, input: ChangeWorksite) -> Answer<Worksite> {
    let active = ctx
        .worksite
        .clone()
        .ok_or_else(|| Failure::new("no_active_worksite", NO_ACTIVE_WORKSITE_MESSAGE))?;

    let name = input.name.as_deref().map(str::trim);
    let committee_goal = input.committee_goal;
    if name.is_none() && committee_goal.is_none() {
        return Err(Failure::new(
            "invalid_input",
            PROVIDE_WORKSITE_FIELD_MESSAGE,
        ));
    }
    if name.is_some_and(str::is_empty) {
        return Err(Failure::new(
            "invalid_input",
            WORKSITE_NAME_REQUIRED_MESSAGE,
        ));
    }
    if committee_goal
        .is_some_and(|goal| !(COMMITTEE_GOAL_MINIMUM..=COMMITTEE_GOAL_MAXIMUM).contains(&goal))
    {
        return Err(Failure::new("invalid_input", COMMITTEE_GOAL_MESSAGE));
    }

    let mut updated = active;
    if let Some(name) = name {
        updated = save_worksite_name(ctx.db.conn(), &updated, name)?;
    }
    if let Some(target) = committee_goal {
        updated = save_worksite_committee_goal(ctx.db.conn(), &updated, target)?;
    }
    Ok(updated)
}

/// Deletes the Active Worksite and answers the surviving Worksite, or null when none remain.
pub(crate) fn delete_worksite(ctx: &Ctx, _: ()) -> Answer<Option<Worksite>> {
    let active = ctx
        .worksite
        .as_ref()
        .ok_or_else(|| Failure::new("no_active_worksite", NO_ACTIVE_WORKSITE_MESSAGE))?;
    if !worksite_persistence::delete_worksite(ctx.db.conn(), &active.id)? {
        return Err(Failure::new(
            "no_active_worksite",
            NO_ACTIVE_WORKSITE_MESSAGE,
        ));
    }
    Ok(resolve_active_worksite(ctx.db.conn(), None)?)
}

#[cfg(test)]
#[path = "worksite_tests.rs"]
mod tests;
