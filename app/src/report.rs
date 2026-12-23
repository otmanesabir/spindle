//! A short log and a report the owner can share. Neither holds names, songs or sign-in details.

use crate::engine::Paths;
use crate::{kindle, port};
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_LOG: u64 = 64 * 1024;

static LOG: OnceLock<Mutex<(PathBuf, File)>> = OnceLock::new();

/// Opens the log. A long one is kept as the previous one, so there are never more than two.
fn open(path: &Path) -> io::Result<File> {
    if fs::metadata(path).is_ok_and(|log| log.len() > MAX_LOG) {
        fs::rename(path, path.with_extension("old"))?;
    }
    File::options().create(true).append(true).open(path)
}

pub fn start(path: PathBuf) -> io::Result<()> {
    let file = open(&path)?;
    let _ = LOG.set(Mutex::new((path, file)));
    Ok(())
}

pub fn note(text: &str) {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |now| now.as_secs());
    if let Some(log) = LOG.get()
        && let Ok(mut log) = log.lock()
    {
        let _ = writeln!(log.1, "{seconds} {text}");
        if log.1.metadata().is_ok_and(|file| file.len() > MAX_LOG)
            && let Ok(file) = open(&log.0)
        {
            log.1 = file;
        }
    }
}

fn first_line(path: &str) -> String {
    let text = fs::read_to_string(path).unwrap_or_default();
    text.lines().next().unwrap_or("unknown").to_owned()
}

fn memory() -> String {
    let text = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let wanted = |line: &&str| line.starts_with("MemTotal") || line.starts_with("MemAvailable");
    let words = text.lines().filter(wanted).flat_map(str::split_whitespace);
    words.collect::<Vec<_>>().join(" ")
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
    line("Memory", memory());
    line("Online", kindle::online().to_string());
    line("Sound goes to", describe(kindle::output()));
    line("USB-C headphones turned on", folder.join(port::SWITCH).exists().to_string());
    line("USB-C headphones possible", port::right_kernel().to_string());
    line("USB-C headphones found", port::card().is_some().to_string());
    line("Updates over Wi-Fi", folder.join("wifi-updates.txt").exists().to_string());
    line("Battery", describe(kindle::battery()));
    if let Some(log) = LOG.get()
        && let Ok(log) = log.lock()
    {
        text += "\n";
        for path in [log.0.with_extension("old"), log.0.clone()] {
            text += &fs::read_to_string(path).unwrap_or_default();
        }
    }
    fs::write(folder.join("report.txt"), text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_log_becomes_the_previous_one() {
        let path = std::env::temp_dir().join(format!("spindle-log-{}.txt", std::process::id()));
        fs::write(&path, vec![b'x'; MAX_LOG as usize + 1]).unwrap();
        open(&path).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);
        let old = path.with_extension("old");
        assert_eq!(fs::metadata(&old).unwrap().len(), MAX_LOG + 1);
        fs::remove_file(path).unwrap();
        fs::remove_file(old).unwrap();
    }
}
