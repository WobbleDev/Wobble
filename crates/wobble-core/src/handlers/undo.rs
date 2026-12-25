//! The Undo action: puts back what one saved edit changed. The reply counts the parts restored
//! and kept: one part for each Worker of a bulk change, one for any other edit.

use serde::Deserialize;

use crate::actions::{Answer, Ctx, Failure};
use crate::edits::{self, Undone};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct Undo {
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub edit: u64,
}

pub(crate) fn undo(ctx: &Ctx, input: Undo) -> Answer<Undone> {
    edits::undo(ctx.db, &ctx.locale, input.edit)?
        .ok_or_else(|| Failure::new("undo_expired", "This edit can no longer be undone."))
}
