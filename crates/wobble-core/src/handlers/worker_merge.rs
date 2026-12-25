//! The Worker merge actions: preview and commit. Undo is the shared `POST /api/undo`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::actions::{Answer, Ctx, Failure};
use crate::schema::Worksite;
use crate::worker_merge::{
    commit_merge, preview_merge, MergeCommitted, MergeDecisions, MergeOutcome, MergePreview,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct PreviewMerge {
    pub survivor_id: String,
    pub absorbed_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct MergeWorkers {
    pub survivor_id: String,
    pub absorbed_id: String,
    pub read_set: String,
    #[cfg_attr(feature = "ts", ts(as = "crate::worker_merge::MergeDecisions"))]
    pub decisions: Value,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct MergeDraftsUnresolvedDetails {
    pub worker_ids: Vec<String>,
}

fn active<'a>(ctx: &'a Ctx) -> Answer<&'a Worksite> {
    ctx.worksite
        .as_ref()
        .ok_or_else(|| Failure::new("no_active_worksite", "There is no Active Worksite."))
}

fn invalid_merge(message: &str) -> Failure {
    Failure::new("invalid_merge", message)
}

/// The answer each refusal shares between preview and commit.
fn refusal<T>(outcome: MergeOutcome<T>) -> Answer<T> {
    Err(match outcome {
        MergeOutcome::Done(value) => return Ok(value),
        MergeOutcome::NotFound => Failure::new(
            "worker_not_found",
            "Both Workers must be different Workers of this Worksite.",
        ),
        MergeOutcome::DraftsUnresolved(worker_ids) => Failure::with_details(
            "merge_drafts_unresolved",
            "A Worker has an unsaved draft.",
            serde_json::to_value(MergeDraftsUnresolvedDetails { worker_ids })
                .map_err(crate::Error::from)?,
        ),
        MergeOutcome::Stale => {
            Failure::new("merge_stale", "The Workers changed after the preview.")
        }
        MergeOutcome::DecisionsRequired => Failure::new(
            "merge_decisions_required",
            "Every conflict needs one decision.",
        ),
    })
}

/// Previews merging `absorbed_id` into `survivor_id`. Runs as a `change` action so a
/// stale/gone Worksite is refused instead of falling back.
pub(crate) fn preview_merge_action(ctx: &Ctx, input: PreviewMerge) -> Answer<MergePreview> {
    let active = active(ctx)?;
    if input.survivor_id.is_empty() || input.absorbed_id.is_empty() {
        return Err(invalid_merge("survivorId and absorbedId are required."));
    }
    refusal(preview_merge(
        ctx.db.conn(),
        active,
        &input.survivor_id,
        &input.absorbed_id,
    )?)
}

/// Commits merging `absorbed_id` into `survivor_id` against a preview `read_set`.
pub(crate) fn merge_workers(ctx: &Ctx, input: MergeWorkers) -> Answer<MergeCommitted> {
    let active = active(ctx)?;
    if input.survivor_id.is_empty() || input.absorbed_id.is_empty() || input.read_set.is_empty() {
        return Err(invalid_merge(
            "survivorId, absorbedId, readSet and decisions are required.",
        ));
    }
    let Some(decisions) = MergeDecisions::parse(&input.decisions) else {
        return Err(invalid_merge(
            "survivorId, absorbedId, readSet and decisions are required.",
        ));
    };
    refusal(commit_merge(
        ctx.db.conn(),
        active,
        &input.survivor_id,
        &input.absorbed_id,
        &input.read_set,
        &decisions,
        &ctx.ids,
    )?)
}
