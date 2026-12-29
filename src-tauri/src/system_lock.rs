//! System sleep, fast user switching, and screen-lock observation.
//!
//! The pure mapping from system notices to lock/ignore is cross-platform and unit-tested
//! everywhere. The macOS observer wiring lives behind `cfg(target_os = "macos")` so Linux CI
//! compiles cleanly.

#[cfg(target_os = "macos")]
use std::sync::Arc;

#[cfg(target_os = "macos")]
use crate::sync::Desktop;

/// System-level notices relevant to automatic locking.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemNotice {
    WillSleep,
    SessionDidResignActive,
    ScreenIsLocked,
    DidResignActiveApp,
    DidHide,
    WindowMiniaturize,
    Other,
}

/// Maps a macOS notification name to a [`SystemNotice`].
#[allow(dead_code)]
pub fn classify_notification_name(name: &str) -> SystemNotice {
    match name {
        "NSWorkspaceWillSleepNotification" => SystemNotice::WillSleep,
        "NSWorkspaceSessionDidResignActiveNotification" => SystemNotice::SessionDidResignActive,
        "com.apple.screenIsLocked" => SystemNotice::ScreenIsLocked,
        "NSApplicationDidResignActiveNotification" => SystemNotice::DidResignActiveApp,
        "NSApplicationDidHideNotification" => SystemNotice::DidHide,
        "NSWindowWillMiniaturizeNotification" => SystemNotice::WindowMiniaturize,
        _ => SystemNotice::Other,
    }
}

/// Whether this notice should lock Wobble when the `lockOnSleep` setting has the given value.
/// Switching apps, hiding, or minimising never locks by itself.
#[allow(dead_code)]
pub fn should_lock_for_notice(notice: SystemNotice, lock_on_sleep: bool) -> bool {
    if !lock_on_sleep {
        return false;
    }
    matches!(
        notice,
        SystemNotice::WillSleep
            | SystemNotice::SessionDidResignActive
            | SystemNotice::ScreenIsLocked
    )
}

#[cfg(target_os = "macos")]
pub fn install(app: tauri::AppHandle, desktop: Arc<Desktop>) {
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::{define_class, msg_send, sel, AnyThread, DefinedClass};
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{
        NSDistributedNotificationCenter, NSNotification, NSNotificationSuspensionBehavior,
        NSObject, NSString,
    };
    use std::ptr::NonNull;
    use tauri::Emitter;

    struct ScreenLockIvars {
        app: tauri::AppHandle,
        desktop: Arc<Desktop>,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[ivars = ScreenLockIvars]
        struct ScreenLockObserver;

        impl ScreenLockObserver {
            #[unsafe(method(onScreenLocked:))]
            fn on_screen_locked(&self, _notification: &NSNotification) {
                let ivars = self.ivars();
                let notice = classify_notification_name("com.apple.screenIsLocked");
                if ivars.desktop.handle_system_notice(notice) {
                    let _ = ivars.app.emit("system-locked", ());
                }
            }
        }
    );

    impl ScreenLockObserver {
        fn new(app: tauri::AppHandle, desktop: Arc<Desktop>) -> Retained<Self> {
            let this = Self::alloc().set_ivars(ScreenLockIvars { app, desktop });
            unsafe { msg_send![super(this), init] }
        }
    }

    // Observe NSWorkspace sleep and fast user switching (session resign).
    let workspace = NSWorkspace::sharedWorkspace();
    let workspace_center = workspace.notificationCenter();

    for name in [
        "NSWorkspaceWillSleepNotification",
        "NSWorkspaceSessionDidResignActiveNotification",
    ] {
        let notice = classify_notification_name(name);
        let app_clone = app.clone();
        let desktop_clone = desktop.clone();
        let block = RcBlock::new(move |_notification: NonNull<NSNotification>| {
            if desktop_clone.handle_system_notice(notice) {
                let _ = app_clone.emit("system-locked", ());
            }
        });
        let ns_name = NSString::from_str(name);
        let token = unsafe {
            workspace_center.addObserverForName_object_queue_usingBlock(
                Some(&ns_name),
                None,
                None,
                &block,
            )
        };
        // Observers live for the entire process lifetime.
        std::mem::forget(token);
        std::mem::forget(block);
    }

    // Observe com.apple.screenIsLocked with immediate delivery so it fires even while
    // Wobble is minimised or in the background.
    let distributed_center = NSDistributedNotificationCenter::defaultCenter();
    let observer = ScreenLockObserver::new(app, desktop);
    let screen_lock_name = NSString::from_str("com.apple.screenIsLocked");
    unsafe {
        distributed_center.addObserver_selector_name_object_suspensionBehavior(
            &observer,
            sel!(onScreenLocked:),
            Some(&screen_lock_name),
            None,
            NSNotificationSuspensionBehavior::DeliverImmediately,
        );
    }
    std::mem::forget(observer);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::Desktop;
    use serde_json::json;
    use wobble_core::{actions::Call, handle::App, key::Secret};

    #[test]
    fn maps_each_system_notice_to_lock_or_ignore() {
        for (raw, expected_notice, locks_when_enabled) in [
            (
                "NSWorkspaceWillSleepNotification",
                SystemNotice::WillSleep,
                true,
            ),
            (
                "NSWorkspaceSessionDidResignActiveNotification",
                SystemNotice::SessionDidResignActive,
                true,
            ),
            (
                "com.apple.screenIsLocked",
                SystemNotice::ScreenIsLocked,
                true,
            ),
            (
                "NSApplicationDidResignActiveNotification",
                SystemNotice::DidResignActiveApp,
                false,
            ),
            (
                "NSApplicationDidHideNotification",
                SystemNotice::DidHide,
                false,
            ),
            (
                "NSWindowWillMiniaturizeNotification",
                SystemNotice::WindowMiniaturize,
                false,
            ),
            (
                "NSWorkspaceDidActivateApplicationNotification",
                SystemNotice::Other,
                false,
            ),
        ] {
            let notice = classify_notification_name(raw);
            assert_eq!(notice, expected_notice, "{raw}");
            assert_eq!(
                should_lock_for_notice(notice, true),
                locks_when_enabled,
                "{raw} enabled"
            );
            assert!(
                !should_lock_for_notice(notice, false),
                "{raw} must not lock when lockOnSleep is false"
            );
        }
    }

    #[tokio::test]
    async fn desktop_system_notice_respects_lock_on_sleep_setting() {
        let dir = std::env::temp_dir().join(format!("wobble-sys-lock-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("workers.sqlite");
        let secret = Secret::from_passphrase("synthetic-sleep-passphrase").unwrap();
        let desktop = Desktop::new(App::open_keyed(path.to_str().unwrap(), Some(&secret)));

        // Switching apps or minimising never locks.
        assert!(!desktop.handle_system_notice(SystemNotice::DidResignActiveApp));
        assert!(!desktop.handle_system_notice(SystemNotice::DidHide));
        assert!(!desktop.handle_system_notice(SystemNotice::WindowMiniaturize));

        // By default lockOnSleep is true, so sleep/screen lock locks the core.
        assert!(desktop.handle_system_notice(SystemNotice::ScreenIsLocked));

        // Unlock again.
        let _ = desktop
            .call(Call {
                action: "unlockApp".to_owned(),
                input: json!({ "passphrase": "synthetic-sleep-passphrase" }),
                worksite: None,
                locale: None,
            })
            .await
            .unwrap();

        // Turn lockOnSleep off: sleep and screen lock must not lock.
        let _ = desktop
            .call(Call {
                action: "saveSettings".to_owned(),
                input: json!({ "lockOnSleep": false }),
                worksite: None,
                locale: None,
            })
            .await
            .unwrap();
        assert!(!desktop.handle_system_notice(SystemNotice::WillSleep));
        assert!(!desktop.handle_system_notice(SystemNotice::ScreenIsLocked));
        assert!(!desktop.handle_system_notice(SystemNotice::SessionDidResignActive));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
