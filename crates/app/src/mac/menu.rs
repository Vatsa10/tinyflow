//! The menu bar item and its menu. The menu is rebuilt each time it opens, so it always shows the current state.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSControlStateValueOff, NSControlStateValueOn, NSMenu, NSMenuDelegate, NSMenuItem, NSStatusBar, NSStatusItem, NSVariableStatusItemLength};
use objc2_foundation::{NSObject, NSObjectProtocol, NSSize, NSString};
use tinyflow_core::anim::{self, Anim};

use super::hud::image_from_rgba;
use super::util::ns;

/// What a menu item does; the item carries it as its tag, with a string (a language, a pack) as its represented
/// object where one is needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(isize)]
pub enum Cmd {
    None = 0,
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
    VoiceCommands,
    TrailingSpace,
    RestoreClipboard,
    Sounds,
    KeepHistory,
    LaunchAtLogin,
    CopyHistory,
    PasteLast,
    ClearHistory,
    OpenConfig,
    OpenModels,
    GrantAccessibility,
    GrantMicrophone,
    Quit,
}

impl Cmd {
    const ALL: [Cmd; 28] = [
        Cmd::None, Cmd::Language, Cmd::AutoLanguage, Cmd::AddPack, Cmd::Hotkey, Cmd::RecordHotkey, Cmd::KeepMicReady, Cmd::ClickBeforeInsert, Cmd::ModeHold, Cmd::ModeToggle, Cmd::InsertPaste, Cmd::InsertType, Cmd::InsertCopy, Cmd::Fillers,
        Cmd::VoiceCommands, Cmd::TrailingSpace, Cmd::RestoreClipboard, Cmd::Sounds, Cmd::KeepHistory, Cmd::LaunchAtLogin, Cmd::CopyHistory, Cmd::PasteLast, Cmd::ClearHistory,
        Cmd::OpenConfig, Cmd::OpenModels, Cmd::GrantAccessibility, Cmd::GrantMicrophone, Cmd::Quit,
    ];

    fn from_tag(tag: isize) -> Cmd {
        Cmd::ALL.iter().copied().find(|c| *c as isize == tag).unwrap_or(Cmd::None)
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; the class adds no state and is used on the main thread.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TinyFlowMenuHandler"]
    pub struct Handler;

    unsafe impl NSObjectProtocol for Handler {}

    impl Handler {
        #[unsafe(method(menuAction:))]
        fn menu_action(&self, sender: &NSMenuItem) {
            let cmd = Cmd::from_tag(sender.tag());
            let payload = sender.representedObject().and_then(|o| o.downcast::<NSString>().ok()).map(|s| s.to_string()).unwrap_or_default();
            // after the menu has closed and this call has returned
            super::util::on_main(move || {
                super::with_app(|app| app.command(cmd, &payload));
            });
        }
    }

    unsafe impl NSMenuDelegate for Handler {
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, menu: &NSMenu) {
            super::with_app(|app| app.fill_menu(menu));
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

pub struct Status {
    mtm: MainThreadMarker,
    item: Retained<NSStatusItem>,
    _menu: Retained<NSMenu>,
    handler: Retained<Handler>,
    glyph: Anim,
    recording: Option<bool>,
}

impl Status {
    pub fn new(mtm: MainThreadMarker) -> Result<Status, String> {
        let handler = Handler::new(mtm);
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &ns("TinyFlow"));
        menu.setAutoenablesItems(false);
        // the menu does not retain its delegate: the handler is kept alive below, next to it
        menu.setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(&*handler)));
        item.setMenu(Some(&menu));
        let mut s = Status { mtm, item, _menu: menu, handler, glyph: Anim::new(anim::GLYPH_JSON)?, recording: None };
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

    /// A menu item that runs `cmd` (with `payload`) when chosen.
    pub fn item(&self, title: &str, cmd: Cmd, payload: &str, checked: bool) -> Retained<NSMenuItem> {
        // SAFETY: the selector exists on the handler, which is set as the target right below.
        let item = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(self.mtm), &ns(title), Some(sel!(menuAction:)), &ns("")) };
        let target: &AnyObject = &self.handler;
        // SAFETY: the handler outlives every menu item (it is owned alongside the menu).
        unsafe { item.setTarget(Some(target)) };
        item.setTag(cmd as isize);
        if !payload.is_empty() {
            let p = ns(payload);
            let obj: &AnyObject = &p;
            // SAFETY: an immutable string, retained by the item.
            unsafe { item.setRepresentedObject(Some(obj)) };
        }
        item.setState(if checked { NSControlStateValueOn } else { NSControlStateValueOff });
        item
    }

    /// A line of text that cannot be chosen.
    pub fn label(&self, title: &str) -> Retained<NSMenuItem> {
        // SAFETY: no action and no target.
        let item = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(self.mtm), &ns(title), None, &ns("")) };
        item.setEnabled(false);
        item
    }

    pub fn separator(&self) -> Retained<NSMenuItem> {
        NSMenuItem::separatorItem(self.mtm)
    }

    /// An item that opens `items` as a submenu.
    pub fn submenu(&self, title: &str, items: &[Retained<NSMenuItem>]) -> Retained<NSMenuItem> {
        let sub = NSMenu::initWithTitle(NSMenu::alloc(self.mtm), &ns(title));
        sub.setAutoenablesItems(false);
        for i in items {
            sub.addItem(i);
        }
        // SAFETY: no action and no target.
        let item = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(self.mtm), &ns(title), None, &ns("")) };
        item.setSubmenu(Some(&sub));
        item
    }
}
