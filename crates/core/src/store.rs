//! The model files on disk: recognizer packs (`<pack>.tzf`, or still gzipped as `<pack>.tzf.gz`) and the shared
//! auxiliary models, looked up in a list of directories (the user's own first, then the ones shipped in the app).

use std::io::Read;
use std::path::{Path, PathBuf};

use crate::catalog;

#[derive(Debug, Clone, PartialEq)]
pub struct Installed {
    pub pack: String,
    pub path: PathBuf,
    pub gz: bool,
    /// The pack's languages: exact for packs of the catalog, guessed from the file name for others (corrected once
    /// the file has been loaded).
    pub langs: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Store {
    dirs: Vec<PathBuf>,
}

impl Store {
    pub fn new(dirs: Vec<PathBuf>) -> Store {
        Store { dirs }
    }

    pub fn dirs(&self) -> &[PathBuf] {
        &self.dirs
    }

    /// Every recognizer pack found, once each (an earlier directory wins; in one directory the unpacked file wins
    /// over the gzipped one), catalog packs first in catalog order, then others by name.
    pub fn installed(&self) -> Vec<Installed> {
        let mut out: Vec<Installed> = Vec::new();
        for dir in &self.dirs {
            let Ok(rd) = std::fs::read_dir(dir) else { continue };
            let mut found: Vec<(String, PathBuf, bool)> = Vec::new();
            for e in rd.flatten() {
                let path = e.path();
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
                let (stem, gz) = match (name.strip_suffix(".tzf"), name.strip_suffix(".tzf.gz")) {
                    (Some(s), _) => (s, false),
                    (_, Some(s)) => (s, true),
                    _ => continue,
                };
                if stem.is_empty() || stem.starts_with('.') {
                    continue;
                }
                found.push((stem.to_string(), path.clone(), gz));
            }
            found.sort_by(|a, b| a.0.cmp(&b.0).then(a.2.cmp(&b.2)));
            for (pack, path, gz) in found {
                if out.iter().any(|i| i.pack == pack) {
                    continue;
                }
                let langs = match catalog::pack(&pack) {
                    Some(p) => p.langs.iter().map(|s| s.to_string()).collect(),
                    None => pack.split('-').map(str::to_string).collect(),
                };
                out.push(Installed { pack, path, gz, langs });
            }
        }
        let rank = |p: &str| catalog::PACKS.iter().position(|c| c.name == p).unwrap_or(usize::MAX);
        out.sort_by(|a, b| rank(&a.pack).cmp(&rank(&b.pack)).then(a.pack.cmp(&b.pack)));
        out
    }

    /// Where an auxiliary file is (`silero_vad.onnx`, `tinylid.bin`, `tinypar.tpar`), plain or gzipped.
    pub fn aux_path(&self, name: &str) -> Option<PathBuf> {
        self.dirs.iter().flat_map(|d| [d.join(name), d.join(format!("{name}.gz"))]).find(|p| p.is_file())
    }

    pub fn aux(&self, name: &str) -> Result<Vec<u8>, String> {
        let p = self.aux_path(name).ok_or_else(|| format!("{name} not found in {}", self.describe()))?;
        read_maybe_gz(&p).map_err(|e| format!("{}: {e}", p.display()))
    }

    pub fn describe(&self) -> String {
        self.dirs.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join(", ")
    }
}

pub fn gunzip(bytes: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(bytes.len() + bytes.len() / 4);
    flate2::read::GzDecoder::new(bytes).read_to_end(&mut out)?;
    Ok(out)
}

/// A file's bytes, unpacked if it is gzip (by its magic number, whatever its name).
pub fn read_maybe_gz(path: &Path) -> std::io::Result<Vec<u8>> {
    let b = std::fs::read(path)?;
    if b.starts_with(&[0x1f, 0x8b]) { gunzip(&b) } else { Ok(b) }
}

/// Unpacks a downloaded `.gz` into `dest` (written through a temporary file, so a half-written model is never
/// picked up). The source is left in place.
pub fn install_gz(gz: &Path, dest: &Path) -> std::io::Result<()> {
    let bytes = read_maybe_gz(gz)?;
    if bytes.is_empty() {
        return Err(std::io::Error::other("empty file"));
    }
    crate::config::write_atomic(dest, &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn gz(data: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tinyflow-store-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn finds_packs_in_order_and_once() {
        let (user, bundle) = (dir("user"), dir("bundle"));
        std::fs::write(bundle.join("en-es-it-pt.tzf"), b"x").unwrap();
        std::fs::write(bundle.join("fr-de.tzf.gz"), gz(b"y")).unwrap();
        std::fs::write(bundle.join("silero_vad.onnx"), b"vad").unwrap();
        std::fs::write(user.join("fr-de.tzf"), b"mine").unwrap();
        std::fs::write(user.join("fr-de.tzf.gz"), gz(b"mine")).unwrap();
        std::fs::write(user.join("xx-yy.tzf"), b"custom").unwrap();
        std::fs::write(user.join("notes.txt"), b"-").unwrap();
        std::fs::write(user.join("tinylid.bin.gz"), gz(b"lid")).unwrap();
        let s = Store::new(vec![user.clone(), bundle.clone(), PathBuf::from("/nonexistent/dir")]);
        let got = s.installed();
        assert_eq!(got.iter().map(|i| i.pack.as_str()).collect::<Vec<_>>(), vec!["en-es-it-pt", "fr-de", "xx-yy"]);
        assert_eq!(got[1].path, user.join("fr-de.tzf"));
        assert!(!got[1].gz);
        assert_eq!(got[0].langs, vec!["en", "es", "it", "pt"]);
        assert_eq!(got[2].langs, vec!["xx", "yy"]);
        assert_eq!(s.aux("silero_vad.onnx").unwrap(), b"vad");
        assert_eq!(s.aux("tinylid.bin").unwrap(), b"lid");
        assert!(s.aux("tinypar.tpar").unwrap_err().contains("not found"));
    }

    #[test]
    fn installs_a_download() {
        let d = dir("install");
        std::fs::write(d.join("dl.gz"), gz(b"model bytes")).unwrap();
        install_gz(&d.join("dl.gz"), &d.join("models").join("ko.tzf")).unwrap();
        assert_eq!(std::fs::read(d.join("models").join("ko.tzf")).unwrap(), b"model bytes");
        std::fs::write(d.join("bad.gz"), [0x1f, 0x8b, 1, 2, 3]).unwrap();
        assert!(install_gz(&d.join("bad.gz"), &d.join("models").join("bad.tzf")).is_err());
        assert!(!d.join("models").join("bad.tzf").exists());
    }
}
