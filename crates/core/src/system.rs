//! Small pieces of the app that touch the system only through files and plain commands, so they run (and are
//! tested) anywhere: downloading a model pack, the login item, the log file.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::catalog;

/// Downloads `url` to `dest` with the system's curl (present on every Mac), following redirects.
pub fn download(url: &str, dest: &Path) -> Result<(), String> {
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let mut error = String::new();
    // not curl's own --retry: with it, the curl of some macOS versions exits with 0 when the download failed
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        let out = Command::new("curl")
            .args(["--fail", "--location", "--silent", "--show-error", "--connect-timeout", "20", "--output"])
            .arg(dest)
            .arg(url)
            .output()
            .map_err(|e| format!("could not run curl: {e}"))?;
        if out.status.success() {
            return Ok(());
        }
        let _ = std::fs::remove_file(dest);
        error = String::from_utf8_lossy(&out.stderr).trim().to_string();
    }
    Err(error)
}

/// Downloads one file of the model repository (`<stem>.<ext>.gz`) and unpacks it into `models_dir`.
pub fn fetch_model_file(stem: &str, ext: &str, models_dir: &Path) -> Result<PathBuf, String> {
    let dest = models_dir.join(format!("{stem}.{ext}"));
    let tmp = models_dir.join(format!(".{stem}.{ext}.gz.part"));
    download(&catalog::download_url(stem, ext), &tmp)?;
    let r = crate::store::install_gz(&tmp, &dest).map_err(|e| format!("{stem}.{ext}: {e}"));
    let _ = std::fs::remove_file(&tmp);
    r.map(|()| dest)
}

/// Downloads a recognizer pack into `models_dir` and returns its path.
pub fn fetch_pack(name: &str, models_dir: &Path) -> Result<PathBuf, String> {
    if catalog::pack(name).is_none() {
        return Err(format!("unknown model pack {name}"));
    }
    fetch_model_file(name, "tzf", models_dir)
}

pub const LOGIN_LABEL: &str = "app.tinyflow.login";

/// The launch agent that opens the app at login (`~/Library/LaunchAgents/<label>.plist`). It goes through `open`
/// so the app starts as it does from Finder, with its own privacy permissions.
pub fn login_plist(app_bundle: &Path) -> String {
    let path = xml_escape(&app_bundle.display().to_string());
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n\t<key>Label</key>\n\t<string>{LOGIN_LABEL}</string>\n\t<key>ProgramArguments</key>\n\t<array>\n\t\t<string>/usr/bin/open</string>\n\t\t<string>-g</string>\n\t\t<string>{path}</string>\n\t</array>\n\t<key>RunAtLoad</key>\n\t<true/>\n</dict>\n</plist>\n"
    )
}

pub fn login_plist_path(home: &Path) -> PathBuf {
    home.join("Library").join("LaunchAgents").join(format!("{LOGIN_LABEL}.plist"))
}

pub fn login_enabled(home: &Path) -> bool {
    login_plist_path(home).is_file()
}

pub fn set_login(home: &Path, app_bundle: &Path, on: bool) -> std::io::Result<()> {
    let p = login_plist_path(home);
    if on {
        crate::config::write_atomic(&p, login_plist(app_bundle).as_bytes())
    } else {
        match std::fs::remove_file(&p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Appends a line to the log file (and stderr), starting the file over once it passes 256 KiB.
pub fn log(path: &Path, msg: &str) {
    eprintln!("tinyflow: {msg}");
    if std::fs::metadata(path).is_ok_and(|m| m.len() > 256 * 1024) {
        let _ = std::fs::remove_file(path);
    }
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let _ = writeln!(f, "{secs} {msg}");
    }
}

/// Seconds since the Unix epoch.
pub fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_item_round_trip() {
        let home = std::env::temp_dir().join(format!("tinyflow-home-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        assert!(!login_enabled(&home));
        set_login(&home, Path::new("/Applications/Tiny & Flow.app"), true).unwrap();
        assert!(login_enabled(&home));
        let s = std::fs::read_to_string(login_plist_path(&home)).unwrap();
        assert!(s.contains("<string>/Applications/Tiny &amp; Flow.app</string>") && s.contains("<key>RunAtLoad</key>"));
        set_login(&home, Path::new("/x"), false).unwrap();
        set_login(&home, Path::new("/x"), false).unwrap();
        assert!(!login_enabled(&home));
    }

    #[test]
    fn download_reports_failure() {
        let d = std::env::temp_dir().join(format!("tinyflow-dl-{}", std::process::id()));
        let e = download("file:///nonexistent/tinyflow/file", &d.join("x")).unwrap_err();
        assert!(!e.is_empty());
        assert!(!d.join("x").exists());
        assert!(fetch_pack("no-such-pack", &d).unwrap_err().contains("unknown"));
    }

    #[test]
    fn log_appends() {
        let p = std::env::temp_dir().join(format!("tinyflow-log-{}.log", std::process::id()));
        let _ = std::fs::remove_file(&p);
        log(&p, "one");
        log(&p, "two");
        let s = std::fs::read_to_string(&p).unwrap();
        assert_eq!(s.lines().count(), 2);
        assert!(s.lines().last().unwrap().ends_with(" two"));
    }
}
