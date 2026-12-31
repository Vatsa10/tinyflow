//! The last dictations, newest last, one JSON object per line.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Seconds since the Unix epoch.
    pub ts: u64,
    pub lang: String,
    pub text: String,
    /// Length of the recording (s).
    pub secs: f32,
}

pub struct History {
    path: PathBuf,
    cap: usize,
}

impl History {
    pub fn new(path: impl Into<PathBuf>, cap: usize) -> History {
        History { path: path.into(), cap }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends an entry; when the file has grown to twice the cap it is rewritten with the newest `cap` entries.
    pub fn add(&self, e: &Entry) -> std::io::Result<()> {
        if self.cap == 0 {
            return Ok(());
        }
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&self.path)?;
        let line = serde_json::to_string(e).map_err(std::io::Error::other)?;
        writeln!(f, "{line}")?;
        drop(f);
        let all = self.read_all();
        if all.len() >= self.cap * 2 {
            let keep = &all[all.len() - self.cap..];
            let mut s = String::new();
            for e in keep {
                s.push_str(&serde_json::to_string(e).map_err(std::io::Error::other)?);
                s.push('\n');
            }
            crate::config::write_atomic(&self.path, s.as_bytes())?;
        }
        Ok(())
    }

    fn read_all(&self) -> Vec<Entry> {
        let Ok(s) = std::fs::read_to_string(&self.path) else { return Vec::new() };
        s.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
    }

    /// The newest `n` entries (at most the cap), newest first.
    pub fn recent(&self, n: usize) -> Vec<Entry> {
        let mut all = self.read_all();
        all.reverse();
        all.truncate(n.min(self.cap));
        all
    }

    pub fn clear(&self) -> std::io::Result<()> {
        match std::fs::remove_file(&self.path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_newest() {
        let p = std::env::temp_dir().join(format!("tinyflow-hist-{}.jsonl", std::process::id()));
        let _ = std::fs::remove_file(&p);
        let h = History::new(&p, 3);
        assert!(h.recent(10).is_empty());
        for i in 0..8u64 {
            h.add(&Entry { ts: i, lang: "en".into(), text: format!("line {i}\nwith \"quotes\""), secs: 1.5 }).unwrap();
        }
        let r = h.recent(10);
        assert_eq!(r.iter().map(|e| e.ts).collect::<Vec<_>>(), vec![7, 6, 5]);
        assert_eq!(r[0].text, "line 7\nwith \"quotes\"");
        // the file itself stays bounded (rewritten at 2x the cap)
        assert!(std::fs::read_to_string(&p).unwrap().lines().count() < 6);
        assert_eq!(h.recent(1).len(), 1);
        h.clear().unwrap();
        h.clear().unwrap();
        assert!(h.recent(10).is_empty());
        // a cap of 0 stores nothing
        let h0 = History::new(&p, 0);
        h0.add(&Entry { ts: 1, lang: "en".into(), text: "x".into(), secs: 0.0 }).unwrap();
        assert!(!p.exists());
    }
}
