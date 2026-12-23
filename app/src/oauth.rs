//! Spotify sign-in: OAuth with PKCE, so there is no client secret to protect.
//!
//! The owner signs in on a computer, and a script on the USB drive brings back a one-time code. The
//! verifier that belongs to the code never leaves the Kindle's private storage.

use crate::http::{self, Method, Request, encode};
use crate::json::Json;
use crate::settings::Folder;
use ring::digest;
use ring::rand::{SecureRandom, SystemRandom};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;
use std::time::Duration;

const SCRIPT: &str = include_str!("../../kindle/Sign in to Spotify.command");
pub const SCRIPT_NAME: &str = "Sign in to Spotify.command";
pub const CODE_NAME: &str = "sign-in-code.txt";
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
        Ok(Self { client: client.to_owned(), verifier: random()?, state: random()? })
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
    let sign_in = match folder.sign_in().filter(|started| started.client == client) {
        Some(started) => started,
        None => {
            let new = SignIn::new(client)?;
            clear(folder, drive);
            folder.save_sign_in(&new)?;
            new
        }
    };
    let (path, script) = (drive.join(SCRIPT_NAME), SCRIPT.replace("@LINK@", &sign_in.url()));
    if fs::read(&path).is_ok_and(|there| there == script.as_bytes()) {
        return Ok(());
    }
    let mut file = File::create(path)?;
    file.write_all(script.as_bytes())?;
    file.sync_all()
}

/// The code the script has left on the drive. Anything could have written that file.
pub fn answer(folder: &Folder, drive: &Path, client: &str) -> Option<(SignIn, String)> {
    let sign_in = folder.sign_in().filter(|started| started.client == client)?;
    let mut code = String::new();
    let file = File::open(drive.join(CODE_NAME)).ok()?;
    file.take(LONGEST_CODE + 2).read_to_string(&mut code).ok()?;
    let code = code.trim_end();
    let plain = code.bytes().all(|b| (0x21..0x7F).contains(&b));
    (!code.is_empty() && code.len() as u64 <= LONGEST_CODE && plain)
        .then(|| (sign_in, code.to_owned()))
}

/// Forgets a sign-in that is finished. macOS may have left a `._` file next to each of ours.
pub fn clear(folder: &Folder, drive: &Path) {
    folder.forget_sign_in();
    for name in [SCRIPT_NAME, CODE_NAME] {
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
    fn a_rejected_sign_in_differs_from_a_network_problem() {
        let refused = tokens(400, b"{\"error\":\"invalid_grant\"}").err().unwrap();
        assert_eq!(refused, Failure::Expired);
        assert!(matches!(tokens(503, b"busy"), Err(Failure::Network(_))));
        assert!(matches!(tokens(200, b"{}"), Err(Failure::Network(_))));
        let good = tokens(200, b"{\"access_token\":\"a\",\"expires_in\":60}").ok().unwrap();
        assert_eq!((good.access.as_str(), good.refresh, good.lifetime.as_secs()), ("a", None, 60));
    }
}
