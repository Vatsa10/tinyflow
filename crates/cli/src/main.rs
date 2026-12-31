//! Command-line front end of the TinyFlow engine: transcribe WAV files exactly as the app transcribes the
//! microphone, check the installed models, and render the overlay animations. Runs on macOS and Linux.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use tinyflow_core::{anim, catalog, system, text, wav, Config, DictationOptions, Engine, EngineConfig, Update};

const USAGE: &str = "\
tinyflow-cli: the TinyFlow dictation engine on the command line

USAGE
  tinyflow-cli transcribe [options] <file.wav>...   recognize recordings through the live pipeline
  tinyflow-cli packs [--verify]                     installed model packs and their languages
  tinyflow-cli fetch <pack>... | --list             download model packs (as the app's menu does)
  tinyflow-cli text [options] <text>                run only the text clean-up
  tinyflow-cli render <level|busy|glyph> <pos 0..1> <scale> <out.rgba>
                                                    one animation frame as raw RGBA (prints its size)
OPTIONS
  --models DIR        model directory (default: $TINYFLOW_MODELS, else ./models); repeatable
  --lang CODE         language: auto (default) or a model code such as en, hi, zh-Hant
  --among A,B,..      languages auto-detect chooses among (default: all installed)
  --start-lang CODE   language auto-detect starts in
  --dict A,B,..       terms to bias recognition toward
  --replace A=B       replace phrase A with B (repeatable)
  --config FILE       read settings from a TinyFlow config.json (flags after it override)
  --beam N            beam width of the full-context pass (default 4)
  --threads N         recognizer threads (default: up to 4)
  --realtime          feed audio at its real speed (shows what the overlay would show, when)
  --partials          print the live text as it changes
  --cut SECS          stop the audio after SECS (a key released mid-sentence)
  --raw               print the text as recognized, before clean-up
  --voice-commands / --keep-fillers / --no-trailing-space
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match run(&args) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    };
    std::process::exit(code);
}

struct Opts {
    models: Vec<PathBuf>,
    cfg: Config,
    start_lang: String,
    threads: usize,
    realtime: bool,
    partials: bool,
    raw: bool,
    verify: bool,
    cut: Option<f32>,
    rest: Vec<String>,
}

fn parse(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts {
        models: Vec::new(),
        cfg: Config { history_size: 0, max_seconds: 3600, ..Config::default() },
        start_lang: String::new(),
        threads: 0,
        realtime: false,
        partials: false,
        raw: false,
        verify: false,
        cut: None,
        rest: Vec::new(),
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = |name: &str| it.next().cloned().ok_or(format!("{name} needs a value"));
        let list = |s: String| s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect::<Vec<_>>();
        match a.as_str() {
            "--models" => o.models.push(PathBuf::from(val("--models")?)),
            "--lang" => o.cfg.language = val("--lang")?,
            "--among" => o.cfg.auto_languages = list(val("--among")?),
            "--start-lang" => o.start_lang = val("--start-lang")?,
            "--dict" => o.cfg.dictionary = list(val("--dict")?),
            "--replace" => {
                let v = val("--replace")?;
                let (from, to) = v.split_once('=').ok_or("--replace needs A=B")?;
                o.cfg.replacements.insert(from.to_string(), to.to_string());
            }
            "--config" => {
                let p = val("--config")?;
                let (c, err) = Config::load(Path::new(&p));
                if let Some(e) = err {
                    return Err(e);
                }
                o.cfg = c;
            }
            "--beam" => o.cfg.beam = val("--beam")?.parse().map_err(|_| "--beam needs a number")?,
            "--threads" => o.threads = val("--threads")?.parse().map_err(|_| "--threads needs a number")?,
            "--cut" => o.cut = Some(val("--cut")?.parse().map_err(|_| "--cut needs seconds")?),
            "--realtime" => o.realtime = true,
            "--partials" => o.partials = true,
            "--raw" => o.raw = true,
            "--verify" => o.verify = true,
            "--list" => {}
            "--voice-commands" => o.cfg.voice_commands = true,
            "--keep-fillers" => o.cfg.remove_fillers = false,
            "--no-trailing-space" => o.cfg.trailing_space = false,
            s if s.starts_with("--") => return Err(format!("unknown option {s}")),
            _ => o.rest.push(a.clone()),
        }
    }
    if o.models.is_empty() {
        o.models.push(std::env::var_os("TINYFLOW_MODELS").map_or_else(|| PathBuf::from("models"), PathBuf::from));
    }
    Ok(o)
}

fn engine(o: &Opts) -> Result<Engine, String> {
    let threads = if o.threads > 0 { o.threads } else { std::thread::available_parallelism().map_or(1, |n| n.get()).min(4) };
    Engine::new(EngineConfig { model_dirs: o.models.clone(), threads, max_loaded: 3 })
}

fn run(args: &[String]) -> Result<(), String> {
    let Some(cmd) = args.first() else {
        print!("{USAGE}");
        return Ok(());
    };
    let o = parse(&args[1..])?;
    match cmd.as_str() {
        "transcribe" => transcribe(&o),
        "packs" => packs(&o),
        "fetch" => fetch(&o, args.iter().any(|a| a == "--list")),
        "text" => {
            let raw = o.rest.join(" ");
            let lang = if o.cfg.is_auto() { "en" } else { &o.cfg.language };
            println!("{:?}", text::postprocess(&raw, lang, &o.cfg.text_options()));
            Ok(())
        }
        "render" => render(&o),
        "-h" | "--help" | "help" => {
            print!("{USAGE}");
            Ok(())
        }
        other => Err(format!("unknown command {other}\n\n{USAGE}")),
    }
}

/// Downloads packs (and the shared models, if missing) into the first model directory.
fn fetch(o: &Opts, list: bool) -> Result<(), String> {
    if list || o.rest.is_empty() {
        for p in catalog::PACKS {
            let names: Vec<String> = p.langs.iter().map(|c| catalog::display_name(c)).collect();
            println!("{:<20} {:>3} MB  {}", p.name, p.mib, names.join(", "));
        }
        return Ok(());
    }
    let dir = &o.models[0];
    for f in catalog::AUX_FILES {
        if !dir.join(f).is_file() {
            let (stem, ext) = f.rsplit_once('.').ok_or("bad file name")?;
            println!("{}", system::fetch_model_file(stem, ext, dir)?.display());
        }
    }
    for pack in &o.rest {
        println!("{}", system::fetch_pack(pack, dir)?.display());
    }
    Ok(())
}

fn packs(o: &Opts) -> Result<(), String> {
    let e = engine(o)?;
    let installed = e.installed();
    if installed.is_empty() {
        return Err(format!("no .tzf model in {}", e.store().describe()));
    }
    println!("language detection: {}", if e.has_lid() { "tinylid" } else { "not installed (tinylid.bin)" });
    let mut bad = 0;
    for i in &installed {
        let names: Vec<String> = i.langs.iter().map(|c| format!("{c} ({})", catalog::display_name(c))).collect();
        println!("{:<20} {}", i.pack, names.join(", "));
        if o.verify {
            let t = Instant::now();
            let code = i.langs[0].clone();
            let d = DictationOptions { language: code, beam: 1, ..Default::default() };
            match e.preload(&d) {
                Err(err) => {
                    bad += 1;
                    println!("    FAILED to load: {err}");
                }
                Ok(_) => {
                    let real = e.installed().into_iter().find(|x| x.pack == i.pack).map(|x| x.langs).unwrap_or_default();
                    let known = catalog::pack(&i.pack).map(|p| p.langs.iter().map(|s| s.to_string()).collect::<Vec<_>>());
                    let ok = known.as_ref().is_none_or(|k| *k == real);
                    if !ok {
                        bad += 1;
                    }
                    println!("    loaded in {:.0} ms; languages in the file {}", t.elapsed().as_secs_f64() * 1e3, if ok { "match".to_string() } else { format!("DIFFER: {real:?}") });
                }
            }
        }
    }
    if bad > 0 { Err(format!("{bad} pack(s) failed verification")) } else { Ok(()) }
}

fn transcribe(o: &Opts) -> Result<(), String> {
    if o.rest.is_empty() {
        return Err("no file given".into());
    }
    let e = engine(o)?;
    for file in &o.rest {
        let mut pcm = wav::read_16k(Path::new(file))?;
        if let Some(c) = o.cut {
            pcm.truncate((c * 16000.0) as usize);
        }
        let secs = pcm.len() as f64 / 16000.0;
        let (tx, rx) = mpsc::channel();
        let t0 = Instant::now();
        let d = e.start(
            DictationOptions { live: true, ..o.cfg.dictation_options(&o.start_lang) },
            Box::new(move |u| {
                let _ = tx.send((t0.elapsed(), u));
            }),
        );
        for (k, chunk) in pcm.chunks(640).enumerate() {
            if o.realtime {
                let due = Duration::from_secs_f64((k + 1) as f64 * 0.04);
                if let Some(wait) = due.checked_sub(t0.elapsed()) {
                    std::thread::sleep(wait);
                }
            }
            d.push(chunk);
        }
        let fed = t0.elapsed();
        d.finish_and_wait();
        let total = t0.elapsed();
        let mut first_text = None;
        for (at, u) in rx {
            match u {
                Update::Listening { lang } => eprintln!("[{:7.2}s] language: {lang} ({})", at.as_secs_f64(), catalog::display_name(&lang)),
                Update::Partial { text } => {
                    if first_text.is_none() && !text.is_empty() {
                        first_text = Some(at);
                    }
                    if o.partials {
                        eprintln!("[{:7.2}s] {text}", at.as_secs_f64());
                    }
                }
                Update::Error(err) => return Err(format!("{file}: {err}")),
                Update::Final(t) => {
                    let p = t.lang_p.map_or(String::new(), |p| format!(", tinylid {:.0}%", p * 100.0));
                    eprintln!(
                        "{file}: {secs:.1} s of audio, {} ({}{p}); text ready {} ms after the audio ended{}; whole run {:.2} s ({:.0}x real time)",
                        catalog::display_name(&t.lang),
                        t.lang,
                        t.finish_ms,
                        first_text.map_or(String::new(), |f| format!(", first words after {:.2} s", f.as_secs_f64())),
                        total.as_secs_f64(),
                        secs / (total.as_secs_f64() - if o.realtime { fed.as_secs_f64() } else { 0.0 }).max(1e-3),
                    );
                    println!("{}", if o.raw { &t.raw } else { &t.text });
                }
            }
        }
    }
    Ok(())
}

fn render(o: &Opts) -> Result<(), String> {
    let [which, pos, scale, out] = o.rest.as_slice() else { return Err("render <level|busy|glyph> <pos> <scale> <out.rgba>".into()) };
    let json = match which.as_str() {
        "level" => anim::LEVEL_JSON,
        "busy" => anim::BUSY_JSON,
        "glyph" => anim::GLYPH_JSON,
        _ => return Err("unknown animation".into()),
    };
    let mut a = anim::Anim::new(json)?;
    let scale: f32 = scale.parse().map_err(|_| "scale")?;
    let pos: f32 = pos.parse().map_err(|_| "pos")?;
    let (w, h) = a.size();
    let (w, h) = ((w as f32 * scale) as u32, (h as f32 * scale) as u32);
    let frame = a.frame_at(pos);
    let t = Instant::now();
    let px = a.render(frame, w, h)?.to_vec();
    let us = t.elapsed().as_micros();
    std::fs::write(out, &px).map_err(|e| e.to_string())?;
    println!("{w} {h} frame {frame:.1} of {} rendered in {us} us", a.frame_count());
    Ok(())
}
