//! Deterministic HTTP fixture. Each connection carries one request. A watch channel
//! wakes longpoll only when a new revision is visible in the requested namespace.
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::watch,
    task::JoinHandle,
};
use wobble_core::sync::crypto::{DataEnvelope, KEY_ROTATION_MAGIC};

#[derive(Default)]
pub struct Folder {
    pub files: BTreeMap<String, Vec<u8>>,
    pub history: Vec<Value>,
    owner: String,
    name: String,
    pub pending: BTreeSet<String>,
    members: BTreeSet<String>,
    timestamps: BTreeMap<String, String>,
}
impl Folder {
    pub fn transfer(&mut self, next: &str) {
        self.members
            .insert(std::mem::replace(&mut self.owner, next.into()));
        self.pending.remove(next);
    }
    pub fn access(&self, actor: &str) -> bool {
        self.owner == actor || self.members.contains(actor) || self.pending.contains(actor)
    }
    pub fn inject(&mut self, bytes: Vec<u8>) {
        self.put(format!("{}.wbld", blake3::hash(&bytes).to_hex()), bytes);
    }
    fn put(&mut self, name: String, bytes: Vec<u8>) {
        self.history.push(meta(&name, bytes.len()));
        self.files.insert(name, bytes);
    }
    /// Someone deletes a file by hand.
    pub fn lose(&mut self, bytes: &[u8]) {
        let name = format!("{}.wbld", blake3::hash(bytes).to_hex());
        assert!(self.files.remove(&name).is_some());
        self.history.push(json!({".tag":"deleted","name":name}));
    }
    pub fn wipe(&mut self) {
        self.files.clear();
        self.history.clear()
    }
}
fn meta(name: &str, size: usize) -> Value {
    json!({".tag":"file","name":name,"size":size,"server_modified":"2026-01-01T00:00:00Z"})
}
#[derive(Default)]
pub struct State {
    pub folders: BTreeMap<String, Folder>,
    pub calls: Vec<String>,
    pub throttle: usize,
    pub unauthorized: bool,
    pub unverified: bool,
    pub oversize: bool,
    pub reset: bool,
    pub owner_denied: bool,
    pub deny_removal: bool,
    pub fail_rotation: bool,
    pub challenge: String,
    pub fail_approval: bool,
    pub fail_pointer: bool,
    pub backoff: u64,
    pub page_size: usize,
    pub modified: Option<String>,
    pub offline: bool,
    pub failures: Vec<tokio::time::Instant>,
    pub uploads: Vec<(String, String, String)>,
    pub deleted: Vec<String>,
    pub fail_account: bool,
    pub fail_snapshot: bool,
    pub fail_delete: bool,
}
pub struct Server {
    pub port: u16,
    pub shared: Arc<Mutex<State>>,
    task: JoinHandle<()>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Server {
    pub async fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let shared = Arc::new(Mutex::new(State::default()));
        let state = shared.clone();
        let (tx, _) = watch::channel(0u64);
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, state.clone(), tx.clone()));
            }
        });
        Self { port, shared, task }
    }
    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.shared.lock().unwrap()
    }
}
struct Request {
    method: String,
    actor: String,
    ns: String,
    arg: Value,
    body: Vec<u8>,
}
async fn read(stream: &mut TcpStream) -> Option<Request> {
    let mut buf = Vec::new();
    let index = loop {
        if stream.read_buf(&mut buf).await.ok()? == 0 {
            return None;
        }
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let head = String::from_utf8(buf[..index].to_vec()).unwrap();
    let get = |key: &str| {
        head.lines().find_map(|line| {
            let (k, v) = line.split_once(": ")?;
            k.eq_ignore_ascii_case(key).then_some(v)
        })
    };
    let len: usize = get("content-length").unwrap_or("0").parse().unwrap();
    while buf.len() < index + len {
        if stream.read_buf(&mut buf).await.ok()? == 0 {
            return None;
        }
    }
    let body = buf[index..].to_vec();
    let path = head.split_whitespace().nth(1)?;
    let method = path.strip_prefix("/2/").unwrap_or(path).to_owned();
    let actor = get("authorization")
        .unwrap_or_default()
        .trim_start_matches("Bearer ")
        .to_string();
    let ns = if method.starts_with("files/") {
        let root: Value =
            serde_json::from_str(get("dropbox-api-path-root").expect("missing namespace header"))
                .unwrap();
        assert_eq!(root[".tag"], "namespace_id");
        root["namespace_id"].as_str().unwrap().to_string()
    } else {
        String::new()
    };
    let arg = if let Some(v) = get("dropbox-api-arg") {
        serde_json::from_str(v).unwrap()
    } else {
        serde_json::from_slice(&body).unwrap_or_default()
    };
    Some(Request {
        method,
        actor,
        ns,
        arg,
        body,
    })
}
async fn serve(mut stream: TcpStream, state: Arc<Mutex<State>>, tx: watch::Sender<u64>) {
    let Some(req) = read(&mut stream).await else {
        return;
    };
    let mut rx = tx.subscribe();
    let (status, body) = state.lock().unwrap().reply(&req);
    if req.method == "files/list_folder/longpoll"
        && status == 200
        && state.lock().unwrap().backoff == 0
    {
        loop {
            let revision = state
                .lock()
                .unwrap()
                .folders
                .get(&req.ns)
                .map(|f| f.history.len())
                .unwrap_or_default();
            if req.arg["cursor"]
                .as_str()
                .and_then(|c| c.parse::<usize>().ok())
                != Some(revision)
            {
                break;
            }
            tokio::select! {_=rx.changed()=>{},_=stream.readable()=>return}
        }
    } else if req.method == "files/upload" || req.method == "files/delete_batch" {
        tx.send_modify(|v| *v += 1);
    }
    let head=format!("HTTP/1.1 {status} fixture\r\nContent-Length: {}\r\nRetry-After: 0\r\nConnection: close\r\n\r\n",body.len());
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(&body).await;
}
fn ok(value: Value) -> (u16, Vec<u8>) {
    (200, value.to_string().into_bytes())
}
fn err(code: u16, msg: &str) -> (u16, Vec<u8>) {
    let error = match msg {
        "not_a_member" => json!({".tag":"member_error","member_error":{".tag":msg}}),
        "not_found" | "conflict" => json!({".tag":"path","path":{".tag":msg}}),
        _ => json!({".tag":msg}),
    };
    (
        code,
        json!({"error":error,"error_summary":"fixture"})
            .to_string()
            .into_bytes(),
    )
}
impl State {
    pub fn share_spam(&mut self, target: &str, blobs: Vec<Vec<u8>>) {
        let mut f = Folder {
            owner: "dbid:c".into(),
            name: "f".repeat(32),
            ..Default::default()
        };
        f.pending.insert(target.into());
        for blob in blobs {
            f.inject(blob)
        }
        self.folders.insert("0".into(), f);
    }
    fn reply(&mut self, r: &Request) -> (u16, Vec<u8>) {
        let Request {
            method,
            actor,
            ns,
            arg,
            body,
        } = r;
        let folder_id = arg["shared_folder_id"].as_str().unwrap_or_default();
        self.calls.push(format!("{method}:{ns}{folder_id}"));
        if method == "/oauth2/token" {
            use base64::{prelude::BASE64_URL_SAFE_NO_PAD, Engine};
            use sha2::{Digest, Sha256};
            let form: BTreeMap<_, _> = url::form_urlencoded::parse(body).collect();
            if form["grant_type"] == "authorization_code" {
                assert_eq!(form["code"], "valid");
                assert_eq!(
                    BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(form["code_verifier"].as_bytes())),
                    self.challenge
                );
                return ok(
                    json!({"access_token":"dbid:a","account_id":"dbid:a","refresh_token":"dbid:a"}),
                );
            }
            return ok(json!({"access_token":form["refresh_token"]}));
        }
        if std::mem::take(&mut self.unauthorized) {
            return err(401, "expired_access_token");
        }
        if self.throttle > 0 {
            self.throttle -= 1;
            return err(
                if self.throttle == 0 { 409 } else { 429 },
                "too_many_write_operations",
            );
        }
        if self.unverified {
            return err(409, "email_unverified");
        }
        if method == "users/get_current_account" {
            if std::mem::take(&mut self.fail_account) {
                return err(500, "injected");
            }
            return ok(json!({"account_id":actor,"email":"organizer@example.test"}));
        }
        match method.as_str() {
            "sharing/share_folder" => {
                assert_eq!(arg["acl_update_policy"][".tag"], "editors");
                let name = arg["path"]
                    .as_str()
                    .unwrap()
                    .strip_prefix("/Wobble Sync/")
                    .unwrap();
                assert_eq!(name.len(), 32);
                let id = (self.folders.len() + 1).to_string();
                self.folders.insert(
                    id.clone(),
                    Folder {
                        owner: actor.clone(),
                        name: name.to_string(),
                        ..Folder::default()
                    },
                );
                return ok(json!({".tag":"complete","shared_folder_id":id}));
            }
            "sharing/add_folder_member" => {
                assert_eq!(arg["quiet"], true);
                for member in arg["members"].as_array().unwrap() {
                    let id = &member["member"];
                    let target = id["dropbox_id"]
                        .as_str()
                        .or_else(|| id["email"].as_str())
                        .unwrap();
                    self.folders
                        .get_mut(folder_id)
                        .unwrap()
                        .pending
                        .insert(target.into());
                }
                return ok(Value::Null);
            }
            "sharing/list_mountable_folders" => {
                let entries: Vec<_> = self
                    .folders
                    .iter()
                    .filter(|(_, f)| f.pending.contains(actor))
                    .map(|(id, f)| json!({"shared_folder_id":id,"name":f.name}))
                    .collect();
                return ok(json!({"entries":entries}));
            }
            "sharing/mount_folder" => {
                let folder = self.folders.get_mut(folder_id).unwrap();
                if !folder.pending.remove(actor) {
                    return err(409, "already_mounted");
                }
                folder.members.insert(actor.clone());
                return ok(json!({}));
            }
            "sharing/list_folder_members" => {
                return ok(
                    json!({"users":[{"user":{"account_id":self.folders[folder_id].owner},"access_type":{".tag":"owner"}}]}),
                )
            }
            "sharing/remove_folder_member" => {
                assert_eq!(arg["leave_a_copy"], false);
                let f = self.folders.get_mut(folder_id).unwrap();
                let target = arg["member"]["dropbox_id"]
                    .as_str()
                    .or_else(|| arg["member"]["email"].as_str())
                    .unwrap();
                if self.deny_removal {
                    return err(409, "no_permission");
                }
                if target == f.owner {
                    self.owner_denied = true;
                    return err(409, "folder_owner");
                }
                if !f.members.remove(target) && !f.pending.remove(target) {
                    self.calls.push("not_a_member".into());
                    return err(409, "not_a_member");
                }
                return ok(json!({".tag":"async_job_id","async_job_id":"job"}));
            }
            "sharing/check_remove_member_job_status" => return ok(json!({".tag":"complete"})),
            _ => {}
        }
        let Some(f) = self.folders.get_mut(ns) else {
            return err(409, "not_found");
        };
        if method != "files/list_folder/longpoll" && actor != &f.owner && !f.members.contains(actor)
        {
            return err(409, "no_permission");
        }
        let name = arg["path"]
            .as_str()
            .unwrap_or_default()
            .trim_start_matches('/');
        match method.as_str() {
            "files/upload" => {
                if name.ends_with(".approval") && std::mem::take(&mut self.fail_approval) {
                    return err(500, "injected");
                }
                if name.ends_with(".wbld") {
                    assert_eq!(name, format!("{}.wbld", blake3::hash(body).to_hex()));
                    let kind = if body.starts_with(&KEY_ROTATION_MAGIC) {
                        "rotation".to_string()
                    } else {
                        format!("{:?}", DataEnvelope::decode(body).unwrap().header.kind)
                    };
                    self.calls.push(format!("{kind}:{ns}"));
                    self.uploads.push((actor.clone(), kind.clone(), ns.clone()));
                    if kind == "rotation"
                        && ns == "1"
                        && self.fail_pointer
                        && !f.files.contains_key(name)
                        && !wobble_core::sync::crypto::KeyRotationEnvelope::decode(body)
                            .unwrap()
                            .payload
                            .revoked_device_ids
                            .is_empty()
                    {
                        self.fail_pointer = false;
                        return err(500, "injected");
                    }
                    if kind == "Snapshot" && std::mem::take(&mut self.fail_snapshot) {
                        return err(500, "injected");
                    }
                    if kind == "rotation" && ns == "2" && self.fail_rotation {
                        return err(500, "injected");
                    }
                }
                if f.files.contains_key(name) {
                    return err(409, "conflict");
                }
                f.put(name.into(), body.clone());
                if let Some(time) = self.modified.clone() {
                    f.timestamps.insert(name.into(), time);
                }
                ok(json!({}))
            }
            "files/get_metadata" => match f.files.get(name) {
                Some(b) => {
                    let mut entry = meta(name, b.len());
                    if let Some(time) = f.timestamps.get(name) {
                        entry["server_modified"] = json!(time)
                    }
                    ok(entry)
                }
                None => err(409, "not_found"),
            },
            "files/download" => match f.files.get(name) {
                Some(b) => (200, b.clone()),
                None => err(409, "not_found"),
            },
            "files/list_folder/longpoll" => ok(json!({"changes":true,"backoff":self.backoff})),
            "files/list_folder/get_latest_cursor" => {
                ok(json!({"cursor":f.history.len().to_string()}))
            }
            "files/list_folder" | "files/list_folder/continue" => {
                if self.offline {
                    self.failures.push(tokio::time::Instant::now());
                    return err(503, "offline");
                }
                if method.ends_with("continue") && std::mem::take(&mut self.reset) {
                    return err(409, "reset");
                }
                let start = arg["cursor"]
                    .as_str()
                    .unwrap_or("0")
                    .parse::<usize>()
                    .unwrap();
                let limit = if self.page_size > 0 {
                    self.page_size
                } else {
                    16
                };
                let end = (start + limit).min(f.history.len());
                if end < f.history.len() {
                    self.calls.push("has_more".into());
                }
                let mut entries: Vec<_> = f
                    .history
                    .iter()
                    .skip(start)
                    .take(limit)
                    .filter(|v| {
                        // A first listing says nothing of what was deleted before it.
                        v[".tag"] == "deleted" && method.ends_with("continue")
                            || f.files.contains_key(v["name"].as_str().unwrap())
                    })
                    .cloned()
                    .collect();
                if self.oversize {
                    entries.insert(0, meta(&format!("{}.wbld", "0".repeat(64)), usize::MAX))
                }
                ok(
                    json!({"entries":entries,"cursor":end.to_string(),"has_more":end<f.history.len()}),
                )
            }
            "files/delete_batch" => {
                if std::mem::take(&mut self.fail_delete) {
                    return err(500, "injected");
                }
                for entry in arg["entries"].as_array().unwrap() {
                    let n = entry["path"].as_str().unwrap().trim_start_matches('/');
                    if let Some(bytes) = f.files.remove(n) {
                        self.deleted.push(format!(
                            "{:?}",
                            DataEnvelope::decode(&bytes).unwrap().header.kind
                        ));
                        f.history.push(json!({".tag":"deleted","name":n}));
                    }
                }
                ok(json!({".tag":"complete","entries":[]}))
            }
            _ => panic!("unexpected RPC {method}"),
        }
    }
}
