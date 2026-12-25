//! What the app writes to the diagnostics log about a request or action: its method/name, the
//! route it matched, the status it got and the error code, and nothing else. See
//! [`crate::event_log`]. Also implements `readLogs`.

use crate::actions::{Answer, AppCtx, Reply};
use crate::event_log::{method_word, EventLog, Field, Level};
use crate::handle::{RecentLogs, Request, Response};

/// How many lines Copy recent logs takes.
const RECENT_LINES: usize = 200;

/// `readLogs`: the newest lines of the diagnostics log. A locked or broken database is when they
/// matter most, so it answers then too.
pub(crate) fn read_logs(ctx: &mut AppCtx, _: ()) -> Answer<RecentLogs> {
    Ok(RecentLogs {
        available: ctx.log.is_some(),
        lines: ctx
            .log
            .map(|log| log.recent(RECENT_LINES))
            .unwrap_or_default(),
    })
}

/// Logs one refused request. The locked answer is not a failure.
pub(crate) fn log_exchange(log: &EventLog, request: &Request, response: &Response) {
    let level = match response.status {
        423 => return,
        500.. => Level::Error,
        400..=499 => Level::Warn,
        _ => return,
    };
    let mut fields = vec![
        Field::word("method", method_word(&request.method)),
        Field::number("status", u64::from(response.status)),
    ];
    if let Some(code) = response.body.get("code").and_then(|code| code.as_str()) {
        fields.push(Field::code("code", code));
    }
    log.record(level, "request", &fields);
}

/// Logs one action: every save, and anything else only when it failed. A stored draft is not
/// worth a line: drafts save while the organizer types, and would push the rest out of the log.
/// `name` is the list's own spelling, so an unknown name is never echoed.
pub(crate) fn log_action(log: &EventLog, name: Option<&'static str>, saves: bool, reply: &Reply) {
    let code = match reply {
        Reply::Done { .. } => None,
        Reply::Failed(failure) => Some(failure.code),
    };
    let quiet_success = matches!(name, Some("saveDraft" | "deleteDraft"));
    if code == Some("database_locked") || (code.is_none() && (!saves || quiet_success)) {
        return;
    }
    let level = if code.is_some() {
        Level::Warn
    } else {
        Level::Info
    };
    let mut fields = vec![Field::word("name", name.unwrap_or("unknown"))];
    if let Some(code) = code {
        fields.push(Field::code("code", code));
    }
    log.record(level, "action", &fields);

    // A scheduled copy that could not be written answers Done with the failure in its value.
    if name == Some("runAutoBackup") {
        if let Reply::Done { value, .. } = reply {
            if value
                .pointer("/autoBackup/failure")
                .is_some_and(|failure| !failure.is_null())
            {
                log.record(Level::Warn, "auto_backup_failed", &[]);
            }
        }
    }
}
