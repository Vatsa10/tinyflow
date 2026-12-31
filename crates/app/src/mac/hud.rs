//! The overlay shown while dictating: a capsule of dark glass near the bottom of the screen, with the voice bars
//! and, as words are recognized, the text.
//!
//! Black and white only. The surface is the system's own translucent HUD material (a real blur of what is behind
//! it, which the system turns solid under Reduce Transparency), a hairline of white marks its edge, and everything
//! on it is white. Motion follows `tinyflow_core::anim::hud`: it appears at once, the width springs after the text,
//! it fades out briefly, and nothing moves under Reduce Motion.

use std::ptr;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameDarkAqua, NSAutoresizingMaskOptions, NSBackingStoreType, NSBezierPath, NSBox, NSBoxType, NSColor, NSEvent, NSFont,
    NSFontWeightMedium, NSImage, NSImageResizingMode, NSImageScaling, NSImageView, NSLineBreakMode, NSPanel, NSScreen, NSStatusWindowLevel, NSTextField, NSTitlePosition, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWindowCollectionBehavior, NSWindowStyleMask, NSWorkspace,
};
use objc2_core_foundation::{CFData, CFRetained};
use objc2_core_graphics::{CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage, CGImageAlphaInfo};
use objc2_foundation::{NSEdgeInsets, NSPoint, NSRect, NSSize};
use tinyflow_core::anim::{self, hud, Anim, LevelMeter, Spring};
use tinyflow_core::config::OverlayScreen;

use super::util::ns;

const BARS_W: f64 = 48.0;
const BARS_H: f64 = 28.0;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Hidden,
    Listening,
    /// The audio is over and the last words are being recognized.
    Busy { since: f64 },
    /// A short message instead of the bars.
    Notice { until: f64 },
    Fading { since: f64 },
}

pub struct Hud {
    mtm: MainThreadMarker,
    panel: Retained<NSPanel>,
    bars: Retained<NSImageView>,
    label: Retained<NSTextField>,
    level_anim: Anim,
    busy_anim: Anim,
    meter: LevelMeter,
    width: Spring,
    mode: Mode,
    text_width: f64,
    last_tick: f64,
    placement: OverlayScreen,
    /// Where the pill is centred, and how dense the screen is.
    anchor: (f64, f64),
    scale: f64,
}

/// An RGBA bitmap (premultiplied, rows top to bottom) as an image `points` large.
pub fn image_from_rgba(rgba: &[u8], width: usize, height: usize, points: NSSize) -> Option<Retained<NSImage>> {
    let data = CFData::from_bytes(rgba);
    let provider = CGDataProvider::with_cf_data(Some(&data))?;
    let space = CGColorSpace::new_device_rgb()?;
    // SAFETY: the provider holds width * height * 4 bytes, matching the layout described; no decode array.
    let cg: CFRetained<CGImage> = unsafe {
        CGImage::new(width, height, 8, 32, width * 4, Some(&space), CGBitmapInfo(CGImageAlphaInfo::PremultipliedLast.0), Some(&provider), ptr::null(), true, CGColorRenderingIntent::RenderingIntentDefault)
    }?;
    Some(NSImage::initWithCGImage_size(NSImage::alloc(), &cg, points))
}

fn reduce_motion() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

impl Hud {
    pub fn new(mtm: MainThreadMarker) -> Result<Hud, String> {
        let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(hud::MIN_WIDTH, hud::HEIGHT));
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(NSPanel::alloc(mtm), rect, NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel, NSBackingStoreType::Buffered, false);
        // SAFETY: the panel is owned by this struct for the life of the app; AppKit must not free it on close.
        unsafe { panel.setReleasedWhenClosed(false) };
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(true);
        panel.setIgnoresMouseEvents(true);
        panel.setHidesOnDeactivate(false);
        panel.setFloatingPanel(true);
        panel.setLevel(NSStatusWindowLevel);
        // on every Space, over full-screen apps, and never part of window cycling or Exposé
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::FullScreenAuxiliary | NSWindowCollectionBehavior::Stationary | NSWindowCollectionBehavior::IgnoresCycle,
        );
        // SAFETY: reading an immutable AppKit constant.
        let dark = NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua });
        panel.setAppearance(dark.as_deref());

        let fill = NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable;
        let radius = hud::HEIGHT / 2.0;
        let root = NSView::initWithFrame(NSView::alloc(mtm), rect);

        // the glass
        let glass = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), rect);
        glass.setMaterial(NSVisualEffectMaterial::HUDWindow);
        glass.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
        glass.setState(NSVisualEffectState::Active);
        glass.setAutoresizingMask(fill);
        let draw = RcBlock::new(move |r: NSRect| -> Bool {
            NSColor::blackColor().set();
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, radius, radius).fill();
            Bool::YES
        });
        let side = radius * 2.0 + 1.0;
        let mask = NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(side, side), false, &draw);
        mask.setCapInsets(NSEdgeInsets { top: radius, left: radius, bottom: radius, right: radius });
        mask.setResizingMode(NSImageResizingMode::Stretch);
        glass.setMaskImage(Some(&mask));
        root.addSubview(&glass);

        // its edge: a hairline of light, stronger when the user asks for more contrast
        let more_contrast = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldIncreaseContrast();
        let edge = NSBox::initWithFrame(NSBox::alloc(mtm), rect);
        edge.setBoxType(NSBoxType::Custom);
        edge.setTitlePosition(NSTitlePosition::NoTitle);
        edge.setFillColor(&NSColor::clearColor());
        edge.setBorderColor(&NSColor::colorWithWhite_alpha(1.0, if more_contrast { 0.7 } else { 0.16 }));
        edge.setBorderWidth(1.0);
        edge.setCornerRadius(radius);
        edge.setAutoresizingMask(fill);
        root.addSubview(&edge);

        let bars = NSImageView::initWithFrame(NSImageView::alloc(mtm), NSRect::new(NSPoint::new(hud::PAD, (hud::HEIGHT - BARS_H) / 2.0), NSSize::new(BARS_W, BARS_H)));
        bars.setImageScaling(NSImageScaling::ScaleNone);
        root.addSubview(&bars);

        let label = NSTextField::labelWithString(&ns(""), mtm);
        // SAFETY: reading an immutable AppKit constant.
        label.setFont(Some(&NSFont::systemFontOfSize_weight(hud::FONT_SIZE, unsafe { NSFontWeightMedium })));
        label.setTextColor(Some(&NSColor::colorWithWhite_alpha(1.0, 0.94)));
        // the newest words stay visible: a long text loses its beginning, not its end
        label.setLineBreakMode(NSLineBreakMode::ByTruncatingHead);
        label.setUsesSingleLineMode(true);
        label.setHidden(true);
        root.addSubview(&label);

        panel.setContentView(Some(&root));

        Ok(Hud {
            mtm,
            panel,
            bars,
            label,
            level_anim: Anim::new(anim::LEVEL_JSON)?,
            busy_anim: Anim::new(anim::BUSY_JSON)?,
            meter: LevelMeter::default(),
            width: Spring::new(hud::MIN_WIDTH, hud::WIDTH_RESPONSE),
            mode: Mode::Hidden,
            text_width: 0.0,
            last_tick: 0.0,
            placement: OverlayScreen::default(),
            anchor: (0.0, 0.0),
            scale: 2.0,
        })
    }

    pub fn is_visible(&self) -> bool {
        self.mode != Mode::Hidden
    }

    pub fn set_placement(&mut self, placement: OverlayScreen) {
        self.placement = placement;
    }

    /// Picks the display for the pill. With several displays the text lands on the one whose window has keyboard
    /// focus, which is not always the one the mouse rests on (after ⌘-Tab, say), so that one is the default;
    /// AppKit calls it the main screen. The mouse pointer's display is the other choice, and the fallback.
    fn place_on_screen(&mut self) {
        let under_pointer = || {
            let mouse = NSEvent::mouseLocation();
            NSScreen::screens(self.mtm).iter().find(|s| {
                let f = s.frame();
                mouse.x >= f.origin.x && mouse.x < f.origin.x + f.size.width && mouse.y >= f.origin.y && mouse.y < f.origin.y + f.size.height
            })
        };
        let screen = match self.placement {
            OverlayScreen::Focus => NSScreen::mainScreen(self.mtm).or_else(under_pointer),
            OverlayScreen::Pointer => under_pointer().or_else(|| NSScreen::mainScreen(self.mtm)),
        };
        let Some(screen) = screen else { return };
        let v = screen.visibleFrame();
        self.anchor = (v.origin.x + v.size.width / 2.0, v.origin.y + hud::BOTTOM);
        self.scale = screen.backingScaleFactor().max(1.0);
    }

    fn set_label(&mut self, text: &str) {
        let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
        self.label.setStringValue(&ns(&flat));
        self.label.sizeToFit();
        self.text_width = if flat.is_empty() { 0.0 } else { self.label.frame().size.width.ceil() };
        self.label.setHidden(flat.is_empty());
    }

    fn target_width(&self) -> f64 {
        let w = match self.mode {
            Mode::Notice { .. } => self.text_width + 2.0 * (hud::PAD + 4.0),
            _ if self.text_width > 0.0 => hud::PAD + BARS_W + hud::GAP + self.text_width + hud::PAD + 4.0,
            _ => hud::MIN_WIDTH,
        };
        w.clamp(hud::MIN_WIDTH, hud::MAX_WIDTH)
    }

    /// Applies the current width to the window and lays the content out in it.
    fn layout(&self) {
        let w = self.width.value.round();
        let frame = NSRect::new(NSPoint::new((self.anchor.0 - w / 2.0).round(), self.anchor.1), NSSize::new(w, hud::HEIGHT));
        self.panel.setFrame_display(frame, true);
        self.panel.invalidateShadow();
        let notice = matches!(self.mode, Mode::Notice { .. });
        let left = if notice { hud::PAD + 4.0 } else { hud::PAD + BARS_W + hud::GAP };
        let h = self.label.frame().size.height;
        self.label.setFrame(NSRect::new(NSPoint::new(left, ((hud::HEIGHT - h) / 2.0).round()), NSSize::new((w - left - hud::PAD).max(0.0), h)));
        self.bars.setHidden(notice);
    }

    /// Shows the pill, at once: it is summoned by a key many times a day, so it does not animate in.
    pub fn show_listening(&mut self, now: f64) {
        if matches!(self.mode, Mode::Listening) {
            return;
        }
        if matches!(self.mode, Mode::Hidden) {
            self.place_on_screen();
        }
        // a new recording starts clean, whatever the pill was showing (the end of the last one, a notice)
        self.mode = Mode::Listening;
        self.set_label("");
        self.meter.reset();
        self.width.snap(self.target_width());
        self.last_tick = now;
        self.panel.setAlphaValue(1.0);
        self.render_bars(now, 0.0);
        self.layout();
        self.panel.orderFrontRegardless();
    }

    /// The words so far.
    pub fn set_text(&mut self, text: &str) {
        if !matches!(self.mode, Mode::Listening | Mode::Busy { .. }) {
            return;
        }
        self.set_label(text);
        self.width.target = self.target_width();
        if reduce_motion() {
            self.width.snap(self.target_width());
        }
        self.layout();
    }

    pub fn set_busy(&mut self, now: f64) {
        if self.is_visible() {
            self.mode = Mode::Busy { since: now };
        }
    }

    /// A short message (an error, "No speech heard") that goes away by itself.
    pub fn notice(&mut self, text: &str, now: f64) {
        self.notice_for(text, now, hud::NOTICE_SECS);
    }

    /// A message that stays for `secs` (a prompt that waits for the user).
    pub fn notice_for(&mut self, text: &str, now: f64, secs: f64) {
        if matches!(self.mode, Mode::Hidden) {
            self.place_on_screen();
        }
        self.mode = Mode::Notice { until: now + secs };
        self.set_label(text);
        self.width.snap(self.target_width());
        self.last_tick = now;
        self.panel.setAlphaValue(1.0);
        self.layout();
        self.panel.orderFrontRegardless();
    }

    /// Done: fade out (or just go, under Reduce Motion).
    pub fn hide(&mut self, now: f64) {
        match self.mode {
            Mode::Hidden | Mode::Fading { .. } => {}
            _ if reduce_motion() => self.hide_now(),
            _ => self.mode = Mode::Fading { since: now },
        }
    }

    pub fn hide_now(&mut self) {
        self.mode = Mode::Hidden;
        self.panel.orderOut(None);
        self.panel.setAlphaValue(1.0);
        self.set_label("");
    }

    fn render_bars(&mut self, now: f64, level: f32) {
        let (w, h) = ((BARS_W * self.scale) as u32, (BARS_H * self.scale) as u32);
        let px = match self.mode {
            Mode::Busy { since } => {
                let f = self.busy_anim.frame_looped(now - since);
                self.busy_anim.render(f, w, h)
            }
            _ => {
                // a slow breath on top of the level keeps the bars from freezing on a held vowel
                let breath = if level > 0.04 && !reduce_motion() { 0.035 * (now * 9.0).sin() as f32 } else { 0.0 };
                let f = self.level_anim.frame_at(level + breath);
                self.level_anim.render(f, w, h)
            }
        };
        if let Ok(px) = px {
            if let Some(img) = image_from_rgba(px, w as usize, h as usize, NSSize::new(BARS_W, BARS_H)) {
                self.bars.setImage(Some(&img));
            }
        }
    }

    /// One frame. `rms` is the loudness of the newest audio. Returns whether the overlay is still on screen.
    pub fn tick(&mut self, now: f64, rms: f32) -> bool {
        let dt = (now - self.last_tick).clamp(0.0, 0.1);
        self.last_tick = now;
        match self.mode {
            Mode::Hidden => return false,
            Mode::Fading { since } => {
                let t = (now - since) / hud::EXIT_FADE;
                if t >= 1.0 {
                    self.hide_now();
                    return false;
                }
                self.panel.setAlphaValue(1.0 - anim::ease_out(t));
                return true;
            }
            Mode::Notice { until } => {
                if now >= until {
                    self.hide(now);
                }
                return self.is_visible();
            }
            Mode::Listening => {
                let level = self.meter.update(rms, dt as f32);
                self.render_bars(now, level);
            }
            Mode::Busy { .. } => self.render_bars(now, 0.0),
        }
        if !self.width.settled() || (self.width.value - self.width.target).abs() > 0.01 {
            self.width.step(dt);
            self.layout();
        }
        true
    }
}
