//! Spotify sign-in: OAuth with PKCE, so there is no client secret to protect.
//!
//! The owner signs in on a computer, which brings back a one-time code. Spindle's own sign-in file
//! keeps the verifier that belongs to the code in the Kindle's private storage. The installer signs
//! in before Spindle has ever run, so it brings both, and they are taken off the drive first thing.

use crate::http::{self, Method, Request, encode};
use crate::json::Json;
use crate::settings::{self, Account, Folder};
use ring::digest;
use ring::rand::{SecureRandom, SystemRandom};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;
use std::time::Duration;

const SCRIPT: &str = include_str!("../../kindle/Sign in to Spotify.command");
pub const SCRIPT_NAME: &str = "Sign in to Spotify.command";
pub const CODE_NAME: &str = "sign-in-code.txt";
/// What the installer leaves: the app it signed in to, the code and the verifier.
pub const PAIR_NAME: &str = "sign-in.txt";
/// Where the script on the computer waits. It is also written in the owner's Spotify app.
const REDIRECT: &str = "http://127.0.0.1:8898/callback";
const LONGEST_CODE: u64 = 2048;
pub const SCOPES: &str = "playlist-read-private playlist-read-collaborative user-library-read \
                          user-read-recently-played user-read-playback-state \
                          user-modify-playback-state";
const TOKEN_URL: &str = "https://accounts.spotify.com/api/token";
/// In seconds. Spotify uses an hour; anything beyond a day is nonsense.
const LONGEST_LIFETIME: u64 = 86_400;

#[derive(Debug, PartialEq)]
pub enum Failure {
    /// The sign-in is no longer valid and has to be done again.
    Expired,
    /// The code from the computer came too late, was used before, or belongs to another sign-in.
    Refused,
    Network(String),
}

pub struct Tokens {
    pub access: String,
    pub refresh: Option<String>,
    pub lifetime: Duration,
}

/// A sign-in that has been started and waits for its code.
#[derive(Clone, Debug, PartialEq)]
pub struct SignIn {
    pub client: String,
    pub verifier: String,
    pub state: String,
    /// Already there if the installer made this sign-in.
    pub code: Option<String>,
}

fn base64url(data: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let word =
            chunk.iter().fold(0u32, |word, &b| word << 8 | u32::from(b)) << (8 * (3 - chunk.len()));
        for place in 0..=chunk.len() {
            out.push(LETTERS[(word >> (18 - 6 * place) & 63) as usize] as char);
        }
    }
    out
}

fn random() -> io::Result<String> {
    let mut bytes = [0; 32];
    SystemRandom::new().fill(&mut bytes).map_err(|_| io::Error::other("no random numbers"))?;
    Ok(base64url(&bytes))
}

impl SignIn {
    fn new(client: &str) -> io::Result<Self> {
        Ok(Self { client: client.to_owned(), verifier: random()?, state: random()?, code: None })
    }

    /// The page to open in the computer's browser.
    fn url(&self) -> String {
        let challenge =
            base64url(digest::digest(&digest::SHA256, self.verifier.as_bytes()).as_ref());
        format!(
            "https://accounts.spotify.com/authorize?response_type=code&client_id={}&scope={}\
             &redirect_uri={}&state={}&code_challenge_method=S256&code_challenge={challenge}",
            encode(&self.client),
            encode(SCOPES),
            encode(REDIRECT),
            encode(&self.state),
        )
    }

    pub fn redeem(&self, code: &str) -> Result<Tokens, Failure> {
        let result = request(&format!(
            "grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}",
            encode(code),
            encode(REDIRECT),
            encode(&self.client),
            encode(&self.verifier),
        ));
        result.map_err(|failure| match failure {
            Failure::Expired => Failure::Refused,
            other => other,
        })
    }
}

/// Puts the script on the drive. A sign-in that was started before stays the same, so a script the
/// owner has already opened keeps working.
pub fn offer(folder: &Folder, drive: &Path, client: &str) -> io::Result<()> {
    let usable = |started: &SignIn| started.client == client && started.code.is_none();
    let sign_in = match folder.sign_in().filter(usable) {
        Some(started) => started,
        None => {
            let new = SignIn::new(client)?;
            clear(folder, drive);
            folder.save_sign_in(&new)?;
            new
        }
    };
    let (path, script) = (drive.join(SCRIPT_NAME), SCRIPT.replace("@LINK@", &sign_in.url()));
    let same_size = fs::metadata(&path).is_ok_and(|there| there.len() == script.len() as u64);
    if same_size && fs::read(&path).is_ok_and(|there| there == script.as_bytes()) {
        return Ok(());
    }
    let mut file = File::create(path)?;
    file.write_all(script.as_bytes())?;
    file.sync_all()
}

/// Moves a sign-in the installer has made from the drive to the private folder. The file on the
/// drive goes in any case, so code and verifier are never together there for longer than needed.
/// It may be for another Spotify app, which then takes the place of the old one.
pub fn adopt(folder: &Folder, drive: &Path, account: &mut Account) -> io::Result<()> {
    let path = drive.join(PAIR_NAME);
    // Left if the cable came out while the installer was writing.
    remove(drive, &["sign-in.txt.new", "sign-in-code.txt.new"]);
    let Ok(file) = File::open(&path) else { return Ok(()) };
    let mut text = String::new();
    let _ = file.take(2 * LONGEST_CODE).read_to_string(&mut text);
    let saved = pair(&text).map_or(Ok(()), |made| {
        if made.client != account.client {
            let new = Account { client: made.client.clone(), refresh: None };
            folder.save(&new)?;
            *account = new;
        }
        folder.save_sign_in(&made)?;
        remove(drive, &[SCRIPT_NAME, CODE_NAME]);
        Ok(())
    });
    let erased = settings::erase(&path);
    remove(drive, &[PAIR_NAME]);
    saved.and(erased)
}

fn pair(text: &str) -> Option<SignIn> {
    let value = |wanted| {
        let mut lines = text.lines().filter_map(|line| line.split_once('='));
        lines.find(|(name, _)| name.trim() == wanted).map(|(_, value)| value.trim().to_owned())
    };
    let verifier = value("verifier")?;
    let fits = (43..=128).contains(&verifier.len())
        && verifier.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b));
    let code = value("code").filter(|code| fits && is_code(code))?;
    let client = value("client_id").filter(|client| {
        (8..=64).contains(&client.len())
            && client.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    })?;
    Some(SignIn { client, verifier, state: String::new(), code: Some(code) })
}

fn is_code(text: &str) -> bool {
    (1..=LONGEST_CODE).contains(&(text.len() as u64))
        && text.bytes().all(|b| (0x21..0x7F).contains(&b))
}

/// The code that waits to be traded. Anything could have written the file on the drive.
pub fn answer(folder: &Folder, drive: &Path, client: &str) -> Option<(SignIn, String)> {
    let sign_in = folder.sign_in().filter(|started| started.client == client)?;
    if let Some(code) = sign_in.code.clone() {
        return Some((sign_in, code));
    }
    let mut code = String::new();
    let file = File::open(drive.join(CODE_NAME)).ok()?;
    file.take(LONGEST_CODE + 2).read_to_string(&mut code).ok()?;
    let code = code.trim_end();
    is_code(code).then(|| (sign_in, code.to_owned()))
}

/// Forgets a sign-in that is finished.
pub fn clear(folder: &Folder, drive: &Path) {
    folder.forget_sign_in();
    remove(drive, &[SCRIPT_NAME, CODE_NAME]);
}

/// macOS may have left a `._` file next to each of ours.
fn remove(drive: &Path, names: &[&str]) {
    for name in names {
        let _ = fs::remove_file(drive.join(name));
        let _ = fs::remove_file(drive.join(format!("._{name}")));
    }
}

pub fn refresh(client: &str, token: &str) -> Result<Tokens, Failure> {
    let (token, client) = (encode(token), encode(client));
    request(&format!("grant_type=refresh_token&refresh_token={token}&client_id={client}"))
}

fn request(form: &str) -> Result<Tokens, Failure> {
    let reply = http::send(&Request {
        method: Method::Post,
        url: TOKEN_URL,
        token: None,
        body: Some(("application/x-www-form-urlencoded", form)),
    })
    .map_err(|_| Failure::Network("Spindle can’t reach Spotify.".into()))?;
    tokens(reply.status, &reply.body)
}

fn tokens(status: u16, body: &[u8]) -> Result<Tokens, Failure> {
    let json = std::str::from_utf8(body).ok().and_then(Json::parse).unwrap_or(Json::Null);
    match (status, json.at("access_token").text()) {
        (200, Some(access)) => Ok(Tokens {
            access: access.to_owned(),
            refresh: json.at("refresh_token").text().map(str::to_owned),
            lifetime: Duration::from_secs(
                json.at("expires_in").count().unwrap_or(3600).min(LONGEST_LIFETIME),
            ),
        }),
        (400 | 401, _) => Err(Failure::Expired),
        _ => Err(Failure::Network(format!("Spotify answered with error {status}."))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_published_pkce_example() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let hash = digest::digest(&digest::SHA256, verifier.as_bytes());
        assert_eq!(base64url(hash.as_ref()), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert_eq!((base64url(b"a"), base64url(b"ab")), ("YQ".into(), "YWI".into()));
    }

    #[test]
    fn the_secret_stays_in_the_private_folder_and_a_started_sign_in_is_kept() {
        let root = std::env::temp_dir().join(format!("spindle-oauth-{}", std::process::id()));
        let (folder, drive) = (Folder::open(root.join("home")).unwrap(), root.join("drive"));
        assert!(offer(&folder, &drive, "client'1").is_err(), "there is no drive");
        fs::create_dir(&drive).unwrap();
        offer(&folder, &drive, "client'1").unwrap();
        let sign_in = folder.sign_in().unwrap();
        let script = fs::read_to_string(drive.join(SCRIPT_NAME)).unwrap();
        assert!(!script.contains(&sign_in.verifier) && !script.contains("@LINK@"));
        assert!(script.contains(&sign_in.state) && script.contains("client_id=client%271&"));
        assert!(script.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A8898%2Fcallback"));

        fs::write(drive.join(SCRIPT_NAME), "damaged").unwrap();
        offer(&folder, &drive, "client'1").unwrap();
        assert_eq!(fs::read_to_string(drive.join(SCRIPT_NAME)).unwrap(), script);
        offer(&folder, &drive, "another").unwrap();
        assert_ne!(folder.sign_in().unwrap().verifier, sign_in.verifier);
        clear(&folder, &drive);
        assert_eq!(folder.sign_in(), None);
        assert_eq!(fs::read_dir(&drive).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_code_from_the_drive_is_checked() {
        let root = std::env::temp_dir().join(format!("spindle-code-{}", std::process::id()));
        let (folder, drive) = (Folder::open(root.join("home")).unwrap(), root.join("drive"));
        fs::create_dir(&drive).unwrap();
        let read = |text: &[u8]| {
            fs::write(drive.join(CODE_NAME), text).unwrap();
            answer(&folder, &drive, "client").map(|(_, code)| code)
        };
        assert_eq!(read(b"code"), None, "nobody asked for one");
        offer(&folder, &drive, "client").unwrap();
        assert_eq!(read(b"AQ-b_9/x\r\n").as_deref(), Some("AQ-b_9/x"));
        let longest = "a".repeat(LONGEST_CODE as usize);
        assert_eq!(read(longest.as_bytes()), Some(longest.clone()));
        for odd in ["", "\n", "a b", "a\nb", "\u{e9}", "a\0"] {
            assert_eq!(read(odd.as_bytes()), None, "{odd:?}");
        }
        assert_eq!(read(format!("{longest}a").as_bytes()), None);
        assert_eq!(read(b"\xff\xfe"), None);
        assert!(answer(&folder, &drive, "another").is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn what_the_installer_leaves_moves_to_the_private_folder() {
        let root = std::env::temp_dir().join(format!("spindle-pair-{}", std::process::id()));
        let (folder, drive) = (Folder::open(root.join("home")).unwrap(), root.join("drive"));
        fs::create_dir(&drive).unwrap();
        let verifier = "v".repeat(43);
        let good = format!("client_id = client-1\r\ncode = AQ-b_9/x=\r\nverifier = {verifier}\r\n");
        let adopt = |text: &str| {
            fs::write(drive.join(PAIR_NAME), text).unwrap();
            fs::write(drive.join(format!("._{PAIR_NAME}")), "x").unwrap();
            fs::write(drive.join(format!("{PAIR_NAME}.new")), &good).unwrap();
            if text == good {
                fs::write(drive.join(SCRIPT_NAME), "old").unwrap();
                fs::write(drive.join(CODE_NAME), "old").unwrap();
            }
            let old = Account { client: "client-1".into(), refresh: Some("old".into()) };
            let mut account = old.clone();
            folder.save(&old).unwrap();
            adopt(&folder, &drive, &mut account).unwrap();
            assert_eq!(folder.account(), Some(account.clone()));
            assert_eq!(account == old, !text.contains("another-1"), "{text:?}");
            assert_eq!(fs::read_dir(&drive).unwrap().count(), 0, "{text:?} is still there");
            folder.sign_in()
        };
        for odd in [
            String::new(),
            good.replace("= client-1", "= client"),
            good.replace("= client-1", "= client&1"),
            good.replace("AQ-b_9/x=", ""),
            good.replace("AQ-b", "AQ b"),
            good.replace("AQ-b", &"a".repeat(LONGEST_CODE as usize)),
            good.replace("vvv", ""),
            good.replace("vvv", "v&v"),
            good.replace("verifier", "other"),
        ] {
            assert_eq!(adopt(&odd), None, "{odd:?}");
        }
        let made = adopt(&good).unwrap();
        assert_eq!((made.verifier.as_str(), made.code.as_deref()), (&*verifier, Some("AQ-b_9/x=")));
        let (_, code) = answer(&folder, &drive, "client-1").unwrap();
        assert_eq!(code, "AQ-b_9/x=");
        assert!(answer(&folder, &drive, "another").is_none());

        offer(&folder, &drive, "client-1").unwrap();
        let new = folder.sign_in().unwrap();
        assert!(new.verifier != verifier && new.code.is_none(), "an old secret was used again");

        // The owner has made another Spotify app.
        adopt(&good.replace("= client-1", "= another-1")).unwrap();
        assert!(answer(&folder, &drive, "another-1").is_some());
        assert_eq!(folder.account(), Some(Account { client: "another-1".into(), refresh: None }));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_rejected_sign_in_differs_from_a_network_problem() {
        let refused = tokens(400, b"{\"error\":\"invalid_grant\"}").err().unwrap();
        assert_eq!(refused, Failure::Expired);
        assert!(matches!(tokens(503, b"busy"), Err(Failure::Network(_))));
        assert!(matches!(tokens(200, b"{}"), Err(Failure::Network(_))));
        let good = tokens(200, b"{\"access_token\":\"a\",\"expires_in\":60}").ok().unwrap();
        assert_eq!((good.access.as_str(), good.refresh, good.lifetime.as_secs()), ("a", None, 60));
    }
}
