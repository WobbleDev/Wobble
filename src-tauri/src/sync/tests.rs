use super::*;
use serde_json::{json, Value};
use std::{
    future::Future,
    path::PathBuf,
    pin::Pin,
    sync::{
        atomic::AtomicUsize,
        mpsc::{channel, Sender},
    },
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    time::{sleep, timeout, Instant},
};
use wobble_core::{
    key::Secret,
    open_database::OpenDatabase,
    persistence::worksite::create_worksite,
    sync::{capture::*, SyncMode},
};
use wobble_sync::DropboxApiTransport;
use zeroize::Zeroizing;

/// Fails a deadlock. Creating, restoring, erasing and re-keying a database each open several
/// SQLCipher copies with the full key derivation, which alone passes 10 s on a small runner,
/// so this limit sits far above the working time. Exit bounds are asserted separately.
const HANG: Duration = Duration::from_secs(60);

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("wobble-shell-sync-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct Server {
    /// Connections a client still holds open, stalled requests included.
    open: AtomicUsize,
    /// Answer uploads from now on, where by default they stall.
    accept_uploads: AtomicBool,
}
#[derive(Clone, Default)]
struct Mock(Arc<Mutex<Vec<String>>>, Arc<Server>);
impl Mock {
    fn count(&self, path: &str) -> usize {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.as_str() == path)
            .count()
    }
    async fn start(&self) -> u16 {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let calls = self.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let calls = calls.clone();
                let server = calls.1.clone();
                server.open.fetch_add(1, Ordering::SeqCst);
                let serve = async move {
                    let mut request = Zeroizing::new(Vec::new());
                    let mut buf = Zeroizing::new([0; 4096]);
                    loop {
                        let Ok(n) = socket.read(&mut *buf).await else {
                            return;
                        };
                        if n == 0 {
                            return;
                        }
                        request.extend_from_slice(&buf[..n]);
                        if request.windows(4).any(|w| w == b"\r\n\r\n") {
                            break;
                        }
                    }
                    let path = std::str::from_utf8(request.split(|&c| c == b'\n').next().unwrap())
                        .unwrap()
                        .split_whitespace()
                        .nth(1)
                        .unwrap()
                        .to_owned();
                    if path == "/2/files/upload" {
                        let meta = request
                            .split(|&b| b == b'\n')
                            .filter_map(|line| std::str::from_utf8(line).ok())
                            .filter_map(|line| line.split_once(": "))
                            .find(|(key, _)| key.eq_ignore_ascii_case("dropbox-api-arg"))
                            .unwrap()
                            .1;
                        let arg: Value = serde_json::from_str(meta).unwrap();
                        calls
                            .0
                            .lock()
                            .unwrap()
                            .push(arg["path"].as_str().unwrap().to_owned());
                    }
                    calls.0.lock().unwrap().push(path.clone());
                    // Leave uploads and subscriptions stalled until the client drops them.
                    let body = match path.as_str() {
                        "/oauth2/token" => r#"{"access_token":"fixture"}"#,
                        "/2/users/get_current_account" => r#"{"email":"fixture@example.test"}"#,
                        "/2/files/list_folder/get_latest_cursor" => r#"{"cursor":"0"}"#,
                        "/2/files/list_folder" | "/2/files/list_folder/continue" => {
                            r#"{"entries":[],"cursor":"0","has_more":false}"#
                        }
                        "/2/sharing/list_mountable_folders" => r#"{"entries":[]}"#,
                        "/2/files/upload" if calls.1.accept_uploads.load(Ordering::SeqCst) => "{}",
                        _ => {
                            while matches!(socket.read(&mut *buf).await,Ok(n) if n>0) {}
                            return;
                        }
                    };
                    let reply = format!(
                        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = socket.write_all(reply.as_bytes()).await;
                };
                tokio::spawn(async move {
                    serve.await;
                    server.open.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        port
    }
}
fn action(name: &str, input: Value) -> Call {
    Call {
        action: name.into(),
        input,
        worksite: None,
        locale: None,
    }
}
fn unlock() -> Call {
    action("unlock", json!({"passphrase":"local"}))
}
fn delete_worksite(ws: String) -> Call {
    let mut call = action("deleteWorksite", Value::Null);
    call.worksite = Some(ws);
    call
}

async fn call_ok(desktop: &Desktop, call: Call) {
    let (reply, _) = desktop.call(call).await.unwrap();
    assert!(matches!(reply, Reply::Done { .. }), "{reply:?}");
}
fn enroll(db: &Db) -> wobble_core::Result<String> {
    let ws = create_worksite(db.conn(), &RandomId)?.id;
    save_dropbox_account(
        db.conn(),
        &DropboxAccount {
            account_id: "dbid:a".into(),
            refresh_token: Zeroizing::new("fixture".into()),
            email: None,
        },
    )?;
    enable_worksite_sync_on_db(db, &ws, SyncMode::AlwaysAvailableDropbox, Some("1".into()))?;
    Ok(ws)
}
async fn fixture(temp: &Temp, enabled: bool) -> (Arc<Desktop>, Mock, String) {
    let file = temp.0.join("workers.sqlite");
    let source = OpenDatabase::create(&file, Secret::from_passphrase("local").unwrap()).unwrap();
    let ws = if enabled {
        enroll(source.db().unwrap()).unwrap()
    } else {
        create_worksite(source.db().unwrap().conn(), &RandomId)
            .unwrap()
            .id
    };
    drop(source);
    let (desktop, mock) = shell_fixture(file).await;
    (desktop, mock, ws)
}
async fn shell_fixture(file: PathBuf) -> (Arc<Desktop>, Mock) {
    let mock = Mock::default();
    let port = mock.start().await;
    let core = Core {
        woken: Default::default(),
        app: Arc::new(Mutex::new(Some(App::locked(file.to_str().unwrap())))),
        handle: Arc::default(),
        retrying: Arc::default(),
        reachable: Arc::default(),
    };
    let coordinator = SyncCoordinator::new(core.clone(), move |host, _| {
        Ok(Some(Arc::new(DropboxApiTransport::fixture(
            host.clone(),
            port,
        )?)))
    })
    .with_direct(file.with_file_name("arti-state"));
    (
        Arc::new(Desktop {
            core,
            coordinator,
            launch_store: crate::touch_id_launch::TouchIdLaunchStore::platform(
                file.to_str().unwrap(),
            ),
            exiting: AtomicBool::new(false),
            cancel_actions: Default::default(),
        }),
        mock,
    )
}
async fn wait_for(mut done: impl FnMut() -> bool) {
    timeout(Duration::from_secs(5), async {
        while !done() {
            sleep(Duration::from_millis(10)).await
        }
    })
    .await
    .unwrap()
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn locked_failed_unlock_and_off_do_not_start_sync() {
    timeout(HANG, async {
        let temp = Temp::new();
        let (desktop, mock, _) = fixture(&temp, false).await;
        assert_eq!(desktop.coordinator.worker_count().await, 0);
        let (err, remember) = desktop
            .call(action("unlock", json!({"passphrase":"wrong"})))
            .await
            .unwrap();
        assert!(matches!(err, Reply::Failed(_)), "{err:?}");
        assert_eq!(remember, None, "nothing is read before the unlock");
        assert_eq!(desktop.coordinator.worker_count().await, 0);
        let (reply, remember) = desktop.call(unlock()).await.unwrap();
        assert!(matches!(reply, Reply::Done { .. }), "{reply:?}");
        assert_eq!(remember, Some(true), "the window is put back after it");
        assert_eq!(desktop.coordinator.worker_count().await, 0);
        assert!(mock.0.lock().unwrap().is_empty());
    })
    .await
    .expect("test timed out");
}

/// The core only knows what is stored. The app adds what its workers see now.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sync_status_says_what_the_workers_see() {
    timeout(HANG, async {
        let s = synced().await;
        let status = || async {
            let mut call = action("syncStatus", Value::Null);
            call.worksite = Some(s.ws.clone());
            match s.desktop.call(call).await.unwrap().0 {
                Reply::Done { value, .. } => value,
                Reply::Failed(failure) => panic!("{failure:?}"),
            }
        };
        let before = status().await;
        assert_eq!(before["worksiteId"], json!(s.ws));
        assert_eq!(before["retrying"], json!(false));
        assert_eq!(before["peers"][0]["reachable"], json!(false));
        let peer = before["peers"][0]["deviceId"].as_str().unwrap();

        s.desktop.core.retrying(&s.ws, true);
        s.desktop.core.peer_reachable(&s.ws, peer, true);
        let after = status().await;
        assert_eq!(after["retrying"], json!(true));
        assert_eq!(after["peers"][0]["reachable"], json!(true));
    })
    .await
    .expect("test timed out");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn concurrent_sync_drains_before_rotate_and_delete() {
    timeout(HANG, async {
        let temp = Temp::new();
        let (desktop, mock, ws) = fixture(&temp, true).await;
        let delete = delete_worksite(ws);
        let rotate = action(
            "changePassphrase",
            json!({"current":"local","next":"next","confirm":"next"}),
        );
        exercise_barriers(&desktop, &mock, [rotate, delete]).await;
    })
    .await
    .expect("test timed out");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn concurrent_sync_drains_before_restore_and_erase() {
    timeout(HANG, async {
        let temp = Temp::new();
        let (desktop, mock, _) = fixture(&temp, true).await;
        let backup = temp.0.join("source.sqlite");
        drop(OpenDatabase::create(&backup, Secret::from_passphrase("backup").unwrap()).unwrap());
        let restore = action(
            "restore",
            json!({"path":backup,"sourcePassphrase":"backup"}),
        );
        let erase = action("erase", json!({"confirm":"erase"}));
        exercise_barriers(&desktop, &mock, [restore, erase]).await;
    })
    .await
    .expect("test timed out");
}

async fn exercise_barriers(desktop: &Desktop, mock: &Mock, actions: [Call; 2]) {
    assert!(mock.0.lock().unwrap().is_empty());
    call_ok(desktop, unlock()).await;
    for (index, call) in actions.into_iter().enumerate() {
        if desktop.coordinator.worker_count().await == 0 {
            let barrier = desktop.coordinator.quiesce().await;
            desktop.core.with_db(enroll).unwrap();
            barrier.resume().unwrap();
        }
        wait_for(|| mock.count("/2/files/list_folder/longpoll") > index).await;
        // The in-flight listener and repeated host reads compete with the actual request.
        let core = desktop.core.clone();
        let traffic = tokio::task::spawn_blocking(move || {
            for _ in 0..64 {
                core.with_db(|db| list_synced_worksites(db.conn())).unwrap();
                std::thread::yield_now();
            }
        });
        let root = PathBuf::from(desktop.core.app.lock().unwrap().as_ref().unwrap().db_path())
            .with_file_name("arti-state");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("marker"), b"cache").unwrap();
        call_ok(desktop, call).await;
        assert!(!root.exists());
        traffic.await.unwrap();
        assert!(mock
            .0
            .lock()
            .unwrap()
            .iter()
            .all(|path| !path.contains("delete")
                && !path.contains("unshare")
                && !path.contains("remove_folder_member")));
    }
    assert_eq!(desktop.coordinator.worker_count().await, 0);
}

#[derive(Clone, Default)]
struct FakeShell(Arc<AtomicUsize>);
impl Shell for FakeShell {
    fn request_quit(&self) {}
    fn exit_now(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tauri_exit_is_bounded_and_idempotent_on_stalled_dropbox() {
    timeout(HANG, async {
        let temp = Temp::new();
        let (desktop, mock, ws) = fixture(&temp, true).await;
        call_ok(&desktop, unlock()).await;
        // Activation stalls on the outbox snapshot. Exit must retry that exact file once.
        wait_for(|| mock.count("/2/files/upload") == 1).await;
        let entry = desktop
            .core
            .with_db(|db| list_pending_outbox(db.conn(), &ws, 1))
            .unwrap()
            .pop()
            .unwrap();
        let hash: String = entry
            .envelope_id
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let path = format!("/{hash}.wbld");
        assert_eq!(mock.count(&path), 1);
        let shell = FakeShell::default();
        let host = TauriHost {
            shell: shell.clone(),
            desktop: desktop.clone(),
        };
        let start = Instant::now();
        host.exit();
        host.exit();
        assert!(start.elapsed() < Duration::from_millis(250));
        wait_for(|| shell.0.load(Ordering::SeqCst) > 0).await;
        assert!(start.elapsed() < Duration::from_secs(3));
        assert_eq!(mock.count(&path), 2);
        assert_eq!(shell.0.load(Ordering::SeqCst), 1);
        assert_eq!(desktop.coordinator.worker_count().await, 0);
        assert!(desktop.core.app.lock().unwrap().is_none());
    })
    .await
    .expect("test timed out");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hung_page_timeout_also_closes_the_database() {
    timeout(HANG, async {
        let temp = Temp::new();
        let (desktop, _, _) = fixture(&temp, false).await;
        call_ok(&desktop, unlock()).await;
        let shell = FakeShell::default();
        let host = TauriHost {
            shell: shell.clone(),
            desktop: desktop.clone(),
        };
        let gate = crate::quit::QuitGate::new(host, Duration::from_millis(20));
        gate.request();
        wait_for(|| shell.0.load(Ordering::SeqCst) > 0).await;
        assert!(desktop.core.app.lock().unwrap().is_none());
    })
    .await
    .expect("test timed out");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn boot_create_starts_first_enrollment_and_quit_flush() {
    timeout(HANG, async {
        let temp = Temp::new();
        let (desktop, mock) = shell_fixture(temp.0.join("new.sqlite")).await;
        call_ok(
            &desktop,
            action(
                "createData",
                json!({"passphrase":"local","confirm":"local"}),
            ),
        )
        .await;
        let barrier = desktop.coordinator.quiesce().await;
        desktop.core.with_db(enroll).unwrap();
        barrier.resume().unwrap();
        wait_for(|| mock.count("/2/files/upload") == 1).await;
        assert_eq!(desktop.coordinator.worker_count().await, 1);
        desktop.drain_and_scrub().await;
        assert_eq!(mock.count("/2/files/upload"), 2);
        assert!(desktop.core.app.lock().unwrap().is_none());
    })
    .await
    .expect("test timed out");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lifecycle_error_and_panic_resume_the_worker() {
    timeout(HANG, async {
        let temp = Temp::new();
        let (desktop, mock, _) = fixture(&temp, true).await;
        call_ok(&desktop, unlock()).await;
        wait_for(|| mock.count("/2/files/upload") == 1).await;
        let (reply, _) = desktop
            .call(action("erase", json!({"confirm":"wrong"})))
            .await
            .unwrap();
        assert!(matches!(reply, Reply::Failed(_)), "{reply:?}");
        wait_for(|| mock.count("/2/files/upload") == 2).await;
        let failure = desktop
            .call_with(action("restore", Value::Null), |_, _| {
                panic!("injected lifecycle failure")
            })
            .await;
        assert!(failure.is_err());
        wait_for(|| mock.count("/2/files/upload") == 3).await;
        assert_eq!(desktop.coordinator.worker_count().await, 1);
    })
    .await
    .expect("test timed out");
}

#[tokio::test]
async fn a_save_moved_to_call_still_wakes_sync() {
    timeout(HANG, async {
        let temp = Temp::new();
        let (desktop, _, ws) = fixture(&temp, false).await;
        call_ok(&desktop, unlock()).await;
        let send = |action: &str, input: Value| Call {
            action: action.to_owned(),
            input,
            worksite: Some(ws.clone()),
            locale: None,
        };
        desktop.core.woken.lock().unwrap().clear();
        desktop
            .call(send("listLanguages", Value::Null))
            .await
            .unwrap();
        assert!(desktop.core.woken.lock().unwrap().is_empty());
        let (reply, _) = desktop
            .call(send("addLanguage", json!({ "name": "Welsh" })))
            .await
            .unwrap();
        assert!(matches!(reply, Reply::Done { .. }));
        assert_eq!(*desktop.core.woken.lock().unwrap(), vec![ws.clone()]);
    })
    .await
    .expect("test timed out");
}

#[tokio::test]
async fn last_direct_disable_removes_cache_without_bootstrapping() {
    timeout(HANG, async {
        let temp = Temp::new();
        let (desktop, mock, ws) = fixture(&temp, false).await;
        call_ok(&desktop, unlock()).await;
        let barrier = desktop.coordinator.quiesce().await;
        let root = temp.0.join("arti-state");
        std::fs::create_dir_all(&root).unwrap();
        desktop
            .core
            .with_db(|db| enable_worksite_sync_on_db(db, &ws, SyncMode::DirectArti, None))
            .unwrap();
        desktop.coordinator.purge_if_unused().await.unwrap();
        assert!(root.exists());
        desktop
            .core
            .with_db(|db| disable_worksite_sync_on_db(db, &ws))
            .unwrap();
        desktop.coordinator.purge_if_unused().await.unwrap();
        assert!(!root.exists());
        barrier.resume().unwrap();
        assert!(mock.0.lock().unwrap().is_empty());
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn locked_desktop_rejects_transport_before_launch() {
    timeout(HANG, async {
        let temp = Temp::new();
        let desktop = Desktop::new(App::locked(temp.0.join("workers.sqlite").to_str().unwrap()));
        let (res, _) = desktop
            .call(action("sync", json!({"action":"link"})))
            .await
            .unwrap();
        assert!(
            matches!(res, Reply::Failed(ref f) if f.code == "sync_locked"),
            "{res:?}"
        );
        assert_eq!(desktop.coordinator.worker_count().await, 0);
    })
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dropped_quiesce_guard_resumes_sync_workers() {
    timeout(HANG, async {
        let temp = Temp::new();
        let (desktop, mock, _) = fixture(&temp, true).await;
        call_ok(&desktop, unlock()).await;
        wait_for(|| mock.count("/2/files/upload") == 1).await;
        {
            let _guard = desktop.coordinator.quiesce().await;
            // Dropped without calling resume() (simulates panic or future cancellation).
        }
        wait_for(|| mock.count("/2/files/upload") == 2).await;
        assert_eq!(desktop.coordinator.worker_count().await, 1);
    })
    .await
    .expect("test timed out");
}

#[tokio::test]
async fn pending_direct_join_keeps_arti_state_until_cleared() {
    timeout(HANG, async {
        let temp = Temp::new();
        let (desktop, _, ws) = fixture(&temp, false).await;
        call_ok(&desktop, unlock()).await;
        let root = temp.0.join("arti-state");
        std::fs::create_dir_all(&root).unwrap();
        let invite_id = desktop
            .core
            .with_db(|db| {
                let mut id = [9u8; 16];
                id[0] = 7;
                let ticket = Invite {
                    mode: SyncMode::DirectArti,
                    worksite_name: "Fixture Worksite".into(),
                    inviter_name: "This computer".into(),
                    invite_id: id,
                    worksite_tag: [1u8; 16],
                    epoch: 1,
                    inviter_ed25519_pk: [2u8; 32],
                    bootstrap_secret: wobble_core::sync::crypto::BootstrapSecret::generate()?,
                    endpoint: Some("example.onion".into()),
                    submit_by: i64::MAX,
                };
                wobble_core::sync::api::prepare_join(db, &ticket, None)?;
                let _ = ws;
                Ok(id)
            })
            .unwrap();
        desktop.coordinator.purge_if_unused().await.unwrap();
        assert!(root.exists());
        desktop
            .core
            .with_db(|db| wobble_core::sync::api::clear_attempt(db, &invite_id))
            .unwrap();
        desktop.coordinator.purge_if_unused().await.unwrap();
        assert!(!root.exists());
    })
    .await
    .unwrap();
}

// Storage operations. Restore, passphrase change, Worksite deletion and Erase pause Sync;
// export does not. Each is tried with an edit still queued for delivery.

#[derive(Clone, Copy, Debug, PartialEq)]
enum Operation {
    Export,
    Restore,
    PassphraseChange,
    DeleteWorksite,
    Erase,
}

struct Synced {
    temp: Temp,
    desktop: Arc<Desktop>,
    mock: Mock,
    ws: String,
    /// The upload path of every queued envelope, oldest first.
    queued: Vec<String>,
}

/// An unlocked, synced Desktop whose first upload is stalled, with a new Worker queued behind it.
async fn synced() -> Synced {
    let temp = Temp::new();
    let (desktop, mock, ws) = fixture(&temp, true).await;
    call_ok(&desktop, unlock()).await;
    wait_for(|| {
        mock.count("/2/files/upload") == 1 && mock.count("/2/files/list_folder/longpoll") == 1
    })
    .await;
    let mut create = action("createWorker", json!({"name":"Synthetic Queued"}));
    create.worksite = Some(ws.clone());
    call_ok(&desktop, create).await;
    let queued = outbox(&desktop, &ws);
    assert!(queued.len() > 1, "the Worker is not queued");
    Synced {
        temp,
        desktop,
        mock,
        ws,
        queued,
    }
}

fn outbox(desktop: &Desktop, ws: &str) -> Vec<String> {
    desktop
        .core
        .with_db(|db| list_pending_outbox(db.conn(), ws, 64))
        .unwrap()
        .iter()
        .map(|row| {
            let hash: String = row.envelope_id.iter().map(|b| format!("{b:02x}")).collect();
            format!("/{hash}.wbld")
        })
        .collect()
}

fn worker_names(desktop: &Desktop) -> Vec<String> {
    desktop
        .core
        .with_db(|db| {
            let mut statement = db
                .conn()
                .prepare("SELECT name FROM workers ORDER BY name")?;
            let names = statement
                .query_map([], |row| row.get(0))?
                .collect::<Result<_, _>>()?;
            Ok(names)
        })
        .unwrap()
}

fn back_up(path: &std::path::Path) -> Call {
    action("backUp", json!({ "path": path }))
}

impl Operation {
    /// A call this operation accepts.
    fn call(self, s: &Synced) -> Call {
        match self {
            Self::Export => back_up(&s.temp.0.join("export.sqlite")),
            Self::Restore => {
                let backup = s.temp.0.join("source.sqlite");
                drop(
                    OpenDatabase::create(&backup, Secret::from_passphrase("backup").unwrap())
                        .unwrap(),
                );
                action(
                    "restore",
                    json!({"path":backup,"sourcePassphrase":"backup"}),
                )
            }
            Self::PassphraseChange => action(
                "changePassphrase",
                json!({"current":"local","next":"next","confirm":"next"}),
            ),
            Self::DeleteWorksite => delete_worksite(s.ws.clone()),
            Self::Erase => action("erase", json!({"confirm":"erase"})),
        }
    }

    /// A call that fails inside the operation itself, and the code it fails with.
    fn failing_call(self, s: &Synced) -> (Call, &'static str) {
        let mut call = self.call(s);
        let code = match self {
            Self::Export => {
                call = back_up(&s.temp.0.join("missing").join("export.sqlite"));
                "backup_destination_invalid"
            }
            // The backup passes the first checks, so this fails with the live database closed.
            Self::Restore => {
                let backup = s.temp.0.join("source.sqlite");
                OpenDatabase::open(&backup, Secret::from_passphrase("backup").unwrap())
                    .unwrap()
                    .db()
                    .unwrap()
                    .conn()
                    .execute_batch("DROP TABLE app_settings;")
                    .unwrap();
                "restore_failed"
            }
            Self::PassphraseChange => {
                call.input = json!({"current":"wrong","next":"next","confirm":"next"});
                "boot_wrong_key"
            }
            // Both delete the Worksite's row, which the database is made to refuse.
            Self::DeleteWorksite | Self::Erase => {
                s.desktop
                    .core
                    .with_db(|db| {
                        db.conn().execute_batch(
                            "CREATE TEMP TRIGGER refuse_delete BEFORE DELETE ON worksites \
                             BEGIN SELECT RAISE(ABORT, 'injected'); END;",
                        )?;
                        Ok(())
                    })
                    .unwrap();
                if self == Self::Erase {
                    "erase_failed"
                } else {
                    "database"
                }
            }
        };
        (call, code)
    }
}

/// Makes a call and stops inside its handler, which holds the database lock. Send
/// `true` to run the real operation, or `false` to leave the database untouched. The returned
/// future is not polled again until the caller awaits it, so dropping it instead abandons the
/// operation with nothing after the handler done.
async fn hold(
    desktop: &Desktop,
    call: Call,
) -> (
    Pin<Box<impl Future<Output = Result<Reply, &'static str>> + '_>>,
    Sender<bool>,
) {
    let (entered, inside) = tokio::sync::oneshot::channel();
    let (release, run) = channel();
    let mut dispatched = Box::pin(async move {
        desktop
            .call_with(call, move |app, call| {
                entered.send(()).unwrap();
                if run.recv().unwrap() {
                    app.call(call, &RandomId)
                } else {
                    Reply::Failed(wobble_core::actions::Failure {
                        code: "cancelled",
                        message: "Cancelled.".to_owned(),
                        details: None,
                    })
                }
            })
            .await
            .map(|(reply, _)| reply)
    });
    tokio::select! {
        biased;
        _ = &mut dispatched => panic!("the request finished without reaching its handler"),
        entered = inside => entered.unwrap(),
    }
    (dispatched, release)
}

async fn holds_sync_still(operation: Operation) {
    let s = synced().await;
    let (dispatched, release) = hold(&s.desktop, operation.call(&s)).await;

    // The stalled upload and subscription are dropped, and nothing replaces them.
    wait_for(|| s.mock.1.open.load(Ordering::SeqCst) == 0).await;
    let seen = s.mock.0.lock().unwrap().len();
    // Longer than a Sync worker's 1.5 s flush tick.
    sleep(Duration::from_secs(2)).await;
    assert_eq!(s.mock.0.lock().unwrap().len(), seen);
    assert_eq!(s.mock.1.open.load(Ordering::SeqCst), 0);
    // The handler has the database lock, and the pause still has the coordinator's.
    assert!(s.desktop.core.app.try_lock().is_err());
    assert!(timeout(
        Duration::from_millis(50),
        s.desktop.coordinator.worker_count()
    )
    .await
    .is_err());

    s.mock.1.accept_uploads.store(true, Ordering::SeqCst);
    release.send(true).unwrap();
    let reply = dispatched.await.unwrap();
    assert!(matches!(reply, Reply::Done { .. }), "{reply:?}");

    if operation == Operation::PassphraseChange {
        wait_for(|| s.queued.iter().all(|path| s.mock.count(path) > 0)).await;
        assert_eq!(s.desktop.coordinator.worker_count().await, 1);
    } else {
        // Nothing is left to sync.
        assert_eq!(s.desktop.coordinator.worker_count().await, 0);
        assert!(worker_names(&s.desktop).is_empty());
    }
}

async fn resumes_after_failure(operation: Operation) {
    let s = synced().await;
    let (call, code) = operation.failing_call(&s);
    s.mock.1.accept_uploads.store(true, Ordering::SeqCst);
    let (reply, _) = s.desktop.call(call).await.unwrap();
    let Reply::Failed(failure) = reply else {
        panic!("expected failure, got {reply:?}");
    };
    assert_eq!(failure.code, code, "{failure:?}");
    if operation == Operation::Restore {
        // It got as far as taking a safety copy.
        assert!(
            failure
                .details
                .as_ref()
                .is_some_and(|details| details["recoveryPath"].is_string()),
            "{failure:?}"
        );
    }

    assert_eq!(worker_names(&s.desktop), ["Synthetic Queued"]);
    // The stalled first envelope is sent again, then everything queued behind it.
    wait_for(|| {
        s.mock.count(&s.queued[0]) >= 2 && s.queued.iter().all(|path| s.mock.count(path) > 0)
    })
    .await;
    assert_eq!(s.desktop.coordinator.worker_count().await, 1);
}

/// Export leaves Sync running: it only locks the database while it copies.
async fn export_while_syncing(call: impl FnOnce(&Synced) -> (Call, Option<&'static str>)) {
    let s = synced().await;
    let (call, code) = call(&s);
    let (dispatched, release) = hold(&s.desktop, call).await;

    assert!(s.desktop.core.app.try_lock().is_err());
    assert!(s.mock.1.open.load(Ordering::SeqCst) > 0);
    assert_eq!(s.desktop.coordinator.worker_count().await, 1);

    release.send(true).unwrap();
    let failed = match dispatched.await.unwrap() {
        Reply::Done { .. } => None,
        Reply::Failed(failure) => Some(failure.code),
    };
    assert_eq!(failed, code);
    assert_eq!(worker_names(&s.desktop), ["Synthetic Queued"]);
    assert_eq!(outbox(&s.desktop, &s.ws), s.queued);
    assert_eq!(s.desktop.coordinator.worker_count().await, 1);
}

/// Drops the operation while its handler is open, closes the database, and opens the same file
/// in a new `Desktop`. `written` says whether the handler had done its work by then.
async fn quit_partway(operation: Operation, written: bool) {
    let s = synced().await;
    let (dispatched, release) = hold(&s.desktop, operation.call(&s)).await;
    release.send(written).unwrap();
    // Dropping the pause restarts Sync, which waits here for the handler to release the database.
    drop(dispatched);
    s.desktop.coordinator.quiesce().await.stop();
    drop(s.desktop.core.app.lock().unwrap().take());

    let (desktop, mock) = shell_fixture(s.temp.0.join("workers.sqlite")).await;
    mock.1.accept_uploads.store(true, Ordering::SeqCst);
    let passphrase = if written && operation == Operation::PassphraseChange {
        "next"
    } else {
        "local"
    };
    call_ok(
        &desktop,
        action("unlock", json!({ "passphrase": passphrase })),
    )
    .await;

    let removed = written
        && matches!(
            operation,
            Operation::Restore | Operation::DeleteWorksite | Operation::Erase
        );
    if removed {
        assert!(worker_names(&desktop).is_empty());
        assert_eq!(desktop.coordinator.worker_count().await, 0);
        assert!(mock.0.lock().unwrap().is_empty());
    } else {
        assert_eq!(worker_names(&desktop), ["Synthetic Queued"]);
        wait_for(|| s.queued.iter().all(|path| mock.count(path) > 0)).await;
        assert_eq!(desktop.coordinator.worker_count().await, 1);
    }
}

async fn quit_before_and_after_writing(operation: Operation) {
    for written in [false, true] {
        timeout(HANG, quit_partway(operation, written))
            .await
            .expect("test timed out");
    }
}

macro_rules! storage_tests {
    ($($name:ident => $body:expr;)*) => {$(
        #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
        async fn $name() {
            timeout(HANG, $body).await.expect("test timed out");
        }
    )*};
}
storage_tests! {
    restore_holds_sync_still => holds_sync_still(Operation::Restore);
    passphrase_change_holds_sync_still => holds_sync_still(Operation::PassphraseChange);
    worksite_deletion_holds_sync_still => holds_sync_still(Operation::DeleteWorksite);
    erase_holds_sync_still => holds_sync_still(Operation::Erase);
    failed_restore_resumes_sync => resumes_after_failure(Operation::Restore);
    failed_passphrase_change_resumes_sync => resumes_after_failure(Operation::PassphraseChange);
    failed_worksite_deletion_resumes_sync => resumes_after_failure(Operation::DeleteWorksite);
    failed_erase_resumes_sync => resumes_after_failure(Operation::Erase);
    export_leaves_sync_running => export_while_syncing(|s| (Operation::Export.call(s), None));
    failed_export_leaves_sync_running =>
        export_while_syncing(|s| {
            let (call, code) = Operation::Export.failing_call(s);
            (call, Some(code))
        });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn quit_during_export_keeps_queued_edits() {
    quit_before_and_after_writing(Operation::Export).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn quit_during_restore_keeps_one_whole_database() {
    quit_before_and_after_writing(Operation::Restore).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn quit_during_passphrase_change_keeps_queued_edits() {
    quit_before_and_after_writing(Operation::PassphraseChange).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn quit_during_worksite_deletion_keeps_one_whole_database() {
    quit_before_and_after_writing(Operation::DeleteWorksite).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn quit_during_erase_keeps_one_whole_database() {
    quit_before_and_after_writing(Operation::Erase).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn sync_actions_are_refused_while_app_locked() {
    let dir = Temp::new();
    let path = dir.0.join("workers.sqlite");
    let passphrase = "synthetic-sync-lock-passphrase";
    let secret = Secret::from_passphrase(passphrase).unwrap();
    let app = App::open_keyed(path.to_str().unwrap(), Some(&secret));
    let desktop = Desktop::new(app);

    let (lock_reply, _) = desktop
        .call(Call {
            action: "lock".to_owned(),
            input: Value::Null,
            worksite: None,
            locale: None,
        })
        .await
        .unwrap();
    assert!(matches!(lock_reply, Reply::Done { .. }), "{lock_reply:?}");

    for (action, input) in [
        ("syncAccount", Value::Null),
        ("syncStatus", Value::Null),
        ("sync", json!({ "command": "unlink" })),
    ] {
        let (reply, _) = desktop
            .call(Call {
                action: action.to_owned(),
                input,
                worksite: None,
                locale: None,
            })
            .await
            .unwrap();
        assert!(
            matches!(reply, Reply::Failed(ref failure) if failure.code == wobble_core::key::APP_LOCKED_CODE),
            "{action} should be refused while app-locked, got {reply:?}"
        );
    }

    let (unlock_reply, _) = desktop
        .call(Call {
            action: "unlockApp".to_owned(),
            input: json!({ "passphrase": passphrase }),
            worksite: None,
            locale: None,
        })
        .await
        .unwrap();
    assert!(
        matches!(unlock_reply, Reply::Done { .. }),
        "{unlock_reply:?}"
    );

    let (account_reply, _) = desktop
        .call(Call {
            action: "syncAccount".to_owned(),
            input: Value::Null,
            worksite: None,
            locale: None,
        })
        .await
        .unwrap();
    assert!(
        matches!(account_reply, Reply::Done { .. }),
        "{account_reply:?}"
    );
}
