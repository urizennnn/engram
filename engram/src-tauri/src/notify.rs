//! macOS notifications through UNUserNotificationCenter, the API current macOS shows banners for.
//! (The notification plugin uses the deprecated NSUserNotificationCenter, whose banners macOS drops.)

/// Whether Engram runs as an installed .app. UNUserNotificationCenter aborts the process otherwise,
/// so dev builds keep using the plugin.
#[cfg(target_os = "macos")]
fn bundled() -> bool {
    objc2_foundation::NSBundle::mainBundle().bundlePath().to_string().ends_with(".app")
}

/// Asks once for permission to show banners. macOS shows its prompt only the first time.
#[cfg(target_os = "macos")]
pub fn request_permission() {
    use objc2_user_notifications::{UNAuthorizationOptions, UNUserNotificationCenter};
    if !bundled() {
        return;
    }
    let done = block2::RcBlock::new(|_ok: objc2::runtime::Bool, _err: *mut objc2_foundation::NSError| {});
    UNUserNotificationCenter::currentNotificationCenter()
        .requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound, &done);
}

#[cfg(target_os = "macos")]
fn request(id: &str, title: &str, body: &str) -> objc2::rc::Retained<objc2_user_notifications::UNNotificationRequest> {
    use objc2_foundation::NSString;
    use objc2_user_notifications::{UNMutableNotificationContent, UNNotificationRequest, UNNotificationSound};
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(body));
    content.setSound(Some(&UNNotificationSound::defaultSound()));
    UNNotificationRequest::requestWithIdentifier_content_trigger(&NSString::from_str(id), &content, None)
}

/// Shows a banner. Returns false when this build can't (not an installed .app), so the caller falls back.
#[cfg(target_os = "macos")]
pub fn show(id: &str, title: &str, body: &str) -> bool {
    use objc2_user_notifications::UNUserNotificationCenter;
    if !bundled() {
        return false;
    }
    let req = request(id, title, body);
    let done = block2::RcBlock::new(|err: *mut objc2_foundation::NSError| {
        if let Some(err) = unsafe { err.as_ref() } {
            eprintln!("notification failed: {err:?}");
        }
    });
    UNUserNotificationCenter::currentNotificationCenter().addNotificationRequest_withCompletionHandler(&req, Some(&done));
    true
}

/// `engram notify-test`: asks for permission, sends one banner, and prints what macOS answers.
#[cfg(target_os = "macos")]
pub fn test() {
    use objc2_user_notifications::{UNAuthorizationOptions, UNUserNotificationCenter};
    use std::{sync::mpsc, time::Duration};
    if !bundled() {
        return println!("Run this from inside Engram.app: Engram.app/Contents/MacOS/engram notify-test");
    }
    let center = UNUserNotificationCenter::currentNotificationCenter();
    let (tx, rx) = mpsc::channel::<String>();
    let wait = |what: &str| println!("{}", rx.recv_timeout(Duration::from_secs(60)).unwrap_or(format!("{what}: no answer from macOS")));

    let t = tx.clone();
    let asked = block2::RcBlock::new(move |ok: objc2::runtime::Bool, err: *mut objc2_foundation::NSError| {
        let _ = t.send(format!("permission granted: {} {:?}", ok.as_bool(), unsafe { err.as_ref() }.map(|e| e.localizedDescription())));
    });
    center.requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound, &asked);
    wait("permission");

    let t = tx.clone();
    let settings = block2::RcBlock::new(move |s: std::ptr::NonNull<objc2_user_notifications::UNNotificationSettings>| {
        let s = unsafe { s.as_ref() };
        let _ = t.send(format!("status {:?}, alerts {:?}, style {:?}", s.authorizationStatus(), s.alertSetting(), s.alertStyle()));
    });
    center.getNotificationSettingsWithCompletionHandler(&settings);
    wait("settings");

    let t = tx.clone();
    let sent = block2::RcBlock::new(move |err: *mut objc2_foundation::NSError| {
        let _ = t.send(match unsafe { err.as_ref() } {
            Some(e) => format!("banner failed: {}", e.localizedDescription()),
            None => "banner delivered to Notification Center".to_string(),
        });
    });
    center.addNotificationRequest_withCompletionHandler(&request("engram-test", "Engram", "Test notification: banners work."), Some(&sent));
    wait("banner");
}

#[cfg(not(target_os = "macos"))]
pub fn test() {}

#[cfg(not(target_os = "macos"))]
pub fn request_permission() {}

#[cfg(not(target_os = "macos"))]
pub fn show(_id: &str, _title: &str, _body: &str) -> bool {
    false
}
