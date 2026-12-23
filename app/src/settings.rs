//! What Spindle remembers: which Spotify app it signs in as, and the sign-in itself.
//!
//! The folder is readable only by its owner and is not on the part of the Kindle shown over USB.

use crate::json::Json;
use crate::oauth::SignIn;
use std::fs::{self, File, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Account {
    pub client: String,
    pub refresh: Option<String>,
}

/// What the owner typed into `setup.txt` on their computer.
#[derive(Debug, Default, PartialEq)]
pub struct Setup {
    pub client: Option<String>,
    pub key: Option<String>,
}

#[derive(Clone)]
pub struct Folder(PathBuf);

impl Folder {
    pub fn open(path: impl Into<PathBuf>) -> io::Result<Self> {
        let path = path.into();
        fs::create_dir_all(&path)?;
        fs::set_permissions(&path, Permissions::from_mode(0o700))?;
        Ok(Self(path))
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    pub fn account(&self) -> Option<Account> {
        let json = Json::parse(&fs::read_to_string(self.path("account.json")).ok()?)?;
        let client = json.at("client").text()?.to_owned();
        Some(Account { client, refresh: json.at("refresh").text().map(str::to_owned) })
    }

    pub fn save(&self, account: &Account) -> io::Result<()> {
        let refresh = account.refresh.as_deref().map_or(Json::Null, Json::from);
        let json = Json::object([("client", account.client.as_str().into()), ("refresh", refresh)]);
        self.write("account.json", json.to_string().as_bytes())
    }

    /// The sign-in that was started and waits for its code.
    pub fn sign_in(&self) -> Option<SignIn> {
        let json = Json::parse(&fs::read_to_string(self.path("sign-in.json")).ok()?)?;
        let text = |name| json.at(name).text().map(str::to_owned);
        Some(SignIn {
            client: text("client")?,
            verifier: text("verifier")?,
            state: text("state")?,
            code: text("code"),
        })
    }

    pub fn save_sign_in(&self, sign_in: &SignIn) -> io::Result<()> {
        let json = Json::object([
            ("client", sign_in.client.as_str().into()),
            ("verifier", sign_in.verifier.as_str().into()),
            ("state", sign_in.state.as_str().into()),
            ("code", sign_in.code.as_deref().map_or(Json::Null, Json::from)),
        ]);
        self.write("sign-in.json", json.to_string().as_bytes())
    }

    pub fn forget_sign_in(&self) {
        let _ = fs::remove_file(self.path("sign-in.json"));
    }

    /// Replaces a file in one step, so losing power never leaves half of it.
    fn write(&self, name: &str, content: &[u8]) -> io::Result<()> {
        let draft = self.path(&format!("{name}.new"));
        let _ = fs::remove_file(&draft);
        let mut file = File::options().write(true).create_new(true).mode(0o600).open(&draft)?;
        file.write_all(content)?;
        file.sync_all()?;
        fs::rename(&draft, self.path(name))?;
        File::open(&self.0)?.sync_all()
    }
}

/// Longer than any file that Spindle or its installer puts on the drive.
const LONGEST: u64 = 64 * 1024;

/// Reads `setup.txt`, which is on the USB-visible part of the Kindle.
pub fn read_setup(path: &Path) -> Setup {
    let mut text = String::new();
    if let Ok(file) = File::open(path) {
        let _ = file.take(LONGEST).read_to_string(&mut text);
    }
    let mut setup = Setup::default();
    for line in text.lines() {
        let Some((name, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        let plain = value.bytes().all(|b| (0x21..0x7F).contains(&b));
        if value.is_empty() || value.len() > 4096 || !plain {
            continue;
        }
        match name.trim() {
            "client_id" => setup.client = Some(value.to_owned()),
            "soloist_key" => setup.key = Some(value.to_owned()),
            _ => {}
        }
    }
    setup
}

/// Removes a file with something private in it from the USB-visible part of the Kindle.
pub fn erase(path: &Path) -> io::Result<()> {
    let mut file = File::options().write(true).open(path)?;
    let length = file.metadata()?.len().min(LONGEST);
    file.write_all(&vec![b' '; length as usize])?;
    file.sync_all()?;
    fs::remove_file(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temporary(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("spindle-{name}-{}", std::process::id()))
    }

    #[test]
    fn the_account_is_private_and_survives_a_reload() {
        let path = temporary("settings");
        let folder = Folder::open(&path).unwrap();
        assert_eq!(folder.account(), None);
        let account = Account { client: "abc".into(), refresh: Some("secret".into()) };
        folder.save(&account).unwrap();
        folder.save(&account).unwrap();
        assert_eq!(folder.account(), Some(account));
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&path), mode(&folder.path("account.json"))), (0o700, 0o600));
        fs::write(folder.path("account.json"), "{\"client\":").unwrap();
        assert_eq!(folder.account(), None);
        fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn setup_accepts_windows_line_endings_and_ignores_the_rest() {
        let path = temporary("setup.txt");
        let text =
            "# notes\r\nclient_id = abc123\r\nsoloist_key=\r\nother=1\r\nsoloist_key = k-9\r\n";
        fs::write(&path, text).unwrap();
        let setup = read_setup(&path);
        assert_eq!(setup, Setup { client: Some("abc123".into()), key: Some("k-9".into()) });
        erase(&path).unwrap();
        assert_eq!(read_setup(&path), Setup::default());
        assert!(!path.exists());
    }

    #[test]
    fn a_huge_file_on_the_drive_costs_no_memory() {
        let path = temporary("huge");
        File::create(&path).unwrap().set_len(1 << 40).unwrap();
        assert_eq!(read_setup(&path), Setup::default());
        erase(&path).unwrap();
        assert!(!path.exists());
    }
}
