//! The menu bar icon, and what clicks do: the icon and every control in the window send a [`Cmd`] to the app.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSControl, NSEventMask, NSMenuItem, NSStatusBar, NSStatusItem, NSUserInterfaceItemIdentification,
    NSVariableStatusItemLength, NSWindowDelegate,
};
use objc2_foundation::{NSNotification, NSObject, NSObjectProtocol, NSSize, NSString};
use tinyflow_core::anim::{self, Anim};

use super::hud::image_from_rgba;
use super::util::{ns, on_main};

/// What a control does; the control carries it as its tag, with a string (a language, a pack) where one is needed:
/// a menu item as its represented object, any other control as its identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(isize)]
pub enum Cmd {
    None = 0,
    OpenWindow,
    ShowPage,
    AddWord,
    RemoveWord,
    AddReplacement,
    RemoveReplacement,
    Language,
    AutoLanguage,
    AddPack,
    Hotkey,
    RecordHotkey,
    KeepMicReady,
    ClickBeforeInsert,
    ModeHold,
    ModeToggle,
    InsertPaste,
    InsertType,
    InsertCopy,
    Fillers,
    Numbers,
    VoiceCommands,
    TrailingSpace,
    RestoreClipboard,
    Sounds,
    KeepHistory,
    LaunchAtLogin,
    CopyHistory,
    ClearHistory,
    OpenConfig,
    OpenModels,
    GrantAccessibility,
    GrantMicrophone,
    Quit,
}

impl Cmd {
    const ALL: [Cmd; 34] = [
        Cmd::None, Cmd::OpenWindow, Cmd::ShowPage, Cmd::AddWord, Cmd::RemoveWord, Cmd::AddReplacement, Cmd::RemoveReplacement, Cmd::Language, Cmd::AutoLanguage, Cmd::AddPack, Cmd::Hotkey, Cmd::RecordHotkey, Cmd::KeepMicReady, Cmd::ClickBeforeInsert, Cmd::ModeHold, Cmd::ModeToggle, Cmd::InsertPaste, Cmd::InsertType, Cmd::InsertCopy, Cmd::Fillers, Cmd::Numbers,
        Cmd::VoiceCommands, Cmd::TrailingSpace, Cmd::RestoreClipboard, Cmd::Sounds, Cmd::KeepHistory, Cmd::LaunchAtLogin, Cmd::CopyHistory, Cmd::ClearHistory,
        Cmd::OpenConfig, Cmd::OpenModels, Cmd::GrantAccessibility, Cmd::GrantMicrophone, Cmd::Quit,
    ];

    fn from_tag(tag: isize) -> Cmd {
        Cmd::ALL.iter().copied().find(|c| *c as isize == tag).unwrap_or(Cmd::None)
    }
}

/// After the click has been handled: the app's state may be in use until then.
fn send(cmd: Cmd, payload: String) {
    on_main(move || {
        super::with_app(|app| app.command(cmd, &payload));
    });
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; the class adds no state and is used on the main thread.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TinyFlowHandler"]
    pub struct Handler;

    unsafe impl NSObjectProtocol for Handler {}

    impl Handler {
        #[unsafe(method(uiAction:))]
        fn ui_action(&self, sender: &AnyObject) {
            let (tag, payload) = if let Some(item) = sender.downcast_ref::<NSMenuItem>() {
                (item.tag(), item.representedObject().and_then(|o| o.downcast::<NSString>().ok()))
            } else if let Some(control) = sender.downcast_ref::<NSControl>() {
                (control.tag(), control.identifier())
            } else {
                return;
            };
            send(Cmd::from_tag(tag), payload.map(|s| s.to_string()).unwrap_or_default());
        }
    }

    unsafe impl NSApplicationDelegate for Handler {
        /// Opened again (Finder, Spotlight, the Dock) while running.
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopen(&self, _app: &NSApplication, _visible: bool) -> bool {
            send(Cmd::OpenWindow, String::new());
            false
        }
    }

    unsafe impl NSWindowDelegate for Handler {
        /// Back to being only a menu bar icon.
        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _n: &NSNotification) {
            NSApplication::sharedApplication(self.mtm()).setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        }
    }
);

impl Handler {
    pub fn new(mtm: MainThreadMarker) -> Retained<Handler> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSObject's designated initializer.
        unsafe { msg_send![super(this), init] }
    }
}

/// A menu item that runs `cmd` (with `payload`) when chosen.
pub fn menu_item(mtm: MainThreadMarker, handler: &Handler, title: &str, cmd: Cmd, payload: &str) -> Retained<NSMenuItem> {
    // SAFETY: the selector exists on the handler, which is set as the target right below.
    let item = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &ns(title), Some(sel!(uiAction:)), &ns("")) };
    // SAFETY: the handler lives as long as the app.
    unsafe { item.setTarget(Some(handler)) };
    item.setTag(cmd as isize);
    if !payload.is_empty() {
        // SAFETY: an immutable string, retained by the item.
        unsafe { item.setRepresentedObject(Some(&ns(payload))) };
    }
    item
}

pub struct Status {
    mtm: MainThreadMarker,
    item: Retained<NSStatusItem>,
    glyph: Anim,
    recording: Option<bool>,
}

impl Status {
    pub fn new(mtm: MainThreadMarker, handler: &Handler) -> Result<Status, String> {
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        if let Some(button) = item.button(mtm) {
            // SAFETY: the handler implements the action and lives as long as the app.
            unsafe {
                button.setTarget(Some(handler));
                button.setAction(Some(sel!(uiAction:)));
            }
            button.setTag(Cmd::OpenWindow as isize);
            // only the left button: a right click does nothing
            button.sendActionOn(NSEventMask::LeftMouseUp);
            button.setToolTip(Some(&ns("TinyFlow")));
        }
        let mut s = Status { mtm, item, glyph: Anim::new(anim::GLYPH_JSON)?, recording: None };
        s.set_recording(false);
        Ok(s)
    }

    /// The glyph in the menu bar: a template image (the system colours it for the bar), taller bars while recording.
    pub fn set_recording(&mut self, on: bool) {
        if self.recording == Some(on) {
            return;
        }
        self.recording = Some(on);
        let (w, h) = (36u32, 36u32);
        let frame = self.glyph.frame_at(if on { 1.0 } else { 0.0 });
        let Ok(alpha) = self.glyph.render_alpha(frame, w, h) else { return };
        let rgba: Vec<u8> = alpha.iter().flat_map(|a| [0, 0, 0, *a]).collect();
        let Some(img) = image_from_rgba(&rgba, w as usize, h as usize, NSSize::new(18.0, 18.0)) else { return };
        img.setTemplate(true);
        if let Some(button) = self.item.button(self.mtm) {
            button.setImage(Some(&img));
        }
    }
}
