//! The actions the page calls, each listed once in [`actions`]. One visitor over the list runs
//! the named action; another writes the TypeScript the page calls them with. A route that has
//! not moved here yet is still in `router.rs`.

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;

use crate::db::Db;
use crate::handle;
use crate::handlers::{data, vocabulary};
use crate::id::IdSource;
use crate::key::{BootState, Secret, LOCKED_MESSAGE};
use crate::request_worksite::resolve_named_worksite;
use crate::schema::Worksite;
use crate::sync;
use crate::{edits, Error};

/// Every action, once. How it is listed decides what Sync does around it:
/// - `boot_read` reads start-up state without opening the database.
/// - `unlock` creates, converts, or opens the database.
/// - `swap` changes the passphrase or replaces the open encrypted database.
/// - `read` changes nothing.
/// - `save` edits the Worksite inside [`edits::save_value`], so Undo and Sync both get it.
/// - `change` writes in its own transaction (Undo itself, a new Worksite, settings, a backup).
///   It runs without a Worksite too, so one that needs it refuses for itself.
/// - `replace` replaces or destroys stored data. Sync pauses, and nothing before it can be undone.
fn actions(a: &mut impl Actions) {
    a.boot_read("bootStatus", handle::boot_status);
    a.unlock("createData", handle::create_data);
    a.unlock("unlock", handle::unlock);
    a.swap("changePassphrase", handle::change_passphrase);
    a.swap("restore", handle::restore);
    a.replace("erase", data::erase);
    a.read("syncAccount", sync::api::read_account);
    a.read("syncStatus", sync::api::read_status);
    a.change("sync", sync::api::run_command);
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

pub(crate) struct AppCtx<'a> {
    pub state: &'a mut handle::AppState,
    pub path: &'a str,
}

pub(crate) type BootRun<I, O> = fn(&mut AppCtx, I) -> Answer<O>;
pub(crate) type Run<I, O> = fn(&Ctx, I) -> Answer<O>;
pub(crate) type Answer<T> = Result<T, Failure>;

pub(crate) trait Actions {
    fn boot_read<I: Input, O: Output>(&mut self, name: &'static str, run: BootRun<I, O>);
    fn unlock<I: Input, O: Output>(&mut self, name: &'static str, run: BootRun<I, O>);
    fn swap<I: Input, O: Output>(&mut self, name: &'static str, run: BootRun<I, O>);
    fn read<I: Input, O: Output>(&mut self, name: &'static str, run: Run<I, O>);
    fn save<I: Input, O: Output>(&mut self, name: &'static str, run: Run<I, O>);
    fn change<I: Input, O: Output>(&mut self, name: &'static str, run: Run<I, O>);
    fn replace<I: Input, O: Output>(&mut self, name: &'static str, run: Run<I, O>);
}

/// What an action works with. `worksite` is the Active Worksite, which a `save` always has. In a
/// `change` or `replace` it is None when the page named one that is gone.
pub(crate) struct Ctx<'a> {
    pub db: &'a Db,
    pub secret: Option<&'a Secret>,
    pub worksite: Option<Worksite>,
    /// The language the organizer is writing in, "en" when the call names none.
    pub locale: String,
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

fn zeroize_value(value: &mut Value) {
    use zeroize::Zeroize;
    match value {
        Value::String(s) => s.zeroize(),
        Value::Array(items) => {
            for item in items {
                zeroize_value(item);
            }
        }
        Value::Object(map) => {
            for (_, v) in map.iter_mut() {
                zeroize_value(v);
            }
        }
        _ => {}
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        zeroize_value(&mut self.input);
    }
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

    pub(crate) fn with_details(code: &'static str, message: &str, details: Value) -> Self {
        Self {
            code,
            message: message.to_owned(),
            details: Some(details),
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
        ("DELETE", "/api/worksite") => Effect::ReplacesData,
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
    fn boot_read<I: Input, O: Output>(&mut self, name: &'static str, _: BootRun<I, O>) {
        self.see(name, Effect::Read);
    }
    fn unlock<I: Input, O: Output>(&mut self, name: &'static str, _: BootRun<I, O>) {
        self.see(name, Effect::Unlocks);
    }
    fn swap<I: Input, O: Output>(&mut self, name: &'static str, _: BootRun<I, O>) {
        self.see(name, Effect::ReplacesData);
    }
    fn read<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
        self.see(name, Effect::Read);
    }
    fn save<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
        self.see(name, Effect::Save);
    }
    fn change<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
        self.see(name, Effect::Save);
    }
    fn replace<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
        self.see(name, Effect::ReplacesData);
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
    call_with_secret(db, None, call, ids)
}

/// Runs one action on the open database with an optional installation secret.
pub(crate) fn call_with_secret(
    db: &Db,
    secret: Option<&Secret>,
    call: Call,
    ids: &dyn IdSource,
) -> Reply {
    dispatch(actions, db, secret, call, ids)
}

/// Runs one action against the application state, enforcing lock/recovery gating by action kind.
pub(crate) fn call_app(
    state: &mut handle::AppState,
    path: &str,
    call: Call,
    ids: &dyn IdSource,
) -> Reply {
    let mut app_dispatch = AppDispatch {
        state,
        path,
        call,
        reply: None,
    };
    actions(&mut app_dispatch);
    if let Some(reply) = app_dispatch.reply {
        return reply;
    }
    match app_dispatch.state {
        handle::AppState::Unavailable(BootState::Locked { .. }) => {
            Reply::Failed(Failure::new(crate::key::BOOT_LOCKED_CODE, LOCKED_MESSAGE))
        }
        handle::AppState::Unavailable(_) => Reply::Failed(Failure::new(
            "database_recovery_required",
            "Database recovery is required.",
        )),
        handle::AppState::Legacy(Err(error)) => Reply::Failed(Failure::new(
            error.code().unwrap_or("unexpected"),
            &error.to_string(),
        )),
        handle::AppState::Legacy(Ok(db)) => dispatch(actions, db, None, app_dispatch.call, ids),
        handle::AppState::Encrypted(opened) => match opened.db() {
            Ok(db) => dispatch(actions, db, Some(opened.secret()), app_dispatch.call, ids),
            Err(_) => Reply::Failed(Failure::new(
                "database_recovery_required",
                "Database recovery is required.",
            )),
        },
    }
}

struct AppDispatch<'a> {
    state: &'a mut handle::AppState,
    path: &'a str,
    call: Call,
    reply: Option<Reply>,
}

impl AppDispatch<'_> {
    fn input<I: Input>(&self) -> Answer<I> {
        I::deserialize(&self.call.input)
            .map_err(|_| Failure::new("invalid_input", "The request is not valid."))
    }

    fn locked_or_recovery(&self) -> Reply {
        match &*self.state {
            handle::AppState::Unavailable(BootState::Locked { .. }) => {
                Reply::Failed(Failure::new(crate::key::BOOT_LOCKED_CODE, LOCKED_MESSAGE))
            }
            handle::AppState::Unavailable(_) => Reply::Failed(Failure::new(
                "database_recovery_required",
                "Database recovery is required.",
            )),
            handle::AppState::Legacy(Err(error)) => Reply::Failed(Failure::new(
                error.code().unwrap_or("unexpected"),
                &error.to_string(),
            )),
            handle::AppState::Legacy(Ok(_)) => {
                Reply::Failed(Failure::new(crate::key::BOOT_LOCKED_CODE, LOCKED_MESSAGE))
            }
            handle::AppState::Encrypted(_) => Reply::Failed(Failure::new(
                "database_recovery_required",
                "Database recovery is required.",
            )),
        }
    }
}

impl Actions for AppDispatch<'_> {
    fn boot_read<I: Input, O: Output>(&mut self, name: &'static str, run: BootRun<I, O>) {
        if name != self.call.action {
            return;
        }
        let done = self.input::<I>().and_then(|input| {
            let mut ctx = AppCtx {
                state: self.state,
                path: self.path,
            };
            Ok((run(&mut ctx, input)?, None))
        });
        self.reply = Some(answer(done));
    }

    fn unlock<I: Input, O: Output>(&mut self, name: &'static str, run: BootRun<I, O>) {
        if name != self.call.action {
            return;
        }
        let done = self.input::<I>().and_then(|input| {
            let mut ctx = AppCtx {
                state: self.state,
                path: self.path,
            };
            Ok((run(&mut ctx, input)?, None))
        });
        self.reply = Some(answer(done));
    }

    fn swap<I: Input, O: Output>(&mut self, name: &'static str, run: BootRun<I, O>) {
        if name != self.call.action {
            return;
        }
        let encrypted_open = matches!(
            self.state,
            handle::AppState::Encrypted(opened) if opened.db().is_ok()
        );
        if !encrypted_open {
            self.reply = Some(self.locked_or_recovery());
            return;
        }
        let done = self.input::<I>().and_then(|input| {
            let mut ctx = AppCtx {
                state: self.state,
                path: self.path,
            };
            Ok((run(&mut ctx, input)?, None))
        });
        self.reply = Some(answer(done));
    }

    fn read<I: Input, O: Output>(&mut self, _: &'static str, _: Run<I, O>) {}
    fn save<I: Input, O: Output>(&mut self, _: &'static str, _: Run<I, O>) {}
    fn change<I: Input, O: Output>(&mut self, _: &'static str, _: Run<I, O>) {}
    fn replace<I: Input, O: Output>(&mut self, _: &'static str, _: Run<I, O>) {}
}

struct Dispatch<'a> {
    db: &'a Db,
    secret: Option<&'a Secret>,
    call: Call,
    ids: &'a dyn IdSource,
    reply: Option<Reply>,
}

fn dispatch<'a>(
    list: impl FnOnce(&mut Dispatch<'a>),
    db: &'a Db,
    secret: Option<&'a Secret>,
    call: Call,
    ids: &'a dyn IdSource,
) -> Reply {
    let mut dispatch = Dispatch {
        db,
        secret,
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
    fn context(&self, is_read: bool) -> Answer<Ctx<'a>> {
        let locale = self.call.locale.as_deref().map(str::trim);
        let locale = locale.filter(|locale| !locale.is_empty()).unwrap_or("en");
        Ok(Ctx {
            db: self.db,
            secret: self.secret,
            // A write that names a Worksite which is gone must not land in another one.
            worksite: resolve_named_worksite(
                self.db.conn(),
                self.call.worksite.as_deref(),
                is_read,
            )?,
            locale: locale.to_owned(),
            ids: Ids(self.ids),
        })
    }

    fn input<I: Input>(&mut self) -> Answer<I> {
        I::deserialize(&self.call.input)
            .map_err(|_| Failure::new("invalid_input", "The request is not valid."))
    }

    fn write<I: Input, O: Output>(&mut self, run: Run<I, O>) -> Reply {
        let _guard = edits::guard(self.db.conn());
        answer(self.context(false).and_then(|ctx| {
            let input = self.input()?;
            Ok((run(&ctx, input)?, None))
        }))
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
    fn boot_read<I: Input, O: Output>(&mut self, _: &'static str, _: BootRun<I, O>) {}
    fn unlock<I: Input, O: Output>(&mut self, _: &'static str, _: BootRun<I, O>) {}
    fn swap<I: Input, O: Output>(&mut self, _: &'static str, _: BootRun<I, O>) {}

    fn read<I: Input, O: Output>(&mut self, name: &'static str, run: Run<I, O>) {
        if name != self.call.action {
            return;
        }
        let before = self.db.conn().total_changes();
        let done = self.context(true).and_then(|ctx| {
            let input = self.input()?;
            Ok((run(&ctx, input)?, None))
        });
        // Sync is never told of a read, so what it wrote would stay on this device.
        debug_assert_eq!(
            before,
            self.db.conn().total_changes(),
            "{name} is listed as a read, but it wrote"
        );
        self.reply = Some(answer(done));
    }

    fn save<I: Input, O: Output>(&mut self, name: &'static str, run: Run<I, O>) {
        if name != self.call.action {
            return;
        }
        let done = self.context(false).and_then(|ctx| {
            if ctx.worksite.is_none() {
                return Err(Failure::new(
                    "no_active_worksite",
                    "There is no Active Worksite.",
                ));
            }
            let input = self.input()?;
            edits::save_value(ctx.db, &ctx.locale, || run(&ctx, input))
        });
        self.reply = Some(answer(done));
    }

    fn change<I: Input, O: Output>(&mut self, name: &'static str, run: Run<I, O>) {
        if name == self.call.action {
            self.reply = Some(self.write(run));
        }
    }

    fn replace<I: Input, O: Output>(&mut self, name: &'static str, run: Run<I, O>) {
        if name == self.call.action {
            // What an Undo would restore is about to go.
            self.db.history().borrow_mut().clear();
            self.reply = Some(self.write(run));
        }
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
