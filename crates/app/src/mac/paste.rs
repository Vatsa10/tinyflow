//! Putting the text where the cursor is: through the clipboard and ⌘V (the default), as typed characters, or on
//! the clipboard only.
//!
//! Pasting borrows the clipboard, so three things are done to borrow it politely:
//! - The text is offered lazily: the pasteboard asks for it when an app actually reads it. That tells us the paste
//!   has happened, and only then (never on a timer alone) is the earlier clipboard put back.
//! - It is marked transient and machine-generated (the nspasteboard.org conventions), so clipboard managers leave
//!   it out of their history, and kept on this Mac (not sent to other devices through Universal Clipboard).
//! - The earlier content goes back only if nothing else has been copied meanwhile.

use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::{self, NonNull};

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSPasteboard, NSPasteboardContentsOptions, NSPasteboardItem, NSPasteboardItemDataProvider, NSPasteboardType, NSPasteboardTypeString, NSPasteboardWriting};
use objc2_core_foundation::{CFData, CFRetained, CFType};
use objc2_core_graphics::{CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation, CGEventType, CGMouseButton};
use objc2_foundation::{NSArray, NSData, NSObject, NSObjectProtocol, NSString};
use tinyflow_core::hotkey::paste_key;

use super::hotkey::OWN_EVENT;
use super::util::ns;

const KEY_RETURN: u16 = 36;
/// Between a key going down and coming up: some apps miss a stroke with no time in it.
const STROKE_GAP: std::time::Duration = std::time::Duration::from_millis(3);

// The keyboard layout, to find the key that types "v" (Text Input Sources and Unicode Utilities, in Carbon).
#[link(name = "Carbon", kind = "framework")]
extern "C" {
    fn TISCopyCurrentKeyboardLayoutInputSource() -> *mut c_void;
    fn TISGetInputSourceProperty(source: *mut c_void, key: *const c_void) -> *mut c_void;
    static kTISPropertyUnicodeKeyLayoutData: *const c_void;
    fn UCKeyTranslate(
        layout: *const c_void,
        virtual_key_code: u16,
        key_action: u16,
        modifier_key_state: u32,
        keyboard_type: u32,
        options: u32,
        dead_key_state: *mut u32,
        max_length: usize,
        actual_length: *mut usize,
        unicode_string: *mut u16,
    ) -> i32;
    fn LMGetKbdType() -> u8;
}

/// The key to press with ⌘ to paste on the layout in use (the US position of V if the layout cannot be read).
fn paste_keycode() -> u16 {
    const ACTION_DISPLAY: u16 = 3; // kUCKeyActionDisplay: the character on the key, no dead-key state
    const NO_DEAD_KEYS: u32 = 1; // kUCKeyTranslateNoDeadKeysMask
    const COMMAND: u32 = 1; // cmdKey >> 8
    // SAFETY: the calls follow their documented contracts: the input source is released by the CFRetained, the
    // property is a CFData owned by the source (copied before the source goes away), and UCKeyTranslate writes at
    // most `max_length` units into `out`.
    let layout: Option<(Vec<u8>, u32)> = unsafe {
        NonNull::new(TISCopyCurrentKeyboardLayoutInputSource()).and_then(|source| {
            let source: CFRetained<CFType> = CFRetained::from_raw(source.cast());
            let data = NonNull::new(TISGetInputSourceProperty(CFRetained::as_ptr(&source).as_ptr().cast(), kTISPropertyUnicodeKeyLayoutData))?;
            let data: &CFData = data.cast::<CFData>().as_ref();
            Some((data.to_vec(), LMGetKbdType() as u32))
        })
    };
    let Some((bytes, keyboard)) = layout else { return paste_key(|_, _| None) };
    paste_key(|key, command| {
        let (mut dead, mut len, mut out) = (0u32, 0usize, [0u16; 4]);
        // SAFETY: as above; `bytes` holds the layout data for the duration of the call.
        let status = unsafe { UCKeyTranslate(bytes.as_ptr().cast(), key, ACTION_DISPLAY, if command { COMMAND } else { 0 }, keyboard, NO_DEAD_KEYS, &mut dead, out.len(), &mut len, out.as_mut_ptr()) };
        (status == 0 && len >= 1).then(|| char::from_u32(out[0] as u32)).flatten()
    })
}

pub struct ProviderState {
    text: String,
    read: Cell<bool>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; the class is used on the main thread only (the pasteboard
    // asks its owner for promised data on the owner's main thread).
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TinyFlowPasteProvider"]
    #[ivars = ProviderState]
    pub struct Provider;

    unsafe impl NSObjectProtocol for Provider {}

    unsafe impl NSPasteboardItemDataProvider for Provider {
        #[unsafe(method(pasteboard:item:provideDataForType:))]
        fn provide(&self, _pasteboard: Option<&NSPasteboard>, item: &NSPasteboardItem, ty: &NSPasteboardType) {
            item.setString_forType(&ns(&self.ivars().text), ty);
            self.ivars().read.set(true);
        }
    }
);

impl Provider {
    fn new(text: &str, mtm: MainThreadMarker) -> Retained<Provider> {
        let this = Self::alloc(mtm).set_ivars(ProviderState { text: text.to_string(), read: Cell::new(false) });
        // SAFETY: NSObject's designated initializer.
        unsafe { msg_send![super(this), init] }
    }
}

type Snapshot = Vec<Vec<(Retained<NSString>, Retained<NSData>)>>;

/// A paste in flight: what was on the clipboard before, and the means to tell whether the app has taken the text.
pub struct Pasted {
    /// None when the earlier clipboard is not to be put back.
    saved: Option<Snapshot>,
    provider: Retained<Provider>,
    /// The pasteboard's change count with our text on it: if it has moved, someone else copied something, and that
    /// must not be overwritten.
    change_count: isize,
}

fn snapshot(pb: &NSPasteboard) -> Snapshot {
    let mut out = Vec::new();
    let Some(items) = pb.pasteboardItems() else { return out };
    for item in items.iter() {
        let mut reps = Vec::new();
        for ty in item.types().iter() {
            if let Some(data) = item.dataForType(&ty) {
                reps.push((ty.clone(), data));
            }
        }
        if !reps.is_empty() {
            out.push(reps);
        }
    }
    out
}

/// Puts `text` on the clipboard for the user to paste: an ordinary copy.
pub fn copy(text: &str) {
    let pb = NSPasteboard::generalPasteboard();
    pb.clearContents();
    // SAFETY: reading an immutable AppKit constant.
    pb.setString_forType(&ns(text), unsafe { NSPasteboardTypeString });
}

impl Pasted {
    /// The app in front has read the text from the clipboard.
    pub fn was_read(&self) -> bool {
        self.provider.ivars().read.get()
    }

    /// Puts the earlier clipboard back, unless something else has been copied since the paste.
    pub fn restore(self) {
        let Some(saved) = self.saved else { return };
        let pb = NSPasteboard::generalPasteboard();
        if pb.changeCount() != self.change_count {
            return;
        }
        pb.clearContents();
        let mut objects: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = Vec::new();
        for reps in &saved {
            let item = NSPasteboardItem::new();
            for (ty, data) in reps {
                item.setData_forType(data, ty);
            }
            objects.push(ProtocolObject::from_retained(item));
        }
        if !objects.is_empty() {
            pb.writeObjects(&NSArray::from_retained_slice(&objects));
        }
    }

    /// Nobody read the text (the paste did not take): leave it on the clipboard as an ordinary copy, so the user
    /// can paste it by hand, rather than as a promise that dies with this object.
    pub fn leave_on_clipboard(self) {
        if NSPasteboard::generalPasteboard().changeCount() == self.change_count {
            copy(&self.provider.ivars().text);
        }
    }

    /// The earlier clipboard, for a paste that follows before this one was settled.
    pub fn into_saved(self) -> Option<Snapshot> {
        self.saved
    }
}

/// Offers `text` on the clipboard and presses ⌘V. `keep_previous`: remember what is on the clipboard now, to put
/// it back afterwards; `carry`: use this earlier snapshot instead (the clipboard currently holds our own last
/// dictation, not the user's content).
pub fn paste(text: &str, keep_previous: bool, carry: Option<Snapshot>, mtm: MainThreadMarker) -> Pasted {
    let pb = NSPasteboard::generalPasteboard();
    let saved = match carry {
        Some(s) => Some(s),
        None => keep_previous.then(|| snapshot(&pb)),
    };
    pb.prepareForNewContentsWithOptions(NSPasteboardContentsOptions::CurrentHostOnly);
    let provider = Provider::new(text, mtm);
    let item = NSPasteboardItem::new();
    // SAFETY: reading an immutable AppKit constant.
    let string_type = unsafe { NSPasteboardTypeString };
    item.setDataProvider_forTypes(ProtocolObject::from_ref(&*provider), &NSArray::from_slice(&[string_type]));
    let empty = NSData::new();
    item.setData_forType(&empty, &ns("org.nspasteboard.TransientType"));
    item.setData_forType(&empty, &ns("org.nspasteboard.AutoGeneratedType"));
    let object: Retained<ProtocolObject<dyn NSPasteboardWriting>> = ProtocolObject::from_retained(item);
    pb.writeObjects(&NSArray::from_retained_slice(&[object]));
    let change_count = pb.changeCount();
    key_stroke(paste_keycode(), CGEventFlags::MaskCommand, None);
    Pasted { saved, provider, change_count }
}

/// Types the text as key events that carry the characters themselves (independent of the keyboard layout).
pub fn type_text(text: &str) {
    for (k, line) in text.split('\n').enumerate() {
        if k > 0 {
            key_stroke(KEY_RETURN, CGEventFlags(0), None);
        }
        let units: Vec<u16> = line.encode_utf16().collect();
        // an event carries at most 20 UTF-16 units; never split a surrogate pair
        let mut i = 0;
        while i < units.len() {
            let mut end = (i + 20).min(units.len());
            if end < units.len() && (0xD800..0xDC00).contains(&units[end - 1]) {
                end -= 1;
            }
            key_stroke(0, CGEventFlags(0), Some(&units[i..end]));
            i = end;
        }
    }
}

/// One key going down and up. The flags are set on the events themselves, so a modifier the user still holds (the
/// shortcut, in toggle mode) does not leak into the stroke.
fn key_stroke(keycode: u16, flags: CGEventFlags, unicode: Option<&[u16]>) {
    let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState);
    for down in [true, false] {
        let Some(ev) = CGEvent::new_keyboard_event(source.as_deref(), keycode, down) else { continue };
        CGEvent::set_flags(Some(&ev), flags);
        CGEvent::set_integer_value_field(Some(&ev), CGEventField::EventSourceUserData, OWN_EVENT);
        if let Some(u) = unicode {
            // SAFETY: the pointer and length describe a live slice; the event copies the characters.
            unsafe { CGEvent::keyboard_set_unicode_string(Some(&ev), u.len() as _, if u.is_empty() { ptr::null() } else { u.as_ptr() }) };
        }
        CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&ev));
        std::thread::sleep(STROKE_GAP);
    }
}

/// Clicks where the mouse pointer is, to give the field under it the keyboard focus.
pub fn click_at_pointer() {
    // an empty event is created at the pointer's current position
    let Some(probe) = CGEvent::new(None) else { return };
    let at = CGEvent::location(Some(&probe));
    let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState);
    for ty in [CGEventType::LeftMouseDown, CGEventType::LeftMouseUp] {
        let Some(ev) = CGEvent::new_mouse_event(source.as_deref(), ty, at, CGMouseButton::Left) else { continue };
        // a plain click, even if a modifier is still held (the shortcut, in toggle mode): ⌥-click and ⌘-click
        // mean other things
        CGEvent::set_flags(Some(&ev), CGEventFlags(0));
        CGEvent::set_integer_value_field(Some(&ev), CGEventField::EventSourceUserData, OWN_EVENT);
        CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&ev));
        std::thread::sleep(std::time::Duration::from_millis(12));
    }
}
