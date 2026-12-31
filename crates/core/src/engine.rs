//! The dictation engine: live recognition of microphone audio with tinyasr, the language picked by tinylid.
//!
//! One [`Dictation`] is one press of the hotkey. Audio goes in from any thread; a worker thread recognizes it and
//! reports through a callback: the words so far while speaking, then the finished text.
//!
//! Language auto-detect follows tinyasr's web demo. Recognition starts in the language used last, so words show up
//! at once. tinylid then listens after 1, 2, 5, 10 and 20 s of speech (pauses not counted); when it is sure of
//! another language, the recording so far is replayed into a session for that one (recognition runs far faster than
//! real time, so this is not noticeable).
//!
//! That live language is a first guess. Meanwhile every phrase is judged by itself ([`Follower`]), and at the end the
//! language is followed through the whole recording (`mixed`): when it changes on the way, each stretch is recognized
//! in its own.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use tinyasr::lid::Mode;
use tinyasr::{Event, Models, Options, Session, Transcription, Word};

use crate::catalog::{base, display_name, same_code};
use crate::mixed::{self, Phrase};
use crate::store::{read_maybe_gz, Installed, Store};
use crate::text::{assemble, postprocess, Ellipsis, TextOptions};

const SR: usize = tinyasr::SAMPLE_RATE as usize;

/// tinylid runs once this much speech was heard (s); its answer counts when it is this sure.
const LID_AT: [(f32, f32); 5] = [(1.0, 0.85), (2.0, 0.75), (5.0, 0.6), (10.0, 0.6), (20.0, 0.6)];
/// A language tinylid already confirmed moves only on an answer this sure.
const LID_RECONFIRM: f32 = 0.8;
/// The recording is kept for replays and for following the language at most this long (s); after that it stays.
const KEEP_SECS: usize = 600;
/// Phrases are judged in batches, once this much new audio is there (s).
const JUDGE_SECS: usize = 8;
/// At most this many recognizers are tried on a phrase; when there are more, those whose language it sounds like at
/// least this much.
const TRY_FROM: f32 = 0.15;
const TRY_MAX: usize = 4;

pub struct EngineConfig {
    /// Where model files are looked for, in order.
    pub model_dirs: Vec<PathBuf>,
    /// Recognizer threads (at least 1).
    pub threads: usize,
    /// Recognizer packs kept in memory at once (about 120 MiB each).
    pub max_loaded: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LangInfo {
    /// The model's code: what goes into the config.
    pub code: String,
    pub name: String,
    pub pack: String,
}

#[derive(Debug, Clone, Default)]
pub struct DictationOptions {
    /// `"auto"` or one model code.
    pub language: String,
    /// What auto-detect chooses among; empty: all installed languages.
    pub auto_languages: Vec<String>,
    /// Where auto-detect starts (the language of the last dictation).
    pub start_lang: String,
    /// Terms to bias recognition toward.
    pub phrases: Vec<String>,
    /// Report the words while speaking.
    pub live: bool,
    pub beam: usize,
    pub text: TextOptions,
    /// Stop by itself after this much audio (s); 0: no limit.
    pub max_secs: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Transcript {
    /// The text to insert (after clean-up).
    pub text: String,
    /// As recognized.
    pub raw: String,
    pub lang: String,
    /// tinylid's probability for `lang` when it chose it.
    pub lang_p: Option<f32>,
    pub audio_secs: f32,
    /// Time from the end of the audio to the finished text (ms).
    pub finish_ms: u32,
    /// The limit of [`DictationOptions::max_secs`] ended it.
    pub hit_limit: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    /// Recognition runs in this language (again whenever auto-detect switches).
    Listening { lang: String },
    /// Everything said so far, not final.
    Partial { text: String },
    Final(Transcript),
    Error(String),
}

pub type Sink = Box<dyn FnMut(Update) + Send + 'static>;

enum Msg {
    Audio(Vec<f32>),
    Finish,
    Cancel,
}

struct Shared {
    store: Store,
    threads: usize,
    max_loaded: usize,
    vad: Vec<u8>,
    lid: Option<tinyasr::lid::Model>,
    para: Option<Vec<u8>>,
    installed: Mutex<Vec<Installed>>,
    /// Loaded packs, most recently used first.
    cache: Mutex<Vec<(String, Arc<Models>)>>,
    /// Languages as the loaded files report them (for packs the catalog does not know).
    real_langs: Mutex<HashMap<String, Vec<String>>>,
}

#[derive(Clone)]
pub struct Engine {
    shared: Arc<Shared>,
}

impl Engine {
    pub fn new(cfg: EngineConfig) -> Result<Engine, String> {
        let store = Store::new(cfg.model_dirs);
        let vad = store.aux("silero_vad.onnx")?;
        let threads = cfg.threads.max(1);
        let lid = match store.aux("tinylid.bin") {
            Err(_) => None,
            Ok(b) => {
                let mut m = tinyasr::lid::Model::from_bytes(&b).map_err(|e| format!("tinylid.bin: {e}"))?;
                m.set_vad(&vad).map_err(|e| format!("silero_vad.onnx: {e}"))?;
                m.set_threads(threads);
                Some(m)
            }
        };
        let para = store.aux("tinypar.tpar").ok();
        let installed = store.installed();
        Ok(Engine {
            shared: Arc::new(Shared {
                store,
                threads,
                max_loaded: cfg.max_loaded.max(1),
                vad,
                lid,
                para,
                installed: Mutex::new(installed),
                cache: Mutex::new(Vec::new()),
                real_langs: Mutex::new(HashMap::new()),
            }),
        })
    }

    /// Look at the model directories again (after a download).
    pub fn rescan(&self) {
        *self.shared.installed.lock().unwrap() = self.shared.store.installed();
    }

    pub fn store(&self) -> &Store {
        &self.shared.store
    }

    pub fn installed(&self) -> Vec<Installed> {
        self.shared.installed()
    }

    /// Every language that can be recognized now, once each, in pack order.
    pub fn languages(&self) -> Vec<LangInfo> {
        let mut out: Vec<LangInfo> = Vec::new();
        for i in self.shared.installed() {
            for code in &i.langs {
                if !out.iter().any(|l| same_code(&l.code, code)) {
                    out.push(LangInfo { code: code.clone(), name: display_name(code), pack: i.pack.clone() });
                }
            }
        }
        out
    }

    pub fn has_lid(&self) -> bool {
        self.shared.lid.is_some()
    }

    /// The languages auto-detect would choose among for this setting.
    pub fn auto_candidates(&self, wanted: &[String]) -> Vec<String> {
        self.shared.auto_candidates(wanted)
    }

    /// Whether auto-detect can use only one of these two codes (spelling variants of one language).
    pub fn sound_the_same(&self, a: &str, b: &str) -> bool {
        self.shared.sound_the_same(a, b)
    }

    /// Loads the recognizer for a language (or for where auto-detect would start) ahead of the first dictation.
    /// Returns the model code that will be used.
    pub fn preload(&self, o: &DictationOptions) -> Result<String, String> {
        let (lang, hint, _) = self.shared.start_language(o)?;
        let (inst, code) = self.shared.resolve(&lang, &hint).ok_or_else(|| no_model(&lang))?;
        self.shared.load(&inst)?;
        Ok(code)
    }

    /// Drops the loaded recognizers (they load again on the next dictation).
    pub fn unload(&self) {
        self.shared.cache.lock().unwrap().clear();
    }

    pub fn loaded_packs(&self) -> Vec<String> {
        self.shared.cache.lock().unwrap().iter().map(|(p, _)| p.clone()).collect()
    }

    /// Starts a dictation. `sink` is called on the engine's worker thread.
    pub fn start(&self, opts: DictationOptions, sink: Sink) -> Dictation {
        let (tx, rx) = mpsc::channel();
        let shared = self.shared.clone();
        let join = std::thread::Builder::new()
            .name("tinyflow-dictation".into())
            .spawn(move || run(shared, opts, rx, sink))
            .expect("spawn dictation thread");
        Dictation { tx, join: Some(join), done: false }
    }

    /// A whole recording at once, through the same path as live audio (fed in 40 ms pieces).
    pub fn transcribe(&self, pcm: &[f32], opts: DictationOptions) -> Result<Transcript, String> {
        let (tx, rx) = mpsc::channel();
        let d = self.start(
            opts,
            Box::new(move |u| {
                let _ = tx.send(u);
            }),
        );
        for c in pcm.chunks(640) {
            d.push(c);
        }
        d.finish_and_wait();
        let mut last = Err("no result".to_string());
        for u in rx {
            match u {
                Update::Final(t) => last = Ok(t),
                Update::Error(e) => last = Err(e),
                _ => {}
            }
        }
        last
    }
}

fn no_model(lang: &str) -> String {
    format!("No model installed for {} ({lang})", display_name(lang))
}

fn is_auto(lang: &str) -> bool {
    lang.trim().is_empty() || lang.trim().eq_ignore_ascii_case("auto")
}

impl Shared {
    fn installed(&self) -> Vec<Installed> {
        let real = self.real_langs.lock().unwrap();
        let mut v = self.installed.lock().unwrap().clone();
        for i in &mut v {
            if let Some(l) = real.get(&i.pack) {
                i.langs = l.clone();
            }
        }
        v
    }

    /// The pack and model code for a language: an exact code, or a plain language whose variants a pack has (its
    /// first). Among several packs: one already in memory, else the one covering most of `hint` (the languages in
    /// use, so one pack serves them all), else the first.
    fn resolve(&self, lang: &str, hint: &[String]) -> Option<(Installed, String)> {
        let lang = lang.trim();
        let installed = self.installed();
        let find = |exact: bool| -> Vec<(Installed, String)> {
            installed
                .iter()
                .filter_map(|i| {
                    let code = i.langs.iter().find(|c| if exact { same_code(c, lang) } else { same_code(base(c), lang) })?;
                    Some((i.clone(), code.clone()))
                })
                .collect()
        };
        let mut found = find(true);
        if found.is_empty() {
            found = find(false);
        }
        let loaded: Vec<String> = self.cache.lock().unwrap().iter().map(|(p, _)| p.clone()).collect();
        let cover = |i: &Installed| hint.iter().filter(|h| i.langs.iter().any(|c| same_code(c, h) || same_code(base(c), base(h)))).count();
        found.into_iter().enumerate().min_by_key(|(k, (i, _))| (!loaded.contains(&i.pack), usize::MAX - cover(i), *k)).map(|(_, f)| f)
    }

    /// Two codes for one spoken language, written differently: listening cannot choose between them.
    fn sound_the_same(&self, a: &str, b: &str) -> bool {
        let known = |c: &str| self.lid.as_ref().is_some_and(|m| m.languages().iter().any(|l| same_code(l, c)));
        same_code(a, b) || (same_code(base(a), base(b)) && !(known(a) && known(b)))
    }

    fn auto_candidates(&self, wanted: &[String]) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        if wanted.is_empty() {
            // one spelling per language: tinylid cannot tell variants apart (they sound the same)
            for i in self.installed() {
                for c in &i.langs {
                    if !out.iter().any(|o| same_code(base(o), base(c))) {
                        out.push(c.clone());
                    }
                }
            }
        } else {
            for w in wanted {
                if let Some((_, code)) = self.resolve(w, wanted) {
                    match out.iter().position(|o| self.sound_the_same(o, &code)) {
                        // of several spellings of a language the plain one
                        Some(k) if base(&code) == code => out[k] = code,
                        Some(_) => {}
                        None => out.push(code),
                    }
                }
            }
        }
        out
    }

    /// The language a dictation starts in, the languages in use, and whether tinylid will be asked.
    fn start_language(&self, o: &DictationOptions) -> Result<(String, Vec<String>, bool), String> {
        if !is_auto(&o.language) {
            return Ok((o.language.trim().to_string(), vec![o.language.trim().to_string()], false));
        }
        let cands = self.auto_candidates(&o.auto_languages);
        let first = cands.first().ok_or("No speech model is installed")?.clone();
        let start = cands.iter().find(|c| same_code(c, &o.start_lang)).or_else(|| cands.iter().find(|c| same_code(base(c), base(&o.start_lang)))).cloned().unwrap_or(first);
        let detect = self.lid.is_some() && cands.len() > 1;
        Ok((start, cands, detect))
    }

    /// The loaded recognizer for a language and the model code to use with it.
    fn recognizer(&self, lang: &str, hint: &[String]) -> Result<(Arc<Models>, String), String> {
        let (inst, code) = self.resolve(lang, hint).ok_or_else(|| no_model(lang))?;
        Ok((self.load(&inst)?, code))
    }

    fn load(&self, inst: &Installed) -> Result<Arc<Models>, String> {
        let mut cache = self.cache.lock().unwrap();
        if let Some(k) = cache.iter().position(|(p, _)| *p == inst.pack) {
            let e = cache.remove(k);
            cache.insert(0, e.clone());
            return Ok(e.1);
        }
        // make room first: two packs in memory only while both are wanted
        while cache.len() >= self.max_loaded {
            cache.pop();
        }
        let err = |e: &str| format!("{}: {e}", inst.path.display());
        // An unpacked file is read tensor by tensor (the raw file is never in memory beside the packed model);
        // a gzipped one has to be unpacked into memory first.
        let plain_vad = self.store.aux_path("silero_vad.onnx").filter(|p| p.extension().is_none_or(|e| e != "gz"));
        let mut m = match (inst.gz, plain_vad) {
            (false, Some(vad)) => Models::load_file(&inst.path, vad).map_err(err)?,
            _ => {
                let bytes = read_maybe_gz(&inst.path).map_err(|e| err(&e.to_string()))?;
                Models::load(tinyasr::Files { asr: &bytes, vad: &self.vad }).map_err(err)?
            }
        };
        if let Some(p) = &self.para {
            m.set_para(Some(p)).map_err(|e| format!("tinypar.tpar: {e}"))?;
        }
        m.set_threads(self.threads);
        self.real_langs.lock().unwrap().insert(inst.pack.clone(), m.langs().iter().map(|s| s.to_string()).collect());
        let m = Arc::new(m);
        cache.insert(0, (inst.pack.clone(), m.clone()));
        Ok(m)
    }
}

/// A running dictation. Dropping it without [`Dictation::finish`] cancels it.
pub struct Dictation {
    tx: Sender<Msg>,
    join: Option<std::thread::JoinHandle<()>>,
    done: bool,
}

/// Feeds audio from another thread (the audio callback).
#[derive(Clone)]
pub struct AudioSender(Sender<Msg>);

impl AudioSender {
    /// 16 kHz mono samples in [-1, 1].
    pub fn push(&self, pcm: &[f32]) {
        let _ = self.0.send(Msg::Audio(pcm.to_vec()));
    }
}

impl Dictation {
    pub fn push(&self, pcm: &[f32]) {
        let _ = self.tx.send(Msg::Audio(pcm.to_vec()));
    }

    pub fn sender(&self) -> AudioSender {
        AudioSender(self.tx.clone())
    }

    /// End of audio: the sink gets `Final` (or `Error`) when the text is ready.
    pub fn finish(mut self) {
        self.done = true;
        let _ = self.tx.send(Msg::Finish);
    }

    /// `finish`, returning once the sink has been called.
    pub fn finish_and_wait(mut self) {
        self.done = true;
        let _ = self.tx.send(Msg::Finish);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }

    /// Throw the recording away; the sink is not called again.
    pub fn cancel(mut self) {
        self.done = true;
        let _ = self.tx.send(Msg::Cancel);
    }
}

impl Drop for Dictation {
    fn drop(&mut self) {
        if !self.done {
            let _ = self.tx.send(Msg::Cancel);
        }
    }
}

/// The words of one session as they stand.
#[derive(Default)]
struct Live {
    committed: Vec<Word>,
    open: Vec<Word>,
    tail: Vec<Word>,
    shown: String,
}

impl Live {
    fn apply(&mut self, events: Vec<Event>) {
        for e in events {
            match e {
                Event::Commit(w) => {
                    self.committed.extend(w);
                    self.open.clear();
                    self.tail.clear();
                }
                Event::Replace(w) => {
                    self.committed = w;
                    self.open.clear();
                    self.tail.clear();
                }
                Event::Partial { open, tail } => {
                    self.open = open;
                    self.tail = tail;
                }
                Event::Eou { .. } => {}
            }
        }
    }

    fn text(&self) -> String {
        let all: Vec<Word> = self.committed.iter().chain(&self.open).chain(&self.tail).cloned().collect();
        assemble(&all)
    }
}

/// tinylid's answer on the first `secs` of speech in `audio`.
enum Verdict {
    /// Not that much speech yet: this many samples of it.
    NotEnough(usize),
    /// The language and its probability.
    Lang(String, f32),
    Unknown,
}

fn lid_verdict(lid: &tinyasr::lid::Model, audio: &[f32], secs: f32, cands: &[String]) -> Verdict {
    let speech = lid.speech(audio).unwrap_or_else(|| audio.to_vec());
    let need = (secs * SR as f32) as usize;
    if speech.len() < need {
        return Verdict::NotEnough(speech.len());
    }
    let refs: Vec<&str> = cands.iter().map(String::as_str).collect();
    match lid.detect(&speech[..need], &refs) {
        Some((lang, p)) => Verdict::Lang(lang, p),
        None => Verdict::Unknown,
    }
}

/// Judges the phrases of a recording as it grows, and in the end follows the language through them.
struct Follower<'a> {
    sh: &'a Shared,
    lid: &'a tinyasr::lid::Model,
    cands: &'a [String],
    phrases: Vec<Phrase>,
    /// The recording is judged up to here (samples).
    done: usize,
    /// Languages (places in `cands`) phrases have been in so far.
    seen: Vec<usize>,
}

impl Follower<'_> {
    /// Judges the new phrases of `audio`; all but the last one, which may still go on, unless it is `over`.
    fn listen(&mut self, audio: &[f32], over: bool) -> Result<(), String> {
        let new = &audio[self.done..];
        if !over && new.len() < JUDGE_SECS * SR {
            return Ok(());
        }
        let speech = self.lid.speech_ranges(new).unwrap_or_else(|| vec![(0, new.len())]);
        let mut cuts = mixed::cut(&speech, new);
        if !over {
            cuts.pop();
        }
        let from = self.done;
        for (a, b) in cuts {
            let phrase = self.judge(&new[a..b], from + a, from + b)?;
            self.phrases.push(phrase);
            self.done = from + b;
        }
        Ok(())
    }

    fn judge(&mut self, x: &[f32], start: usize, end: usize) -> Result<Phrase, String> {
        let refs: Vec<&str> = self.cands.iter().map(String::as_str).collect();
        let probs = self.lid.restrict(&self.lid.predict_parallel(x, Mode::Fast), &refs);
        // tinylid knows plain languages, the recognizers also variants
        let p_of = |c: &String| self.lid.languages().iter().position(|l| same_code(l, c)).or_else(|| self.lid.languages().iter().position(|l| same_code(base(l), base(c)))).map_or(0.0, |k| probs[k]);
        let heard: Vec<f32> = self.cands.iter().map(p_of).collect();
        let mut order: Vec<usize> = (0..heard.len()).collect();
        order.sort_by(|&a, &b| heard[b].total_cmp(&heard[a]));
        if !self.seen.contains(&order[0]) {
            self.seen.push(order[0]);
        }
        order.retain(|k| self.cands.len() <= TRY_MAX || heard[*k] >= TRY_FROM || self.seen.contains(k));
        let (mut sure, mut text) = (vec![None; heard.len()], vec![String::new(); heard.len()]);
        for &k in order.iter().take(TRY_MAX) {
            let (models, code) = self.sh.recognizer(&self.cands[k], self.cands)?;
            (text[k], sure[k]) = models.try_lang(x, &code)?;
        }
        Ok(Phrase { start, end, heard: heard.iter().map(|p| p.max(1e-6).ln()).collect(), sure, text })
    }

    /// The stretches of the recording and their languages, from the language it started in.
    fn stretches(&self, current: &str) -> Vec<(usize, usize, &str)> {
        let start = self.cands.iter().position(|c| same_code(c, current)).unwrap_or(0);
        let path = mixed::follow(&self.phrases, start);
        mixed::stretches(&self.phrases, &path).into_iter().map(|(a, b, k)| (a, b, self.cands[k].as_str())).collect()
    }
}

/// Recognizes each stretch in its own language. Returns the text to insert, the raw text, and the language of most.
fn recognize_stretches(sh: &Shared, o: &DictationOptions, cands: &[String], audio: &[f32], stretches: &[(usize, usize, &str)]) -> Result<(String, String, String), String> {
    let phrases: Vec<&str> = o.phrases.iter().map(String::as_str).collect();
    let between = TextOptions { trailing_space: false, ellipsis: Ellipsis::Strip, ..o.text.clone() };
    let (mut text, mut raw) = (Vec::new(), Vec::new());
    let mut spoken: Vec<(String, usize)> = Vec::new();
    for (k, &(a, b, lang)) in stretches.iter().enumerate() {
        let (models, code) = sh.recognizer(lang, cands)?;
        let mut file = Transcription::new(&models, &code, o.beam.max(1))?;
        if !phrases.is_empty() {
            file.set_context_phrases(&phrases, 0.0);
        }
        file.push(&audio[a..b]);
        file.finish();
        let words: Vec<Word> = file.flatten().collect();
        let part = assemble(&words);
        let last = k + 1 == stretches.len();
        let clean = postprocess(&part, &code, if last { &o.text } else { &between });
        if !clean.is_empty() {
            text.push(clean);
            raw.push(part);
        }
        match spoken.iter_mut().find(|(l, _)| *l == code) {
            Some((_, n)) => *n += b - a,
            None => spoken.push((code, b - a)),
        }
    }
    let lang = spoken.into_iter().max_by_key(|(_, n)| *n).map(|(l, _)| l).unwrap_or_default();
    Ok((text.join(" "), raw.join(" "), lang))
}

fn run(sh: Arc<Shared>, o: DictationOptions, rx: Receiver<Msg>, mut sink: Sink) {
    if let Err(e) = run_inner(&sh, &o, &rx, &mut sink) {
        sink(Update::Error(e));
    }
}

fn run_inner(sh: &Shared, o: &DictationOptions, rx: &Receiver<Msg>, sink: &mut Sink) -> Result<(), String> {
    let (mut lang, cands, detect) = sh.start_language(o)?;
    let max = if o.max_secs == 0 { usize::MAX } else { o.max_secs as usize * SR };

    let mut audio: Vec<f32> = Vec::new(); // the recording so far, while a replay may still be needed
    let mut keep = detect;
    let mut total = 0usize; // samples received
    let mut step = 0; // next entry of LID_AT
    let mut next_check = 0usize; // samples of audio before tinylid is worth asking again
    let mut confirmed = false;
    let mut lang_p: Option<f32> = None;
    let mut ending: Option<(Instant, bool)> = None; // set once the audio is over: (when, by the limit)
    let mut follower = sh.lid.as_ref().filter(|_| detect).map(|lid| Follower { sh, lid, cands: &cands, phrases: Vec::new(), done: 0, seen: Vec::new() });

    loop {
        let (models, code) = sh.recognizer(&lang, &cands)?;
        let phrases: Vec<&str> = o.phrases.iter().map(String::as_str).collect();
        let mut sess = Session::new(&models, &code, Options { beam: o.beam.max(1), ..Options::default() })?;
        if !phrases.is_empty() {
            sess.set_context_phrases(&phrases, 0.0);
        }
        sink(Update::Listening { lang: sess.lang().to_string() });
        let mut live = Live::default();
        if !audio.is_empty() {
            live.apply(sess.push(&audio)); // a replay after a language switch
        }

        let switch_to = loop {
            if let Some((since, hit_limit)) = ending {
                if let Some(f) = follower.as_mut().filter(|_| keep) {
                    f.listen(&audio, true)?;
                    let stretches = f.stretches(sess.lang());
                    // one language all along, the one recognized live: that text is ready
                    if stretches.len() > 1 || stretches.iter().any(|s| !same_code(s.2, sess.lang())) {
                        // a single stretch in another language is the whole recording
                        let whole = [(0, audio.len(), stretches[0].2)];
                        let (text, raw, lang) = recognize_stretches(sh, o, &cands, &audio, if stretches.len() == 1 { &whole } else { &stretches })?;
                        let lang_p = lang_p.filter(|_| same_code(&lang, sess.lang()));
                        sink(Update::Listening { lang: lang.clone() });
                        sink(Update::Final(Transcript { text, raw, lang, lang_p, audio_secs: total as f32 / SR as f32, finish_ms: since.elapsed().as_millis() as u32, hit_limit }));
                        return Ok(());
                    }
                }
                live.apply(sess.finish());
                let raw = assemble(&live.committed);
                let text = postprocess(&raw, sess.lang(), &o.text);
                sink(Update::Final(Transcript {
                    text,
                    raw,
                    lang: sess.lang().to_string(),
                    lang_p,
                    audio_secs: total as f32 / SR as f32,
                    finish_ms: since.elapsed().as_millis() as u32,
                    hit_limit,
                }));
                return Ok(());
            }
            if o.live {
                let t = live.text();
                if t != live.shown {
                    live.shown.clone_from(&t);
                    sink(Update::Partial { text: t });
                }
            }
            match rx.recv() {
                Err(_) | Ok(Msg::Cancel) => return Ok(()),
                Ok(Msg::Audio(buf)) => {
                    total += buf.len();
                    if keep {
                        audio.extend_from_slice(&buf);
                    }
                    live.apply(sess.push(&buf));
                    if total >= max {
                        ending = Some((Instant::now(), true));
                        continue;
                    }
                    if !keep {
                        continue;
                    }
                    if audio.len() > KEEP_SECS * SR {
                        (keep, audio) = (false, Vec::new());
                        continue;
                    }
                    if let Some(f) = &mut follower {
                        f.listen(&audio, false)?;
                    }
                    if step >= LID_AT.len() || audio.len() < next_check {
                        continue;
                    }
                    let (secs, min_p) = LID_AT[step];
                    let lid = sh.lid.as_ref().expect("detect implies tinylid");
                    match lid_verdict(lid, &audio, secs, &cands) {
                        Verdict::NotEnough(have) => next_check = audio.len() + ((secs * SR as f32) as usize - have),
                        Verdict::Unknown => step += 1,
                        Verdict::Lang(l, p) => {
                            step += 1;
                            if p < min_p {
                                continue; // not sure: the next check hears more
                            }
                            if same_code(&l, sess.lang()) {
                                (confirmed, lang_p) = (true, Some(p));
                            } else if !confirmed || p >= LID_RECONFIRM {
                                (confirmed, lang_p) = (true, Some(p));
                                break l;
                            }
                        }
                    }
                }
                Ok(Msg::Finish) => ending = Some((Instant::now(), false)),
            }
        };
        lang = switch_to;
    }
}
