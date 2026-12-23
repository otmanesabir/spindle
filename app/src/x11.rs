//! The part of the X11 protocol needed to show a window and read taps.

use crate::draw::{Canvas, Rect};
use std::io::{self, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

const EXPOSE: u8 = 12;
const BUTTON_PRESS: u8 = 4;
const BUTTON_RELEASE: u8 = 5;
const VISIBILITY: u8 = 15;
const CONFIGURE: u8 = 22;
const CLIENT_MESSAGE: u8 = 33;

const PRESS_MASK: u32 = 1 << 2;
const RELEASE_MASK: u32 = 1 << 3;
const EXPOSE_MASK: u32 = 1 << 15;
const VISIBILITY_MASK: u32 = 1 << 16;
const STRUCTURE_MASK: u32 = 1 << 17;

const ATOM_ATOM: u32 = 4;
const ATOM_STRING: u32 = 31;
const ATOM_WM_NAME: u32 = 39;

/// Requests are capped at 256 KiB; this leaves room for the header.
const STRIP_BYTES: usize = 200 * 1024;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Press(i32, i32),
    Release(i32, i32),
    Resize(i32, i32),
    Redraw,
    /// Whether any part of the window can be seen.
    Visible(bool),
    Close,
}

pub struct Window {
    stream: UnixStream,
    window: u32,
    context: u32,
    depth: u8,
    bytes: usize,
    pub width: i32,
    pub height: i32,
}

pub struct Events {
    input: BufReader<UnixStream>,
    delete: u32,
}

struct Message(Vec<u8>);

impl Message {
    fn new(kind: u8, detail: u8) -> Self {
        Message(vec![kind, detail, 0, 0])
    }

    fn long(mut self, value: u32) -> Self {
        self.0.extend_from_slice(&value.to_le_bytes());
        self
    }

    fn short(mut self, value: i32) -> Self {
        self.0.extend_from_slice(&(value as u16).to_le_bytes());
        self
    }

    fn bytes(mut self, value: &[u8]) -> Self {
        self.0.extend_from_slice(value);
        self
    }

    fn send(mut self, mut to: &UnixStream) -> io::Result<()> {
        self.0.resize(self.0.len().next_multiple_of(4), 0);
        let length = (self.0.len() / 4) as u16;
        self.0[2..4].copy_from_slice(&length.to_le_bytes());
        to.write_all(&self.0)
    }
}

fn failed(message: &str) -> io::Error {
    io::Error::other(message)
}

fn short(data: &[u8], at: usize) -> u16 {
    data.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
}

fn long(data: &[u8], at: usize) -> u32 {
    u32::from(short(data, at)) | u32::from(short(data, at + 2)) << 16
}

pub fn open(title: &str) -> io::Result<(Window, Events)> {
    let display = std::env::var("DISPLAY").unwrap_or(":0".into());
    let number = display.trim_start_matches(':').split('.').next().unwrap_or("0");
    let stream = UnixStream::connect(format!("/tmp/.X11-unix/X{number}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    (&stream).write_all(&[b'l', 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0])?;
    let mut input = BufReader::new(stream.try_clone()?);
    let mut head = [0; 8];
    input.read_exact(&mut head)?;
    let mut setup = vec![0; usize::from(short(&head, 6)) * 4];
    input.read_exact(&mut setup)?;
    if head[0] != 1 {
        return Err(failed("the screen refused the connection"));
    }
    let base = long(&setup, 4);
    let formats = 32 + usize::from(short(&setup, 16)).next_multiple_of(4);
    let format_count = usize::from(setup.get(21).copied().unwrap_or(0));
    let screen = formats + format_count * 8;
    let root = long(&setup, screen);
    let (width, height) =
        (i32::from(short(&setup, screen + 20)), i32::from(short(&setup, screen + 22)));
    let depth = setup.get(screen + 38).copied().unwrap_or(0);
    let bits = (0..format_count)
        .map(|index| formats + index * 8)
        .find(|&at| setup.get(at) == Some(&depth))
        .and_then(|at| setup.get(at + 1).copied())
        .unwrap_or(0);
    if !matches!(bits, 8 | 32) || width == 0 || height == 0 {
        return Err(failed("the screen format is not supported"));
    }

    let (window, context) = (base, base + 1);
    Message::new(1, 0)
        .long(window)
        .long(root)
        .short(0)
        .short(0)
        .short(width)
        .short(height)
        .short(0)
        .short(1)
        .long(0)
        .long(1 << 11)
        .long(PRESS_MASK | RELEASE_MASK | EXPOSE_MASK | VISIBILITY_MASK | STRUCTURE_MASK)
        .send(&stream)?;
    let mut atom = |name: &str| -> io::Result<u32> {
        Message::new(16, 0)
            .short(name.len() as i32)
            .short(0)
            .bytes(name.as_bytes())
            .send(&stream)?;
        loop {
            let mut reply = [0; 32];
            input.read_exact(&mut reply)?;
            match reply[0] {
                0 => return Err(failed("the screen rejected a request")),
                1 => return Ok(long(&reply, 8)),
                _ => {}
            }
        }
    };
    let (protocols, delete) = (atom("WM_PROTOCOLS")?, atom("WM_DELETE_WINDOW")?);
    Message::new(18, 0)
        .long(window)
        .long(ATOM_WM_NAME)
        .long(ATOM_STRING)
        .long(8)
        .long(title.len() as u32)
        .bytes(title.as_bytes())
        .send(&stream)?;
    Message::new(18, 0)
        .long(window)
        .long(protocols)
        .long(ATOM_ATOM)
        .long(32)
        .long(1)
        .long(delete)
        .send(&stream)?;
    Message::new(55, 0).long(context).long(window).long(0).send(&stream)?;
    Message::new(8, 0).long(window).send(&stream)?;
    stream.set_read_timeout(None)?;
    let bytes = usize::from(bits / 8);
    Ok((Window { stream, window, context, depth, bytes, width, height }, Events { input, delete }))
}

impl Window {
    pub fn hide(&self) -> io::Result<()> {
        Message::new(10, 0).long(self.window).send(&self.stream)
    }

    /// Brings the window back in front of everything else.
    pub fn raise(&self) -> io::Result<()> {
        self.hide()?;
        Message::new(8, 0).long(self.window).send(&self.stream)
    }

    pub fn show(&self, canvas: &Canvas, area: Rect) -> io::Result<()> {
        // The touch areas of buttons near an edge reach past it.
        let area = canvas.clip(area);
        let line = (area.w as usize * self.bytes).next_multiple_of(4);
        if area.w <= 0 || area.h <= 0 {
            return Ok(());
        }
        let strip = (STRIP_BYTES / line).max(1) as i32;
        for top in (area.y..area.bottom()).step_by(strip as usize) {
            let height = strip.min(area.bottom() - top);
            let mut data = Vec::with_capacity(line * height as usize);
            for y in top..top + height {
                let start = (y * canvas.width + area.x) as usize;
                let row = &canvas.pixels[start..start + area.w as usize];
                match self.bytes {
                    1 => data.extend_from_slice(row),
                    _ => data.extend(row.iter().flat_map(|&shade| [shade, shade, shade, 0])),
                }
                data.resize(data.len().next_multiple_of(4), 0);
            }
            Message::new(72, 2)
                .long(self.window)
                .long(self.context)
                .short(area.w)
                .short(height)
                .short(area.x)
                .short(top)
                .bytes(&[0, self.depth, 0, 0])
                .bytes(&data)
                .send(&self.stream)?;
        }
        Ok(())
    }
}

impl Events {
    pub fn next(&mut self) -> io::Result<Event> {
        loop {
            let mut event = [0; 32];
            self.input.read_exact(&mut event)?;
            let at = |offset| i32::from(short(&event, offset) as i16);
            match event[0] & 0x7F {
                1 => {
                    let mut rest = vec![0; long(&event, 4) as usize * 4];
                    self.input.read_exact(&mut rest)?;
                }
                BUTTON_PRESS if event[1] == 1 => return Ok(Event::Press(at(24), at(26))),
                BUTTON_RELEASE if event[1] == 1 => return Ok(Event::Release(at(24), at(26))),
                EXPOSE if short(&event, 16) == 0 => return Ok(Event::Redraw),
                VISIBILITY => return Ok(Event::Visible(event[8] != 2)),
                CONFIGURE => return Ok(Event::Resize(at(20).max(1), at(22).max(1))),
                CLIENT_MESSAGE if long(&event, 12) == self.delete => return Ok(Event::Close),
                _ => {}
            }
        }
    }
}
