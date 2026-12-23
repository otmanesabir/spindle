//! An HTTPS client for the few requests Spindle makes. One request per connection.

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use std::fmt;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

const MAX_BODY: u64 = 8 << 20;
const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub retry_after: Option<u64>,
    pub body: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Method {
    Get,
    Post,
    Put,
}

impl fmt::Display for Method {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
        })
    }
}

pub struct Request<'a> {
    pub method: Method,
    pub url: &'a str,
    pub token: Option<&'a str>,
    /// Content type and content.
    pub body: Option<(&'a str, &'a str)>,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn config() -> io::Result<Arc<ClientConfig>> {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    if let Some(config) = CONFIG.get() {
        return Ok(config.clone());
    }
    let roots = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    // The suggested replacement is a large C library; ring is maintained and builds for the Kindle.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(io::Error::other)?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(CONFIG.get_or_init(|| Arc::new(config)).clone())
}

/// Splits an `https://host/path` address. Anything else is refused.
fn split(url: &str) -> io::Result<(&str, &str)> {
    let rest = url.strip_prefix("https://").ok_or_else(|| invalid("only https is allowed"))?;
    let at = rest.find('/').unwrap_or(rest.len());
    let (host, path) = rest.split_at(at);
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-');
    let printable = path.bytes().all(|b| (0x21..0x7F).contains(&b));
    if host.is_empty() || !host.chars().all(plain) || !printable {
        return Err(invalid("not a valid address"));
    }
    Ok((host, if path.is_empty() { "/" } else { path }))
}

fn connect(host: &str) -> io::Result<TcpStream> {
    let mut last = io::Error::new(io::ErrorKind::NotFound, "no address for this server");
    for address in (host, 443).to_socket_addrs()? {
        match TcpStream::connect_timeout(&address, TIMEOUT) {
            Ok(stream) => return Ok(stream),
            Err(error) => last = error,
        }
    }
    Err(last)
}

/// Whether Spotify itself answers. A network with a sign-in page of its own also takes connections.
pub fn reachable() -> bool {
    #[cfg(debug_assertions)]
    if let Some(offline) = std::env::var_os("SPINDLE_TEST_OFFLINE") {
        return !Path::new(&offline).exists();
    }
    let host = "api.spotify.com";
    connect(host).and_then(|stream| secure(host, stream)).is_ok()
}

pub fn send(request: &Request) -> io::Result<Reply> {
    let mut input = ask(request)?;
    let head = read_head(&mut input)?;
    let body = read_body(&mut input, &head)?;
    Ok(Reply { status: head.status, retry_after: head.retry_after, body })
}

/// Saves a file, which has to say how long it is so a cut-off download is noticed. Another address
/// it is passed on to has to be on a host that `trusted` accepts.
pub fn download(url: &str, path: &Path, most: u64, trusted: fn(&str) -> bool) -> io::Result<()> {
    const MOST_HOPS: usize = 5;
    let mut url = url.to_owned();
    let mut hops = 0;
    let (mut input, head) = loop {
        let request = Request { method: Method::Get, url: &url, token: None, body: None };
        let mut input = ask(&request)?;
        let head = read_head(&mut input)?;
        let Some(next) =
            head.location.clone().filter(|_| matches!(head.status, 301..=303 | 307 | 308))
        else {
            break (input, head);
        };
        hops += 1;
        if hops > MOST_HOPS || !trusted(split(&next)?.0) {
            return Err(invalid("passed on to an address that is not trusted"));
        }
        url = next;
    };
    let length = head.length.filter(|length| *length <= most && !head.chunked);
    let (200, Some(length)) = (head.status, length) else {
        return Err(invalid("The server sent something unexpected."));
    };
    let mut file = File::create(path)?;
    if io::copy(&mut (&mut input).take(length), &mut file)? != length {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    file.sync_all()
}

trait Stream: Read + Write {}
impl<T: Read + Write> Stream for T {}

type Input = BufReader<Box<dyn Stream>>;

fn open(host: &str) -> io::Result<Box<dyn Stream>> {
    // Lets the tests answer in Spotify's place. Release builds do not contain this.
    #[cfg(debug_assertions)]
    if let Ok(address) = std::env::var("SPINDLE_TEST_SERVER") {
        return Ok(Box::new(TcpStream::connect(address)?));
    }
    Ok(Box::new(secure(host, connect(host)?)?))
}

/// Returns once the server has shown its certificate.
fn secure(
    host: &str,
    mut stream: TcpStream,
) -> io::Result<StreamOwned<ClientConnection, TcpStream>> {
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let name = ServerName::try_from(host.to_owned()).map_err(|_| invalid("not a valid host"))?;
    let mut tls = ClientConnection::new(config()?, name).map_err(io::Error::other)?;
    while tls.is_handshaking() {
        tls.complete_io(&mut stream)?;
    }
    Ok(StreamOwned::new(tls, stream))
}

fn ask(request: &Request) -> io::Result<Input> {
    let (host, path) = split(request.url)?;
    let mut stream = open(host)?;
    stream.write_all(head(request, host, path)?.as_bytes())?;
    if let Some((_, content)) = request.body {
        stream.write_all(content.as_bytes())?;
    }
    stream.flush()?;
    Ok(BufReader::new(stream))
}

fn head(request: &Request, host: &str, path: &str) -> io::Result<String> {
    let mut head = format!(
        "{} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nAccept-Encoding: identity\r\n\
         User-Agent: spindle/{}\r\n",
        request.method,
        env!("CARGO_PKG_VERSION")
    );
    if let Some(token) = request.token {
        if !token.bytes().all(|b| (0x21..0x7F).contains(&b)) {
            return Err(invalid("not a valid token"));
        }
        head += &format!("Authorization: Bearer {token}\r\n");
    }
    if let Some((kind, _)) = request.body {
        head += &format!("Content-Type: {kind}\r\n");
    }
    if request.method != Method::Get {
        head += &format!("Content-Length: {}\r\n", request.body.map_or(0, |(_, c)| c.len()));
    }
    Ok(head + "\r\n")
}

struct Head {
    status: u16,
    length: Option<u64>,
    chunked: bool,
    retry_after: Option<u64>,
    location: Option<String>,
}

fn read_head(input: &mut impl BufRead) -> io::Result<Head> {
    let mut lines = input.take(64 * 1024);
    let mut line = String::new();
    lines.read_line(&mut line)?;
    let status = line
        .strip_prefix("HTTP/1.")
        .and_then(|rest| rest.get(2..5))
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| invalid("not an HTTP reply"))?;
    let (mut length, mut chunked, mut retry_after, mut location) = (None, false, None, None);
    loop {
        line.clear();
        if lines.read_line(&mut line)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let Some((name, value)) = line.trim_end().split_once(':') else {
            if line.trim_end().is_empty() {
                break;
            }
            return Err(invalid("a malformed header"));
        };
        let value = value.trim();
        match name.to_ascii_lowercase().as_str() {
            "content-length" => {
                length = Some(value.parse::<u64>().map_err(|_| invalid("a malformed length"))?);
            }
            "transfer-encoding" => chunked = value.eq_ignore_ascii_case("chunked"),
            "retry-after" => retry_after = value.parse().ok(),
            "location" => location = Some(value.to_owned()),
            _ => {}
        }
    }
    Ok(Head { status, length, chunked, retry_after, location })
}

fn read_body(input: &mut impl BufRead, head: &Head) -> io::Result<Vec<u8>> {
    let mut body = Vec::new();
    match (head.status, head.chunked, head.length) {
        (204 | 304, ..) => {}
        (_, true, _) => read_chunks(input, &mut body)?,
        (_, _, Some(length)) if length > MAX_BODY => {
            return Err(invalid("the reply is too large"));
        }
        (_, _, Some(length)) => {
            body.resize(length as usize, 0);
            input.read_exact(&mut body)?;
        }
        _ => {
            input.take(MAX_BODY).read_to_end(&mut body)?;
        }
    }
    Ok(body)
}

fn read_chunks(input: &mut impl BufRead, body: &mut Vec<u8>) -> io::Result<()> {
    loop {
        let mut line = String::new();
        input.take(128).read_line(&mut line)?;
        let size = line.split(';').next().unwrap_or("").trim();
        let size = u64::from_str_radix(size, 16).map_err(|_| invalid("a malformed chunk"))?;
        if size > MAX_BODY - body.len() as u64 {
            return Err(invalid("the reply is too large"));
        }
        if size == 0 {
            return Ok(());
        }
        let start = body.len();
        body.resize(start + size as usize, 0);
        input.read_exact(&mut body[start..])?;
        input.read_exact(&mut [0; 2])?;
    }
}

/// Percent-encodes a value for a query string or form.
pub fn encode(text: &str) -> String {
    text.bytes().fold(String::new(), |mut out, byte| {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char);
            }
            _ => out += &format!("%{byte:02X}"),
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &[u8]) -> io::Result<Reply> {
        let mut input = BufReader::new(text);
        let head = read_head(&mut input)?;
        let body = read_body(&mut input, &head)?;
        Ok(Reply { status: head.status, retry_after: head.retry_after, body })
    }

    #[test]
    fn reads_each_kind_of_body() {
        let sized = parse(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabcdef").unwrap();
        assert_eq!((sized.status, sized.body), (200, b"abc".to_vec()));
        let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;x\r\nde\r\n0\r\n\r\n";
        assert_eq!(parse(chunked).unwrap().body, b"abcde");
        assert_eq!(parse(b"HTTP/1.1 200 OK\r\n\r\nrest").unwrap().body, b"rest");
        let busy =
            parse(b"HTTP/1.1 429 No\r\nretry-after: 7\r\nContent-Length: 0\r\n\r\n").unwrap();
        assert_eq!((busy.status, busy.retry_after), (429, Some(7)));
        assert!(parse(b"HTTP/1.1 204 No Content\r\n\r\n").unwrap().body.is_empty());
    }

    #[test]
    fn only_a_server_with_a_certificate_counts() {
        for answer in [&b""[..], b"HTTP/1.1 302 Found\r\nLocation: http://login.example/\r\n\r\n"] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let (mut visitor, _) = listener.accept().unwrap();
            visitor.write_all(answer).unwrap();
            visitor.shutdown(std::net::Shutdown::Write).unwrap();
            assert!(secure("api.spotify.com", stream).is_err());
        }
    }

    #[test]
    fn refuses_bad_replies() {
        for bad in [
            &b"hello"[..],
            b"HTTP/1.1 200 OK\r\nContent-Length: 99999999999\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nabc",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nffffffffffffffff\r\n",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Length: 5",
        ] {
            assert!(parse(bad).is_err());
        }
    }

    #[test]
    fn refuses_unsafe_addresses() {
        assert_eq!(split("https://i.scdn.co/image/a?b=c").unwrap(), ("i.scdn.co", "/image/a?b=c"));
        assert_eq!(split("https://a.b").unwrap(), ("a.b", "/"));
        for bad in
            ["http://a.b/", "https:///x", "https://a.b/ x", "https://a@b/", "https://a.b/\r\nX: y"]
        {
            assert!(split(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn everything_unusual_is_encoded() {
        let text = "a b&c=d/é+%";
        assert_eq!(encode(text), "a%20b%26c%3Dd%2F%C3%A9%2B%25");
    }

    #[test]
    #[ignore = "uses the network"]
    fn reaches_spotify_over_verified_tls() {
        let get = |url| send(&Request { method: Method::Get, url, token: None, body: None });
        assert_eq!(get("https://api.spotify.com/v1/me").unwrap().status, 401);
        assert!(get("https://expired.badssl.com/").is_err());
        assert!(get("https://wrong.host.badssl.com/").is_err());
    }
}
