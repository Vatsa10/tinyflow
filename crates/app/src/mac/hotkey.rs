//! The global shortcut, watched with two event taps on the main run loop.
//!
//! - Modifier changes are only listened to. A tap that could alter them sits in the path of every modifier press in
//!   every app, and is known to disturb things like Finder's Option-key menus; listening cannot.
//! - Key presses go through a filtering tap, because three of them must not reach the app in front: Esc while
//!   recording (it cancels), the shortcut itself when it is a key combination, and whatever is pressed while a new
//!   shortcut is being recorded. Every other key is passed on untouched, at once.
//!
//! The callbacks only hand the events to the app, which feeds the state machines in `tinyflow_core`; what a press
//! leads to runs afterwards, outside the tap, so a slow microphone start can never hold up the keyboard.

use std::ffi::c_void;
use std::ptr::{self, NonNull};

use objc2_core_foundation::{kCFRunLoopCommonModes, CFMachPort, CFRetained, CFRunLoop, CFRunLoopSource};
use objc2_core_graphics::{CGEvent, CGEventField, CGEventMask, CGEventSource, CGEventSourceStateID, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy, CGEventType};

/// Marks the events this app posts itself (the paste, the click), so its own taps ignore them.
pub const OWN_EVENT: i64 = 0x7466_6c6f; // "tflo"

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    HotDown,
    HotUp,
    /// Any other key went down.
    Other,
    Escape,
}

struct OneTap {
    port: CFRetained<CFMachPort>,
    source: CFRetained<CFRunLoopSource>,
}

impl OneTap {
    fn new(options: CGEventTapOptions, mask: CGEventMask, callback: unsafe extern "C-unwind" fn(CGEventTapProxy, CGEventType, NonNull<CGEvent>, *mut c_void) -> *mut CGEvent) -> Option<OneTap> {
        // SAFETY: the callback is a plain function that lives for the whole program and takes no user data.
        let port = unsafe { CGEvent::tap_create(CGEventTapLocation::SessionEventTap, CGEventTapPlacement::HeadInsertEventTap, options, mask, Some(callback), ptr::null_mut()) }?;
        let source = CFMachPort::new_run_loop_source(None, Some(&port), 0)?;
        let main = CFRunLoop::main()?;
        // SAFETY: reading an immutable CoreFoundation constant.
        main.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
        CGEvent::tap_enable(&port, true);
        Some(OneTap { port, source })
    }

    fn healthy(&self) -> bool {
        self.port.is_valid()
    }

    fn ensure_enabled(&self) {
        if !CGEvent::tap_is_enabled(&self.port) {
            CGEvent::tap_enable(&self.port, true);
        }
    }
}

impl Drop for OneTap {
    fn drop(&mut self) {
        CGEvent::tap_enable(&self.port, false);
        if let Some(main) = CFRunLoop::main() {
            // SAFETY: reading an immutable CoreFoundation constant.
            main.remove_source(Some(&self.source), unsafe { kCFRunLoopCommonModes });
        }
        self.port.invalidate();
    }
}

pub struct Taps {
    modifiers: OneTap,
    keys: OneTap,
}

impl Taps {
    /// None until the app is allowed to watch the keyboard (Accessibility).
    pub fn install() -> Option<Taps> {
        let modifiers = OneTap::new(CGEventTapOptions::ListenOnly, 1 << CGEventType::FlagsChanged.0, on_modifier)?;
        let keys = OneTap::new(CGEventTapOptions::Default, (1 << CGEventType::KeyDown.0) | (1 << CGEventType::KeyUp.0), on_key)?;
        Some(Taps { modifiers, keys })
    }

    /// Whether a tap is off right now, so that key events are being missed.
    pub fn interrupted(&self) -> bool {
        [&self.modifiers, &self.keys].iter().any(|t| !t.healthy() || !CGEvent::tap_is_enabled(&t.port))
    }

    /// The system disables a tap that was slow once, or while the user types into a secure field; turn it back on.
    /// False when a tap is gone for good and both should be made anew.
    pub fn keep_alive(&self) -> bool {
        if !self.modifiers.healthy() || !self.keys.healthy() {
            return false;
        }
        self.modifiers.ensure_enabled();
        self.keys.ensure_enabled();
        true
    }
}

/// Whether the system says a key is physically down right now, whatever events were or were not seen. For some keys
/// it says no while they are held, so a "no" needs `ReleaseWatch` to judge it.
pub fn key_is_down(keycode: u16) -> bool {
    CGEventSource::key_state(CGEventSourceStateID::HIDSystemState, keycode)
}

/// Events from the keyboard itself, not posted by a program (those often carry no modifier flags).
fn from_keyboard(ev: &CGEvent) -> bool {
    CGEvent::integer_value_field(Some(ev), CGEventField::EventSourceUnixProcessID) == 0
}

fn reenable_if_disabled(ty: CGEventType) -> bool {
    if ty == CGEventType::TapDisabledByTimeout || ty == CGEventType::TapDisabledByUserInput {
        super::with_app(|app| app.taps_keep_alive());
        return true;
    }
    false
}

unsafe extern "C-unwind" fn on_modifier(_proxy: CGEventTapProxy, ty: CGEventType, event: NonNull<CGEvent>, _user: *mut c_void) -> *mut CGEvent {
    if reenable_if_disabled(ty) || ty != CGEventType::FlagsChanged {
        return event.as_ptr();
    }
    // SAFETY: the system hands the callback a valid event for the duration of the call.
    let ev = unsafe { event.as_ref() };
    let keycode = CGEvent::integer_value_field(Some(ev), CGEventField::KeyboardEventKeycode) as u16;
    let flags = CGEvent::flags(Some(ev)).0;
    let real = from_keyboard(ev);
    super::with_app(|app| {
        if real {
            app.check_still_held(keycode, flags);
        }
        app.modifier_event(keycode, flags);
    });
    event.as_ptr()
}

unsafe extern "C-unwind" fn on_key(_proxy: CGEventTapProxy, ty: CGEventType, event: NonNull<CGEvent>, _user: *mut c_void) -> *mut CGEvent {
    if reenable_if_disabled(ty) || (ty != CGEventType::KeyDown && ty != CGEventType::KeyUp) {
        return event.as_ptr();
    }
    // SAFETY: as above.
    let ev = unsafe { event.as_ref() };
    if CGEvent::integer_value_field(Some(ev), CGEventField::EventSourceUserData) == OWN_EVENT {
        return event.as_ptr();
    }
    let keycode = CGEvent::integer_value_field(Some(ev), CGEventField::KeyboardEventKeycode) as u16;
    let repeat = CGEvent::integer_value_field(Some(ev), CGEventField::KeyboardEventAutorepeat) != 0;
    let flags = CGEvent::flags(Some(ev)).0;
    let real = from_keyboard(ev);
    let swallow = super::with_app(|app| {
        if real {
            app.check_still_held(keycode, flags);
        }
        app.key_event(ty == CGEventType::KeyDown, keycode, flags, repeat)
    })
    .unwrap_or(false);
    if swallow { ptr::null_mut() } else { event.as_ptr() }
}
