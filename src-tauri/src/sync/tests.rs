use super::*;
use serde_json::{json, Value};
use std::{path::PathBuf, sync::atomic::AtomicUsize};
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

#[derive(Clone, Default)]
struct Mock(Arc<Mutex<Vec<String>>>);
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
                tokio::spawn(async move {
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
                    // Leave all uploads and subscriptions stalled until the client drops them.
                    let body = match path.as_str() {
                        "/oauth2/token" => r#"{"access_token":"fixture"}"#,
                        "/2/users/get_current_account" => r#"{"email":"fixture@example.test"}"#,
                        "/2/files/list_folder/get_latest_cursor" => r#"{"cursor":"0"}"#,
                        "/2/files/list_folder" | "/2/files/list_folder/continue" => {
                            r#"{"entries":[],"cursor":"0","has_more":false}"#
                        }
                        "/2/sharing/list_mountable_folders" => r#"{"entries":[]}"#,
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
                });
            }
        });
        port
    }
}
fn post(path: &str, body: Value) -> Request {
    Request {
        method: "POST".into(),
        path: path.into(),
        query: String::new(),
        headers: vec![],
        body: Some(body.to_string()),
    }
}
fn unlock() -> Request {
    post("/api/boot-unlock", json!({"passphrase":"local"}))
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
async fn dispatch(desktop: &Desktop, req: Request) {
    let (reply, _) = desktop.dispatch(req).await.unwrap();
    assert_eq!(reply.status, 200, "{:?}", reply.body);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn locked_failed_unlock_and_off_do_not_start_sync() {
    timeout(HANG, async {
        let temp = Temp::new();
        let (desktop, mock, _) = fixture(&temp, false).await;
        assert_eq!(desktop.coordinator.worker_count().await, 0);
        let (err, _) = desktop
            .dispatch(post("/api/boot-unlock", json!({"passphrase":"wrong"})))
            .await
            .unwrap();
        assert_ne!(err.status, 200);
        assert_eq!(desktop.coordinator.worker_count().await, 0);
        dispatch(&desktop, unlock()).await;
        assert_eq!(desktop.coordinator.worker_count().await, 0);
        assert!(mock.0.lock().unwrap().is_empty());
    })
    .await
    .expect("test timed out");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn concurrent_sync_drains_before_rotate_and_delete() {
    timeout(HANG, async {
        let temp = Temp::new();
        let (desktop, mock, ws) = fixture(&temp, true).await;
        let mut delete = post("/api/worksite", Value::Null);
        delete.method = "DELETE".into();
        delete.headers.push(("x-wobble-worksite".into(), ws));
        let rotate = post(
            "/api/boot-change-passphrase",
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
        let restore = post(
            "/api/restore",
            json!({"path":backup,"sourcePassphrase":"backup"}),
        );
        let erase = post("/api/erase", json!({"confirm":"erase"}));
        exercise_barriers(&desktop, &mock, [restore, erase]).await;
    })
    .await
    .expect("test timed out");
}

async fn exercise_barriers(desktop: &Desktop, mock: &Mock, actions: [Request; 2]) {
    assert!(mock.0.lock().unwrap().is_empty());
    dispatch(desktop, unlock()).await;
    for (index, req) in actions.into_iter().enumerate() {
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
        dispatch(desktop, req).await;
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
        dispatch(&desktop, unlock()).await;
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
        dispatch(&desktop, unlock()).await;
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
        dispatch(
            &desktop,
            post(
                "/api/boot-create",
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
        dispatch(&desktop, unlock()).await;
        wait_for(|| mock.count("/2/files/upload") == 1).await;
        let invalid = post("/api/erase", json!({"confirm":"wrong"}));
        let (reply, _) = desktop.dispatch(invalid).await.unwrap();
        assert_ne!(reply.status, 200);
        wait_for(|| mock.count("/2/files/upload") == 2).await;
        let failure = desktop
            .dispatch_with(post("/api/restore", Value::Null), |_, _| {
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
async fn last_direct_disable_removes_cache_without_bootstrapping() {
    timeout(HANG, async {
        let temp = Temp::new();
        let (desktop, mock, ws) = fixture(&temp, false).await;
        dispatch(&desktop, unlock()).await;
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
            .dispatch(Request {
                method: "POST".into(),
                path: "/api/sync".into(),
                headers: vec![],
                query: String::new(),
                body: Some(r#"{"action":"link"}"#.into()),
            })
            .await
            .unwrap();
        assert_eq!(res.body["code"], "sync_locked");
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
        dispatch(&desktop, unlock()).await;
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
        dispatch(&desktop, unlock()).await;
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
