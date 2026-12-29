//! Touch ID unlock right after launch (#703).
//!
//! Stores a Secure Enclave key representation, one-time ECDH public key, and AES-GCM sealed
//! passphrase in a single user-readable-only (`0600`) file beside the database. The passphrase
//! never crosses to the webview: the host opens it and calls the core's ordinary `unlock` action,
//! wiping the plaintext immediately afterward.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use zeroize::Zeroizing;

use crate::touch_id::{sanitize_reason, TouchIdOutcome};

const FILE_NAME: &str = "touch-id-launch.bin";
const FILE_MAGIC: &[u8; 4] = b"WBTI";
const FILE_VERSION: u8 = 1;
const MAX_PART_LEN: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedBlob {
    pub key_representation: Vec<u8>,
    pub ephemeral_public_key: Vec<u8>,
    pub sealed_bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchError {
    /// Keep the sealed file and report this Touch ID outcome.
    Keep(TouchIdOutcome),
    /// Delete the sealed file (corrupt blob or chip rejected the key) and fall back to passphrase.
    DeleteFile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TouchIdLaunchEnableOutcome {
    Enabled,
    WrongPassphrase,
    Unavailable,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TouchIdLaunchUnlockResult {
    pub outcome: TouchIdOutcome,
    pub status: Option<serde_json::Value>,
}

/// Hardware security chip boundary. Production macOS uses the Swift CryptoKit Secure Enclave
/// bridge; non-macOS returns Unavailable; tests inject a fake here.
pub trait LaunchCipher: Send + Sync {
    fn is_available(&self) -> bool;
    fn seal(&self, secret: &[u8]) -> Result<SealedBlob, LaunchError>;
    fn open(&self, blob: &SealedBlob, reason: &str) -> Result<Zeroizing<Vec<u8>>, LaunchError>;
}

/// Path to the sealed launch-unlock file beside `db_path`.
pub fn launch_file_path(db_path: &str) -> PathBuf {
    Path::new(db_path).with_file_name(FILE_NAME)
}

/// Whether a successful core action must delete the sealed launch-unlock file.
pub fn should_delete_launch_file_after_action(action: &str, input: &serde_json::Value) -> bool {
    match action {
        "changePassphrase" | "restore" | "erase" | "resetSettings" => true,
        "saveSettings" => {
            input
                .get("touchIdUnlock")
                .and_then(serde_json::Value::as_bool)
                == Some(false)
        }
        _ => false,
    }
}

pub fn encode_blob(blob: &SealedBlob) -> Result<Vec<u8>, LaunchError> {
    for part in [
        &blob.key_representation,
        &blob.ephemeral_public_key,
        &blob.sealed_bytes,
    ] {
        if part.is_empty() || part.len() > MAX_PART_LEN {
            return Err(LaunchError::DeleteFile);
        }
    }
    let total = 4
        + 1
        + 4
        + blob.key_representation.len()
        + 4
        + blob.ephemeral_public_key.len()
        + 4
        + blob.sealed_bytes.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(FILE_MAGIC);
    out.push(FILE_VERSION);
    for part in [
        &blob.key_representation,
        &blob.ephemeral_public_key,
        &blob.sealed_bytes,
    ] {
        out.extend_from_slice(&(part.len() as u32).to_be_bytes());
        out.extend_from_slice(part);
    }
    Ok(out)
}

pub fn decode_blob(bytes: &[u8]) -> Result<SealedBlob, LaunchError> {
    if bytes.len() < 5 || &bytes[0..4] != FILE_MAGIC || bytes[4] != FILE_VERSION {
        return Err(LaunchError::DeleteFile);
    }
    let mut rest = &bytes[5..];
    let mut take_part = || -> Result<Vec<u8>, LaunchError> {
        if rest.len() < 4 {
            return Err(LaunchError::DeleteFile);
        }
        let len = u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
        rest = &rest[4..];
        if len == 0 || len > MAX_PART_LEN || rest.len() < len {
            return Err(LaunchError::DeleteFile);
        }
        let part = rest[..len].to_vec();
        rest = &rest[len..];
        Ok(part)
    };
    let key_representation = take_part()?;
    let ephemeral_public_key = take_part()?;
    let sealed_bytes = take_part()?;
    if !rest.is_empty() {
        return Err(LaunchError::DeleteFile);
    }
    Ok(SealedBlob {
        key_representation,
        ephemeral_public_key,
        sealed_bytes,
    })
}

#[derive(Clone)]
pub struct TouchIdLaunchStore {
    path: PathBuf,
    cipher: Arc<dyn LaunchCipher>,
}

impl TouchIdLaunchStore {
    pub fn new(db_path: &str, cipher: Arc<dyn LaunchCipher>) -> Self {
        Self {
            path: launch_file_path(db_path),
            cipher,
        }
    }

    pub fn platform(db_path: &str) -> Self {
        Self::new(db_path, platform_cipher())
    }

    pub fn is_available(&self) -> bool {
        self.cipher.is_available()
    }

    pub fn has_sealed_file(&self) -> bool {
        self.cipher.is_available() && self.path.is_file()
    }

    pub fn delete_file(&self) {
        let _ = fs::remove_file(&self.path);
    }

    pub fn seal_and_write(&self, passphrase: &str) -> Result<(), LaunchError> {
        if !self.cipher.is_available() {
            return Err(LaunchError::Keep(TouchIdOutcome::Unavailable));
        }
        let blob = self.cipher.seal(passphrase.as_bytes())?;
        let encoded = encode_blob(&blob)?;
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|_| LaunchError::Keep(TouchIdOutcome::Unavailable))?;
        }
        let tmp_name = format!(".{}.tmp.{}", FILE_NAME, std::process::id());
        let tmp_path = self.path.with_file_name(tmp_name);
        let write_result = (|| -> std::io::Result<()> {
            let mut opts = fs::OpenOptions::new();
            opts.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut file = opts.open(&tmp_path)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600))?;
            }
            file.write_all(&encoded)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp_path, &self.path)?;
            Ok(())
        })();
        if write_result.is_err() {
            let _ = fs::remove_file(&tmp_path);
            return Err(LaunchError::Keep(TouchIdOutcome::Unavailable));
        }
        Ok(())
    }

    /// Reads the sealed file and asks the chip to open it after Touch ID.
    ///
    /// - Cancel, wrong finger (`Failed`), lockout, and transient unavailability KEEP the file.
    /// - Unreadable/corrupt files or chip rejection (`CorruptOrRejected`) DELETE the file.
    pub fn open_secret(&self, reason: &str) -> Result<Zeroizing<String>, TouchIdOutcome> {
        if !self.cipher.is_available() || !self.path.is_file() {
            return Err(TouchIdOutcome::Unavailable);
        }
        let raw = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(_) => {
                self.delete_file();
                return Err(TouchIdOutcome::Unavailable);
            }
        };
        let blob = match decode_blob(&raw) {
            Ok(blob) => blob,
            Err(_) => {
                self.delete_file();
                return Err(TouchIdOutcome::Unavailable);
            }
        };
        let clean_reason = sanitize_reason(reason);
        match self.cipher.open(&blob, &clean_reason) {
            Ok(bytes) => match String::from_utf8(bytes.to_vec()) {
                Ok(text) => Ok(Zeroizing::new(text)),
                Err(_) => {
                    self.delete_file();
                    Err(TouchIdOutcome::Unavailable)
                }
            },
            Err(LaunchError::Keep(outcome)) => Err(outcome),
            Err(LaunchError::DeleteFile) => {
                self.delete_file();
                Err(TouchIdOutcome::Unavailable)
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::{LaunchCipher, LaunchError, SealedBlob};
    use crate::touch_id::TouchIdOutcome;
    use zeroize::Zeroizing;

    const STATUS_OK: i32 = 0;
    const STATUS_CANCELLED: i32 = 1;
    const STATUS_FAILED: i32 = 2;
    const STATUS_LOCKOUT: i32 = 3;
    const STATUS_CORRUPT_OR_REJECTED: i32 = 4;

    extern "C" {
        fn wobble_se_is_available() -> bool;
        fn wobble_se_seal(
            secret_ptr: *const u8,
            secret_len: usize,
            out_key_ptr: *mut *mut u8,
            out_key_len: *mut usize,
            out_ephem_ptr: *mut *mut u8,
            out_ephem_len: *mut usize,
            out_sealed_ptr: *mut *mut u8,
            out_sealed_len: *mut usize,
        ) -> i32;
        fn wobble_se_open(
            key_ptr: *const u8,
            key_len: usize,
            ephem_ptr: *const u8,
            ephem_len: usize,
            sealed_ptr: *const u8,
            sealed_len: usize,
            reason_ptr: *const u8,
            reason_len: usize,
            out_secret_ptr: *mut *mut u8,
            out_secret_len: *mut usize,
        ) -> i32;
        fn wobble_se_free(ptr: *mut u8, len: usize);
    }

    fn map_status(code: i32) -> LaunchError {
        match code {
            STATUS_CANCELLED => LaunchError::Keep(TouchIdOutcome::Cancelled),
            STATUS_FAILED => LaunchError::Keep(TouchIdOutcome::Failed),
            STATUS_LOCKOUT => LaunchError::Keep(TouchIdOutcome::Lockout),
            STATUS_CORRUPT_OR_REJECTED => LaunchError::DeleteFile,
            _ => LaunchError::Keep(TouchIdOutcome::Unavailable),
        }
    }

    unsafe fn take_heap_vec(ptr: *mut u8, len: usize) -> Vec<u8> {
        if ptr.is_null() || len == 0 {
            return Vec::new();
        }
        let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
        let out = slice.to_vec();
        unsafe { wobble_se_free(ptr, len) };
        out
    }

    pub struct SecureEnclaveCipher;

    impl LaunchCipher for SecureEnclaveCipher {
        fn is_available(&self) -> bool {
            unsafe { wobble_se_is_available() }
        }

        fn seal(&self, secret: &[u8]) -> Result<SealedBlob, LaunchError> {
            let mut key_ptr: *mut u8 = std::ptr::null_mut();
            let mut key_len: usize = 0;
            let mut ephem_ptr: *mut u8 = std::ptr::null_mut();
            let mut ephem_len: usize = 0;
            let mut sealed_ptr: *mut u8 = std::ptr::null_mut();
            let mut sealed_len: usize = 0;

            let code = unsafe {
                wobble_se_seal(
                    secret.as_ptr(),
                    secret.len(),
                    &mut key_ptr,
                    &mut key_len,
                    &mut ephem_ptr,
                    &mut ephem_len,
                    &mut sealed_ptr,
                    &mut sealed_len,
                )
            };
            if code != STATUS_OK {
                unsafe {
                    wobble_se_free(key_ptr, key_len);
                    wobble_se_free(ephem_ptr, ephem_len);
                    wobble_se_free(sealed_ptr, sealed_len);
                }
                return Err(map_status(code));
            }
            let key_representation = unsafe { take_heap_vec(key_ptr, key_len) };
            let ephemeral_public_key = unsafe { take_heap_vec(ephem_ptr, ephem_len) };
            let sealed_bytes = unsafe { take_heap_vec(sealed_ptr, sealed_len) };
            Ok(SealedBlob {
                key_representation,
                ephemeral_public_key,
                sealed_bytes,
            })
        }

        fn open(&self, blob: &SealedBlob, reason: &str) -> Result<Zeroizing<Vec<u8>>, LaunchError> {
            let mut secret_ptr: *mut u8 = std::ptr::null_mut();
            let mut secret_len: usize = 0;
            let reason_bytes = reason.as_bytes();
            let code = unsafe {
                wobble_se_open(
                    blob.key_representation.as_ptr(),
                    blob.key_representation.len(),
                    blob.ephemeral_public_key.as_ptr(),
                    blob.ephemeral_public_key.len(),
                    blob.sealed_bytes.as_ptr(),
                    blob.sealed_bytes.len(),
                    reason_bytes.as_ptr(),
                    reason_bytes.len(),
                    &mut secret_ptr,
                    &mut secret_len,
                )
            };
            if code != STATUS_OK {
                unsafe { wobble_se_free(secret_ptr, secret_len) };
                return Err(map_status(code));
            }
            let bytes = unsafe { take_heap_vec(secret_ptr, secret_len) };
            Ok(Zeroizing::new(bytes))
        }
    }
}

#[cfg(not(target_os = "macos"))]
struct UnavailableCipher;

#[cfg(not(target_os = "macos"))]
impl LaunchCipher for UnavailableCipher {
    fn is_available(&self) -> bool {
        false
    }
    fn seal(&self, _secret: &[u8]) -> Result<SealedBlob, LaunchError> {
        Err(LaunchError::Keep(TouchIdOutcome::Unavailable))
    }
    fn open(&self, _blob: &SealedBlob, _reason: &str) -> Result<Zeroizing<Vec<u8>>, LaunchError> {
        Err(LaunchError::Keep(TouchIdOutcome::Unavailable))
    }
}

fn platform_cipher() -> Arc<dyn LaunchCipher> {
    #[cfg(target_os = "macos")]
    {
        Arc::new(macos::SecureEnclaveCipher)
    }
    #[cfg(not(target_os = "macos"))]
    {
        Arc::new(UnavailableCipher)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::Desktop;
    use serde_json::json;
    use std::sync::Mutex;
    use wobble_core::actions::{Call, Reply};
    use wobble_core::handle::App;

    struct FakeCipher {
        available: bool,
        next_open_error: Mutex<Option<LaunchError>>,
    }

    impl FakeCipher {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                available: true,
                next_open_error: Mutex::new(None),
            })
        }
        fn fail_next_open(&self, err: LaunchError) {
            *self.next_open_error.lock().unwrap() = Some(err);
        }
    }

    impl LaunchCipher for FakeCipher {
        fn is_available(&self) -> bool {
            self.available
        }
        fn seal(&self, secret: &[u8]) -> Result<SealedBlob, LaunchError> {
            // XOR with a fixed synthetic mask in tests so plaintext never sits raw in the file.
            let masked: Vec<u8> = secret.iter().map(|b| b ^ 0x5A).collect();
            Ok(SealedBlob {
                key_representation: b"fake-chip-key-rep".to_vec(),
                ephemeral_public_key: b"fake-ephem-pub".to_vec(),
                sealed_bytes: masked,
            })
        }
        fn open(
            &self,
            blob: &SealedBlob,
            _reason: &str,
        ) -> Result<Zeroizing<Vec<u8>>, LaunchError> {
            if let Some(err) = self.next_open_error.lock().unwrap().take() {
                return Err(err);
            }
            if blob.key_representation != b"fake-chip-key-rep" {
                return Err(LaunchError::DeleteFile);
            }
            let plain: Vec<u8> = blob.sealed_bytes.iter().map(|b| b ^ 0x5A).collect();
            Ok(Zeroizing::new(plain))
        }
    }

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "wobble-touch-id-launch-{label}-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn call(action: &str, input: serde_json::Value) -> Call {
        Call {
            action: action.to_owned(),
            input,
            worksite: None,
            locale: None,
        }
    }

    #[tokio::test]
    async fn setup_unlock_cancel_stale_and_no_passphrase_in_reply_or_logs() {
        let dir = temp_dir("lifecycle");
        let db_path = dir.join("workers.sqlite");
        let log_dir = dir.join("logs");
        let passphrase = "synthetic-launch-passphrase-703";
        let cipher = FakeCipher::new();

        // 1. Create encrypted DB and enable Touch ID launch.
        let mut app = App::locked(db_path.to_str().unwrap());
        app.set_event_log(&log_dir);
        let desktop = Desktop::new_with_launch_cipher(app, cipher.clone());
        let (created, _) = desktop
            .call(call(
                "createData",
                json!({ "passphrase": passphrase, "confirm": passphrase }),
            ))
            .await
            .unwrap();
        assert!(matches!(created, Reply::Done { .. }));

        // Wrong passphrase at set-up writes no file.
        assert_eq!(
            desktop.enable_touch_id_launch(Zeroizing::new("wrong passphrase".to_owned())),
            TouchIdLaunchEnableOutcome::WrongPassphrase
        );
        assert!(!desktop.touch_id_launch_ready());
        assert!(!launch_file_path(db_path.to_str().unwrap()).exists());

        // Exact passphrase writes a 0600 file beside the database.
        assert_eq!(
            desktop.enable_touch_id_launch(Zeroizing::new(passphrase.to_owned())),
            TouchIdLaunchEnableOutcome::Enabled
        );
        let sealed_path = launch_file_path(db_path.to_str().unwrap());
        assert!(sealed_path.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&sealed_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        // Raw passphrase must not sit unencrypted in the file.
        let raw_file = fs::read(&sealed_path).unwrap();
        assert!(
            !raw_file
                .windows(passphrase.len())
                .any(|w| w == passphrase.as_bytes()),
            "sealed file must not contain plaintext passphrase"
        );
        drop(desktop);

        // 2. Cold restart: reopen locked App with the same DB and sealed file.
        let mut restarted = App::locked(db_path.to_str().unwrap());
        restarted.set_event_log(&log_dir);
        let desktop = Desktop::new_with_launch_cipher(restarted, cipher.clone());
        assert!(desktop.touch_id_launch_ready());

        // Cancel, wrong finger, and lockout all KEEP the file and leave DB locked.
        for (err, expected) in [
            (
                LaunchError::Keep(TouchIdOutcome::Cancelled),
                TouchIdOutcome::Cancelled,
            ),
            (
                LaunchError::Keep(TouchIdOutcome::Failed),
                TouchIdOutcome::Failed,
            ),
            (
                LaunchError::Keep(TouchIdOutcome::Lockout),
                TouchIdOutcome::Lockout,
            ),
        ] {
            cipher.fail_next_open(err);
            let (result, _) = desktop
                .unlock_at_launch_with_touch_id("Unlock Wobble".to_owned())
                .await;
            assert_eq!(result.outcome, expected);
            assert!(result.status.is_none());
            assert!(
                sealed_path.is_file(),
                "file must be kept after {expected:?}"
            );
        }

        // Real touch unlocks through the ordinary `unlock` action; reply has no passphrase.
        let (result, _) = desktop
            .unlock_at_launch_with_touch_id("Unlock Wobble".to_owned())
            .await;
        assert_eq!(result.outcome, TouchIdOutcome::Unlocked);
        let reply_json = serde_json::to_string(&result).unwrap();
        assert!(!reply_json.contains(passphrase));
        assert_eq!(
            result.status.as_ref().and_then(|s| s.get("state")),
            Some(&json!("open"))
        );

        // Verify the passphrase never appeared in any log file.
        if let Ok(entries) = fs::read_dir(&log_dir) {
            for entry in entries.flatten() {
                let text = fs::read_to_string(entry.path()).unwrap_or_default();
                assert!(
                    !text.contains(passphrase),
                    "passphrase leaked into log file"
                );
            }
        }
        drop(desktop);

        // 3. Stale passphrase inside the sealed file removes the file on attempt.
        let stale_store = TouchIdLaunchStore::new(db_path.to_str().unwrap(), cipher.clone());
        stale_store
            .seal_and_write("stale-wrong-passphrase")
            .unwrap();
        assert!(sealed_path.is_file());
        let desktop =
            Desktop::new_with_launch_cipher(App::locked(db_path.to_str().unwrap()), cipher.clone());
        let (stale_result, _) = desktop
            .unlock_at_launch_with_touch_id("Unlock Wobble".to_owned())
            .await;
        assert_eq!(stale_result.outcome, TouchIdOutcome::Unavailable);
        assert!(
            !sealed_path.exists(),
            "stale passphrase must delete the sealed file"
        );

        // 4. Corrupt file or chip rejection removes the file.
        fs::write(&sealed_path, b"corrupt-bytes").unwrap();
        let (corrupt_result, _) = desktop
            .unlock_at_launch_with_touch_id("Unlock Wobble".to_owned())
            .await;
        assert_eq!(corrupt_result.outcome, TouchIdOutcome::Unavailable);
        assert!(!sealed_path.exists());

        stale_store.seal_and_write(passphrase).unwrap();
        cipher.fail_next_open(LaunchError::DeleteFile);
        let (rejected_result, _) = desktop
            .unlock_at_launch_with_touch_id("Unlock Wobble".to_owned())
            .await;
        assert_eq!(rejected_result.outcome, TouchIdOutcome::Unavailable);
        assert!(!sealed_path.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn every_deletion_case_removes_the_sealed_file() {
        let dir = temp_dir("deletions");
        let db_path = dir.join("workers.sqlite");
        let backup_path = dir.join("backup.sqlite");
        let passphrase = "synthetic-deletion-phrase-1";
        let next_passphrase = "synthetic-deletion-phrase-2";
        let cipher = FakeCipher::new();
        let sealed_path = launch_file_path(db_path.to_str().unwrap());

        let desktop =
            Desktop::new_with_launch_cipher(App::locked(db_path.to_str().unwrap()), cipher.clone());
        let (created, _) = desktop
            .call(call(
                "createData",
                json!({ "passphrase": passphrase, "confirm": passphrase }),
            ))
            .await
            .unwrap();
        assert!(matches!(created, Reply::Done { .. }));

        // Make a backup we can restore from later.
        let (backed_up, _) = desktop
            .call(call(
                "backUp",
                json!({ "path": backup_path.to_str().unwrap() }),
            ))
            .await
            .unwrap();
        assert!(matches!(backed_up, Reply::Done { .. }));

        // Case 1: turning off "Also after launch".
        assert_eq!(
            desktop.enable_touch_id_launch(Zeroizing::new(passphrase.to_owned())),
            TouchIdLaunchEnableOutcome::Enabled
        );
        assert!(sealed_path.is_file());
        desktop.disable_touch_id_launch();
        assert!(!sealed_path.exists(), "disable must remove file");

        // Case 2: turning off Touch ID (`saveSettings({ touchIdUnlock: false })`).
        assert_eq!(
            desktop.enable_touch_id_launch(Zeroizing::new(passphrase.to_owned())),
            TouchIdLaunchEnableOutcome::Enabled
        );
        let (saved, _) = desktop
            .call(call("saveSettings", json!({ "touchIdUnlock": false })))
            .await
            .unwrap();
        assert!(matches!(saved, Reply::Done { .. }));
        assert!(
            !sealed_path.exists(),
            "touchIdUnlock=false must remove file"
        );

        // Case 3: Reset settings.
        assert_eq!(
            desktop.enable_touch_id_launch(Zeroizing::new(passphrase.to_owned())),
            TouchIdLaunchEnableOutcome::Enabled
        );
        let (reset, _) = desktop
            .call(call("resetSettings", serde_json::Value::Null))
            .await
            .unwrap();
        assert!(matches!(reset, Reply::Done { .. }));
        assert!(!sealed_path.exists(), "resetSettings must remove file");

        // Case 4: Passphrase change.
        assert_eq!(
            desktop.enable_touch_id_launch(Zeroizing::new(passphrase.to_owned())),
            TouchIdLaunchEnableOutcome::Enabled
        );
        let (changed, _) = desktop
            .call(call(
                "changePassphrase",
                json!({
                    "current": passphrase,
                    "next": next_passphrase,
                    "confirm": next_passphrase
                }),
            ))
            .await
            .unwrap();
        assert!(matches!(changed, Reply::Done { .. }));
        assert!(!sealed_path.exists(), "changePassphrase must remove file");

        // Case 5: Restore.
        assert_eq!(
            desktop.enable_touch_id_launch(Zeroizing::new(next_passphrase.to_owned())),
            TouchIdLaunchEnableOutcome::Enabled
        );
        let (restored, _) = desktop
            .call(call(
                "restore",
                json!({
                    "path": backup_path.to_str().unwrap(),
                    "sourcePassphrase": passphrase
                }),
            ))
            .await
            .unwrap();
        assert!(matches!(restored, Reply::Done { .. }));
        assert!(!sealed_path.exists(), "restore must remove file");

        // Case 6: Erase all data.
        assert_eq!(
            desktop.enable_touch_id_launch(Zeroizing::new(next_passphrase.to_owned())),
            TouchIdLaunchEnableOutcome::Enabled
        );
        let (erased, _) = desktop
            .call(call("erase", json!({ "confirm": "erase" })))
            .await
            .unwrap();
        assert!(matches!(erased, Reply::Done { .. }));
        assert!(!sealed_path.exists(), "erase must remove file");

        let _ = fs::remove_dir_all(&dir);
    }
}
