//! The Tauri shell (E01): one `call` command that runs an action of the Rust core, plus the
//! window that loads the static SPA.
//!
//! Prevents an additional console window on Windows in release, DO NOT REMOVE.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod quit;
mod remembered_window;
mod sync;
mod system_lock;
mod touch_id;
mod touch_id_launch;
mod updater;

use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use quit::{QuitGate, ANSWER_TIMEOUT};
use serde::Deserialize;
use sync::{Desktop, TauriHost};
use tauri::menu::{MenuBuilder, MenuItemBuilder, SubmenuBuilder};
use tauri::Manager;
use tauri_plugin_window_state::StateFlags;
use wobble_core::actions::{Call, Reply};
use wobble_core::handle::App;

struct WindowRestoration {
    applied: AtomicBool,
    snapshot: Option<remembered_window::RememberedWindow>,
}

fn remembered_window_flags() -> StateFlags {
    StateFlags::SIZE | StateFlags::POSITION | StateFlags::MAXIMIZED | StateFlags::FULLSCREEN
}

fn apply_window_restoration(window: &tauri::WebviewWindow, preference: Option<bool>) {
    let restoration = window.state::<WindowRestoration>();
    if let Some(remember) = preference {
        if !restoration.applied.swap(true, Ordering::AcqRel)
            && remember
            && restoration
                .snapshot
                .as_ref()
                .is_some_and(|saved| saved.restore(window).is_err())
        {
            eprintln!("Wobble could not restore the remembered window.");
        }
    }
}

/// One action from the list in the core. Its blocking SQLite work stays off both the UI thread and
/// the async executor.
#[tauri::command(async)]
async fn call(window: tauri::WebviewWindow, request: Call) -> Result<Reply, &'static str> {
    let desktop = window.state::<Arc<Desktop>>().inner().clone();
    let (reply, preference) = desktop.call(request).await?;
    apply_window_restoration(&window, preference);
    Ok(reply)
}

type Gate = QuitGate<TauriHost>;

/// The app-controlled native menu labels, supplied by the frontend from the same
/// catalogs the interface uses. Platform-provided items keep their own labels.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NativeMenuLabels {
    lock: String,
    edit: String,
    window: String,
    quit: String,
}

fn valid_menu_label(label: &str) -> bool {
    let trimmed = label.trim();
    !trimmed.is_empty() && trimmed.len() <= 80 && !trimmed.chars().any(char::is_control)
}

/// Rebuilds the native menu in the confirmed startup language. Called once per document
/// initialization by the shell's resolved locale; a saved preference never calls it.
#[tauri::command]
fn initialize_native_locale(
    app: tauri::AppHandle,
    locale: String,
    labels: NativeMenuLabels,
) -> Result<(), String> {
    if !matches!(locale.as_str(), "en" | "es-419") {
        return Err("The native locale must be en or es-419.".to_owned());
    }
    for (name, label) in [
        ("lock", &labels.lock),
        ("edit", &labels.edit),
        ("window", &labels.window),
        ("quit", &labels.quit),
    ] {
        if !valid_menu_label(label) {
            return Err(format!("The native {name} label is invalid."));
        }
    }

    let lock = MenuItemBuilder::with_id("lock", labels.lock.trim())
        .accelerator("CmdOrCtrl+L")
        .build(&app)
        .map_err(|error| error.to_string())?;
    let quit = MenuItemBuilder::with_id("quit", labels.quit.trim())
        .accelerator("CmdOrCtrl+Q")
        .build(&app)
        .map_err(|error| error.to_string())?;
    let app_menu = SubmenuBuilder::new(&app, "Wobble")
        .about(None)
        .separator()
        .item(&lock)
        .separator()
        .hide()
        .hide_others()
        .show_all()
        .separator()
        .item(&quit)
        .build()
        .map_err(|error| error.to_string())?;
    let edit_menu = SubmenuBuilder::new(&app, labels.edit.trim())
        .undo()
        .redo()
        .separator()
        .cut()
        .copy()
        .paste()
        .select_all()
        .build()
        .map_err(|error| error.to_string())?;
    let window_menu = SubmenuBuilder::new(&app, labels.window.trim())
        .minimize()
        .maximize()
        .build()
        .map_err(|error| error.to_string())?;

    app.set_menu(
        MenuBuilder::new(&app)
            .items(&[&app_menu, &edit_menu, &window_menu])
            .build()
            .map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    Ok(())
}

/// Whether Touch ID is available and enrolled on this Mac.
#[tauri::command]
fn touch_id_available() -> bool {
    touch_id::is_available()
}

/// Prompts for Touch ID once (for example, when enabling Touch ID in Settings -> Security).
/// Does not unlock the core.
#[tauri::command(async)]
async fn touch_id_verify(reason: String) -> touch_id::TouchIdOutcome {
    touch_id::evaluate(reason).await
}

/// Prompts for Touch ID and unlocks the running, locked core only if the prompt succeeds for
/// the exact lock generation captured before the prompt started and the setting is enabled.
#[tauri::command(async)]
async fn touch_id_unlock(
    desktop: tauri::State<'_, Arc<Desktop>>,
    reason: String,
) -> Result<touch_id::TouchIdOutcome, &'static str> {
    let Some(generation) = desktop.app_lock_generation() else {
        return Ok(touch_id::TouchIdOutcome::Unavailable);
    };
    if !desktop.touch_id_unlock_enabled() {
        return Ok(touch_id::TouchIdOutcome::Unavailable);
    }
    let outcome = touch_id::evaluate(reason).await;
    if outcome != touch_id::TouchIdOutcome::Unlocked {
        return Ok(outcome);
    }
    if desktop.unlock_from_host(generation) {
        Ok(touch_id::TouchIdOutcome::Unlocked)
    } else {
        Ok(touch_id::TouchIdOutcome::Cancelled)
    }
}

/// Whether this Mac has a Secure Enclave and Touch ID available for launch unlock.
#[tauri::command]
fn touch_id_launch_available(desktop: tauri::State<'_, Arc<Desktop>>) -> bool {
    desktop.touch_id_launch_available()
}

/// Whether a sealed launch-unlock file exists beside the database and Touch ID is available.
#[tauri::command]
fn touch_id_launch_ready(desktop: tauri::State<'_, Arc<Desktop>>) -> bool {
    desktop.touch_id_launch_ready()
}

/// Verifies the passphrase against the open database and seals it with a Secure Enclave key.
#[tauri::command(async)]
async fn touch_id_launch_enable(
    desktop: tauri::State<'_, Arc<Desktop>>,
    passphrase: String,
) -> Result<touch_id_launch::TouchIdLaunchEnableOutcome, &'static str> {
    let desktop = desktop.inner().clone();
    let secret = zeroize::Zeroizing::new(passphrase);
    tokio::task::spawn_blocking(move || desktop.enable_touch_id_launch(secret))
        .await
        .map_err(|_| "Could not enable Touch ID after launch.")
}

/// Deletes the sealed launch-unlock file beside the database.
#[tauri::command]
fn touch_id_launch_disable(desktop: tauri::State<'_, Arc<Desktop>>) {
    desktop.disable_touch_id_launch();
}

/// Prompts for Touch ID on the start screen, opens the sealed passphrase in the host, and
/// unlocks the database through the ordinary `unlock` action so Sync starts.
#[tauri::command(async)]
async fn touch_id_launch_unlock(
    window: tauri::WebviewWindow,
    reason: String,
) -> Result<touch_id_launch::TouchIdLaunchUnlockResult, &'static str> {
    let desktop = window.state::<Arc<Desktop>>().inner().clone();
    let (result, preference) = desktop.unlock_at_launch_with_touch_id(reason).await;
    apply_window_restoration(&window, preference);
    Ok(result)
}

type AppUpdater = Arc<updater::UpdateController<updater::TauriUpdateHost>>;

/// Checks GitHub Releases for a newer version without downloading it.
#[tauri::command(async)]
async fn check_for_update(
    controller: tauri::State<'_, AppUpdater>,
) -> Result<updater::CheckReply, &'static str> {
    Ok(controller.inner().check().await)
}

/// Downloads, verifies, backs up, shuts down, installs, and restarts into the checked update.
#[tauri::command(async)]
async fn install_update(
    controller: tauri::State<'_, AppUpdater>,
    expected_version: Option<String>,
) -> Result<updater::InstallReply, &'static str> {
    Ok(controller.inner().install(expected_version).await)
}

/// The page confirmed the quit (nothing unsaved, or the organizer chose to discard).
#[tauri::command(async)]
fn exit_app(gate: tauri::State<'_, Gate>) {
    gate.exit();
}

/// The page received the request and owns the answer from here (a dialog may be open).
#[tauri::command]
fn quit_ack(gate: tauri::State<'_, Gate>) {
    gate.acknowledge();
}

/// Reveals a file in the operating system's file manager: the "Show in Finder" action
/// that also covers Explorer and Linux file managers. The shell deliberately runs the
/// platform's own command rather than adding a plugin dependency for one action.
#[tauri::command]
fn reveal_data_file(path: String) -> Result<(), String> {
    let target = PathBuf::from(&path);
    // The page only ever passes an absolute path it got from the core. Requiring one also means
    // the value can never start with `-` and be read as an option by the platform command.
    if !target.is_absolute() || !target.is_file() {
        return Err(format!("{path} is not a file."));
    }

    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = std::process::Command::new("open");
        command.arg("-R").arg("--").arg(&target);
        command
    };
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = std::process::Command::new("explorer");
        command.arg(format!("/select,{}", target.display()));
        command
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut command = {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(target.parent().unwrap_or(&target));
        command
    };

    command
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not reveal {path}: {error}"))
}

/// Where the diagnostics log lives: `~/Library/Logs/<identifier>` on macOS, the usual place for
/// an app's logs, and a `logs` folder in the local data directory elsewhere. `WOBBLE_LOG_DIR`
/// overrides it for throwaway dev runs.
fn log_dir(identifier: &str) -> PathBuf {
    if let Some(dir) = std::env::var_os("WOBBLE_LOG_DIR") {
        return PathBuf::from(dir);
    }
    #[cfg(target_os = "macos")]
    {
        dirs::home_dir()
            .expect("the home directory")
            .join("Library")
            .join("Logs")
            .join(identifier)
    }
    #[cfg(not(target_os = "macos"))]
    {
        dirs::data_local_dir()
            .expect("the operating system data directory")
            .join(identifier)
            .join("logs")
    }
}

/// Shows the diagnostics log folder in the platform's file manager (Finder on macOS). The page
/// passes nothing: the shell knows the folder, so no path crosses from the page.
#[tauri::command]
fn reveal_log_folder(app: tauri::AppHandle) -> Result<(), String> {
    let folder = log_dir(app.config().identifier.as_str());
    std::fs::create_dir_all(&folder)
        .map_err(|error| format!("Could not open the log folder: {error}"))?;

    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("open");
    #[cfg(target_os = "windows")]
    let mut command = std::process::Command::new("explorer");
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut command = std::process::Command::new("xdg-open");

    command
        .arg(&folder)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not open the log folder: {error}"))
}

/// Clears the saved window state and puts the window back at the size and place
/// tauri.conf.json starts it at. The page disables this while Remember window is off.
#[tauri::command]
fn reset_window(app: tauri::AppHandle) -> Result<(), String> {
    // A reset must not be undone by the deferred launch snapshot.
    app.state::<WindowRestoration>()
        .applied
        .store(true, Ordering::Release);
    let state_file = app
        .path()
        .app_config_dir()
        .map_err(|error| error.to_string())?
        .join(tauri_plugin_window_state::DEFAULT_FILENAME);
    match std::fs::remove_file(&state_file) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("Could not clear the saved window state: {error}")),
    }

    let Some(window) = app.get_webview_window("main") else {
        return Ok(());
    };
    // The window's configured size, not a second copy of it: the config may change.
    let configured = app.config().app.windows.first();
    let width = configured.map_or(1280.0, |window| window.width);
    let height = configured.map_or(832.0, |window| window.height);
    window.unmaximize().map_err(|error| error.to_string())?;
    window
        .set_fullscreen(false)
        .map_err(|error| error.to_string())?;
    window
        .set_size(tauri::LogicalSize::new(width, height))
        .map_err(|error| error.to_string())?;
    window.center().map_err(|error| error.to_string())?;
    Ok(())
}

fn main() {
    // The database lives under the app's data directory, resolved from the bundle
    // identifier (`~/Library/Application Support/com.wobble.desktop` on macOS) — exactly
    // what `app.path().app_data_dir()` would return, but computed before the app exists
    // so Remember window can be read before the window-state plugin is built.
    // `WOBBLE_DB_PATH` still overrides it for throwaway dev databases.
    let context = tauri::generate_context!();
    let db_path = std::env::var_os("WOBBLE_DB_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::data_dir()
                .expect("the operating system data directory")
                .join(context.config().identifier.as_str())
                .join("workers.sqlite")
        });

    let logs = log_dir(context.config().identifier.as_str());

    // Remembers size, position and maximized/fullscreen across launches. VISIBLE is
    // left out on purpose: restoring it would show the window before its first themed
    // paint, which is what `visible: false` in tauri.conf.json prevents.
    let window_state = tauri_plugin_window_state::Builder::default()
        .with_state_flags(remembered_window_flags())
        .skip_initial_state("main");

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(window_state.build())
        .setup(move |app| {
            // No database open or preference read occurs before explicit authentication.
            let mut core = App::locked(&db_path.to_string_lossy());
            core.set_event_log(&logs);
            let desktop = Desktop::new(core);
            desktop.emit_to(app.handle().clone());
            #[cfg(target_os = "macos")]
            system_lock::install(app.handle().clone(), desktop.clone());
            app.manage(desktop.clone());
            app.manage(Arc::new(updater::UpdateController::new(
                updater::TauriUpdateHost::new(app.handle().clone(), desktop.clone()),
            )));
            app.manage(WindowRestoration {
                applied: AtomicBool::new(false),
                snapshot: remembered_window::RememberedWindow::snapshot(app.handle()),
            });
            app.manage(Gate::new(
                TauriHost {
                    shell: app.handle().clone(),
                    desktop,
                },
                ANSWER_TIMEOUT,
            ));

            // A native menu whose Quit asks the page first. The Edit items keep
            // copy/paste working in the webview on macOS.
            let lock = MenuItemBuilder::with_id("lock", "Lock Wobble")
                .accelerator("CmdOrCtrl+L")
                .build(app)?;
            let quit = MenuItemBuilder::with_id("quit", "Quit Wobble")
                .accelerator("CmdOrCtrl+Q")
                .build(app)?;
            let app_menu = SubmenuBuilder::new(app, "Wobble")
                .about(None)
                .separator()
                .item(&lock)
                .separator()
                .hide()
                .hide_others()
                .show_all()
                .separator()
                .item(&quit)
                .build()?;
            let edit_menu = SubmenuBuilder::new(app, "Edit")
                .undo()
                .redo()
                .separator()
                .cut()
                .copy()
                .paste()
                .select_all()
                .build()?;
            let window_menu = SubmenuBuilder::new(app, "Window")
                .minimize()
                .maximize()
                .build()?;
            app.set_menu(
                MenuBuilder::new(app)
                    .items(&[&app_menu, &edit_menu, &window_menu])
                    .build()?,
            )?;

            // The window starts hidden so the user never sees it blank; the frontend
            // shows it after its first themed paint. This is the net under that: if
            // the frontend never gets that far, the window still appears.
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(3));
                if let Some(window) = handle.get_webview_window("main") {
                    let _ = window.show();
                }
            });
            Ok(())
        })
        .on_menu_event(|app, event| {
            if event.id() == "quit" {
                app.state::<Gate>().request();
            } else if event.id() == "lock" {
                use tauri::Emitter;
                let _ = app.emit("lock-requested", ());
            }
        })
        .invoke_handler(tauri::generate_handler![
            call,
            initialize_native_locale,
            touch_id_available,
            touch_id_verify,
            touch_id_unlock,
            touch_id_launch_available,
            touch_id_launch_ready,
            touch_id_launch_enable,
            touch_id_launch_disable,
            touch_id_launch_unlock,
            check_for_update,
            install_update,
            exit_app,
            quit_ack,
            reset_window,
            reveal_data_file,
            reveal_log_folder
        ])
        .build(context)
        .expect("error while building tauri application")
        .run(|app, event| {
            // A quit the platform reports without our menu (the Dock, the app
            // switcher) lands here with no exit code; `exit_app` comes back with one.
            if let tauri::RunEvent::ExitRequested {
                code: None, api, ..
            } = event
            {
                api.prevent_exit();
                app.state::<Gate>().request();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::valid_menu_label;

    #[test]
    fn native_menu_labels_are_non_empty_short_and_printable() {
        assert!(valid_menu_label("Editar"));
        assert!(valid_menu_label("Salir de Wobble"));
        assert!(!valid_menu_label(""));
        assert!(!valid_menu_label("   "));
        assert!(!valid_menu_label("Salir\nWobble"));
        assert!(!valid_menu_label(&"x".repeat(81)));
    }
}
