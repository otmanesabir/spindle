//! Spotify sign-in: OAuth with PKCE, so there is no client secret to protect.
//!
//! The browser runs on the same device, and Spotify sends it back to a page served here.

use crate::http::{self, Method, Request, encode};
use crate::json::Json;
use ring::digest;
use ring::rand::{SecureRandom, SystemRandom};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

pub const PORT: u16 = 8898;
pub const SCOPES: &str = "playlist-read-private playlist-read-collaborative user-library-read \
                          user-read-recently-played user-read-playback-state \
                          user-modify-playback-state";
const TOKEN_URL: &str = "https://accounts.spotify.com/api/token";
/// How long one visitor of the sign-in page may keep others waiting.
const PATIENCE: Duration = Duration::from_secs(3);
/// In seconds. Spotify uses an hour; anything beyond a day is nonsense.
const LONGEST_LIFETIME: u64 = 86_400;

#[derive(Debug, PartialEq)]
pub enum Failure {
    /// The sign-in is no longer valid and has to be done again.
    Expired,
    Network(String),
}

pub struct Tokens {
    pub access: String,
    pub refresh: Option<String>,
    pub lifetime: Duration,
}

pub struct SignIn {
    client: String,
    verifier: String,
    state: String,
    listener: TcpListener,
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

fn redirect() -> String {
    format!("http://127.0.0.1:{PORT}/callback")
}

impl SignIn {
    pub fn start(client: &str) -> io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", PORT))?;
        Ok(Self { client: client.to_owned(), verifier: random()?, state: random()?, listener })
    }

    /// The page to open in the browser.
    pub fn url(&self) -> String {
        let challenge =
            base64url(digest::digest(&digest::SHA256, self.verifier.as_bytes()).as_ref());
        format!(
            "https://accounts.spotify.com/authorize?response_type=code&client_id={}&scope={}\
             &redirect_uri={}&state={}&code_challenge_method=S256&code_challenge={challenge}",
            encode(&self.client),
            encode(SCOPES),
            encode(&redirect()),
            self.state,
        )
    }

    /// Waits for Spotify to send the browser back, ignoring anything without our `state`.
    pub fn wait(&self, limit: Duration) -> Result<Tokens, Failure> {
        let network = |error: io::Error| Failure::Network(error.to_string());
        self.listener.set_nonblocking(true).map_err(network)?;
        let end = Instant::now() + limit;
        while Instant::now() < end {
            let Ok((stream, _)) = self.listener.accept() else {
                std::thread::sleep(Duration::from_millis(200));
                continue;
            };
            match self.answer(&stream) {
                Some(Ok(code)) => return self.exchange(&code),
                Some(Err(())) => return Err(Failure::Network("Sign-in was cancelled.".into())),
                None => {}
            }
        }
        Err(Failure::Network("Sign-in took too long.".into()))
    }

    /// What the browser came back with. Not being able to thank it changes nothing.
    fn answer(&self, stream: &TcpStream) -> Option<Result<String, ()>> {
        let request = request_line(stream).unwrap_or_default();
        let found = self.callback(&request);
        let (status, text) = match found {
            Some(Ok(_)) => ("200 OK", "Spindle is connected. You can close this page."),
            Some(Err(())) => ("200 OK", "Sign-in was cancelled. You can close this page."),
            None => ("404 Not Found", "Nothing here."),
        };
        let _ = stream.set_write_timeout(Some(PATIENCE));
        let _ = write!(
            &mut &*stream,
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{PAGE_START}{text}",
            PAGE_START.len() + text.len()
        );
        found
    }

    fn callback(&self, line: &str) -> Option<Result<String, ()>> {
        let query = line.strip_prefix("GET /callback?")?.split(' ').next()?;
        let value = |name: &str| {
            query
                .split('&')
                .filter_map(|pair| pair.split_once('='))
                .find(|(key, _)| *key == name)
                .and_then(|(_, value)| http::decode(value))
        };
        if value("state")? != self.state {
            return None;
        }
        Some(value("code").ok_or(()))
    }

    fn exchange(&self, code: &str) -> Result<Tokens, Failure> {
        request(&format!(
            "grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}",
            encode(code),
            encode(&redirect()),
            encode(&self.client),
            self.verifier,
        ))
    }
}

const PAGE_START: &str = "<!doctype html><meta name=viewport content=\"width=device-width\">\
    <title>Spindle</title><body style=\"font:2.5em serif;margin:2em 1em\">";

/// Reads a request up to its empty line and returns the first line. A program on the Kindle that
/// sends nothing, or one byte at a time, must not keep the browser waiting for long.
fn request_line(mut stream: &TcpStream) -> io::Result<String> {
    stream.set_nonblocking(false)?;
    let (end, mut request) = (Instant::now() + PATIENCE, Vec::new());
    while !request.windows(4).any(|part| part == b"\r\n\r\n") && request.len() < 8192 {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        stream.set_read_timeout(Some(left))?;
        let mut part = [0; 1024];
        match stream.read(&mut part)? {
            0 => break,
            length => request.extend_from_slice(&part[..length]),
        }
    }
    let text = String::from_utf8_lossy(&request);
    Ok(text.lines().next().unwrap_or("").to_owned())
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
    .map_err(|error| Failure::Network(error.to_string()))?;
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
    fn only_our_own_callback_is_accepted() {
        let sign_in = SignIn::start("client").unwrap();
        let state = &sign_in.state;
        let call = |query: String| sign_in.callback(&format!("GET /callback?{query} HTTP/1.1\r\n"));
        assert_eq!(call(format!("code=a%2Fb&state={state}")), Some(Ok("a/b".into())));
        assert_eq!(call(format!("error=access_denied&state={state}")), Some(Err(())));
        assert_eq!(call("code=stolen&state=wrong".into()), None);
        assert_eq!(call("code=stolen".into()), None);
        assert_eq!(sign_in.callback("GET /favicon.ico HTTP/1.1"), None);
        assert!(sign_in.url().contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A8898%2Fcallback"));
        assert_ne!(random().unwrap(), random().unwrap());

        let mut browser = TcpStream::connect(("127.0.0.1", PORT)).unwrap();
        write!(browser, "GET /callback?code=c&state={state} HTTP/1.1\r\n\r\n").unwrap();
        browser.shutdown(std::net::Shutdown::Both).unwrap();
        let (stream, _) = sign_in.listener.accept().unwrap();
        assert_eq!(sign_in.answer(&stream), Some(Ok("c".into())), "the browser closed too early");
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
