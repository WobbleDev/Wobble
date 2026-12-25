//! The Worker merge actions: preview and commit. Undo is the shared `undo` action.

use serde::{Deserialize, Serialize};

use crate::actions::{Answer, Ctx, Failure};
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
    pub decisions: MergeDecisions,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct MergeDraftsUnresolvedDetails {
    pub worker_ids: Vec<String>,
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

/// Previews merging `absorbed_id` into `survivor_id`. A `change`, though it writes nothing, so
/// that a Worksite that is gone is refused; a `read` would fall back to the first one.
pub(crate) fn preview_merge_action(ctx: &Ctx, input: PreviewMerge) -> Answer<MergePreview> {
    refusal(preview_merge(
        ctx.db.conn(),
        ctx.active()?,
        &input.survivor_id,
        &input.absorbed_id,
    )?)
}

/// Commits merging `absorbed_id` into `survivor_id` against a preview's `read_set`.
pub(crate) fn merge_workers(ctx: &Ctx, input: MergeWorkers) -> Answer<MergeCommitted> {
    refusal(commit_merge(
        ctx.db.conn(),
        ctx.active()?,
        &input.survivor_id,
        &input.absorbed_id,
        &input.read_set,
        &input.decisions,
        &ctx.ids,
    )?)
}
