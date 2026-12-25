//! What each action does, one module per resource. [`crate::actions`] lists them; each reads its
//! typed input, calls persistence or the service, and answers a typed value.

pub(crate) mod attributes;
pub(crate) mod auto_backup;
pub(crate) mod backup;
pub(crate) mod configuration;
pub(crate) mod data;
pub(crate) mod datasets;
pub(crate) mod diagnostics;
pub(crate) mod drafts;
pub(crate) mod runtime;
pub(crate) mod settings;
pub(crate) mod undo;
pub(crate) mod views;
pub(crate) mod vocabulary;
pub(crate) mod worker_merge;
pub(crate) mod workers;
pub(crate) mod worksite;
