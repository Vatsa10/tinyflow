//! The two permissions the app needs: the microphone, and Accessibility (to notice the hotkey in any app and to
//! press ⌘V there).

use block2::RcBlock;
use objc2::runtime::{AnyClass, Bool};
use objc2::msg_send;
use objc2_application_services::{kAXTrustedCheckOptionPrompt, AXIsProcessTrusted, AXIsProcessTrustedWithOptions};
use objc2_core_foundation::{CFBoolean, CFDictionary};
use objc2_foundation::NSString;

use super::util::{ns, open_url};

// AVCaptureDevice is the system's way to ask about microphone access; nothing else of AVFoundation is used, so the
// two class methods are called directly instead of pulling in bindings for the whole framework.
#[link(name = "AVFoundation", kind = "framework")]
extern "C" {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mic {
    /// Never asked: the system will show its prompt.
    NotDetermined,
    Denied,
    Authorized,
}

fn capture_device() -> Option<&'static AnyClass> {
    AnyClass::get(c"AVCaptureDevice")
}

fn audio_media_type() -> objc2::rc::Retained<NSString> {
    ns("soun") // AVMediaTypeAudio
}

pub fn microphone() -> Mic {
    let Some(cls) = capture_device() else { return Mic::Authorized };
    // SAFETY: +[AVCaptureDevice authorizationStatusForMediaType:] takes an NSString and returns an NSInteger enum.
    let status: isize = unsafe { msg_send![cls, authorizationStatusForMediaType: &*audio_media_type()] };
    match status {
        0 => Mic::NotDetermined,
        3 => Mic::Authorized,
        _ => Mic::Denied, // 1 restricted, 2 denied
    }
}

/// Shows the system's microphone prompt (only the first time; afterwards the answer is in System Settings).
pub fn request_microphone(done: impl Fn(bool) + Send + 'static) {
    let Some(cls) = capture_device() else { return };
    let block = RcBlock::new(move |granted: Bool| done(granted.as_bool()));
    // SAFETY: +[AVCaptureDevice requestAccessForMediaType:completionHandler:] takes an NSString and a
    // void (^)(BOOL) block, which it copies.
    let _: () = unsafe { msg_send![cls, requestAccessForMediaType: &*audio_media_type(), completionHandler: &*block] };
}

/// Whether the app may watch and post keyboard events.
pub fn accessibility() -> bool {
    // SAFETY: no arguments, no preconditions.
    unsafe { AXIsProcessTrusted() }
}

/// Adds the app to the Accessibility list (switched off) and shows the system's explanation, once per launch.
pub fn prompt_accessibility() -> bool {
    // SAFETY: the dictionary holds one CFString key and one CFBoolean value, which is what the function documents.
    unsafe {
        let keys = [kAXTrustedCheckOptionPrompt];
        let values = [CFBoolean::new(true)];
        let options = CFDictionary::from_slices(&keys, &values);
        AXIsProcessTrustedWithOptions(Some(options.as_opaque()))
    }
}

/// Removes this app's own entry from the Accessibility list. Called only while access is not in effect: an entry left
/// by an earlier build then still shows as switched on but does nothing, and would have to be removed by hand.
pub fn forget_accessibility() {
    let _ = std::process::Command::new("/usr/bin/tccutil").args(["reset", "Accessibility", "app.tinyflow.TinyFlow"]).output();
}

pub fn open_accessibility_settings() {
    open_url("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility");
}

pub fn open_microphone_settings() {
    open_url("x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone");
}
