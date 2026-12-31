//! Small helpers shared by the macOS modules.

use std::path::Path;

use objc2::rc::Retained;
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSString, NSURL};

pub fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

/// Runs `f` on the main thread, after the current event has been handled.
pub fn on_main(f: impl FnOnce() + Send + 'static) {
    dispatch2::DispatchQueue::main().exec_async(f);
}

pub fn open_url(url: &str) {
    if let Some(u) = NSURL::URLWithString(&ns(url)) {
        NSWorkspace::sharedWorkspace().openURL(&u);
    }
}

/// Opens a file or folder with its default application (Finder for folders).
pub fn open_path(path: &Path) {
    let u = NSURL::fileURLWithPath(&ns(&path.display().to_string()));
    NSWorkspace::sharedWorkspace().openURL(&u);
}

/// The first `max` characters of `s` on one line, with an ellipsis when cut (for menu titles).
pub fn one_line(s: &str, max: usize) -> String {
    let flat: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        flat
    } else {
        let mut t: String = flat.chars().take(max.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}
