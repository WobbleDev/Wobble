//! Request and id-source helpers for the tests that drive the real request boundary.
#![allow(dead_code)]

use serde_json::Value;
#[allow(unused_imports)] // not every test target builds requests
pub use wobble_core::actions::fixtures::request;
use wobble_core::actions::{Call, Reply};
use wobble_core::handle::App;
use wobble_core::id::IdSource;

/// An id source that fails the test the moment a preview consumes one.
pub struct NoIds;

impl IdSource for NoIds {
    fn next_id(&self) -> String {
        panic!("the preview consumed an id");
    }
}

/// What an action that must succeed answers.
pub fn run(
    app: &App,
    action: &str,
    input: Value,
    worksite: Option<&str>,
    ids: &impl IdSource,
) -> Value {
    let call = Call {
        action: action.to_owned(),
        input,
        worksite: worksite.map(str::to_owned),
        locale: None,
    };
    match app.call(call, ids) {
        Reply::Done { value, .. } => value,
        Reply::Failed(failure) => panic!("{action} failed: {failure:?}"),
    }
}

/// The named Worksite as the screens load it, or the first one when none is named.
pub fn load_dataset(app: &App, worksite: Option<&str>, ids: &impl IdSource) -> Value {
    run(app, "loadDataset", Value::Null, worksite, ids)
}
