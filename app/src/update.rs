//! Fetches a newer version of Spindle when the owner asks for one.
//!
//! This only puts the new package on the drive, as the installer does. `Spindle.sh` then installs it,
//! which is safe to interrupt, and opens the old version if the new one does not work.

use crate::child;
use crate::http;
use crate::kindle::end_with_us;
use crate::report::note;
use ring::digest;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

const RELEASES: &str = "https://github.com/otmanesabir/spindle/releases";
/// The installer puts this file on the drive if the owner wants updates over Wi-Fi.
const SWITCH: &str = "wifi-updates.txt";
const PACKAGE: &str = "spindle-kindle.zip";
const MAX_NOTE: u64 = 1024;
const MAX_PACKAGE: u64 = 32 << 20;
const UNPACK_LIMIT: Duration = Duration::from_secs(120);

/// What `update.txt` of the newest release says.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub version: String,
    /// The SHA-256 of the package.
    checksum: String,
}

pub struct Update {
    /// Private storage.
    pub home: PathBuf,
    /// The folder of Spindle on the USB drive.
    pub drive: PathBuf,
}

#[cfg(test)]
impl Offer {
    pub fn example(version: &str) -> Self {
        Self { version: version.into(), checksum: String::new() }
    }
}

static BUSY: Mutex<()> = Mutex::new(());

fn numbers(version: &str) -> Option<[u32; 3]> {
    let parts: Vec<_> = version.split('.').map(str::parse).collect::<Result<_, _>>().ok()?;
    let plain = version.bytes().all(|byte| byte.is_ascii_digit() || byte == b'.');
    <[u32; 3]>::try_from(parts).ok().filter(|_| plain)
}

fn read(text: &str) -> Option<Offer> {
    let (version, checksum) = text.trim_end().split_once(' ')?;
    numbers(version)?;
    let hex = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    (checksum.len() == 64 && checksum.bytes().all(hex))
        .then(|| Offer { version: version.into(), checksum: checksum.into() })
}

/// GitHub passes a download on to its own storage.
fn of_github(host: &str) -> bool {
    host == "github.com" || host.ends_with(".githubusercontent.com")
}

fn checksum(path: &Path) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut sum = digest::Context::new(&digest::SHA256);
    let mut part = vec![0; 64 * 1024];
    loop {
        match file.read(&mut part)? {
            0 => break,
            size => sum.update(&part[..size]),
        }
    }
    Ok(sum.finish().as_ref().iter().map(|byte| format!("{byte:02x}")).collect())
}

fn sync() {
    unsafe extern "C" {
        fn sync();
    }
    // SAFETY: takes nothing and cannot fail.
    unsafe { sync() }
}

impl Update {
    pub fn allowed(&self) -> bool {
        self.drive.join(SWITCH).exists()
    }

    fn staging(&self) -> PathBuf {
        self.drive.join("update")
    }

    fn package(&self) -> PathBuf {
        self.drive.join("package")
    }

    /// The newest version, if it is newer than this one.
    pub fn look(&self) -> io::Result<Option<Offer>> {
        let _busy = BUSY.lock().unwrap();
        let file = self.home.join("update.txt");
        let url = format!("{RELEASES}/latest/download/update.txt");
        let text = http::download(&url, &file, MAX_NOTE, of_github)
            .and_then(|()| fs::read_to_string(&file));
        let _ = fs::remove_file(&file);
        let offer = read(&text?).ok_or(io::ErrorKind::InvalidData)?;
        let newer = numbers(&offer.version) > numbers(env!("CARGO_PKG_VERSION"));
        Ok(newer.then_some(offer))
    }

    /// Puts the new package in place of the old one. `free` says whether the drive may be used.
    pub fn fetch(&self, offer: &Offer, free: impl Fn() -> bool) -> io::Result<()> {
        let _busy = BUSY.lock().unwrap();
        self.clear();
        let archive = self.home.join(PACKAGE);
        let url = format!("{RELEASES}/download/v{}/{PACKAGE}", offer.version);
        let result = http::download(&url, &archive, MAX_PACKAGE, of_github)
            .and_then(|()| match checksum(&archive)? == offer.checksum {
                true => Ok(()),
                false => Err(io::Error::other("The download was damaged.")),
            })
            .and_then(|()| match free() {
                true => self.unpack(&archive),
                false => Err(io::ErrorKind::Interrupted.into()),
            })
            .and_then(|()| match free() {
                true => self.swap(),
                false => Err(io::ErrorKind::Interrupted.into()),
            });
        let _ = fs::remove_file(&archive);
        if free() {
            self.clear();
        }
        result
    }

    fn unpack(&self, archive: &Path) -> io::Result<()> {
        fs::create_dir(self.staging())?;
        let mut command = Command::new("unzip");
        command.arg("-q").arg(archive).arg("-d").arg(self.staging());
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        let done = child::wait(&mut end_with_us(&mut command).spawn()?, UNPACK_LIMIT)?;
        sync();
        match done.success() && self.staging().join("spindle/package/SHA256SUMS").is_file() {
            true => Ok(()),
            false => Err(io::Error::other("The update did not fit on your Kindle.")),
        }
    }

    /// What is tapped comes last, as in the installer.
    fn swap(&self) -> io::Result<()> {
        let staging = self.staging();
        let _ = fs::rename(self.package(), staging.join("previous"));
        fs::rename(staging.join("spindle/package"), self.package())?;
        let uninstaller = "Uninstall Spindle.sh";
        let _ = fs::rename(staging.join("spindle").join(uninstaller), self.drive.join(uninstaller));
        let (new, book) = (staging.join("documents/Spindle.sh"), self.book());
        // The Kindle adds a script that has changed to its library again.
        if fs::read(&new)? != fs::read(&book).unwrap_or_default() {
            fs::rename(new, book)?;
        }
        sync();
        Ok(())
    }

    /// What the owner taps.
    pub fn book(&self) -> PathBuf {
        self.drive.with_file_name("documents").join("Spindle.sh")
    }

    /// Clears up after an update that was cut short.
    pub fn tidy(&self) {
        if let Ok(_free) = BUSY.try_lock() {
            self.clear();
        }
    }

    fn clear(&self) {
        let previous = self.staging().join("previous");
        if previous.is_dir()
            && !self.package().exists()
            && fs::rename(previous, self.package()).is_ok()
        {
            note("an update was cut short");
        }
        let _ = fs::remove_dir_all(self.staging());
        let _ = fs::remove_file(self.home.join(PACKAGE));
        let _ = fs::remove_file(self.home.join("update.txt"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_well_formed_offer_counts() {
        let sum = "0123456789abcdef".repeat(4);
        let offer = read(&format!("1.20.3 {sum}\n")).unwrap();
        assert_eq!((offer.version.as_str(), &offer.checksum), ("1.20.3", &sum));
        for text in [
            String::new(),
            sum.clone(),
            format!("1.2 {sum}"),
            format!("1.2.3.4 {sum}"),
            format!("1.2.+3 {sum}"),
            format!("1.2.3/../x {sum}"),
            format!("1.2.3 {}", &sum[1..]),
            format!("1.2.3 {}", sum.to_uppercase()),
            format!("1.2.3  {sum}"),
        ] {
            assert_eq!(read(&text), None, "{text}");
        }
        assert!(numbers("0.10.0") > numbers("0.9.9"));
    }

    #[test]
    fn only_github_is_followed() {
        assert!(of_github("github.com") && of_github("release-assets.githubusercontent.com"));
        for host in ["evilgithub.com", "github.com.evil.example", "evilgithubusercontent.com"] {
            assert!(!of_github(host), "{host}");
        }
    }

    /// Needs the internet, so it only runs when asked: `cargo test real_release -- --ignored`.
    #[test]
    #[ignore]
    fn a_real_release_can_be_downloaded() {
        let path = std::env::temp_dir().join(format!("spindle-release-{}", std::process::id()));
        let url = "https://github.com/BurntSushi/ripgrep/releases/latest/download/";
        let version = "https://github.com/BurntSushi/ripgrep/releases/download/15.1.0/\
                       ripgrep-15.1.0-x86_64-unknown-linux-musl.tar.gz";
        http::download(version, &path, MAX_PACKAGE, of_github).unwrap();
        assert!(fs::metadata(&path).unwrap().len() > 1 << 20);
        assert!(http::download(version, &path, MAX_PACKAGE, |_| false).is_err());
        assert!(http::download(version, &path, MAX_NOTE, of_github).is_err());
        assert!(http::download(&format!("{url}none"), &path, MAX_NOTE, of_github).is_err());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_swap_can_be_cut_short_anywhere() {
        let root = std::env::temp_dir().join(format!("spindle-update-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let update = Update { home: root.join("home"), drive: root.join("us/spindle") };
        let staging = update.staging();
        let write = |path: PathBuf, text: &str| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        let current = || fs::read_to_string(update.package().join("SHA256SUMS")).unwrap();
        write(update.home.join(PACKAGE), "a part");
        write(update.package().join("SHA256SUMS"), "old");
        write(update.book(), "old book");
        let unpacked = || {
            write(staging.join("spindle/package/SHA256SUMS"), "new");
            write(staging.join("spindle/Uninstall Spindle.sh"), "new");
            write(staging.join("documents/Spindle.sh"), "new book");
        };
        unpacked();
        update.tidy();
        assert_eq!((current().as_str(), staging.exists()), ("old", false));
        assert!(!update.home.join(PACKAGE).exists());

        unpacked();
        fs::rename(update.package(), staging.join("previous")).unwrap();
        update.tidy();
        assert_eq!((current().as_str(), staging.exists()), ("old", false));

        unpacked();
        fs::rename(update.package(), staging.join("previous")).unwrap();
        fs::rename(staging.join("spindle/package"), update.package()).unwrap();
        update.tidy();
        assert_eq!((current().as_str(), staging.exists()), ("new", false));

        write(update.package().join("SHA256SUMS"), "old");
        unpacked();
        update.swap().unwrap();
        update.tidy();
        assert_eq!((current().as_str(), staging.exists()), ("new", false));
        assert_eq!(fs::read_to_string(update.book()).unwrap(), "new book");
        fs::remove_dir_all(root).unwrap();
    }
}
