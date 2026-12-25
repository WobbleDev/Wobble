//! What the app writes to the diagnostics log about a request or action: its method/name, the
//! route it matched, the status it got and the error code, and nothing else. See
//! [`crate::event_log`]. Also implements `readLogs`.

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::actions::{Answer, Ctx, Failure, Reply};
use crate::event_log::{method_word, route_of, EventLog, Field, Level};
use crate::handle::{RecentLogs, Request, Response};

/// Input of `readLogs`: optional `{ lines?: number }`, rejecting nulls, non-integers, and extras.
#[derive(Debug, Default, Deserialize)]
#[serde(try_from = "Map<String, Value>")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct ReadLogs {
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    lines: Option<usize>,
}

impl TryFrom<Map<String, Value>> for ReadLogs {
    type Error = &'static str;

    fn try_from(fields: Map<String, Value>) -> std::result::Result<Self, Self::Error> {
        let mut lines = None;
        for (key, value) in fields {
            match key.as_str() {
                "lines" => {
                    let count = value
                        .as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .ok_or("lines must be a non-negative integer.")?;
                    lines = Some(count);
                }
                _ => return Err("Unknown field."),
            }
        }
        Ok(Self { lines })
    }
}

fn read_recent_logs(log: Option<&EventLog>, input: Option<ReadLogs>) -> RecentLogs {
    let count = input.and_then(|input| input.lines).unwrap_or(200);
    let lines = log.map(|log| log.recent(count)).unwrap_or_default();
    RecentLogs {
        available: log.is_some(),
        lines,
    }
}

/// The newest lines of the diagnostics log (default 200, clamped to `1..=1000`).
pub(crate) fn read_logs(ctx: &Ctx, input: Option<ReadLogs>) -> Answer<RecentLogs> {
    Ok(read_recent_logs(ctx.log, input))
}

/// Answers `readLogs` directly from [`crate::handle::App::call`] in any boot state.
pub(crate) fn read_logs_from(log: Option<&EventLog>, input: Value) -> Reply {
    match serde_json::from_value::<Option<ReadLogs>>(input) {
        Ok(input) => Reply::Done {
            value: serde_json::to_value(read_recent_logs(log, input))
                .expect("RecentLogs serializes"),
            edit: None,
        },
        Err(_) => Reply::Failed(Failure::new("invalid_input", "The request is not valid.")),
    }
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
    let (route, id) = route_of(&request.path);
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
        Field::word("route", route),
        Field::number("status", u64::from(response.status)),
    ];
    if let Some(code) = response.body.get("code").and_then(|code| code.as_str()) {
        fields.push(Field::code("code", code));
    }
    if let Some(id) = id {
        fields.push(Field::id("id", id));
    }
    log.record(level, "request", &fields);
}

/// Logs one action: every save, and anything else only when it failed. `name` is the list's own
/// spelling, so an unknown name is never echoed.
pub(crate) fn log_action(log: &EventLog, name: Option<&'static str>, saves: bool, reply: &Reply) {
    let code = match reply {
        Reply::Done { .. } => None,
        Reply::Failed(failure) => Some(failure.code),
    };
    if code == Some("database_locked") || (code.is_none() && !saves) {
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
