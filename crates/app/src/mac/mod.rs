//! The macOS app: a menu bar item, a global shortcut, the microphone, and the overlay, around the engine in
//! `tinyflow_core`.
//!
//! Everything here runs on the main thread except the audio callback (which only forwards samples) and the
//! engine's worker (which reports back through the main queue). The app's state lives in one place, `App`, reached
//! through `with_app`.

mod audio;
mod hotkey;
mod hud;
mod menu;
mod paste;
mod perm;
mod util;

use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSAlert, NSApplication, NSApplicationActivationPolicy, NSMenu, NSSound};
use objc2_foundation::{NSBundle, NSRunLoop, NSRunLoopCommonModes, NSTimer};
use tinyflow_core::config::{Hotkey, Insert, Mode};
use tinyflow_core::hotkey::{Capture, Captured, Mods, KEY_ESCAPE};
use tinyflow_core::recording::{ReleaseTail, ReleaseWatch};
use tinyflow_core::engine::{Transcript, Update};
use tinyflow_core::history::{Entry, History};
use tinyflow_core::trigger::{Action, Trigger};
use tinyflow_core::{catalog, system, Config, Dictation, Engine, EngineConfig, Paths, State};

use hotkey::Key;
use menu::Cmd;
use util::{ns, on_main, one_line};

/// The clipboard gets its earlier content back once the app in front has read the pasted text, but not sooner
/// than this after the paste (s)...
const RESTORE_MIN: f64 = 0.5;
/// ...and if nobody has read it by then (s), the paste did not take: the text stays on the clipboard instead.
const RESTORE_GIVE_UP: f64 = 2.0;
/// After a click at the pointer, the field gets this long to take the keyboard focus before the text arrives (s).
const CLICK_SETTLE: f64 = 0.15;
/// Recording a new shortcut waits this long for a key (s).
const CAPTURE_SECS: f64 = 12.0;
/// "Paste Last Dictation" waits for its menu to close (s).
const MENU_SETTLE: f64 = 0.2;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` with the app's state. None when the state is in use further up the stack (a callback that arrived
/// while another one was being handled) or the app is not set up yet: the caller then simply does nothing.
pub(crate) fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|slot| slot.try_borrow_mut().ok().and_then(|mut guard| guard.as_mut().map(f)))
}

struct Recording {
    dictation: Dictation,
    id: u64,
}

pub(crate) struct App {
    mtm: MainThreadMarker,
    paths: Paths,
    home: PathBuf,
    /// The .app the binary runs from, if it does.
    bundle: Option<PathBuf>,
    model_dirs: Vec<PathBuf>,
    cfg: Config,
    cfg_mtime: Option<SystemTime>,
    cfg_error: Option<String>,
    state: State,
    engine: Option<Engine>,
    engine_error: Option<String>,
    trigger: Trigger,
    recording: Option<Recording>,
    /// The open microphone: while recording, and between recordings too with "Keep Microphone Ready".
    mic: Option<audio::Recorder>,
    /// When the recording ends after the key was released.
    tail: ReleaseTail,
    /// A new shortcut is being recorded (until this time).
    capture: Option<(Capture, f64)>,
    /// The shortcut is a key combination and its key is down.
    hot_down: bool,
    /// Notices when the release of the held shortcut key was missed.
    release_watch: ReleaseWatch,
    last_fast_tick: f64,
    /// Dictations whose final text is still to come (a new one may start before the last has finished).
    awaiting: Vec<u64>,
    next_id: u64,
    hud: hud::Hud,
    status: menu::Status,
    taps: Option<hotkey::Taps>,
    trusted: bool,
    level: Arc<AtomicU32>,
    history: History,
    downloading: Vec<String>,
    clock: Instant,
    fast_timer: Option<Retained<NSTimer>>,
    /// The paste whose clipboard is still to be settled, and when it happened.
    pasted: Option<(f64, paste::Pasted)>,
    paste_at: Option<(f64, String)>,
    last_text: String,
}

/// The languages ticked for auto-detect, as it uses them (none: all of them).
fn chosen_languages(engine: &Engine, cfg: &Config) -> Vec<String> {
    if cfg.auto_languages.is_empty() { Vec::new() } else { engine.auto_candidates(&cfg.auto_languages) }
}

fn performance_cores() -> usize {
    let sysctl = |name: &str| -> Option<usize> {
        let out = std::process::Command::new("/usr/sbin/sysctl").args(["-n", name]).output().ok()?;
        String::from_utf8_lossy(&out.stdout).trim().parse().ok()
    };
    // Apple silicon: the performance cores (mixing in efficiency cores makes each step wait for the slowest);
    // Intel: the physical cores
    sysctl("hw.perflevel0.physicalcpu").or_else(|| sysctl("hw.physicalcpu")).unwrap_or(2).clamp(1, 4)
}

fn alert(title: &str, text: &str, mtm: MainThreadMarker) {
    let app = NSApplication::sharedApplication(mtm);
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);
    let a = NSAlert::new(mtm);
    a.setMessageText(&ns(title));
    a.setInformativeText(&ns(text));
    a.addButtonWithTitle(&ns("OK"));
    a.runModal();
}

pub fn run() {
    let mtm = MainThreadMarker::new().expect("the app starts on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    match App::new(mtm) {
        Ok(a) => APP.with(|slot| *slot.borrow_mut() = Some(a)),
        Err(e) => {
            alert("TinyFlow could not start", &e, mtm);
            return;
        }
    }

    // The welcome is a modal dialog, so it runs with the state released.
    let welcome = with_app(|a| (!a.state.onboarded).then(|| a.cfg.hotkey.label())).flatten();
    if let Some(key) = welcome {
        alert(
            "TinyFlow is in your menu bar",
            &format!(
                "Hold {key}, speak, and let go: the text is typed where your cursor is. Tap the key twice to keep recording hands-free, and press it once more to finish. Esc cancels.\n\n\
                 macOS will now ask for two permissions: the microphone, to hear you, and Accessibility, to notice the key in any app and paste the text. \
                 Everything is recognized on this Mac; no audio or text leaves it."
            ),
            mtm,
        );
        with_app(|a| {
            a.state.onboarded = true;
            let _ = a.state.save(&a.paths.state());
        });
    }

    with_app(|a| a.startup());

    let slow = RcBlock::new(|_: NonNull<NSTimer>| {
        with_app(|a| a.slow_tick());
    });
    // SAFETY: the block only touches main-thread state and the timer fires on the main run loop.
    let _slow_timer = unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(2.0, true, &slow) };

    app.run();
}

impl App {
    fn new(mtm: MainThreadMarker) -> Result<App, String> {
        let home = PathBuf::from(std::env::var_os("HOME").ok_or("HOME is not set")?);
        let paths = Paths::new(home.join("Library").join("Application Support").join("TinyFlow"));
        let _ = std::fs::create_dir_all(paths.models());

        let main_bundle = NSBundle::mainBundle();
        let bundle = Some(PathBuf::from(main_bundle.bundlePath().to_string())).filter(|p| p.extension().is_some_and(|e| e == "app"));
        let mut model_dirs = vec![paths.models()];
        if let (Some(_), Some(res)) = (&bundle, main_bundle.resourcePath()) {
            model_dirs.push(PathBuf::from(res.to_string()).join("models"));
        }
        if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("models"))) {
            model_dirs.push(dir);
        }
        if let Some(dir) = std::env::var_os("TINYFLOW_MODELS") {
            model_dirs.push(PathBuf::from(dir));
        }

        let (cfg, cfg_error) = Config::load(&paths.config());
        if !paths.config().exists() {
            let _ = cfg.save(&paths.config());
        }
        let cfg_mtime = std::fs::metadata(paths.config()).and_then(|m| m.modified()).ok();
        let state = State::load(&paths.state());
        let history = History::new(paths.history(), cfg.history_size);

        let mut app = App {
            mtm,
            home,
            bundle,
            model_dirs,
            trigger: Trigger::new(cfg.mode),
            cfg,
            cfg_mtime,
            cfg_error,
            state,
            engine: None,
            engine_error: None,
            recording: None,
            mic: None,
            tail: ReleaseTail::new(),
            capture: None,
            hot_down: false,
            release_watch: ReleaseWatch::default(),
            last_fast_tick: 0.0,
            awaiting: Vec::new(),
            next_id: 0,
            hud: hud::Hud::new(mtm)?,
            status: menu::Status::new(mtm)?,
            taps: None,
            trusted: false,
            level: Arc::new(AtomicU32::new(0)),
            history,
            downloading: Vec::new(),
            clock: Instant::now(),
            fast_timer: None,
            pasted: None,
            paste_at: None,
            last_text: String::new(),
            paths,
        };
        app.hud.set_placement(app.cfg.overlay_screen);
        app.make_engine();
        Ok(app)
    }

    fn log(&self, msg: &str) {
        system::log(&self.paths.log(), msg);
    }

    fn now(&self) -> f64 {
        self.clock.elapsed().as_secs_f64()
    }

    fn make_engine(&mut self) {
        let threads = if self.cfg.threads > 0 { self.cfg.threads } else { performance_cores() };
        match Engine::new(EngineConfig { model_dirs: self.model_dirs.clone(), threads, max_loaded: 3 }) {
            Ok(e) if !e.installed().is_empty() => {
                self.engine = Some(e);
                self.engine_error = None;
            }
            Ok(_) => {
                self.engine = None;
                self.engine_error = Some("No speech model installed".into());
            }
            Err(e) => {
                self.log(&format!("engine: {e}"));
                self.engine = None;
                self.engine_error = Some("No speech model installed".into());
            }
        }
    }

    /// Loads the recognizer in the background so the first dictation starts at once.
    fn preload(&self) {
        let Some(engine) = self.engine.clone() else { return };
        let opts = self.cfg.dictation_options(&self.state.last_lang);
        let log = self.paths.log();
        std::thread::spawn(move || {
            if let Err(e) = engine.preload(&opts) {
                system::log(&log, &format!("preload: {e}"));
            }
        });
    }

    fn startup(&mut self) {
        self.trusted = perm::accessibility();
        if !self.trusted {
            perm::prompt_accessibility();
        }
        if perm::microphone() == perm::Mic::NotDetermined {
            perm::request_microphone(|_| {});
        }
        self.install_taps();
        self.preload();
        self.sync_mic();
        if let Some(e) = self.cfg_error.clone() {
            self.log(&format!("config: {e}"));
            let now = self.now();
            self.hud.notice("config.json has an error; using defaults", now);
            self.ensure_fast_timer();
        }
        self.log(&format!("started; models in {}", self.model_dirs.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join(", ")));
    }

    fn install_taps(&mut self) {
        if self.taps.is_none() && self.trusted {
            self.taps = hotkey::Taps::install();
            if self.taps.is_none() {
                self.log("could not create the keyboard event taps");
            }
        }
    }

    pub(crate) fn taps_keep_alive(&mut self) {
        if self.taps.as_ref().is_some_and(|t| t.interrupted()) {
            self.release_watch.interrupted();
        }
        if self.taps.as_ref().is_some_and(|t| !t.keep_alive()) {
            self.taps = None;
            self.install_taps();
        }
    }

    // ---- the shortcut ----------------------------------------------------------------------------------------

    /// Another key's event shows which modifiers are down: if the held shortcut is not among them, its release was
    /// missed.
    pub(crate) fn check_still_held(&mut self, keycode: u16, flags: u64) {
        if let Hotkey::Modifier(m) = self.cfg.hotkey {
            if keycode != m.keycode() && self.trigger.is_holding() && !m.may_be_held(flags) {
                self.missed_release();
            }
        }
    }

    fn missed_release(&mut self) {
        self.log("the shortcut's release was missed; ending the recording");
        self.hot_down = false;
        self.on_key(Key::HotUp);
    }

    /// A modifier key went down or up (from the listening tap).
    pub(crate) fn modifier_event(&mut self, keycode: u16, flags: u64) {
        if let Some((capture, _)) = &mut self.capture {
            let got = capture.flags_changed(keycode, flags);
            self.captured(got);
            return;
        }
        if let Hotkey::Modifier(m) = self.cfg.hotkey {
            if keycode == m.keycode() {
                self.on_key(if flags & m.flag_mask() != 0 { Key::HotDown } else { Key::HotUp });
            }
        }
    }

    /// A key went down or up (from the filtering tap). Returns whether to keep it from the app in front.
    pub(crate) fn key_event(&mut self, down: bool, keycode: u16, flags: u64, repeat: bool) -> bool {
        if let Some((capture, _)) = &mut self.capture {
            // nothing is typed anywhere while a shortcut is being recorded
            if down && !repeat {
                let got = capture.key_down(keycode, flags);
                self.captured(got);
            }
            return true;
        }
        if let Hotkey::Key { keycode: hot, mods } = self.cfg.hotkey {
            if keycode == hot {
                if down {
                    if self.hot_down {
                        return true; // the held shortcut repeating
                    }
                    if Mods::from_flags(flags) == mods {
                        if !repeat {
                            self.hot_down = true;
                            self.on_key(Key::HotDown);
                        }
                        return true;
                    }
                } else if self.hot_down {
                    // the key coming up ends the hold whichever modifiers are still down
                    self.hot_down = false;
                    self.on_key(Key::HotUp);
                    return true;
                }
            }
        }
        if !down || repeat {
            return false;
        }
        if keycode == KEY_ESCAPE {
            return self.on_key(Key::Escape);
        }
        // "the shortcut was only a modifier for this key" applies to modifier shortcuts
        if matches!(self.cfg.hotkey, Hotkey::Modifier(_)) {
            self.on_key(Key::Other);
        }
        false
    }

    /// Feeds the state machine. Returns whether the key should be kept from the app in front (only Esc, and only
    /// when it cancelled a recording).
    fn on_key(&mut self, key: Key) -> bool {
        let now = self.now();
        let action = match key {
            Key::HotDown => self.trigger.key_down(now),
            Key::HotUp => self.trigger.key_up(now),
            Key::Other => self.trigger.other_key(now),
            Key::Escape => self.trigger.escape(),
        };
        if key == Key::HotDown {
            self.release_watch = ReleaseWatch::default();
        }
        if action != Action::None {
            // outside the event tap: starting the microphone must not hold up the keyboard
            on_main(move || {
                with_app(|a| a.perform(action));
            });
        }
        key == Key::Escape && action == Action::Cancel
    }

    fn perform(&mut self, action: Action) {
        match action {
            Action::None => {}
            Action::Start => self.start_recording(),
            Action::Finish => {
                if self.recording.is_some() {
                    // not at once: until the voice has stopped (see ReleaseTail)
                    let now = self.now();
                    self.tail.release(now);
                }
            }
            Action::Cancel => self.cancel_recording(),
        }
    }

    /// "Record Shortcut…": the next key or combination becomes the shortcut.
    fn begin_capture(&mut self) {
        if self.taps.is_none() {
            self.notice("Allow Accessibility first: see the TinyFlow menu");
            return;
        }
        if self.recording.is_some() {
            self.cancel_recording();
        }
        self.trigger.reset();
        self.hot_down = false;
        let now = self.now();
        self.capture = Some((Capture::new(), now + CAPTURE_SECS));
        self.hud.notice_for("Press the new shortcut (Esc to keep the current one)", now, CAPTURE_SECS);
        self.ensure_fast_timer();
    }

    fn captured(&mut self, got: Captured) {
        match got {
            Captured::Pending => {}
            Captured::Done(h) => {
                self.capture = None;
                self.change(|c| c.hotkey = h);
                self.notice(&format!("Shortcut: {}", h.short()));
            }
            Captured::Rejected(why) => {
                // say why and keep listening
                let now = self.now();
                if let Some((_, until)) = &mut self.capture {
                    *until = now + CAPTURE_SECS;
                }
                self.hud.notice_for(&why, now, CAPTURE_SECS);
                self.ensure_fast_timer();
            }
            Captured::Cancelled => {
                self.capture = None;
                self.notice("Shortcut unchanged");
            }
        }
    }

    // ---- the microphone --------------------------------------------------------------------------------------

    /// Opens or closes the microphone to match the "Keep Microphone Ready" setting (never while recording).
    fn sync_mic(&mut self) {
        if self.recording.is_some() {
            return;
        }
        let want = self.cfg.keep_mic_ready && perm::microphone() == perm::Mic::Authorized;
        if !want {
            self.mic = None;
        } else if self.mic.as_ref().is_none_or(|m| m.stalled()) {
            self.mic = None; // close the old queue before opening the new one
            match audio::Recorder::open(self.level.clone(), true) {
                Ok(m) => self.mic = Some(m),
                Err(e) => self.log(&format!("microphone: {e}")),
            }
        }
    }

    /// The recording is over: stop feeding it, and close the microphone unless it is kept ready.
    fn release_mic(&mut self) {
        if let Some(m) = &self.mic {
            m.detach();
        }
        if !self.cfg.keep_mic_ready {
            self.mic = None;
        }
    }

    fn sound(&self, name: &str) {
        if self.cfg.sounds {
            if let Some(s) = NSSound::soundNamed(&ns(name)) {
                s.play();
            }
        }
    }

    fn start_recording(&mut self) {
        if self.recording.is_some() {
            if !self.tail.is_released() {
                return;
            }
            // pressed again during the release tail of the last one: wrap that up now, then start anew
            self.finish_recording();
        }
        self.reload_config_if_changed();
        let now = self.now();
        let Some(engine) = self.engine.clone() else {
            self.trigger.reset();
            self.notice("No speech model installed: add a language from the menu");
            return;
        };
        match perm::microphone() {
            perm::Mic::Authorized => {}
            perm::Mic::NotDetermined => {
                self.trigger.reset();
                perm::request_microphone(|_| {});
                self.notice("Allow the microphone, then try again");
                return;
            }
            perm::Mic::Denied => {
                self.trigger.reset();
                self.notice("Microphone access is off: see the TinyFlow menu");
                return;
            }
        }
        self.next_id += 1;
        let id = self.next_id;
        let dictation = engine.start(
            self.cfg.dictation_options(&self.state.last_lang),
            Box::new(move |update| {
                on_main(move || {
                    with_app(|a| a.on_update(id, update));
                });
            }),
        );
        // a microphone kept ready is used as it is (with what it heard just before); otherwise one is opened now
        if self.mic.as_ref().is_some_and(|m| m.stalled()) {
            self.mic = None;
        }
        let opened = match &self.mic {
            Some(_) => Ok(()),
            None => {
                self.level.store(0, Ordering::Relaxed);
                audio::Recorder::open(self.level.clone(), self.cfg.keep_mic_ready).map(|m| self.mic = Some(m))
            }
        };
        match opened {
            Ok(()) => {
                if let Some(m) = &self.mic {
                    m.attach(dictation.sender());
                }
                self.tail = ReleaseTail::new();
                self.recording = Some(Recording { dictation, id });
                self.unstick(); // the first poll, while the key was only just pressed
                self.hud.show_listening(now);
                self.status.set_recording(true);
                self.ensure_fast_timer();
                self.sound("Tink");
            }
            Err(e) => {
                dictation.cancel();
                self.trigger.reset();
                self.log(&format!("microphone: {e}"));
                self.notice("The microphone could not be opened");
            }
        }
    }

    fn finish_recording(&mut self) {
        let Some(r) = self.recording.take() else { return };
        self.release_mic();
        self.awaiting.push(r.id);
        r.dictation.finish();
        let now = self.now();
        self.hud.set_busy(now);
        self.status.set_recording(false);
        self.sound("Pop");
    }

    fn cancel_recording(&mut self) {
        if let Some(r) = self.recording.take() {
            self.release_mic();
            r.dictation.cancel();
            self.status.set_recording(false);
        }
        // text already on its way from an earlier dictation still arrives; only the overlay goes
        let now = self.now();
        self.hud.hide(now);
    }

    // ---- results ---------------------------------------------------------------------------------------------

    fn on_update(&mut self, id: u64, update: Update) {
        let live = self.recording.as_ref().is_some_and(|r| r.id == id);
        if !live && !self.awaiting.contains(&id) {
            return; // from a dictation that was cancelled
        }
        match update {
            Update::Listening { .. } | Update::Partial { .. } => {}
            Update::Final(t) => {
                if live {
                    // the engine ended it (the length limit): stop listening too
                    self.recording = None;
                    self.release_mic();
                    self.trigger.reset();
                    self.status.set_recording(false);
                }
                self.awaiting.retain(|a| *a != id);
                self.deliver(t);
            }
            Update::Error(e) => {
                if live {
                    self.recording = None;
                    self.release_mic();
                    self.trigger.reset();
                    self.status.set_recording(false);
                }
                self.awaiting.retain(|a| *a != id);
                self.log(&format!("dictation: {e}"));
                self.notice(&one_line(&e, 70));
            }
        }
    }

    fn deliver(&mut self, t: Transcript) {
        let now = self.now();
        if t.text.trim().is_empty() && !t.text.contains('\n') {
            if self.recording.is_none() {
                self.hud.notice("No speech heard", now);
                self.ensure_fast_timer();
            }
            return;
        }
        if self.cfg.click_before_insert && self.trusted && self.cfg.insert != Insert::Copy {
            // put the keyboard focus where the pointer is, and give the field a moment to take it
            paste::click_at_pointer();
            self.paste_at = Some((now + CLICK_SETTLE, t.text.clone()));
            self.ensure_fast_timer();
        } else {
            self.insert(&t.text);
        }
        self.last_text = t.text.clone();
        self.state.last_lang = t.lang.clone();
        let _ = self.state.save(&self.paths.state());
        if self.cfg.save_history {
            let e = Entry { ts: system::unix_now(), lang: t.lang, text: t.text.trim().to_string(), secs: t.audio_secs };
            if let Err(err) = self.history.add(&e) {
                self.log(&format!("history: {err}"));
            }
        }
    }

    /// Puts text at the cursor the way the settings say, and takes the overlay away.
    fn insert(&mut self, text: &str) {
        let now = self.now();
        // while a newer dictation is being recorded the overlay is its own
        let free = self.recording.is_none();
        match self.cfg.insert {
            Insert::Copy => {
                paste::copy(text);
                if free {
                    self.hud.notice("Copied", now);
                }
            }
            Insert::Type if self.trusted => {
                paste::type_text(text);
                if free {
                    self.hud.hide(now);
                }
            }
            Insert::Paste if self.trusted => {
                // if the last paste is not settled yet, the clipboard holds our own last text: what goes back
                // later is still the content from before that one
                let carry = self.pasted.take().and_then(|(_, p)| p.into_saved());
                let pasted = paste::paste(text, self.cfg.restore_clipboard, carry, self.mtm);
                self.pasted = Some((now, pasted));
                if free {
                    self.hud.hide(now);
                }
            }
            _ => {
                // without Accessibility no key can be pressed for the user: leave the text on the clipboard
                paste::copy(text);
                if free {
                    self.hud.notice("Copied: allow Accessibility to paste automatically", now);
                }
            }
        }
        self.ensure_fast_timer();
    }

    fn notice(&mut self, text: &str) {
        let now = self.now();
        self.hud.notice(text, now);
        self.ensure_fast_timer();
    }

    // ---- timers ----------------------------------------------------------------------------------------------

    /// The display-rate timer that drives the overlay; it runs only while there is something to animate or a
    /// deadline to meet.
    fn ensure_fast_timer(&mut self) {
        if self.fast_timer.is_some() {
            return;
        }
        self.last_fast_tick = self.now();
        let block = RcBlock::new(|_: NonNull<NSTimer>| {
            with_app(|a| a.fast_tick());
        });
        // SAFETY: the block only touches main-thread state and the timer fires on the main run loop.
        let timer = unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0 / 60.0, true, &block) };
        // also while a menu is open
        // SAFETY: reading an immutable Foundation constant; the timer is valid.
        unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
        self.fast_timer = Some(timer);
    }

    fn fast_tick(&mut self) {
        let now = self.now();
        let dt = (now - self.last_fast_tick).clamp(0.0, 0.25);
        self.last_fast_tick = now;
        let rms = f32::from_bits(self.level.load(Ordering::Relaxed));
        if self.trigger.tick(now) == Action::Cancel {
            self.cancel_recording();
        }
        if self.recording.is_some() {
            self.tail.observe(rms, dt);
            if self.trigger.is_holding() && self.release_watch.listen(self.tail.is_quiet(rms), dt) {
                self.missed_release();
            }
            if self.tail.done(now, rms) {
                self.finish_recording();
            }
        }
        self.deadlines(now);
        let visible = self.hud.tick(now, rms);
        let idle = !visible && self.recording.is_none() && self.awaiting.is_empty() && self.pasted.is_none() && self.paste_at.is_none() && self.capture.is_none();
        if idle {
            if let Some(t) = self.fast_timer.take() {
                t.invalidate();
            }
        }
    }

    fn deadlines(&mut self, now: f64) {
        // the clipboard after a paste: back to what it was once the text has been read; if it never is, the paste
        // did not take and the text is left there for the user
        if let Some((at, p)) = self.pasted.take() {
            let age = now - at;
            if p.was_read() && age >= RESTORE_MIN {
                p.restore();
            } else if age >= RESTORE_GIVE_UP {
                p.leave_on_clipboard();
            } else {
                self.pasted = Some((at, p));
            }
        }
        if self.paste_at.as_ref().is_some_and(|(at, _)| now >= *at) {
            if let Some((_, text)) = self.paste_at.take() {
                self.insert(&text);
            }
        }
        if self.capture.as_ref().is_some_and(|(_, until)| now >= *until) {
            self.capture = None;
        }
    }

    fn slow_tick(&mut self) {
        let trusted = perm::accessibility();
        if trusted != self.trusted {
            self.trusted = trusted;
            if !trusted {
                self.taps = None;
            }
        }
        self.install_taps();
        self.taps_keep_alive();
        self.sync_mic();
        self.unstick();
        let now = self.now();
        self.deadlines(now);
    }

    /// A key release the taps never saw (they are switched off for a moment now and then) would leave a recording
    /// waiting for it. If the shortcut key is in fact up (see [`ReleaseWatch`]), the release is made up for.
    fn unstick(&mut self) {
        let keycode = match self.cfg.hotkey {
            // Fn is not reliably reported by the key-state query
            Hotkey::Modifier(tinyflow_core::hotkey::ModKey::Fn) => None,
            Hotkey::Modifier(m) => Some(m.keycode()),
            Hotkey::Key { keycode, .. } => Some(keycode),
        };
        let waiting = self.trigger.is_holding() && self.recording.is_some();
        if waiting && keycode.is_some_and(|k| self.release_watch.poll(hotkey::key_is_down(k))) {
            self.missed_release();
        }
    }

    // ---- settings --------------------------------------------------------------------------------------------

    fn reload_config_if_changed(&mut self) {
        let mtime = std::fs::metadata(self.paths.config()).and_then(|m| m.modified()).ok();
        if mtime == self.cfg_mtime {
            return;
        }
        self.cfg_mtime = mtime;
        let (cfg, err) = Config::load(&self.paths.config());
        match err {
            // keep the settings in use rather than fall back to defaults behind the user's back
            Some(e) => {
                self.log(&format!("config: {e}"));
                self.cfg_error = Some(e);
            }
            None => {
                self.cfg_error = None;
                self.apply_config(cfg);
            }
        }
    }

    fn apply_config(&mut self, cfg: Config) {
        let threads_changed = cfg.threads != self.cfg.threads;
        let language_changed = cfg.language != self.cfg.language || cfg.auto_languages != self.cfg.auto_languages;
        if cfg.hotkey != self.cfg.hotkey {
            // a recording started with the old shortcut could not be ended with the new one
            if self.recording.is_some() {
                self.cancel_recording();
            }
            self.trigger.reset();
            self.hot_down = false;
        }
        self.cfg = cfg;
        self.trigger.set_mode(self.cfg.mode);
        self.hud.set_placement(self.cfg.overlay_screen);
        self.sync_mic();
        self.history = History::new(self.paths.history(), self.cfg.history_size);
        if threads_changed {
            self.make_engine();
        }
        if threads_changed || language_changed {
            self.preload();
        }
    }

    fn save_config(&mut self) {
        if let Err(e) = self.cfg.save(&self.paths.config()) {
            self.log(&format!("saving config: {e}"));
        }
        self.cfg_mtime = std::fs::metadata(self.paths.config()).and_then(|m| m.modified()).ok();
        self.cfg_error = None;
    }

    fn change(&mut self, f: impl FnOnce(&mut Config)) {
        self.reload_config_if_changed();
        let mut cfg = self.cfg.clone();
        f(&mut cfg);
        self.apply_config(cfg);
        self.save_config();
    }

    pub(crate) fn command(&mut self, cmd: Cmd, payload: &str) {
        match cmd {
            Cmd::None => {}
            Cmd::Language => self.change(|c| c.language = payload.to_string()),
            Cmd::AutoLanguage => {
                let Some(engine) = self.engine.clone() else { return };
                self.change(|c| {
                    let on = chosen_languages(&engine, c).iter().any(|l| catalog::same_code(l, payload));
                    // a spelling variant takes the place of the other one
                    c.auto_languages.retain(|l| !engine.sound_the_same(l, payload));
                    if !on {
                        c.auto_languages.push(payload.to_string());
                    }
                    c.language = "auto".into();
                });
            }
            Cmd::Hotkey => {
                if let Ok(h) = Hotkey::parse(payload) {
                    self.change(|c| c.hotkey = h);
                }
            }
            Cmd::RecordHotkey => self.begin_capture(),
            Cmd::KeepMicReady => self.change(|c| c.keep_mic_ready = !c.keep_mic_ready),
            Cmd::ClickBeforeInsert => self.change(|c| c.click_before_insert = !c.click_before_insert),
            Cmd::ModeHold => self.change(|c| c.mode = Mode::Hold),
            Cmd::ModeToggle => self.change(|c| c.mode = Mode::Toggle),
            Cmd::InsertPaste => self.change(|c| c.insert = Insert::Paste),
            Cmd::InsertType => self.change(|c| c.insert = Insert::Type),
            Cmd::InsertCopy => self.change(|c| c.insert = Insert::Copy),
            Cmd::Fillers => self.change(|c| c.remove_fillers = !c.remove_fillers),
            Cmd::VoiceCommands => self.change(|c| c.voice_commands = !c.voice_commands),
            Cmd::TrailingSpace => self.change(|c| c.trailing_space = !c.trailing_space),
            Cmd::RestoreClipboard => self.change(|c| c.restore_clipboard = !c.restore_clipboard),
            Cmd::Sounds => self.change(|c| c.sounds = !c.sounds),
            Cmd::KeepHistory => self.change(|c| c.save_history = !c.save_history),
            Cmd::LaunchAtLogin => {
                let Some(bundle) = self.bundle.clone() else { return };
                let on = !system::login_enabled(&self.home);
                if let Err(e) = system::set_login(&self.home, &bundle, on) {
                    self.log(&format!("login item: {e}"));
                }
            }
            Cmd::CopyHistory => {
                let found = payload.parse::<usize>().ok().and_then(|k| self.history.recent(k + 1).into_iter().nth(k));
                if let Some(e) = found {
                    paste::copy(&e.text);
                    self.notice("Copied");
                }
            }
            Cmd::PasteLast => {
                if !self.last_text.is_empty() {
                    self.paste_at = Some((self.now() + MENU_SETTLE, self.last_text.clone()));
                    self.ensure_fast_timer();
                }
            }
            Cmd::ClearHistory => {
                let _ = self.history.clear();
                self.last_text.clear();
            }
            Cmd::OpenConfig => {
                if !self.paths.config().exists() {
                    self.save_config();
                }
                util::open_path(&self.paths.config());
            }
            Cmd::OpenModels => util::open_path(&self.paths.models()),
            Cmd::GrantAccessibility => {
                perm::prompt_accessibility();
                perm::open_accessibility_settings();
            }
            Cmd::GrantMicrophone => {
                if perm::microphone() == perm::Mic::NotDetermined {
                    perm::request_microphone(|_| {});
                } else {
                    perm::open_microphone_settings();
                }
            }
            Cmd::AddPack => self.download(payload),
            Cmd::Quit => NSApplication::sharedApplication(self.mtm).terminate(None),
        }
    }

    // ---- model downloads ---------------------------------------------------------------------------------------

    fn download(&mut self, pack: &str) {
        if catalog::pack(pack).is_none() || self.downloading.iter().any(|p| p == pack) {
            return;
        }
        self.downloading.push(pack.to_string());
        let (name, dir) = (pack.to_string(), self.paths.models());
        // the shared models come along when no directory has them yet
        let missing: Vec<&'static str> = catalog::AUX_FILES.iter().copied().filter(|f| !self.model_dirs.iter().any(|d| d.join(f).is_file() || d.join(format!("{f}.gz")).is_file())).collect();
        std::thread::spawn(move || {
            let mut result = Ok(());
            for f in missing {
                if let Some((stem, ext)) = f.rsplit_once('.') {
                    result = result.and_then(|()| system::fetch_model_file(stem, ext, &dir).map(|_| ()));
                }
            }
            let result = result.and_then(|()| system::fetch_pack(&name, &dir).map(|_| ()));
            on_main(move || {
                with_app(|a| a.download_done(&name, result));
            });
        });
        self.notice(&format!("Downloading {}…", pack_title(pack)));
    }

    fn download_done(&mut self, pack: &str, result: Result<(), String>) {
        self.downloading.retain(|p| p != pack);
        match result {
            Ok(()) => {
                match &self.engine {
                    Some(e) => e.rescan(),
                    None => self.make_engine(),
                }
                self.preload();
                self.notice(&format!("{} ready", pack_title(pack)));
            }
            Err(e) => {
                self.log(&format!("download of {pack}: {e}"));
                self.notice("Download failed: check the connection and try again");
            }
        }
    }

    // ---- the menu ------------------------------------------------------------------------------------------------

    pub(crate) fn fill_menu(&mut self, menu: &NSMenu) {
        self.reload_config_if_changed();
        self.trusted = perm::accessibility();
        let s = &self.status;
        menu.removeAllItems();
        let add = |i: Retained<objc2_app_kit::NSMenuItem>| menu.addItem(&i);

        let how = match self.cfg.mode {
            Mode::Hold => format!("Hold {} to dictate", self.cfg.hotkey.short()),
            Mode::Toggle => format!("Press {} to start and stop", self.cfg.hotkey.short()),
        };
        add(s.label(&how));
        if !self.trusted {
            add(s.item("Allow Accessibility Access…", Cmd::GrantAccessibility, "", false));
        }
        if perm::microphone() != perm::Mic::Authorized {
            add(s.item("Allow Microphone Access…", Cmd::GrantMicrophone, "", false));
        }
        if let Some(e) = &self.engine_error {
            add(s.label(e));
        }
        if self.cfg_error.is_some() {
            add(s.label("config.json has an error (see tinyflow.log)"));
        }
        add(s.separator());

        // languages
        let langs = self.engine.as_ref().map(|e| e.languages()).unwrap_or_default();
        let mut items = Vec::new();
        if self.engine.as_ref().is_some_and(|e| e.has_lid()) && langs.len() > 1 {
            items.push(s.item("Detect Automatically", Cmd::Language, "auto", self.cfg.is_auto()));
            let mine = self.engine.as_ref().map(|e| chosen_languages(e, &self.cfg)).unwrap_or_default();
            let chosen = |code: &str| mine.iter().any(|l| catalog::same_code(l, code));
            let mut list = vec![s.label("Tick only the ones you speak")];
            list.extend(langs.iter().map(|l| s.item(&l.name, Cmd::AutoLanguage, &l.code, chosen(&l.code))));
            items.push(s.submenu("Languages I Speak", &list));
            items.push(s.separator());
        }
        for l in &langs {
            items.push(s.item(&l.name, Cmd::Language, &l.code, !self.cfg.is_auto() && catalog::same_code(&l.code, &self.cfg.language)));
        }
        let installed: Vec<String> = self.engine.as_ref().map(|e| e.installed().into_iter().map(|i| i.pack).collect()).unwrap_or_default();
        let mut more = Vec::new();
        for p in catalog::PACKS.iter().filter(|p| !installed.iter().any(|i| i == p.name)) {
            if self.downloading.iter().any(|d| d == p.name) {
                more.push(s.label(&format!("Downloading {}…", pack_title(p.name))));
            } else {
                more.push(s.item(&format!("{} ({} MB)", pack_title(p.name), p.mib), Cmd::AddPack, p.name, false));
            }
        }
        if !more.is_empty() {
            if !items.is_empty() {
                items.push(s.separator());
            }
            items.push(s.submenu("Add a Language", &more));
        }
        add(s.submenu("Language", &items));

        // shortcut
        let mut items: Vec<_> = Hotkey::PRESETS.iter().map(|h| s.item(&h.label(), Cmd::Hotkey, &h.to_config(), *h == self.cfg.hotkey)).collect();
        if !Hotkey::PRESETS.contains(&self.cfg.hotkey) {
            // one recorded from the keyboard
            items.push(s.item(&self.cfg.hotkey.label(), Cmd::Hotkey, &self.cfg.hotkey.to_config(), true));
        }
        items.push(s.item("Record Shortcut…", Cmd::RecordHotkey, "", false));
        items.push(s.separator());
        items.push(s.item("Hold to Talk (double-tap to lock)", Cmd::ModeHold, "", self.cfg.mode == Mode::Hold));
        items.push(s.item("Press to Start and Stop", Cmd::ModeToggle, "", self.cfg.mode == Mode::Toggle));
        add(s.submenu("Shortcut", &items));

        add(s.submenu(
            "Insert Text By",
            &[
                s.item("Pasting", Cmd::InsertPaste, "", self.cfg.insert == Insert::Paste),
                s.item("Typing", Cmd::InsertType, "", self.cfg.insert == Insert::Type),
                s.item("Copying to the Clipboard Only", Cmd::InsertCopy, "", self.cfg.insert == Insert::Copy),
                s.separator(),
                s.item("Click at the Mouse Pointer First", Cmd::ClickBeforeInsert, "", self.cfg.click_before_insert),
            ],
        ));

        let mut items = vec![
            s.item("Remove “Um” and “Uh”", Cmd::Fillers, "", self.cfg.remove_fillers),
            s.item("Spoken “New Line” and “New Paragraph”", Cmd::VoiceCommands, "", self.cfg.voice_commands),
            s.item("Add a Space After Each Dictation", Cmd::TrailingSpace, "", self.cfg.trailing_space),
            s.item("Put the Clipboard Back After Pasting", Cmd::RestoreClipboard, "", self.cfg.restore_clipboard),
            s.item("Keep Microphone Ready (never clips the first word)", Cmd::KeepMicReady, "", self.cfg.keep_mic_ready),
            s.item("Start and Stop Sounds", Cmd::Sounds, "", self.cfg.sounds),
            s.item("Keep History", Cmd::KeepHistory, "", self.cfg.save_history),
        ];
        if self.bundle.is_some() {
            items.push(s.separator());
            items.push(s.item("Open at Login", Cmd::LaunchAtLogin, "", system::login_enabled(&self.home)));
        }
        add(s.submenu("Options", &items));
        add(s.separator());

        // history
        let recent = self.history.recent(10);
        if !recent.is_empty() {
            let mut items: Vec<_> = recent.iter().enumerate().map(|(k, e)| s.item(&one_line(&e.text, 60), Cmd::CopyHistory, &k.to_string(), false)).collect();
            items.push(s.separator());
            items.push(s.item("Clear History", Cmd::ClearHistory, "", false));
            add(s.submenu("Recent (click to copy)", &items));
        }
        let paste_last = s.item("Paste Last Dictation", Cmd::PasteLast, "", false);
        paste_last.setEnabled(!self.last_text.is_empty());
        add(paste_last);
        add(s.separator());

        add(s.item("Edit Dictionary and Settings…", Cmd::OpenConfig, "", false));
        add(s.item("Open Models Folder", Cmd::OpenModels, "", false));
        add(s.separator());
        add(s.item("Quit TinyFlow", Cmd::Quit, "", false));
    }
}

/// A pack as the menu names it: its languages ("Hindi, Marathi, Urdu").
fn pack_title(pack: &str) -> String {
    let Some(p) = catalog::pack(pack) else { return pack.to_string() };
    let mut names: Vec<String> = Vec::new();
    for l in p.langs {
        let n = catalog::display_name(catalog::base(l));
        if !names.contains(&n) {
            names.push(n);
        }
    }
    names.join(", ")
}
