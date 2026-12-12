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

#[cfg(not(target_os = "macos"))]
pub fn request_permission() {}

#[cfg(not(target_os = "macos"))]
pub fn show(_id: &str, _title: &str, _body: &str) -> bool {
    false
}
