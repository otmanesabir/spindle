//! A WebSocket client for Soloist's local control API.
//!
//! It only ever talks to 127.0.0.1, so there is no TLS and masking is a formality.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::time::Duration;

const MAX_MESSAGE: usize = 4 << 20;
const MASK: [u8; 4] = *b"spin";

const TEXT: u8 = 1;
const CLOSE: u8 = 8;
const PING: u8 = 9;
const PONG: u8 = 10;

pub struct Sender(TcpStream);

pub struct Receiver {
    input: BufReader<TcpStream>,
    output: TcpStream,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub fn connect(address: SocketAddr) -> io::Result<(Sender, Receiver)> {
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(3))?;
    stream.set_nodelay(true)?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    write!(
        stream,
        "GET / HTTP/1.1\r\nHost: {address}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: c3BpbmRsZXNwaW5kbGUhIQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    )?;
    let mut input = BufReader::new(stream.try_clone()?);
    let mut head = (&mut input).take(8192);
    let mut line = String::new();
    head.read_line(&mut line)?;
    if !line.starts_with("HTTP/1.1 101") {
        return Err(invalid("the player refused the connection"));
    }
    while line.trim_end() != "" {
        line.clear();
        if head.read_line(&mut line)? == 0 {
            return Err(invalid("the player's reply was cut short"));
        }
    }
    stream.set_read_timeout(None)?;
    Ok((Sender(stream.try_clone()?), Receiver { input, output: stream }))
}

fn send(stream: &mut TcpStream, kind: u8, payload: &[u8]) -> io::Result<()> {
    let mut frame = vec![0x80 | kind];
    match payload.len() {
        length @ 0..126 => frame.push(0x80 | length as u8),
        length @ 126..65536 => {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(length as u16).to_be_bytes());
        }
        length => {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(length as u64).to_be_bytes());
        }
    }
    frame.extend_from_slice(&MASK);
    frame.extend(payload.iter().zip(MASK.iter().cycle()).map(|(byte, mask)| byte ^ mask));
    stream.write_all(&frame)
}

impl Sender {
    pub fn send(&mut self, text: &str) -> io::Result<()> {
        send(&mut self.0, TEXT, text.as_bytes())
    }

    pub fn close(&self) {
        let _ = self.0.shutdown(Shutdown::Both);
    }
}

impl Receiver {
    /// Waits for the next text message, answering pings on the way.
    pub fn receive(&mut self) -> io::Result<String> {
        let mut message = Vec::new();
        loop {
            let mut head = [0; 2];
            self.input.read_exact(&mut head)?;
            let kind = head[0] & 15;
            let last = head[0] & 0x80 != 0;
            let length = match head[1] {
                126 => {
                    let mut size = [0; 2];
                    self.input.read_exact(&mut size)?;
                    u64::from(u16::from_be_bytes(size))
                }
                127 => {
                    let mut size = [0; 8];
                    self.input.read_exact(&mut size)?;
                    u64::from_be_bytes(size)
                }
                size @ 0..126 => u64::from(size),
                _ => return Err(invalid("a server must not mask its messages")),
            };
            if length > (MAX_MESSAGE - message.len()) as u64 {
                return Err(invalid("a message was too large"));
            }
            let start = message.len();
            let mut control = Vec::new();
            let target = if kind >= CLOSE { &mut control } else { &mut message };
            target.resize(target.len() + length as usize, 0);
            let from = if kind >= CLOSE { 0 } else { start };
            self.input.read_exact(&mut target[from..])?;
            match kind {
                CLOSE => return Err(io::ErrorKind::ConnectionAborted.into()),
                PING => send(&mut self.output, PONG, &control)?,
                PONG => {}
                _ if last => {
                    return String::from_utf8(message).map_err(|_| invalid("not text"));
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    fn serve(reply: Vec<u8>) -> (SocketAddr, thread::JoinHandle<Vec<u8>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut input = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            while line != "\r\n" {
                line.clear();
                input.read_line(&mut line).unwrap();
            }
            stream.write_all(b"HTTP/1.1 101 Switching Protocols\r\nX: y\r\n\r\n").unwrap();
            stream.write_all(&reply).unwrap();
            stream.shutdown(Shutdown::Write).unwrap();
            let mut sent = Vec::new();
            input.read_to_end(&mut sent).unwrap();
            sent
        });
        (address, server)
    }

    #[test]
    fn joins_fragments_and_answers_pings() {
        let long = "x".repeat(300);
        let mut reply = b"\x01\x03abc\x89\x02hi\x80\x03def".to_vec();
        reply.extend_from_slice(&[0x81, 126, 1, 44]);
        reply.extend_from_slice(long.as_bytes());
        let (address, server) = serve(reply);
        let (mut sender, mut receiver) = connect(address).unwrap();
        assert_eq!(receiver.receive().unwrap(), "abcdef");
        assert_eq!(receiver.receive().unwrap(), long);
        sender.send("ok").unwrap();
        assert!(receiver.receive().is_err());
        sender.close();
        let sent = server.join().unwrap();
        let unmask = |b: &[u8]| -> Vec<u8> {
            b.iter().zip(MASK.iter().cycle()).map(|(a, m)| a ^ m).collect()
        };
        assert_eq!((sent[0], sent[1], unmask(&sent[6..8])), (0x8A, 0x82, b"hi".to_vec()));
        assert_eq!((sent[8], sent[9], unmask(&sent[14..16])), (0x81, 0x82, b"ok".to_vec()));
    }

    #[test]
    fn refuses_oversized_and_masked_messages() {
        for reply in [vec![0x81, 127, 0, 0, 0, 1, 0, 0, 0, 0], vec![0x81, 0x81, 0, 0, 0, 0, 1]] {
            let (address, _server) = serve(reply);
            let (_sender, mut receiver) = connect(address).unwrap();
            assert_eq!(receiver.receive().unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
    }
}
