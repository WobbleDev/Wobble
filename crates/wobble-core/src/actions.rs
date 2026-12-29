//! The actions the page calls, each listed once in [`actions`]. One visitor over the list runs
//! the named action; another writes the TypeScript the page calls them with.

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;

use crate::db::Db;
use crate::event_log::EventLog;
use crate::handle;
use crate::handlers::{
    attributes, auto_backup, backup, configuration, data, datasets, diagnostics, drafts, runtime,
    settings, undo, views, vocabulary, worker_merge, workers, worksite,
};
use crate::id::IdSource;
use crate::key::Secret;
use crate::request_worksite::resolve_named_worksite;
use crate::schema::Worksite;
use crate::sync;
use crate::{edits, Error};

/// Every action, once. How it is listed decides what Sync does around it:
/// - `boot_read` reads something about the app itself, so it also runs while locked.
/// - `unlock` creates or opens the database, so it also runs while locked. Sync starts after it.
/// - `swap` closes the open database and puts another file in its place. Sync pauses.
/// - `read` changes nothing.
/// - `save` edits the Worksite inside [`edits::save`], so Undo and Sync both get it.
/// - `change` writes in its own transaction (Undo itself, a new Worksite, settings, a backup).
///   It runs without a Worksite too, so one that needs it refuses for itself.
/// - `replace` replaces or destroys stored data. Sync pauses, and nothing before it can be undone.
fn actions(a: &mut impl Actions) {
    a.boot_read("bootStatus", handle::boot_status);
    a.boot_read("readLogs", diagnostics::read_logs);
    a.unlock("createData", handle::create_data);
    a.unlock("unlock", handle::unlock);
    a.app_lock("lock", handle::lock);
    a.app_lock("unlockApp", handle::unlock_app);
    a.swap("changePassphrase", handle::change_passphrase);
    a.swap("restore", handle::restore);
    a.replace("erase", data::erase);
    a.read("syncAccount", sync::api::read_account);
    a.read("syncStatus", sync::api::read_status);
    a.change("sync", sync::api::run_command);
    a.read("loadDataset", datasets::load_dataset);
    a.read("countWorkers", worksite::count_workers);
    a.change("createWorksite", worksite::create_worksite);
    a.change("chooseWorksite", worksite::choose_worksite);
    a.save("changeWorksite", worksite::change_worksite);
    a.replace("deleteWorksite", worksite::delete_worksite);
    a.read("readRuntime", runtime::read_runtime);
    a.read("listAgitations", vocabulary::list_agitations);
    a.save("addAgitation", vocabulary::add_agitation);
    a.save("saveAgitations", vocabulary::save_agitations);
    a.read("listLanguages", vocabulary::list_languages);
    a.save("addLanguage", vocabulary::add_language);
    a.save("saveLanguages", vocabulary::save_languages);
    a.save("createWorker", workers::create_worker);
    a.save("importWorkers", workers::import_workers);
    a.save("saveWorker", workers::save_worker);
    a.save("editWorker", workers::edit_worker);
    a.save("changeWorkers", workers::change_workers);
    a.save("deleteWorker", workers::delete_worker);
    a.change("undo", undo::undo);
    a.read("readDraft", drafts::read_draft);
    a.change("saveDraft", drafts::save_draft);
    a.change("deleteDraft", drafts::delete_draft);
    a.read("listViews", views::list_views);
    a.save("createView", views::create_view);
    a.save("changeView", views::change_view);
    a.save("deleteView", views::delete_view);
    a.save("saveAttributes", attributes::save_attributes);
    a.save("saveConfiguration", attributes::save_configuration);
    a.change(
        "previewConfiguration",
        configuration::preview_configuration_action,
    );
    a.change(
        "suggestAbbreviations",
        configuration::suggest_abbreviations_action,
    );
    a.change("previewMerge", worker_merge::preview_merge_action);
    a.save("mergeWorkers", worker_merge::merge_workers);
    a.read("readSettings", settings::read_settings);
    a.change("saveSettings", settings::save_settings);
    a.change("resetSettings", settings::reset_settings);
    a.change("backUp", backup::back_up);
    a.read("readAutoBackup", auto_backup::read_auto_backup);
    a.change("changeAutoBackup", auto_backup::change_auto_backup);
    a.change("runAutoBackup", auto_backup::run_auto_backup);
    a.read("readDataFile", data::read_data_file);
    // `App::call` answers this one, in any boot state. A bare database has no log.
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

/// What a `boot_read`, `unlock` or `swap` works with, since its database may be closed.
pub(crate) struct AppCtx<'a> {
    pub state: &'a mut handle::AppState,
    pub path: &'a str,
    pub log: Option<&'a EventLog>,
}

pub(crate) type BootRun<I, O> = fn(&mut AppCtx, I) -> Answer<O>;
pub(crate) type Run<I, O> = fn(&Ctx, I) -> Answer<O>;
pub(crate) type Answer<T> = Result<T, Failure>;

pub(crate) trait Actions {
    fn boot_read<I: Input, O: Output>(&mut self, name: &'static str, run: BootRun<I, O>);
    fn unlock<I: Input, O: Output>(&mut self, name: &'static str, run: BootRun<I, O>);
    fn app_lock<I: Input, O: Output>(&mut self, name: &'static str, run: BootRun<I, O>);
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
    pub worksite: Option<Worksite>,
    /// The language the organizer is writing in, "en" when the call names none.
    pub locale: String,
    pub ids: Ids<'a>,
    /// The installation's key, which every copy of the database is encrypted with. None when
    /// the database has none.
    pub secret: Option<&'a Secret>,
}

impl Ctx<'_> {
    /// The Worksite this works on, for an action that cannot do without one.
    pub(crate) fn active(&self) -> Answer<&Worksite> {
        self.worksite
            .as_ref()
            .ok_or_else(|| Failure::new("no_active_worksite", "There is no Active Worksite."))
    }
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
        Value::String(text) => text.zeroize(),
        Value::Array(items) => items.iter_mut().for_each(zeroize_value),
        Value::Object(map) => map.values_mut().for_each(zeroize_value),
        _ => {}
    }
}

/// The input can hold a passphrase or an invite ticket.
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

/// What an action does to the data, which decides what Sync does around it.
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
    fn app_lock<I: Input, O: Output>(&mut self, name: &'static str, _: BootRun<I, O>) {
        self.see(name, Effect::Read);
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

/// Runs one action on the open database, with the installation's key if it has one.
pub(crate) fn call_with_secret(
    db: &Db,
    secret: Option<&Secret>,
    call: Call,
    ids: &dyn IdSource,
) -> Reply {
    dispatch_with_secret(actions, db, secret, call, ids)
}

#[cfg(test)]
fn dispatch<'a>(
    list: impl FnOnce(&mut Dispatch<'a>),
    db: &'a Db,
    call: Call,
    ids: &'a dyn IdSource,
) -> Reply {
    dispatch_with_secret(list, db, None, call, ids)
}

/// The only actions allowed while the open app is locked behind the passphrase cover.
/// Every other action — including any added later — is refused with `app_locked`.
pub(crate) fn allowed_while_app_locked(action: &str) -> bool {
    matches!(
        action,
        "bootStatus" | "unlockApp" | "readAutoBackup" | "runAutoBackup"
    )
}

/// The refusal returned for any disallowed action while the app is locked.
pub fn app_locked_reply() -> Reply {
    Reply::Failed(Failure::new(
        crate::key::APP_LOCKED_CODE,
        crate::key::APP_LOCKED_MESSAGE,
    ))
}

/// Runs one action on the app, whether or not its database is open.
pub(crate) fn call_app(
    state: &mut handle::AppState,
    path: &str,
    log: Option<&EventLog>,
    call: Call,
    ids: &dyn IdSource,
) -> Reply {
    if state.is_app_locked() && !allowed_while_app_locked(&call.action) {
        return app_locked_reply();
    }
    let mut app = AppDispatch {
        state,
        path,
        log,
        call,
        reply: None,
    };
    actions(&mut app);
    if let Some(reply) = app.reply {
        return reply;
    }
    match app.state.open_db() {
        Ok((db, secret)) => dispatch_with_secret(actions, db, secret, app.call, ids),
        Err(refused) => Reply::Failed(refused),
    }
}

/// Runs the actions that work on the app itself, and leaves the rest to [`Dispatch`], which only
/// exists once the database is open.
struct AppDispatch<'a> {
    state: &'a mut handle::AppState,
    path: &'a str,
    log: Option<&'a EventLog>,
    call: Call,
    reply: Option<Reply>,
}

impl AppDispatch<'_> {
    fn run<I: Input, O: Output>(&mut self, run: BootRun<I, O>) -> Reply {
        answer(input(&self.call).and_then(|input| {
            let mut ctx = AppCtx {
                state: self.state,
                path: self.path,
                log: self.log,
            };
            Ok((run(&mut ctx, input)?, None))
        }))
    }
}

impl Actions for AppDispatch<'_> {
    fn boot_read<I: Input, O: Output>(&mut self, name: &'static str, run: BootRun<I, O>) {
        if name == self.call.action {
            self.reply = Some(self.run(run));
        }
    }

    fn unlock<I: Input, O: Output>(&mut self, name: &'static str, run: BootRun<I, O>) {
        if name == self.call.action {
            self.reply = Some(self.run(run));
        }
    }

    fn app_lock<I: Input, O: Output>(&mut self, name: &'static str, run: BootRun<I, O>) {
        if name == self.call.action && !matches!(self.state, handle::AppState::Unavailable(_)) {
            self.reply = Some(self.run(run));
        }
    }

    fn swap<I: Input, O: Output>(&mut self, name: &'static str, run: BootRun<I, O>) {
        if name == self.call.action && self.state.is_unlocked() {
            self.reply = Some(self.run(run));
        }
    }

    fn read<I: Input, O: Output>(&mut self, _: &'static str, _: Run<I, O>) {}
    fn save<I: Input, O: Output>(&mut self, _: &'static str, _: Run<I, O>) {}
    fn change<I: Input, O: Output>(&mut self, _: &'static str, _: Run<I, O>) {}
    fn replace<I: Input, O: Output>(&mut self, _: &'static str, _: Run<I, O>) {}
}

/// Reads the input in place, so that [`Call`] still holds every passphrase to wipe, also after a
/// refusal.
fn input<I: Input>(call: &Call) -> Answer<I> {
    I::deserialize(&call.input)
        .map_err(|_| Failure::new("invalid_input", "The request is not valid."))
}

struct Dispatch<'a> {
    db: &'a Db,
    secret: Option<&'a Secret>,
    call: Call,
    ids: &'a dyn IdSource,
    reply: Option<Reply>,
}

fn dispatch_with_secret<'a>(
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
            // A write that names a Worksite which is gone must not land in another one.
            worksite: resolve_named_worksite(
                self.db.conn(),
                self.call.worksite.as_deref(),
                is_read,
            )?,
            locale: locale.to_owned(),
            ids: Ids(self.ids),
            secret: self.secret,
        })
    }

    fn write<I: Input, O: Output>(&mut self, run: Run<I, O>) -> Reply {
        let _guard = edits::guard(self.db.conn());
        answer(self.context(false).and_then(|ctx| {
            let input = input(&self.call)?;
            Ok((run(&ctx, input)?, None))
        }))
    }
}

pub(crate) fn answer<O: Output>(answer: Answer<(O, Option<u64>)>) -> Reply {
    let value = answer.and_then(|(output, edit)| {
        let value = serde_json::to_value(output).map_err(Error::from)?;
        Ok(Reply::Done { value, edit })
    });
    value.unwrap_or_else(Reply::Failed)
}

impl Actions for Dispatch<'_> {
    fn boot_read<I: Input, O: Output>(&mut self, _: &'static str, _: BootRun<I, O>) {}
    fn unlock<I: Input, O: Output>(&mut self, _: &'static str, _: BootRun<I, O>) {}
    fn app_lock<I: Input, O: Output>(&mut self, _: &'static str, _: BootRun<I, O>) {}
    fn swap<I: Input, O: Output>(&mut self, _: &'static str, _: BootRun<I, O>) {}

    fn read<I: Input, O: Output>(&mut self, name: &'static str, run: Run<I, O>) {
        if name != self.call.action {
            return;
        }
        let before = self.db.conn().total_changes();
        let done = self.context(true).and_then(|ctx| {
            let input = input(&self.call)?;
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
            ctx.active()?;
            let input = input(&self.call)?;
            edits::save(ctx.db, &ctx.locale, || run(&ctx, input))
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
