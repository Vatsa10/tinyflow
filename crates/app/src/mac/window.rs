//! The TinyFlow window: every setting, the permissions and the history, on dark glass like the overlay.
//!
//! A page is described as plain data (cards of rows, each with one control) by `App::cards`; `Window` draws it and
//! draws it again only when it changed, so it can be asked to refresh at any time.

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSAppearance, NSAppearanceCustomization, NSAppearanceNameDarkAqua, NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSBox, NSBoxType, NSButton,
    NSCellImagePosition, NSColor, NSControl, NSControlStateValueOff, NSControlStateValueOn, NSFont, NSFontWeightMedium, NSFontWeightRegular, NSFontWeightSemibold, NSImage,
    NSLineBreakMode, NSMenu, NSMenuItem, NSPopUpButton, NSScrollView, NSSwitch, NSTextAlignment, NSTextField, NSTitlePosition, NSUserInterfaceItemIdentification, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWindow, NSWindowStyleMask, NSWindowTitleVisibility, NSWorkspace,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use tinyflow_core::config::{Hotkey, Insert, Mode};
use tinyflow_core::{catalog, system};

use super::menu::{menu_item, Cmd, Handler};
use super::util::{ns, one_line};
use super::{chosen_languages, pack_title, perm, App};

const SIZE: NSSize = NSSize::new(780.0, 560.0);
const SIDEBAR: f64 = 196.0;
const PAD: f64 = 24.0;
const HEADER: f64 = 64.0;
const INSET: f64 = 16.0;
const CARD_W: f64 = SIZE.width - SIDEBAR - 2.0 * PAD;
/// How many past dictations the History page lists.
const HISTORY_ROWS: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Home,
    Languages,
    Shortcut,
    Typing,
    Dictionary,
    History,
    General,
}

impl Page {
    /// (page, its name, its SF Symbol)
    const ALL: [(Page, &'static str, &'static str); 7] = [
        (Page::Home, "Home", "house"),
        (Page::Languages, "Languages", "globe"),
        (Page::Shortcut, "Shortcut", "keyboard"),
        (Page::Typing, "Typing", "text.cursor"),
        (Page::Dictionary, "Dictionary", "character.book.closed"),
        (Page::History, "History", "clock"),
        (Page::General, "General", "gearshape"),
    ];

    pub fn named(name: &str) -> Option<Page> {
        Page::ALL.iter().find(|p| p.1 == name).map(|p| p.0)
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Choice {
    title: String,
    cmd: Cmd,
    payload: String,
    chosen: bool,
}

fn choice(title: impl Into<String>, cmd: Cmd, payload: &str, chosen: bool) -> Choice {
    Choice { title: title.into(), cmd, payload: payload.into(), chosen }
}

#[derive(Debug, Clone, PartialEq)]
enum Control {
    Note(String),
    Switch(bool, Cmd, String),
    Button(&'static str, Cmd, String),
    Pick(Vec<Choice>),
    /// Text fields (their placeholders) and an Add button.
    Fields(&'static [&'static str], Cmd),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    title: String,
    detail: String,
    control: Control,
}

fn row(title: impl Into<String>, detail: impl Into<String>, control: Control) -> Row {
    Row { title: title.into(), detail: detail.into(), control }
}

fn switch(title: &str, detail: &str, on: bool, cmd: Cmd) -> Row {
    row(title, detail, Control::Switch(on, cmd, String::new()))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    heading: &'static str,
    rows: Vec<Row>,
}

/// Whether two pages differ in nothing but the positions of their switches.
fn same_but_switches(a: &[Card], b: &[Card]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.heading == b.heading
                && a.rows.len() == b.rows.len()
                && a.rows.iter().zip(&b.rows).all(|(a, b)| {
                    a.title == b.title
                        && a.detail == b.detail
                        && match (&a.control, &b.control) {
                            (Control::Switch(_, c, p), Control::Switch(_, d, q)) => c == d && p == q,
                            (x, y) => x == y,
                        }
                })
        })
}

define_class!(
    // SAFETY: NSView may be subclassed; only `isFlipped` is overridden and no state is added.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "TinyFlowFlippedView"]
    struct Flipped;

    impl Flipped {
        /// Laid out from the top.
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

impl Flipped {
    fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Flipped> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSView's designated initializer.
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

fn white(alpha: f64) -> Retained<NSColor> {
    NSColor::colorWithWhite_alpha(1.0, alpha)
}

/// A pane of lighter glass.
fn pane(mtm: MainThreadMarker, frame: NSRect, fill: f64, edge: f64, radius: f64) -> Retained<NSBox> {
    let b = NSBox::initWithFrame(NSBox::alloc(mtm), frame);
    b.setBoxType(NSBoxType::Custom);
    b.setTitlePosition(NSTitlePosition::NoTitle);
    b.setFillColor(&white(fill));
    b.setBorderColor(&white(edge));
    b.setBorderWidth(if edge > 0.0 { 1.0 } else { 0.0 });
    b.setCornerRadius(radius);
    b
}

#[derive(Clone, Copy)]
enum Weight {
    Regular,
    Medium,
    Semibold,
}

fn label(mtm: MainThreadMarker, text: &str, size: f64, weight: Weight, alpha: f64) -> Retained<NSTextField> {
    let l = NSTextField::wrappingLabelWithString(&ns(text), mtm);
    // SAFETY: reading immutable AppKit constants.
    let weight = unsafe {
        match weight {
            Weight::Regular => NSFontWeightRegular,
            Weight::Medium => NSFontWeightMedium,
            Weight::Semibold => NSFontWeightSemibold,
        }
    };
    l.setFont(Some(&NSFont::systemFontOfSize_weight(size, weight)));
    l.setTextColor(Some(&white(alpha)));
    l.setSelectable(false);
    l
}

pub struct Window {
    mtm: MainThreadMarker,
    window: Retained<NSWindow>,
    pub handler: Retained<Handler>,
    title: Retained<NSTextField>,
    scroll: Retained<NSScrollView>,
    tabs: Vec<(Page, Retained<NSBox>)>,
    page: Page,
    shown: Vec<Card>,
    switches: Vec<Retained<NSSwitch>>,
    fields: Vec<(Cmd, Vec<Retained<NSTextField>>)>,
    contrast: bool,
}

impl Window {
    pub fn new(mtm: MainThreadMarker) -> Window {
        let handler = Handler::new(mtm);
        let app = NSApplication::sharedApplication(mtm);
        // neither the application nor the window retains its delegate: the handler lives in this struct
        app.setDelegate(Some(ProtocolObject::from_ref(&*handler)));
        app.setMainMenu(Some(&main_menu(mtm)));

        let frame = NSRect::new(NSPoint::new(0.0, 0.0), SIZE);
        let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Miniaturizable | NSWindowStyleMask::FullSizeContentView;
        // SAFETY: a plain window with a valid frame.
        let window = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), frame, style, NSBackingStoreType::Buffered, true) };
        // SAFETY: the window is owned by this struct for the life of the app; AppKit must not free it on close.
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&ns("TinyFlow"));
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        window.setTitlebarAppearsTransparent(true);
        window.setMovableByWindowBackground(true);
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setDelegate(Some(ProtocolObject::from_ref(&*handler)));
        // SAFETY: reading an immutable AppKit constant.
        window.setAppearance(NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }).as_deref());

        let glass = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), frame);
        glass.setMaterial(NSVisualEffectMaterial::HUDWindow);
        glass.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
        glass.setState(NSVisualEffectState::Active);
        let root = Flipped::new(mtm, frame);
        glass.addSubview(&root);
        window.setContentView(Some(&glass));

        let contrast = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldIncreaseContrast();
        // smoked, so that white text reads over a bright desktop too
        let smoke = pane(mtm, frame, 0.0, 0.0, 0.0);
        smoke.setFillColor(&NSColor::colorWithWhite_alpha(0.0, if contrast { 0.75 } else { 0.38 }));
        root.addSubview(&smoke);
        root.addSubview(&pane(mtm, rect(0.0, 0.0, SIDEBAR, SIZE.height), 0.05, 0.0, 0.0));
        root.addSubview(&pane(mtm, rect(SIDEBAR, 0.0, 1.0, SIZE.height), if contrast { 0.6 } else { 0.10 }, 0.0, 0.0));
        let mut tabs = Vec::new();
        for (i, (page, name, symbol)) in Page::ALL.into_iter().enumerate() {
            let y = 56.0 + i as f64 * 38.0;
            let back = pane(mtm, rect(10.0, y, SIDEBAR - 20.0, 34.0), 0.14, 0.0, 9.0);
            root.addSubview(&back);
            let target: &AnyObject = &handler;
            // SAFETY: the handler implements the action and outlives the button (both belong to this struct).
            let b = unsafe { NSButton::buttonWithTitle_target_action(&ns(&format!("  {name}")), Some(target), Some(sel!(uiAction:)), mtm) };
            b.setFrame(rect(18.0, y, SIDEBAR - 36.0, 34.0));
            b.setBordered(false);
            b.setAlignment(NSTextAlignment::Left);
            b.setFont(Some(&NSFont::systemFontOfSize(13.5)));
            b.setContentTintColor(Some(&white(0.92)));
            if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(symbol), None) {
                // symbols differ in width: centred in equal boxes, the names line up
                let draw = RcBlock::new(move |r: NSRect| -> Bool {
                    let size = img.size();
                    img.drawInRect(rect((r.size.width - size.width) / 2.0, (r.size.height - size.height) / 2.0, size.width, size.height));
                    Bool::YES
                });
                let icon = NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(24.0, 20.0), false, &draw);
                icon.setTemplate(true);
                b.setImage(Some(&icon));
                b.setImagePosition(NSCellImagePosition::ImageLeft);
            }
            b.setAccessibilityLabel(Some(&ns(name)));
            b.setTag(Cmd::ShowPage as isize);
            b.setIdentifier(Some(&ns(name)));
            root.addSubview(&b);
            tabs.push((page, back));
        }

        let title = label(mtm, "", 22.0, Weight::Semibold, 1.0);
        title.setFrame(rect(SIDEBAR + PAD, 22.0, CARD_W, 30.0));
        root.addSubview(&title);
        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), rect(SIDEBAR, HEADER, SIZE.width - SIDEBAR, SIZE.height - HEADER));
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        root.addSubview(&scroll);
        window.center();

        Window { mtm, window, handler, title, scroll, tabs, page: Page::Home, shown: Vec::new(), switches: Vec::new(), fields: Vec::new(), contrast }
    }

    pub fn is_visible(&self) -> bool {
        self.window.isVisible() || self.window.isMiniaturized()
    }

    /// Brings the window up as an ordinary app: with a Dock icon and a menu bar while it is open.
    pub fn open(&self) {
        let app = NSApplication::sharedApplication(self.mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
        if self.window.isMiniaturized() {
            self.window.deminiaturize(None);
        }
        self.window.makeKeyAndOrderFront(None);
    }

    /// What was typed into the fields of the row that sends `cmd`.
    pub fn typed(&self, cmd: Cmd) -> Vec<String> {
        self.fields.iter().find(|(c, _)| *c == cmd).map(|(_, f)| f.iter().map(|f| f.stringValue().to_string().trim().to_string()).collect()).unwrap_or_default()
    }

    /// Shows `cards` as the content of `page`, touching only what is different.
    fn show(&mut self, page: Page, cards: Vec<Card>) {
        let turned = page != self.page || self.shown.is_empty();
        if !turned && same_but_switches(&self.shown, &cards) {
            let on = cards.iter().flat_map(|c| &c.rows).filter_map(|r| if let Control::Switch(on, ..) = r.control { Some(on) } else { None });
            for (s, on) in self.switches.iter().zip(on) {
                let want = if on { NSControlStateValueOn } else { NSControlStateValueOff };
                if s.state() != want {
                    s.setState(want);
                }
            }
            self.shown = cards;
            return;
        }
        self.page = page;
        for (p, back) in &self.tabs {
            back.setHidden(*p != page);
        }
        let name = Page::ALL.iter().find(|p| p.0 == page).map_or("", |p| p.1);
        self.title.setStringValue(&ns(name));
        self.switches.clear();
        self.fields.clear();

        let doc = Flipped::new(self.mtm, rect(0.0, 0.0, SIZE.width - SIDEBAR, 10.0));
        let mut y = 4.0;
        for card in &cards {
            if !card.heading.is_empty() {
                let h = label(self.mtm, card.heading, 12.0, Weight::Semibold, 0.6);
                h.setFrame(rect(PAD + 4.0, y, CARD_W, 18.0));
                doc.addSubview(&h);
                y += 24.0;
            }
            let back = pane(self.mtm, rect(PAD, y, CARD_W, 10.0), 0.07, if self.contrast { 0.6 } else { 0.12 }, 14.0);
            doc.addSubview(&back);
            let top = y;
            for (i, r) in card.rows.iter().enumerate() {
                if i > 0 {
                    doc.addSubview(&pane(self.mtm, rect(PAD + INSET, y, CARD_W - 2.0 * INSET, 1.0), 0.08, 0.0, 0.0));
                }
                y += self.row(&doc, r, y);
            }
            back.setFrame(rect(PAD, top, CARD_W, y - top));
            y += 20.0;
        }
        let visible = SIZE.height - HEADER;
        doc.setFrameSize(NSSize::new(SIZE.width - SIDEBAR, y.max(visible)));
        let at = if turned { 0.0 } else { self.scroll.documentVisibleRect().origin.y };
        self.scroll.setDocumentView(Some(&doc));
        doc.scrollPoint(NSPoint::new(0.0, at.min((y - visible).max(0.0))));
        self.shown = cards;
    }

    /// Hooks a control up to `cmd`.
    fn wire(&self, c: &NSControl, cmd: Cmd, payload: &str, name: &str) {
        let target: &AnyObject = &self.handler;
        // SAFETY: the handler implements the action and outlives the control.
        unsafe {
            c.setTarget(Some(target));
            c.setAction(Some(sel!(uiAction:)));
        }
        c.setTag(cmd as isize);
        if !payload.is_empty() {
            c.setIdentifier(Some(&ns(payload)));
        }
        if !name.is_empty() {
            c.setAccessibilityLabel(Some(&ns(name)));
        }
    }

    fn button(&self, title: &str, cmd: Cmd, payload: &str, name: &str) -> Retained<NSButton> {
        // SAFETY: no target or action yet; `wire` sets them.
        let b = unsafe { NSButton::buttonWithTitle_target_action(&ns(title), None, None, self.mtm) };
        self.wire(&b, cmd, payload, name);
        b.sizeToFit();
        b
    }

    /// Draws one row at `y`; returns its height.
    fn row(&mut self, doc: &NSView, r: &Row, y: f64) -> f64 {
        let right = PAD + CARD_W - INSET;
        let control: Retained<NSView> = match &r.control {
            Control::Note(text) => {
                let l = label(self.mtm, text, 13.0, Weight::Regular, 0.6);
                l.sizeToFit();
                Retained::into_super(Retained::into_super(l))
            }
            Control::Switch(on, cmd, payload) => {
                let s = NSSwitch::initWithFrame(NSSwitch::alloc(self.mtm), rect(0.0, 0.0, 40.0, 24.0));
                s.sizeToFit();
                s.setState(if *on { NSControlStateValueOn } else { NSControlStateValueOff });
                self.wire(&s, *cmd, payload, &r.title);
                self.switches.push(s.clone());
                Retained::into_super(Retained::into_super(s))
            }
            Control::Button(title, cmd, payload) => {
                let b = self.button(title, *cmd, payload, &format!("{title} {}", r.title));
                Retained::into_super(Retained::into_super(b))
            }
            Control::Pick(choices) => {
                let p = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(self.mtm), rect(0.0, 0.0, 200.0, 26.0), false);
                p.setAutoenablesItems(false);
                if let Some(menu) = p.menu() {
                    for c in choices {
                        menu.addItem(&menu_item(self.mtm, &self.handler, &c.title, c.cmd, &c.payload));
                    }
                }
                p.selectItemAtIndex(choices.iter().position(|c| c.chosen).map_or(-1, |i| i as isize));
                p.setAccessibilityLabel(Some(&ns(&r.title)));
                p.sizeToFit();
                let size = p.frame().size;
                p.setFrameSize(NSSize::new(size.width.min(280.0), size.height));
                Retained::into_super(Retained::into_super(Retained::into_super(p)))
            }
            Control::Fields(hints, cmd) => {
                let add = self.button("Add", *cmd, "", &r.title);
                let size = add.frame().size;
                let height = 52.0;
                add.setFrameOrigin(NSPoint::new(right - size.width, y + (height - size.height) / 2.0));
                let room = right - size.width - 10.0 - PAD - INSET;
                let each = (room - 10.0 * (hints.len() - 1) as f64) / hints.len() as f64;
                let mut fields = Vec::new();
                for (i, hint) in hints.iter().enumerate() {
                    let f = NSTextField::textFieldWithString(&ns(""), self.mtm);
                    f.setPlaceholderString(Some(&ns(hint)));
                    f.setFrame(rect(PAD + INSET + i as f64 * (each + 10.0), y + 14.0, each, 24.0));
                    // Return adds; leaving the field does not
                    if let Some(cell) = f.cell() {
                        cell.setSendsActionOnEndEditing(false);
                    }
                    self.wire(&f, *cmd, "", hint);
                    doc.addSubview(&f);
                    fields.push(f);
                }
                doc.addSubview(&add);
                self.fields.push((*cmd, fields));
                return height;
            }
        };
        let taken = control.frame().size.width + 14.0;
        let width = CARD_W - 2.0 * INSET - taken;
        let title = label(self.mtm, &r.title, 13.5, Weight::Medium, 0.96);
        let detail = label(self.mtm, &r.detail, 12.0, Weight::Regular, 0.6);
        title.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
        let fit = |l: &NSTextField| if l.stringValue().length() == 0 { 0.0 } else { l.sizeThatFits(NSSize::new(width, 1000.0)).height.ceil() };
        let (th, dh) = (fit(&title), fit(&detail));
        let gap = if dh > 0.0 { 2.0 } else { 0.0 };
        let height = (th + gap + dh + 22.0).max(46.0);
        let top = y + (height - th - gap - dh) / 2.0;
        title.setFrame(rect(PAD + INSET, top, width, th));
        doc.addSubview(&title);
        if dh > 0.0 {
            detail.setFrame(rect(PAD + INSET, top + th + gap, width, dh));
            doc.addSubview(&detail);
        }
        let size = control.frame().size;
        control.setFrameOrigin(NSPoint::new(right - size.width, (y + (height - size.height) / 2.0).round()));
        doc.addSubview(&control);
        height
    }
}

/// The menu bar while the window is open. The Edit menu is what makes ⌘V, and so dictation, work in the window.
fn main_menu(mtm: MainThreadMarker) -> Retained<NSMenu> {
    let bar = NSMenu::initWithTitle(NSMenu::alloc(mtm), &ns(""));
    let groups: [(&str, &[(&str, objc2::runtime::Sel, &str)]); 3] = [
        ("TinyFlow", &[("Hide TinyFlow", sel!(hide:), "h"), ("Quit TinyFlow", sel!(terminate:), "q")]),
        ("Edit", &[("Undo", sel!(undo:), "z"), ("Cut", sel!(cut:), "x"), ("Copy", sel!(copy:), "c"), ("Paste", sel!(paste:), "v"), ("Select All", sel!(selectAll:), "a")]),
        ("Window", &[("Minimize", sel!(performMiniaturize:), "m"), ("Close", sel!(performClose:), "w")]),
    ];
    for (name, items) in groups {
        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &ns(name));
        for (title, action, key) in items {
            // SAFETY: standard AppKit actions, sent to the first responder.
            let item = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &ns(title), Some(*action), &ns(key)) };
            menu.addItem(&item);
        }
        let holder = NSMenuItem::new(mtm);
        holder.setSubmenu(Some(&menu));
        bar.addItem(&holder);
    }
    bar
}

impl App {
    /// Opens the window (on `page`, or where it was).
    pub(crate) fn open_window(&mut self, page: Option<Page>) {
        self.show_page(page.unwrap_or(self.window.page));
        self.window.open();
    }

    pub(crate) fn show_page(&mut self, page: Page) {
        self.reload_config_if_changed();
        self.trusted = perm::accessibility();
        let cards = self.cards(page);
        self.window.show(page, cards);
    }

    /// Brings the open window up to date.
    pub(crate) fn refresh_window(&mut self) {
        if self.window.is_visible() {
            self.show_page(self.window.page);
        }
    }

    fn cards(&self, page: Page) -> Vec<Card> {
        let card = |heading, rows| Card { heading, rows };
        let c = &self.cfg;
        let mut cards = match page {
            Page::Home => {
                let how = match c.mode {
                    Mode::Hold => (format!("Hold {} and speak", c.hotkey.short()), "Let go and the text is typed where your cursor is. Tap twice to keep recording. Esc cancels."),
                    Mode::Toggle => (format!("Press {} and speak", c.hotkey.short()), "Press it again and the text is typed where your cursor is. Esc cancels."),
                };
                let mic = match perm::microphone() {
                    perm::Mic::Authorized => Control::Note("Allowed".into()),
                    _ => Control::Button("Allow…", Cmd::GrantMicrophone, String::new()),
                };
                let ax = if self.trusted { Control::Note("Allowed".into()) } else { Control::Button("Allow…", Cmd::GrantAccessibility, String::new()) };
                let ax_detail = if self.trusted { "To notice the shortcut in any app and paste the text." } else { "Switch TinyFlow on in the list that opens. It works at once, with no restart." };
                let mut first = vec![row(how.0, how.1, Control::Button("Change…", Cmd::ShowPage, "Shortcut".into()))];
                let langs = if c.is_auto() {
                    let mine = self.engine.as_ref().map(|e| chosen_languages(e, c)).unwrap_or_default();
                    if mine.is_empty() { "Any installed language".to_string() } else { mine.iter().map(|l| catalog::display_name(l)).collect::<Vec<_>>().join(", ") }
                } else {
                    catalog::display_name(&c.language)
                };
                first.push(row("Languages", langs, Control::Button("Change…", Cmd::ShowPage, "Languages".into())));
                let mut cards = vec![
                    card("", first),
                    card("Permissions", vec![row("Microphone", "To hear you. Nothing you say leaves this Mac.", mic), row("Accessibility", ax_detail, ax)]),
                ];
                if let Some(e) = self.history.recent(1).first() {
                    cards.push(card("Last dictation", vec![row(one_line(&e.text, 300), "", Control::Button("Copy", Cmd::CopyHistory, "0".into()))]));
                }
                cards
            }
            Page::Languages => self.language_cards(),
            Page::Shortcut => {
                let mut keys: Vec<Choice> = Hotkey::PRESETS.iter().map(|h| choice(h.label(), Cmd::Hotkey, &h.to_config(), *h == c.hotkey)).collect();
                if !Hotkey::PRESETS.contains(&c.hotkey) {
                    // one recorded from the keyboard
                    keys.push(choice(c.hotkey.label(), Cmd::Hotkey, &c.hotkey.to_config(), true));
                }
                let modes = vec![choice("Hold to talk", Cmd::ModeHold, "", c.mode == Mode::Hold), choice("Press to start and stop", Cmd::ModeToggle, "", c.mode == Mode::Toggle)];
                vec![card(
                    "",
                    vec![
                        row("Key", "", Control::Pick(keys)),
                        row("Another key", "Any key or combination, such as ⌃⌥Space or F5.", Control::Button("Record…", Cmd::RecordHotkey, String::new())),
                        row("How it works", "With hold to talk, a double tap locks recording on.", Control::Pick(modes)),
                    ],
                )]
            }
            Page::Typing => {
                let ways = vec![
                    choice("Paste", Cmd::InsertPaste, "", c.insert == Insert::Paste),
                    choice("Type", Cmd::InsertType, "", c.insert == Insert::Type),
                    choice("Copy only", Cmd::InsertCopy, "", c.insert == Insert::Copy),
                ];
                vec![
                    card(
                        "Inserting",
                        vec![
                            row("Insert text by", "Paste is fastest. Type is for apps that block pasting.", Control::Pick(ways)),
                            switch("Put the clipboard back after pasting", "", c.restore_clipboard, Cmd::RestoreClipboard),
                            switch("Click at the mouse pointer first", "The text goes into the field under the pointer.", c.click_before_insert, Cmd::ClickBeforeInsert),
                            switch("Add a space after each dictation", "", c.trailing_space, Cmd::TrailingSpace),
                        ],
                    ),
                    card(
                        "Clean-up",
                        vec![
                            switch("Clean up slips", "“um”, words said twice, “five, no sorry, six”. English.", c.remove_fillers, Cmd::Fillers),
                            switch("Format numbers", "7,458.7, $25.50, ₹2,50,000, 3:30 PM. English.", c.format_numbers, Cmd::Numbers),
                            switch("Spoken line breaks", "Say “new line” or “new paragraph” on its own.", c.voice_commands, Cmd::VoiceCommands),
                        ],
                    ),
                ]
            }
            Page::Dictionary => {
                let mut words = vec![row("Add a word", "", Control::Fields(&["A name or term"], Cmd::AddWord))];
                words.extend(c.dictionary.iter().map(|w| row(w, "", Control::Button("Remove", Cmd::RemoveWord, w.clone()))));
                let mut swaps = vec![row("Add a replacement", "", Control::Fields(&["When I say", "Write"], Cmd::AddReplacement))];
                swaps.extend(c.replacements.iter().map(|(from, to)| row(from, to, Control::Button("Remove", Cmd::RemoveReplacement, from.clone()))));
                vec![card("Words to recognize more readily", words), card("Replacements", swaps)]
            }
            Page::History => {
                let recent = self.history.recent(HISTORY_ROWS);
                let mut cards = vec![card("", vec![switch("Keep history", "Kept only on this Mac.", c.save_history, Cmd::KeepHistory)])];
                if !recent.is_empty() {
                    cards[0].rows.push(row("Clear history", "Deletes every saved dictation.", Control::Button("Clear", Cmd::ClearHistory, String::new())));
                    cards.push(card("Recent", recent.iter().enumerate().map(|(k, e)| row(one_line(&e.text, 300), "", Control::Button("Copy", Cmd::CopyHistory, k.to_string()))).collect()));
                }
                cards
            }
            Page::General => {
                let mut rows = vec![
                    switch("Start and stop sounds", "", c.sounds, Cmd::Sounds),
                    switch("Keep the microphone ready", "Never clips the first word. The microphone indicator stays on.", c.keep_mic_ready, Cmd::KeepMicReady),
                ];
                if self.bundle.is_some() {
                    rows.insert(0, switch("Open at login", "", system::login_enabled(&self.home), Cmd::LaunchAtLogin));
                }
                vec![
                    card("", rows),
                    card(
                        "Files",
                        vec![
                            row("Settings file", "Every setting, for editing by hand.", Control::Button("Open", Cmd::OpenConfig, String::new())),
                            row("Models folder", "", Control::Button("Open", Cmd::OpenModels, String::new())),
                        ],
                    ),
                    card("", vec![row("Quit TinyFlow", "Dictation stops until you open it again.", Control::Button("Quit", Cmd::Quit, String::new()))]),
                ]
            }
        };
        if page == Page::Home {
            let mut problems = Vec::new();
            if let Some(e) = &self.engine_error {
                problems.push(row(e, "Add a language to start.", Control::Button("Languages", Cmd::ShowPage, "Languages".into())));
            }
            if let Some(e) = &self.cfg_error {
                problems.push(row("The settings file has an error", one_line(e, 200), Control::Button("Open", Cmd::OpenConfig, String::new())));
            }
            if !problems.is_empty() {
                cards.insert(0, card("Needs attention", problems));
            }
        }
        cards
    }

    fn language_cards(&self) -> Vec<Card> {
        let c = &self.cfg;
        let mut cards = Vec::new();
        let langs = self.engine.as_ref().map(|e| e.languages()).unwrap_or_default();
        let detects = self.engine.as_ref().is_some_and(|e| e.has_lid()) && langs.len() > 1;
        if !langs.is_empty() {
            let mut pick = Vec::new();
            if detects {
                pick.push(choice("Detect automatically", Cmd::Language, "auto", c.is_auto()));
            }
            pick.extend(langs.iter().map(|l| choice(&l.name, Cmd::Language, &l.code, !c.is_auto() && catalog::same_code(&l.code, &c.language))));
            cards.push(Card { heading: "", rows: vec![row("Language", "Automatic follows you when you change language.", Control::Pick(pick))] });
        }
        if detects {
            let mine = self.engine.as_ref().map(|e| chosen_languages(e, c)).unwrap_or_default();
            let on = |code: &str| c.is_auto() && mine.iter().any(|l| catalog::same_code(l, code));
            let rows = langs.iter().map(|l| row(&l.name, "", Control::Switch(on(&l.code), Cmd::AutoLanguage, l.code.clone()))).collect();
            cards.push(Card { heading: "Languages I speak: switch on only yours", rows });
        }
        let installed: Vec<String> = self.engine.as_ref().map(|e| e.installed().into_iter().map(|i| i.pack).collect()).unwrap_or_default();
        let more: Vec<Row> = catalog::PACKS
            .iter()
            .filter(|p| !installed.iter().any(|i| i == p.name))
            .map(|p| {
                let busy = self.downloading.iter().any(|d| d == p.name);
                row(pack_title(p.name), format!("{} MB", p.mib), if busy { Control::Note("Downloading…".into()) } else { Control::Button("Add", Cmd::AddPack, p.name.into()) })
            })
            .collect();
        if !more.is_empty() {
            cards.push(Card { heading: "Add a language", rows: more });
        }
        cards
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_switch_that_moved_keeps_the_page() {
        let page = |on, title: &str| vec![Card { heading: "", rows: vec![switch(title, "", on, Cmd::Sounds)] }];
        assert!(same_but_switches(&page(true, "a"), &page(false, "a")));
        assert!(!same_but_switches(&page(true, "a"), &page(true, "b")));
        assert!(!same_but_switches(&page(true, "a"), &[]));
    }

    #[test]
    fn pages_are_found_by_name() {
        assert!(Page::ALL.iter().all(|p| Page::named(p.1) == Some(p.0)));
    }
}
