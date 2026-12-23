//! The connection that carries sound from Soloist's process to Spindle.
//!
//! Every message is a little-endian `u32` kind and `u32` length, then the payload.

use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::time::Duration;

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

/// An app that takes this long to make room for a message is stuck.
const PATIENCE: Duration = Duration::from_secs(2);

pub struct Link(UnixStream);

pub fn header(kind: u32, size: usize) -> [u8; 8] {
    let mut header = [0; 8];
    header[..4].copy_from_slice(&kind.to_le_bytes());
    header[4..].copy_from_slice(&(size as u32).to_le_bytes());
    header
}

impl Link {
    pub fn connect() -> io::Result<Self> {
        let path = std::env::var_os(SOCKET_VAR)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no Spindle audio socket"))?;
        let socket = UnixStream::connect(path)?;
        socket.set_write_timeout(Some(PATIENCE))?;
        Ok(Self(socket))
    }

    pub fn send(&self, message: &[u8]) -> io::Result<()> {
        (&self.0).write_all(message)
    }

    pub fn receive(&self) -> io::Result<(u32, u32)> {
        let mut reply = [0; 8];
        (&self.0).read_exact(&mut reply)?;
        let word = |at: usize| u32::from_le_bytes(reply[at..at + 4].try_into().unwrap());
        Ok((word(0), word(4)))
    }

    pub fn close(&self) {
        let _ = self.0.shutdown(Shutdown::Both);
    }
}
