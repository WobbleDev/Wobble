//! Touch ID verification for unlocking a running, locked Wobble on macOS.
//!
//! Uses `LocalAuthentication` (`LAContext`) with `LAPolicyDeviceOwnerAuthenticationWithBiometrics`
//! (biometrics only — never the macOS login password or Apple Watch). Every attempt uses a fresh
//! `LAContext` with `localizedFallbackTitle = ""` and `touchIDAuthenticationAllowableReuseDuration = 0`,
//! reading both properties back before prompting.

use serde::Serialize;

/// Outcome of a Touch ID prompt, returned to the webview so it can show a specific message
/// while leaving the passphrase field always available.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TouchIdOutcome {
    Unlocked,
    Cancelled,
    Failed,
    Lockout,
    Unavailable,
}

/// Maps a macOS `LAError` code to a [`TouchIdOutcome`].
#[allow(dead_code)]
pub fn classify_la_error(code: isize) -> TouchIdOutcome {
    match code {
        -1 => TouchIdOutcome::Failed,
        -2 | -3 | -4 | -9 => TouchIdOutcome::Cancelled,
        -8 => TouchIdOutcome::Lockout,
        _ => TouchIdOutcome::Unavailable,
    }
}

/// Sanitizes a user-facing Touch ID prompt reason supplied by the frontend.
#[allow(dead_code)]
pub fn sanitize_reason(reason: &str) -> String {
    let trimmed = reason.trim();
    if trimmed.is_empty() || trimmed.len() > 200 || trimmed.chars().any(char::is_control) {
        "Unlock Wobble".to_owned()
    } else {
        trimmed.to_owned()
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::{classify_la_error, sanitize_reason, TouchIdOutcome};
    use block2::RcBlock;
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2_foundation::NSString;
    use std::sync::Mutex;

    #[link(name = "LocalAuthentication", kind = "framework")]
    extern "C" {}

    /// `LAPolicyDeviceOwnerAuthenticationWithBiometrics` (biometrics only, no password or Watch).
    const LA_POLICY_BIOMETRICS: isize = 1;

    fn new_context() -> Option<Retained<AnyObject>> {
        let cls = AnyClass::get(c"LAContext")?;
        unsafe { msg_send![cls, new] }
    }

    /// Configures a fresh `LAContext` so macOS never shows a password fallback button and never
    /// reuses a recent Touch ID touch. Reads both properties back and returns `false` if either
    /// did not stick.
    fn configure_strict_context(ctx: &AnyObject) -> bool {
        let empty = NSString::from_str("");
        unsafe {
            let _: () = msg_send![ctx, setLocalizedFallbackTitle: &*empty];
            let _: () = msg_send![ctx, setTouchIDAuthenticationAllowableReuseDuration: 0.0_f64];
        }
        let title_back: Option<Retained<NSString>> =
            unsafe { msg_send![ctx, localizedFallbackTitle] };
        let reuse_back: f64 =
            unsafe { msg_send![ctx, touchIDAuthenticationAllowableReuseDuration] };
        title_back.as_deref().map(NSString::to_string).as_deref() == Some("") && reuse_back == 0.0
    }

    pub fn is_available() -> bool {
        let Some(ctx) = new_context() else {
            return false;
        };
        if !configure_strict_context(&ctx) {
            let _: () = unsafe { msg_send![&*ctx, invalidate] };
            return false;
        }
        let mut err: *mut AnyObject = std::ptr::null_mut();
        let can: Bool = unsafe {
            msg_send![
                &*ctx,
                canEvaluatePolicy: LA_POLICY_BIOMETRICS,
                error: &mut err as *mut *mut AnyObject
            ]
        };
        let _: () = unsafe { msg_send![&*ctx, invalidate] };
        can.as_bool()
    }

    fn evaluate_blocking(reason: String) -> TouchIdOutcome {
        let Some(ctx) = new_context() else {
            return TouchIdOutcome::Unavailable;
        };
        if !configure_strict_context(&ctx) {
            let _: () = unsafe { msg_send![&*ctx, invalidate] };
            return TouchIdOutcome::Unavailable;
        }

        let mut err: *mut AnyObject = std::ptr::null_mut();
        let can: Bool = unsafe {
            msg_send![
                &*ctx,
                canEvaluatePolicy: LA_POLICY_BIOMETRICS,
                error: &mut err as *mut *mut AnyObject
            ]
        };
        if !can.as_bool() {
            let outcome = if !err.is_null() {
                let code: isize = unsafe { msg_send![err, code] };
                classify_la_error(code)
            } else {
                TouchIdOutcome::Unavailable
            };
            let _: () = unsafe { msg_send![&*ctx, invalidate] };
            return outcome;
        }

        let (tx, rx) = std::sync::mpsc::channel();
        let sender = Mutex::new(Some(tx));
        let block = RcBlock::new(move |success: Bool, error: *mut AnyObject| {
            let outcome = if success.as_bool() {
                TouchIdOutcome::Unlocked
            } else if !error.is_null() {
                let code: isize = unsafe { msg_send![error, code] };
                classify_la_error(code)
            } else {
                TouchIdOutcome::Failed
            };
            if let Some(tx) = sender
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
            {
                let _ = tx.send(outcome);
            }
        });

        let ns_reason = NSString::from_str(&sanitize_reason(&reason));
        unsafe {
            let _: () = msg_send![
                &*ctx,
                evaluatePolicy: LA_POLICY_BIOMETRICS,
                localizedReason: &*ns_reason,
                reply: &*block
            ];
        }

        let outcome = rx.recv().unwrap_or(TouchIdOutcome::Unavailable);
        let _: () = unsafe { msg_send![&*ctx, invalidate] };
        outcome
    }

    pub async fn evaluate(reason: String) -> TouchIdOutcome {
        tokio::task::spawn_blocking(move || evaluate_blocking(reason))
            .await
            .unwrap_or(TouchIdOutcome::Unavailable)
    }
}

#[cfg(target_os = "macos")]
pub fn is_available() -> bool {
    macos::is_available()
}

#[cfg(not(target_os = "macos"))]
pub fn is_available() -> bool {
    false
}

#[cfg(target_os = "macos")]
pub async fn evaluate(reason: String) -> TouchIdOutcome {
    macos::evaluate(reason).await
}

#[cfg(not(target_os = "macos"))]
pub async fn evaluate(_reason: String) -> TouchIdOutcome {
    TouchIdOutcome::Unavailable
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_la_error_codes_to_expected_outcomes() {
        assert_eq!(classify_la_error(-1), TouchIdOutcome::Failed);
        assert_eq!(classify_la_error(-2), TouchIdOutcome::Cancelled);
        assert_eq!(classify_la_error(-3), TouchIdOutcome::Cancelled);
        assert_eq!(classify_la_error(-4), TouchIdOutcome::Cancelled);
        assert_eq!(classify_la_error(-9), TouchIdOutcome::Cancelled);
        assert_eq!(classify_la_error(-8), TouchIdOutcome::Lockout);
        assert_eq!(classify_la_error(-5), TouchIdOutcome::Unavailable);
        assert_eq!(classify_la_error(-6), TouchIdOutcome::Unavailable);
        assert_eq!(classify_la_error(-7), TouchIdOutcome::Unavailable);
        assert_eq!(classify_la_error(-1004), TouchIdOutcome::Unavailable);
    }

    #[test]
    fn sanitizes_prompt_reasons() {
        assert_eq!(sanitize_reason("Unlock Wobble"), "Unlock Wobble");
        assert_eq!(sanitize_reason("  Confirm Touch ID  "), "Confirm Touch ID");
        assert_eq!(sanitize_reason(""), "Unlock Wobble");
        assert_eq!(sanitize_reason("   "), "Unlock Wobble");
        assert_eq!(sanitize_reason("bad\nline"), "Unlock Wobble");
        assert_eq!(sanitize_reason(&"a".repeat(201)), "Unlock Wobble");
    }
}
