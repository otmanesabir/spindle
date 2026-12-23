//! The connection that carries sound from Soloist's process to Spindle.
//!
//! Every message is a little-endian `u32` kind and `u32` length, then the payload.

use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::sync::Mutex;

pub const SOCKET_VAR: &str = "SPINDLE_AUDIO_SOCKET";

pub const FORMAT: u32 = 1;
pub const PCM: u32 = 2;
pub const CORK: u32 = 3;
pub const UNCORK: u32 = 4;
pub const FLUSH: u32 = 5;

/// Reply: this many bytes of `PCM` payload have reached the audio system.
pub const PLAYED: u32 = 1;
/// Reply: microseconds between the audio system taking a sample and it being heard.
pub const LATENCY: u32 = 2;

pub struct Link {
    socket: UnixStream,
    sending: Mutex<()>,
}

impl Link {
    pub fn connect() -> io::Result<Self> {
        let path = std::env::var_os(SOCKET_VAR)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no Spindle audio socket"))?;
        Ok(Self { socket: UnixStream::connect(path)?, sending: Mutex::new(()) })
    }

    /// Two threads send, so a whole message goes out under one lock.
    pub fn send(&self, kind: u32, payload: &[u8]) -> io::Result<()> {
        let mut message = Vec::with_capacity(8 + payload.len());
        message.extend_from_slice(&kind.to_le_bytes());
        message.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        message.extend_from_slice(payload);
        let _sending = self.sending.lock().unwrap();
        (&self.socket).write_all(&message)
    }

    pub fn receive(&self) -> io::Result<(u32, u32)> {
        let mut reply = [0; 8];
        (&self.socket).read_exact(&mut reply)?;
        let word = |at: usize| u32::from_le_bytes(reply[at..at + 4].try_into().unwrap());
        Ok((word(0), word(4)))
    }

    pub fn close(&self) {
        let _ = self.socket.shutdown(Shutdown::Both);
    }
}
