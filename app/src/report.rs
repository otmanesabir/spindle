//! A short log and a report the owner can share. Neither holds names, songs or sign-in details.

use crate::engine::Paths;
use crate::kindle;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_LOG: u64 = 64 * 1024;

static LOG: OnceLock<Mutex<(PathBuf, File)>> = OnceLock::new();

/// Keeps the previous log if it is still short, so a crash can be looked at afterwards.
pub fn start(path: PathBuf) -> io::Result<()> {
    if fs::metadata(&path).is_ok_and(|log| log.len() > MAX_LOG) {
        fs::remove_file(&path)?;
    }
    let file = File::options().create(true).append(true).open(&path)?;
    let _ = LOG.set(Mutex::new((path, file)));
    Ok(())
}

pub fn note(text: &str) {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |now| now.as_secs());
    if let Some(log) = LOG.get()
        && let Ok(mut log) = log.lock()
    {
        let _ = writeln!(log.1, "{seconds} {text}");
    }
}

fn first_line(path: &str) -> String {
    let text = fs::read_to_string(path).unwrap_or_default();
    text.lines().next().unwrap_or("unknown").to_owned()
}

fn describe<T: std::fmt::Debug>(value: Option<T>) -> String {
    value.map_or("unknown".into(), |value| format!("{value:?}"))
}

pub fn save(folder: &Path, paths: &Paths) -> io::Result<()> {
    let mut text = String::new();
    let mut line = |name: &str, value: String| {
        let _ = writeln!(text, "{name}: {value}");
    };
    line("Spindle", env!("CARGO_PKG_VERSION").into());
    line("Spotify player", describe(paths.version()));
    line("Kindle", first_line("/etc/prettyversion.txt"));
    line("System", first_line("/proc/sys/kernel/osrelease"));
    line("Memory", first_line("/proc/meminfo"));
    line("Online", kindle::online().to_string());
    line("Headphones", describe(kindle::headphones()));
    line("Battery", describe(kindle::battery()));
    if let Some(log) = LOG.get()
        && let Ok(log) = log.lock()
    {
        text += "\n";
        text += &fs::read_to_string(&log.0).unwrap_or_default();
    }
    fs::write(folder.join("report.txt"), text)
}
