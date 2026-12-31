//! User settings (`config.json`), what the app remembers between runs (`state.json`), and where files live.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::text::{Ellipsis, TextOptions};

pub use crate::hotkey::Hotkey;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Hold the key to talk, release to insert. A double tap locks recording on until the next press.
    #[default]
    Hold,
    /// Press once to start, again to insert.
    Toggle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Insert {
    /// Through the clipboard and ⌘V (fast, works nearly everywhere); the clipboard is put back afterwards.
    #[default]
    Paste,
    /// As synthetic key events carrying the characters (slower; for apps that block paste).
    Type,
    /// Only copy to the clipboard.
    Copy,
}

/// Which display the overlay appears on when there are several.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OverlayScreen {
    /// The one with the window that has keyboard focus: where the text is about to land.
    #[default]
    Focus,
    /// The one the mouse pointer is on.
    Pointer,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub hotkey: Hotkey,
    pub mode: Mode,
    /// `"auto"` (tinylid picks among `auto_languages`), or one model code such as `"en"`, `"hi"`, `"zh-Hant"`.
    pub language: String,
    /// The languages auto-detect chooses among; empty: every installed language.
    pub auto_languages: Vec<String>,
    pub insert: Insert,
    /// Click where the mouse pointer is before inserting, so the text goes into the field under the pointer
    /// instead of the one that has the text cursor. Off by default: a click also presses whatever is there.
    pub click_before_insert: bool,
    pub restore_clipboard: bool,
    pub trailing_space: bool,
    pub remove_fillers: bool,
    pub voice_commands: bool,
    pub ellipsis: Ellipsis,
    /// Show the words in the overlay while speaking.
    pub live_preview: bool,
    pub overlay_screen: OverlayScreen,
    /// Keep the microphone open between dictations. The first word is then never clipped (the last 0.45 s before
    /// the key went down are included), at the price of the system's microphone indicator staying lit.
    pub keep_mic_ready: bool,
    pub sounds: bool,
    /// Names and terms to recognize more readily (context biasing of the recognizer).
    pub dictionary: Vec<String>,
    /// Spoken phrase → text to insert instead.
    pub replacements: BTreeMap<String, String>,
    pub save_history: bool,
    pub history_size: usize,
    /// Longest single dictation (seconds); recording stops and inserts when reached.
    pub max_seconds: u32,
    /// Beam width of the full-context pass (1: greedy, fastest; 4: the recognizer's default).
    pub beam: usize,
    /// Recognizer threads; 0: the performance cores, at most 4.
    pub threads: usize,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            hotkey: Hotkey::default(),
            mode: Mode::default(),
            language: "auto".into(),
            auto_languages: Vec::new(),
            insert: Insert::default(),
            click_before_insert: false,
            restore_clipboard: true,
            trailing_space: true,
            remove_fillers: true,
            voice_commands: false,
            ellipsis: Ellipsis::default(),
            live_preview: true,
            overlay_screen: OverlayScreen::default(),
            keep_mic_ready: false,
            sounds: false,
            dictionary: Vec::new(),
            replacements: BTreeMap::new(),
            save_history: true,
            history_size: 50,
            max_seconds: 600,
            beam: 4,
            threads: 0,
        }
    }
}

impl Config {
    /// The file's settings over the defaults. A missing file gives the defaults; a file that does not parse gives the
    /// defaults and the reason, so the app can say so instead of silently ignoring the user's edits.
    pub fn load(path: &Path) -> (Config, Option<String>) {
        match std::fs::read_to_string(path) {
            Err(_) => (Config::default(), None),
            Ok(s) => match serde_json::from_str::<Config>(&s) {
                Ok(c) => (c.sanitized(), None),
                Err(e) => (Config::default(), Some(format!("{}: {e}", path.display()))),
            },
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        write_atomic(path, serde_json::to_string_pretty(self).map_err(std::io::Error::other)?.as_bytes())
    }

    fn sanitized(mut self) -> Config {
        self.beam = self.beam.clamp(1, 8);
        self.max_seconds = self.max_seconds.clamp(5, 3600);
        self.history_size = self.history_size.min(1000);
        self.threads = self.threads.min(16);
        self.dictionary.retain(|s| !s.trim().is_empty());
        if self.language.trim().is_empty() {
            self.language = "auto".into();
        }
        self
    }

    pub fn is_auto(&self) -> bool {
        self.language.trim().eq_ignore_ascii_case("auto")
    }

    pub fn text_options(&self) -> TextOptions {
        TextOptions {
            remove_fillers: self.remove_fillers,
            voice_commands: self.voice_commands,
            replacements: self.replacements.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            trailing_space: self.trailing_space,
            ellipsis: self.ellipsis,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// The language of the last dictation: where auto-detect starts next time.
    pub last_lang: String,
    pub onboarded: bool,
}

impl State {
    pub fn load(path: &Path) -> State {
        std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        write_atomic(path, serde_json::to_string(self).map_err(std::io::Error::other)?.as_bytes())
    }
}

/// Where the app keeps its files.
#[derive(Debug, Clone)]
pub struct Paths {
    pub data_dir: PathBuf,
}

impl Paths {
    pub fn new(data_dir: impl Into<PathBuf>) -> Paths {
        Paths { data_dir: data_dir.into() }
    }
    pub fn config(&self) -> PathBuf {
        self.data_dir.join("config.json")
    }
    pub fn state(&self) -> PathBuf {
        self.data_dir.join("state.json")
    }
    pub fn history(&self) -> PathBuf {
        self.data_dir.join("history.jsonl")
    }
    /// Models the user added (downloaded from the menu, or dropped in by hand).
    pub fn models(&self) -> PathBuf {
        self.data_dir.join("models")
    }
    pub fn log(&self) -> PathBuf {
        self.data_dir.join("tinyflow.log")
    }
}

/// Write through a temporary file in the same directory, so a crash never leaves half a file behind.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tinyflow-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn defaults_when_missing() {
        let d = tmp("cfg-missing");
        let (c, err) = Config::load(&d.join("config.json"));
        assert_eq!(c, Config::default());
        assert!(err.is_none());
        assert!(c.is_auto());
    }

    #[test]
    fn partial_file_keeps_other_defaults() {
        let d = tmp("cfg-partial");
        let p = d.join("config.json");
        std::fs::write(&p, r#"{"hotkey":"fn","language":"hi","dictionary":["TinyASR",""],"replacements":{"my email":"me@example.com"},"beam":99}"#).unwrap();
        let (c, err) = Config::load(&p);
        assert!(err.is_none());
        assert_eq!(c.hotkey, Hotkey::Modifier(crate::hotkey::ModKey::Fn));
        assert!(!c.keep_mic_ready && !c.click_before_insert);
        assert_eq!(c.overlay_screen, OverlayScreen::Focus);
        assert_eq!(c.language, "hi");
        assert_eq!(c.dictionary, vec!["TinyASR".to_string()]);
        assert_eq!(c.beam, 8);
        assert!(c.restore_clipboard && c.trailing_space);
        assert_eq!(c.text_options().replacements, vec![("my email".to_string(), "me@example.com".to_string())]);
    }

    #[test]
    fn broken_file_reports_and_falls_back() {
        let d = tmp("cfg-broken");
        let p = d.join("config.json");
        std::fs::write(&p, "{ not json").unwrap();
        let (c, err) = Config::load(&p);
        assert_eq!(c, Config::default());
        assert!(err.unwrap().contains("config.json"));
    }

    #[test]
    fn round_trip() {
        let d = tmp("cfg-rt");
        let p = d.join("sub").join("config.json");
        let c = Config { hotkey: Hotkey::parse("ctrl+option+space").unwrap(), mode: Mode::Toggle, insert: Insert::Type, language: "zh-Hant".into(), ..Config::default() };
        c.save(&p).unwrap();
        assert_eq!(Config::load(&p), (c, None));
        let s = State { last_lang: "es".into(), onboarded: true };
        s.save(&d.join("state.json")).unwrap();
        assert_eq!(State::load(&d.join("state.json")), s);
        assert_eq!(State::load(&d.join("nope.json")), State::default());
    }

    #[test]
    fn overlay_screen_setting() {
        let d = tmp("cfg-overlay");
        let p = d.join("config.json");
        std::fs::write(&p, r#"{"overlay_screen":"pointer"}"#).unwrap();
        assert_eq!(Config::load(&p).0.overlay_screen, OverlayScreen::Pointer);
        std::fs::write(&p, r#"{"overlay_screen":"somewhere"}"#).unwrap();
        assert!(Config::load(&p).1.is_some(), "an unknown value is reported, not silently ignored");
    }

    #[test]
    fn a_shortcut_that_cannot_work_is_reported() {
        let d = tmp("cfg-hotkey");
        let p = d.join("config.json");
        std::fs::write(&p, r#"{"hotkey":"d"}"#).unwrap();
        let (c, err) = Config::load(&p);
        assert_eq!(c.hotkey, Hotkey::default());
        assert!(err.unwrap().contains("function key"));
        std::fs::write(&p, r#"{"hotkey":"f6"}"#).unwrap();
        assert_eq!(Config::load(&p).0.hotkey.short(), "F6");
    }
}
