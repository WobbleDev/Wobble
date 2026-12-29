//! What the app writes to the diagnostics log about an action: its name and the error code, and
//! nothing else. See [`crate::event_log`]. Also implements `readLogs`.

use crate::actions::{Answer, AppCtx, Reply};
use crate::event_log::{EventLog, Field, Level};
use crate::handle::RecentLogs;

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

/// Whether the app or its data is at fault, and not what was asked.
fn is_fault(code: &str) -> bool {
    matches!(
        code,
        "database"
            | "stored_data_invalid"
            | "unexpected"
            | "database_recovery_required"
            | "boot_io_error"
            | "backup_failed"
            | "restore_failed"
            | "erase_failed"
    )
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
    if matches!(
        code,
        Some(crate::key::BOOT_LOCKED_CODE | crate::key::APP_LOCKED_CODE)
    ) || (code.is_none() && (!saves || quiet_success))
    {
        return;
    }
    let level = match code {
        None => Level::Info,
        Some(code) if is_fault(code) => Level::Error,
        Some(_) => Level::Warn,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Failure;

    #[test]
    fn a_fault_is_an_error_a_refusal_a_warning_and_a_save_information() {
        let dir = std::path::PathBuf::from(crate::test_support::temp_db_path("log-levels"));
        let _ = std::fs::remove_dir_all(&dir);
        let log = EventLog::new(&dir);
        let failed = |code| Reply::Failed(Failure::new(code, "Zed Example is not in the log."));
        let saved = Reply::Done {
            value: serde_json::Value::Null,
            edit: None,
        };
        log_action(&log, Some("editWorker"), true, &failed("database"));
        log_action(&log, Some("backUp"), true, &failed("backup_failed"));
        log_action(&log, Some("editWorker"), true, &failed("invalid_worker"));
        log_action(&log, Some("editWorker"), true, &saved);
        // Waiting for the passphrase is not a failure.
        log_action(
            &log,
            Some("editWorker"),
            true,
            &failed(crate::key::BOOT_LOCKED_CODE),
        );

        let lines = log.recent(10);
        let without_time: Vec<_> = lines.iter().map(|line| &line[21..]).collect();
        assert_eq!(
            without_time,
            [
                "ERROR action name=editWorker code=database",
                "ERROR action name=backUp code=backup_failed",
                "WARN action name=editWorker code=invalid_worker",
                "INFO action name=editWorker",
            ]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
