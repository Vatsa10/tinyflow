//! TinyFlow's platform-independent core: everything between microphone samples and the text to insert.
//!
//! - [`engine`]: live recognition (tinyasr) with spoken-language auto-detect (tinylid)
//! - [`text`]: clean-up of the recognized text
//! - [`store`], [`catalog`]: model files on disk and the downloadable packs
//! - [`config`], [`history`]: settings and the recent dictations
//! - [`hotkey`], [`trigger`], [`recording`]: the shortcut, what pressing it does, and when a recording ends
//! - [`anim`]: the overlay's Lottie animations (tlottie)
//! - [`wav`]: WAV files, for the command-line tool and tests

pub mod anim;
pub mod catalog;
pub mod config;
pub mod engine;
pub mod history;
pub mod hotkey;
pub mod mixed;
pub mod numbers;
pub mod recording;
pub mod store;
pub mod system;
pub mod text;
pub mod trigger;
pub mod wav;

pub use config::{Config, Hotkey, Insert, Mode, Paths, State};
pub use engine::{AudioSender, Dictation, DictationOptions, Engine, EngineConfig, LangInfo, Transcript, Update};

impl Config {
    /// What the engine needs for one dictation with these settings.
    pub fn dictation_options(&self, start_lang: &str) -> DictationOptions {
        DictationOptions {
            language: self.language.clone(),
            auto_languages: self.auto_languages.clone(),
            start_lang: start_lang.to_string(),
            phrases: self.dictionary.clone(),
            live: false,
            beam: self.beam,
            text: self.text_options(),
            max_secs: self.max_seconds,
        }
    }
}
