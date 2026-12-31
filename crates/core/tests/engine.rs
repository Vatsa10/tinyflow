//! End-to-end tests of the engine on real recordings. They need the model files, which are not part of the
//! source tree: run `scripts/fetch-models.sh` first (or point TINYFLOW_MODELS at a model directory). Without
//! models the tests pass after saying that they were skipped.

use std::path::PathBuf;
use std::sync::mpsc;

use tinyflow_core::{wav, Config, DictationOptions, Engine, EngineConfig, Update};

fn models() -> Option<PathBuf> {
    let dir = std::env::var_os("TINYFLOW_MODELS").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../models"));
    let ok = dir.join("silero_vad.onnx").is_file() && dir.join("en-es-it-pt.tzf").is_file();
    if !ok {
        eprintln!("skipped: no models in {} (run scripts/fetch-models.sh)", dir.display());
    }
    ok.then_some(dir)
}

fn engine(dir: PathBuf) -> Engine {
    Engine::new(EngineConfig { model_dirs: vec![dir], threads: 2, max_loaded: 1 }).expect("engine")
}

fn audio(name: &str) -> Vec<f32> {
    wav::read_16k(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(name)).expect("test audio")
}

fn options(language: &str) -> DictationOptions {
    let mut o = Config { language: language.into(), ..Config::default() }.dictation_options("en");
    o.text.trailing_space = false;
    o
}

/// Lower-case words without punctuation, for comparing with a reference.
fn words(s: &str) -> Vec<String> {
    s.split_whitespace().map(|w| w.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>()).filter(|w| !w.is_empty()).collect()
}

#[test]
fn english_dictation_with_live_text() {
    let Some(dir) = models() else { return };
    let e = engine(dir);
    let pcm = audio("en_experience_proves_this.wav");
    let (tx, rx) = mpsc::channel();
    let d = e.start(DictationOptions { live: true, ..options("en") }, Box::new(move |u| tx.send(u).unwrap()));
    for c in pcm.chunks(640) {
        d.push(c);
    }
    d.finish_and_wait();
    let updates: Vec<Update> = rx.iter().collect();
    assert!(matches!(&updates[0], Update::Listening { lang } if lang == "en"));
    assert!(updates.iter().any(|u| matches!(u, Update::Partial { text } if !text.is_empty())), "words appear while speaking");
    let Some(Update::Final(t)) = updates.last() else { panic!("no final text: {updates:?}") };
    assert_eq!(t.text, "Experience proves this.");
    assert_eq!(t.lang, "en");
    assert!((t.audio_secs - 1.975).abs() < 0.05, "{}", t.audio_secs);
    assert!(!t.hit_limit);
    assert_eq!(updates.iter().filter(|u| matches!(u, Update::Final(_))).count(), 1);
}

#[test]
fn auto_detect_switches_language() {
    let Some(dir) = models() else { return };
    let e = engine(dir);
    assert!(e.has_lid());
    assert_eq!(e.auto_candidates(&[]), vec!["en", "es", "it", "pt"]);
    // starts in English (the "last" language), hears Portuguese
    let t = e.transcribe(&audio("pt_uma_raposa_velha.wav"), options("auto")).unwrap();
    assert_eq!(t.lang, "pt");
    assert!(t.lang_p.unwrap() > 0.5);
    assert_eq!(words(&t.text), words("Uma raposa velha não consegue aprender nenhum ofício"));
    // and English stays English
    let t = e.transcribe(&audio("en_why_should_one_halt.wav"), options("auto")).unwrap();
    assert_eq!(t.lang, "en");
    assert_eq!(t.text, "Why should one halt on the way?");
    // restricted to languages that do not include the spoken one, it still answers in one of them
    let mut o = options("auto");
    o.auto_languages = vec!["es".into(), "it".into()];
    let t = e.transcribe(&audio("en_why_should_one_halt.wav"), o).unwrap();
    assert!(t.lang == "es" || t.lang == "it", "{}", t.lang);
}

#[test]
fn silence_gives_no_text_and_cancel_gives_nothing() {
    let Some(dir) = models() else { return };
    let e = engine(dir);
    let t = e.transcribe(&vec![0.0; 16000 * 2], options("en")).unwrap();
    assert_eq!(t.text, "");
    let t = e.transcribe(&[], options("auto")).unwrap();
    assert_eq!(t.text, "");

    let (tx, rx) = mpsc::channel();
    let d = e.start(options("en"), Box::new(move |u| tx.send(u).unwrap()));
    d.push(&audio("en_experience_proves_this.wav"));
    d.cancel();
    assert!(rx.iter().all(|u| !matches!(u, Update::Final(_))), "a cancelled dictation never delivers text");
}

#[test]
fn length_limit_ends_the_dictation() {
    let Some(dir) = models() else { return };
    let e = engine(dir);
    let mut o = options("en");
    o.max_secs = 1;
    let t = e.transcribe(&audio("en_why_should_one_halt.wav"), o).unwrap();
    assert!(t.hit_limit);
    assert!(t.audio_secs < 1.2, "{}", t.audio_secs);
}

#[test]
fn clean_up_and_replacements_apply_to_recognized_text() {
    let Some(dir) = models() else { return };
    let e = engine(dir);
    let mut o = options("en");
    o.text.replacements = vec![("experience".into(), "Practice".into())];
    o.text.trailing_space = true;
    let t = e.transcribe(&audio("en_experience_proves_this.wav"), o).unwrap();
    assert_eq!(t.raw, "Experience proves this.");
    assert_eq!(t.text, "Practice proves this. ");
}

#[test]
fn unknown_language_is_an_error_and_models_load_once() {
    let Some(dir) = models() else { return };
    let e = engine(dir);
    let err = e.transcribe(&[0.0; 1600], options("ja")).unwrap_err();
    assert!(err.contains("Japanese"), "{err}");
    assert!(e.loaded_packs().is_empty());
    assert_eq!(e.preload(&options("es")).unwrap(), "es");
    assert_eq!(e.loaded_packs(), vec!["en-es-it-pt"]);
    e.transcribe(&[0.0; 1600], options("en")).unwrap();
    assert_eq!(e.loaded_packs(), vec!["en-es-it-pt"]);
    let names: Vec<String> = e.languages().into_iter().map(|l| l.name).collect();
    assert_eq!(names, vec!["English", "Spanish", "Italian", "Portuguese"]);
    e.unload();
    assert!(e.loaded_packs().is_empty());
}
