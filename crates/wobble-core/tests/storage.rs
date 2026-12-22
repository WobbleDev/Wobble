//! Storage, SQLite feature, path handling, and upgrade-backup integration tests.

#[path = "common/mod.rs"]
mod common;

#[path = "storage/open_database_paths.rs"]
mod open_database_paths;
#[path = "storage/sqlite_features.rs"]
mod sqlite_features;
#[path = "storage/upgrade_backup.rs"]
mod upgrade_backup;
