//! The actions the page calls, each listed once in [`actions`]. One visitor over the list runs
//! the named action; another writes the TypeScript the page calls them with. A route that has
//! not moved here yet is still in `router.rs`.

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;

use crate::db::Db;
use crate::handlers::vocabulary;
use crate::id::IdSource;
use crate::request_worksite::resolve_named_worksite;
use crate::schema::Worksite;
use crate::{edits, Error};

/// Every action, once. A `read` changes nothing. A `save` runs inside [`edits::save_value`].
fn actions(a: &mut impl Actions) {
    a.read("listAgitations", vocabulary::list_agitations);
    a.save("addAgitation", vocabulary::add_agitation);
    a.save("saveAgitations", vocabulary::save_agitations);
    a.read("listLanguages", vocabulary::list_languages);
    a.save("addLanguage", vocabulary::add_language);
    a.save("saveLanguages", vocabulary::save_languages);
}

#[cfg(not(feature = "ts"))]
pub(crate) trait Input: DeserializeOwned {}
#[cfg(not(feature = "ts"))]
impl<T: DeserializeOwned> Input for T {}
#[cfg(not(feature = "ts"))]
pub(crate) trait Output: Serialize {}
#[cfg(not(feature = "ts"))]
impl<T: Serialize> Output for T {}

#[cfg(feature = "ts")]
pub(crate) trait Input: DeserializeOwned + ts_rs::TS + 'static {}
#[cfg(feature = "ts")]
impl<T: DeserializeOwned + ts_rs::TS + 'static> Input for T {}
#[cfg(feature = "ts")]
pub(crate) trait Output: Serialize + ts_rs::TS + 'static {}
#[cfg(feature = "ts")]
impl<T: Serialize + ts_rs::TS + 'static> Output for T {}

pub(crate) type Run<I, O> = fn(&Ctx, I) -> Answer<O>;
pub(crate) type Answer<T> = Result<T, Failure>;

pub(crate) trait Actions {
    fn read<I: Input, O: Output>(&mut self, name: &'static str, run: Run<I, O>);
    fn save<I: Input, O: Output>(&mut self, name: &'static str, run: Run<I, O>);
}

/// What an action works with. `worksite` is the Active Worksite, which a save always has.
pub(crate) struct Ctx<'a> {
    pub db: &'a Db,
    pub worksite: Option<Worksite>,
    pub ids: Ids<'a>,
}

/// The host's ids, sized so that they pass to the persistence functions.
pub(crate) struct Ids<'a>(&'a dyn IdSource);

impl IdSource for Ids<'_> {
    fn next_id(&self) -> String {
        self.0.next_id()
    }
}

/// One call from the page.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Call {
    pub action: String,
    #[serde(default)]
    pub input: Value,
    /// The Worksite the page chose, if it has chosen one.
    #[serde(default)]
    pub worksite: Option<String>,
    /// The language the organizer is writing in.
    #[serde(default)]
    pub locale: Option<String>,
}

/// Why an action was refused or failed.
#[derive(Debug, Serialize)]
pub struct Failure {
    pub code: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

impl Failure {
    pub(crate) fn new(code: &'static str, message: &str) -> Self {
        Self {
            code,
            message: message.to_owned(),
            details: None,
        }
    }
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::new(error.code().unwrap_or("unexpected"), &error.to_string())
    }
}

/// The answer to a [`Call`].
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Reply {
    /// `edit` is the number Undo takes, or null when there is nothing to undo.
    Done {
        value: Value,
        edit: Option<u64>,
    },
    Failed(Failure),
}

/// What an action or a route does to the data, which decides what Sync does around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    Read,
    /// Changes the Worksite it names, which Sync then has to send.
    Save,
    /// Replaces or destroys stored data, so Sync pauses around it.
    ReplacesData,
    /// Opens the database, so Sync starts after it.
    Unlocks,
}

/// The effect of a route that is not an action yet. Its mark moves to the list when it does.
pub fn route_effect(method: &str, path: &str) -> Effect {
    match (method, path) {
        ("POST", "/api/boot-unlock" | "/api/boot-create") => Effect::Unlocks,
        ("POST", "/api/restore" | "/api/boot-change-passphrase" | "/api/erase")
        | ("DELETE", "/api/worksite") => Effect::ReplacesData,
        ("GET", _) => Effect::Read,
        _ => Effect::Save,
    }
}

struct Find<'a> {
    name: &'a str,
    found: Option<(&'static str, Effect)>,
}

impl Find<'_> {
    fn see(&mut self, name: &'static str, effect: Effect) {
        if name == self.name {
            self.found = Some((name, effect));
        }
    }
}

impl Actions for Find<'_> {
    fn read<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
        self.see(name, Effect::Read);
    }
    fn save<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
        self.see(name, Effect::Save);
    }
}

fn find(list: impl FnOnce(&mut Find), name: &str) -> Option<(&'static str, Effect)> {
    let mut find = Find { name, found: None };
    list(&mut find);
    find.found
}

/// The effect of the named action, or None when there is no such action.
pub fn action_effect(name: &str) -> Option<Effect> {
    find(|a| actions(a), name).map(|(_, effect)| effect)
}

/// The name as the list spells it, which is safe to log: it is never the caller's text.
pub(crate) fn listed_name(name: &str) -> Option<&'static str> {
    find(|a| actions(a), name).map(|(name, _)| name)
}

/// Runs one action on the open database.
pub fn call(db: &Db, call: Call, ids: &dyn IdSource) -> Reply {
    dispatch(actions, db, call, ids)
}

struct Dispatch<'a> {
    db: &'a Db,
    call: Call,
    ids: &'a dyn IdSource,
    reply: Option<Reply>,
}

fn dispatch<'a>(
    list: impl FnOnce(&mut Dispatch<'a>),
    db: &'a Db,
    call: Call,
    ids: &'a dyn IdSource,
) -> Reply {
    let mut dispatch = Dispatch {
        db,
        call,
        ids,
        reply: None,
    };
    list(&mut dispatch);
    dispatch.reply.unwrap_or_else(|| {
        Reply::Failed(Failure::new("unknown_action", "There is no such action."))
    })
}

impl<'a> Dispatch<'a> {
    fn context(&self, saves: bool) -> Answer<Ctx<'a>> {
        // A save that names a Worksite which is gone must not land in another one.
        let worksite =
            resolve_named_worksite(self.db.conn(), self.call.worksite.as_deref(), !saves)?;
        if saves && worksite.is_none() {
            return Err(Failure::new(
                "no_active_worksite",
                "There is no Active Worksite.",
            ));
        }
        Ok(Ctx {
            db: self.db,
            worksite,
            ids: Ids(self.ids),
        })
    }

    fn input<I: Input>(&mut self) -> Answer<I> {
        serde_json::from_value(self.call.input.take())
            .map_err(|_| Failure::new("invalid_input", "The request is not valid."))
    }
}

fn answer<O: Output>(answer: Answer<(O, Option<u64>)>) -> Reply {
    let value = answer.and_then(|(output, edit)| {
        let value = serde_json::to_value(output).map_err(Error::from)?;
        Ok(Reply::Done { value, edit })
    });
    value.unwrap_or_else(Reply::Failed)
}

impl Actions for Dispatch<'_> {
    fn read<I: Input, O: Output>(&mut self, name: &'static str, run: Run<I, O>) {
        if name != self.call.action {
            return;
        }
        let done = self.context(false).and_then(|ctx| {
            let input = self.input()?;
            Ok((run(&ctx, input)?, None))
        });
        self.reply = Some(answer(done));
    }

    fn save<I: Input, O: Output>(&mut self, name: &'static str, run: Run<I, O>) {
        if name != self.call.action {
            return;
        }
        let done = self.context(true).and_then(|ctx| {
            let input = self.input()?;
            let locale = self.call.locale.as_deref().map(str::trim);
            let locale = locale.filter(|locale| !locale.is_empty()).unwrap_or("en");
            edits::save_value(ctx.db, locale, || run(&ctx, input))
        });
        self.reply = Some(answer(done));
    }
}

#[cfg(any(test, feature = "test-fixtures"))]
pub mod fixtures;

/// Writes `core.ts` next to the generated types. `npm run gen:types` runs it.
#[cfg(all(test, feature = "ts"))]
mod typescript;

#[cfg(test)]
#[path = "actions_tests.rs"]
mod tests;
