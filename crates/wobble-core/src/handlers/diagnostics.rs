//! What the app writes to the diagnostics log about a request or action: its method/name, the
//! route it matched, the status it got and the error code, and nothing else. See
//! [`crate::event_log`]. Also implements `readLogs`.

use crate::actions::{answer, Answer, Ctx, Reply};
use crate::event_log::{method_word, route_of, EventLog, Field, Level};
use crate::handle::{RecentLogs, Request, Response};

/// How many lines Copy recent logs takes.
const RECENT_LINES: usize = 200;

/// `readLogs`: the newest lines of the diagnostics log.
pub(crate) fn read_logs(log: Option<&EventLog>) -> Reply {
    answer(Ok((
        RecentLogs {
            available: log.is_some(),
            lines: log.map(|log| log.recent(RECENT_LINES)).unwrap_or_default(),
        },
        None,
    )))
}

pub(crate) fn no_logs(_: &Ctx, _: ()) -> Answer<RecentLogs> {
    Ok(RecentLogs {
        available: false,
        lines: Vec::new(),
    })
}

/// The routes that change what the installation holds or how it is protected. Each is logged
/// whatever the outcome, so a support reader sees that a Restore ran, and how it ended.
const LIFECYCLE: [(&str, &str); 5] = [
    ("POST", "/api/boot-create"),
    ("POST", "/api/boot-unlock"),
    ("POST", "/api/boot-change-passphrase"),
    ("POST", "/api/restore"),
    ("POST", "/api/erase"),
];

/// Logs one answered request, if it is worth a line: a lifecycle route always, anything else
/// only when it failed. The locked answer a boot screen gets for every poll is not a failure.
pub(crate) fn log_exchange(log: &EventLog, request: &Request, response: &Response) {
    let lifecycle = LIFECYCLE
        .iter()
        .any(|(method, path)| *method == request.method && *path == request.path);
    let failed = response.status >= 400 && response.status != 423;
    if !lifecycle && !failed {
        return;
    }
    let level = match response.status {
        500.. => Level::Error,
        400..=499 => Level::Warn,
        _ => Level::Info,
    };
    let mut fields = vec![
        Field::word("method", method_word(&request.method)),
        Field::word("route", route_of(&request.path)),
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
