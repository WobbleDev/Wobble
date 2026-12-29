//! The settings actions: read the typed registry, change one setting at a time, and reset.

use serde::Deserialize;
use serde_json::json;

use crate::actions::{Answer, Ctx, Failure};
use crate::app_settings::{
    get_app_settings, reset_app_settings, save_app_settings, AppSettings, AppSettingsUpdate,
};

const INVALID_SETTING_MESSAGE: &str = "The setting value is invalid.";

/// One setting to save. The externally tagged enum accepts an object with exactly one known key
/// and a value of the expected JSON type.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) enum SaveSettings {
    #[cfg_attr(feature = "ts", ts(type = "'system' | 'light' | 'dark'"))]
    Theme(String),
    #[cfg_attr(feature = "ts", ts(type = "'compact' | 'standard' | 'comfortable'"))]
    Density(String),
    #[cfg_attr(feature = "ts", ts(type = "'system' | 'reduce' | 'full'"))]
    ReduceMotion(String),
    IncreaseContrast(bool),
    ColorBlindAssessments(bool),
    #[cfg_attr(feature = "ts", ts(type = "'100' | '110' | '125' | '150'"))]
    TextSize(String),
    RememberWindow(bool),
    #[cfg_attr(feature = "ts", ts(type = "'system' | 'dmy' | 'mdy' | 'iso'"))]
    DateFormat(String),
    #[cfg_attr(feature = "ts", ts(type = "'system' | '12' | '24'"))]
    TimeFormat(String),
    #[cfg_attr(feature = "ts", ts(type = "'system' | 'en' | 'es-419'"))]
    Language(String),
    #[cfg_attr(feature = "ts", ts(type = "'off' | '1' | '5' | '15' | '30' | '60'"))]
    AutoLockIdle(String),
    LockOnSleep(bool),
    TouchIdUnlock(bool),
}

impl From<SaveSettings> for AppSettingsUpdate {
    fn from(input: SaveSettings) -> Self {
        let (key, value) = match input {
            SaveSettings::Theme(v) => ("theme", json!(v)),
            SaveSettings::Density(v) => ("density", json!(v)),
            SaveSettings::ReduceMotion(v) => ("reduceMotion", json!(v)),
            SaveSettings::IncreaseContrast(v) => ("increaseContrast", json!(v)),
            SaveSettings::ColorBlindAssessments(v) => ("colorBlindAssessments", json!(v)),
            SaveSettings::TextSize(v) => ("textSize", json!(v)),
            SaveSettings::RememberWindow(v) => ("rememberWindow", json!(v)),
            SaveSettings::DateFormat(v) => ("dateFormat", json!(v)),
            SaveSettings::TimeFormat(v) => ("timeFormat", json!(v)),
            SaveSettings::Language(v) => ("language", json!(v)),
            SaveSettings::AutoLockIdle(v) => ("autoLockIdle", json!(v)),
            SaveSettings::LockOnSleep(v) => ("lockOnSleep", json!(v)),
            SaveSettings::TouchIdUnlock(v) => ("touchIdUnlock", json!(v)),
        };
        Self {
            key: key.to_owned(),
            value,
        }
    }
}

/// Every registered setting, with defaults for anything not stored.
pub(crate) fn read_settings(ctx: &Ctx, _: ()) -> Answer<AppSettings> {
    Ok(get_app_settings(ctx.db.conn())?)
}

/// Writes the one supplied setting and returns the fresh settings.
pub(crate) fn save_settings(ctx: &Ctx, input: SaveSettings) -> Answer<AppSettings> {
    let update = AppSettingsUpdate::from(input);
    if update.encode().is_none() {
        return Err(Failure::new("invalid_input", INVALID_SETTING_MESSAGE));
    }
    Ok(save_app_settings(ctx.db.conn(), &update)?)
}

/// Deletes every settings row and returns the fresh defaults.
/// Worksites, Workers and the Active Worksite are untouched.
pub(crate) fn reset_settings(ctx: &Ctx, _: ()) -> Answer<AppSettings> {
    Ok(reset_app_settings(ctx.db.conn())?)
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::actions::{call, Call, Reply};
    use crate::app_settings::AppSettings;
    use crate::db::Db;
    use crate::id::CounterId;
    use crate::test_support::seeded;
    use crate::worksite_persistence::{delete_worksite, list_worksites};

    fn send(db: &Db, ids: &CounterId, action: &str, input: Value) -> Value {
        serde_json::to_value(call(
            db,
            Call {
                action: action.to_owned(),
                input,
                worksite: None,
                locale: None,
            },
            ids,
        ))
        .unwrap()
    }

    fn default_value() -> Value {
        serde_json::to_value(AppSettings::default()).unwrap()
    }

    fn stored_rows(db: &Db) -> i64 {
        db.conn()
            .query_row("SELECT COUNT(*) FROM app_settings", [], |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn read_and_save_settings_update_one_setting_only() {
        let (db, ids) = seeded();

        let reply = send(&db, &ids, "readSettings", Value::Null);
        assert_eq!(reply["value"], default_value());
        assert_eq!(reply["edit"], Value::Null);

        let reply = send(&db, &ids, "saveSettings", json!({ "theme": "dark" }));
        assert_eq!(reply["value"]["theme"], json!("dark"));
        assert_eq!(reply["value"]["density"], json!("standard"));
        assert_eq!(reply["edit"], Value::Null);
    }

    #[test]
    fn save_settings_accepts_every_registered_key_at_its_own_typed_value() {
        let (db, ids) = seeded();

        for (key, value) in [
            ("theme", json!("light")),
            ("density", json!("comfortable")),
            ("reduceMotion", json!("reduce")),
            ("increaseContrast", json!(true)),
            ("colorBlindAssessments", json!(true)),
            ("textSize", json!("125")),
            ("rememberWindow", json!(false)),
            ("dateFormat", json!("iso")),
            ("timeFormat", json!("24")),
            ("language", json!("es-419")),
            ("autoLockIdle", json!("15")),
            ("lockOnSleep", json!(false)),
            ("touchIdUnlock", json!(true)),
        ] {
            let reply = send(&db, &ids, "saveSettings", json!({ key: value }));
            assert_eq!(reply["value"][key], value, "{key}: {reply}");
        }
    }

    #[test]
    fn save_settings_rejects_bad_shapes_two_keys_and_unknown_values() {
        let (db, ids) = seeded();

        for input in [
            json!([]),
            json!(42),
            json!(null),
            json!("theme"),
            json!({ "theme": "dark", "density": "compact" }),
            json!({}),
            json!({ "volume": 1 }),
            json!({ "increaseContrast": "true" }),
            json!({ "increaseContrast": 1 }),
            json!({ "textSize": 125 }),
        ] {
            let reply = send(&db, &ids, "saveSettings", input.clone());
            assert_eq!(reply["code"], json!("invalid_input"), "{input}: {reply}");
            assert!(reply.get("value").is_none(), "{input}");
        }

        for input in [
            json!({ "theme": "sepia" }),
            json!({ "density": "cozy" }),
            json!({ "language": "fr" }),
            json!({ "language": "es" }),
            json!({ "language": "en-US" }),
            json!({ "autoLockIdle": "2" }),
            json!({ "autoLockIdle": "never" }),
        ] {
            let reply = send(&db, &ids, "saveSettings", input.clone());
            assert_eq!(reply["code"], json!("invalid_input"), "{input}: {reply}");
            assert_eq!(reply["message"], json!(INVALID_SETTING_MESSAGE), "{input}");
        }

        let reply = send(&db, &ids, "readSettings", Value::Null);
        assert_eq!(reply["value"], default_value());
    }

    #[test]
    fn read_settings_repairs_invalid_stored_values_with_defaults() {
        let (db, ids) = seeded();
        db.conn()
            .execute(
                "INSERT INTO app_settings (key, value) VALUES ('theme', 'sepia') \
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [],
            )
            .unwrap();
        db.conn()
            .execute(
                "INSERT INTO app_settings (key, value) VALUES ('unknownSetting', 'value')",
                [],
            )
            .unwrap();

        let reply = send(&db, &ids, "readSettings", Value::Null);
        assert_eq!(reply["value"], default_value());
    }

    /// Settings belong to the installation, so a Worksite that is gone changes nothing.
    #[test]
    fn settings_save_with_a_missing_worksite_or_none() {
        let (db, ids) = seeded();
        for worksite in list_worksites(db.conn()).unwrap() {
            delete_worksite(db.conn(), &worksite.id).unwrap();
        }
        for (worksite, theme) in [(Some("gone"), "dark"), (None, "light")] {
            let saved = call(
                &db,
                Call {
                    action: "saveSettings".to_owned(),
                    input: json!({ "theme": theme }),
                    worksite: worksite.map(str::to_owned),
                    locale: None,
                },
                &ids,
            );
            assert!(matches!(saved, Reply::Done { .. }), "{saved:?}");
            assert_eq!(get_app_settings(db.conn()).unwrap().theme, theme);
        }
    }

    #[test]
    fn reset_settings_resets_the_registry_and_keeps_the_data() {
        let (db, ids) = seeded();
        let worksites: i64 = db
            .conn()
            .query_row("SELECT COUNT(*) FROM worksites", [], |row| row.get(0))
            .unwrap();

        for input in [
            json!({ "theme": "dark" }),
            json!({ "density": "compact" }),
            json!({ "increaseContrast": true }),
            json!({ "autoLockIdle": "5" }),
            json!({ "lockOnSleep": false }),
            json!({ "touchIdUnlock": true }),
        ] {
            let reply = send(&db, &ids, "saveSettings", input);
            assert!(reply.get("value").is_some(), "{reply}");
        }
        assert!(stored_rows(&db) >= 2);

        let reply = send(&db, &ids, "resetSettings", Value::Null);
        assert_eq!(reply["value"], default_value());
        assert_eq!(reply["edit"], Value::Null);
        assert_eq!(stored_rows(&db), 0);
        assert_eq!(
            db.conn()
                .query_row("SELECT COUNT(*) FROM worksites", [], |row| {
                    row.get::<_, i64>(0)
                })
                .unwrap(),
            worksites
        );

        let reply = send(&db, &ids, "readSettings", Value::Null);
        assert_eq!(reply["value"], default_value());
    }
}
