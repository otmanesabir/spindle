//! The part of the X11 protocol needed to show a window and read taps.

use crate::draw::{Canvas, Rect, rect};
use std::collections::VecDeque;
use std::io::{self, BufReader, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::time::Duration;

const EXPOSE: u8 = 12;
const DESTROYED: u8 = 17;
const UNMAPPED: u8 = 18;
const MAPPED: u8 = 19;
const PROPERTY: u8 = 28;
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
const CHILDREN_MASK: u32 = 1 << 19;
const PROPERTY_MASK: u32 = 1 << 22;

const ATOM_ATOM: u32 = 4;
const ATOM_STRING: u32 = 31;
const ATOM_WINDOW: u32 = 33;
const ATOM_WM_NAME: u32 = 39;
const ATOM_WM_TRANSIENT_FOR: u32 = 68;

/// How long the screen may take to answer.
const ANSWER: Duration = Duration::from_secs(10);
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
    /// How far down the window its visible part begins.
    pub down: i32,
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

/// A connection to the screen.
pub struct Connection {
    stream: UnixStream,
    input: BufReader<UnixStream>,
    /// Events that came while an answer was awaited.
    waiting: VecDeque<[u8; 32]>,
    /// Counts the requests, as the screen does. An answer or error names the one it is for.
    sent: u16,
    base: u32,
    root: u32,
    width: i32,
    height: i32,
    depth: u8,
    bytes: usize,
}

/// What the screen says about a window of another program.
pub struct Other {
    pub title: String,
    pub area: Rect,
    pub shown: bool,
}

impl Connection {
    pub fn open() -> io::Result<Self> {
        let display = std::env::var("DISPLAY").unwrap_or(":0".into());
        let number = display.trim_start_matches(':').split('.').next().unwrap_or("0");
        let stream = UnixStream::connect(format!("/tmp/.X11-unix/X{number}"))?;
        stream.set_read_timeout(Some(ANSWER))?;
        (&stream).write_all(&[b'l', 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0])?;
        let mut input = BufReader::new(stream.try_clone()?);
        let mut head = [0; 8];
        input.read_exact(&mut head)?;
        let mut setup = vec![0; usize::from(short(&head, 6)) * 4];
        input.read_exact(&mut setup)?;
        if head[0] != 1 {
            return Err(failed("the screen refused the connection"));
        }
        let formats = 32 + usize::from(short(&setup, 16)).next_multiple_of(4);
        let format_count = usize::from(setup.get(21).copied().unwrap_or(0));
        let screen = formats + format_count * 8;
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
        Ok(Connection {
            stream,
            input,
            waiting: VecDeque::new(),
            sent: 0,
            base: long(&setup, 4),
            root: long(&setup, screen),
            width,
            height,
            depth,
            bytes: usize::from(bits / 8),
        })
    }

    fn send(&mut self, message: Message) -> io::Result<()> {
        self.sent = self.sent.wrapping_add(1);
        message.send(&self.stream)
    }

    /// Nothing if the screen rejects the request, such as when a window has just gone.
    fn ask(&mut self, message: Message) -> io::Result<Option<Vec<u8>>> {
        self.send(message)?;
        self.stream.set_read_timeout(Some(ANSWER))?;
        let answer = loop {
            let mut reply = [0; 32];
            self.input.read_exact(&mut reply)?;
            match reply[0] {
                0 if short(&reply, 2) == self.sent => break None,
                // An earlier request that needs no answer, for a window that has gone.
                0 => {}
                1 => {
                    let mut reply = reply.to_vec();
                    let more = long(&reply, 4) as usize * 4;
                    reply.resize(32 + more, 0);
                    self.input.read_exact(&mut reply[32..])?;
                    break Some(reply);
                }
                _ => self.waiting.push_back(reply),
            }
        };
        self.stream.set_read_timeout(None)?;
        Ok(answer)
    }

    fn atom(&mut self, name: &str) -> io::Result<u32> {
        let message = Message::new(16, 0).short(name.len() as i32).short(0).bytes(name.as_bytes());
        let answer = self.ask(message)?.ok_or_else(|| failed("the screen rejected a name"))?;
        Ok(long(&answer, 8))
    }

    fn window(
        mut self,
        title: &str,
        area: Rect,
        over: Option<(u32, i32)>,
    ) -> io::Result<(Window, Events)> {
        let (window, context) = (self.base, self.base + 1);
        let create = Message::new(1, 0)
            .long(window)
            .long(self.root)
            .short(area.x)
            .short(area.y)
            .short(area.w)
            .short(area.h)
            .short(0)
            .short(1)
            .long(0)
            .long(1 << 11)
            .long(PRESS_MASK | RELEASE_MASK | EXPOSE_MASK | VISIBILITY_MASK | STRUCTURE_MASK);
        self.send(create)?;
        let (protocols, delete) = (self.atom("WM_PROTOCOLS")?, self.atom("WM_DELETE_WINDOW")?);
        let set = |name, kind, size: u32, count| {
            Message::new(18, 0).long(window).long(name).long(kind).long(size).long(count)
        };
        let name = set(ATOM_WM_NAME, ATOM_STRING, 8, title.len() as u32);
        self.send(name.bytes(title.as_bytes()))?;
        self.send(set(protocols, ATOM_ATOM, 32, 1).long(delete))?;
        if let Some((owner, down)) = over {
            self.send(set(ATOM_WM_TRANSIENT_FOR, ATOM_WINDOW, 32, 1).long(owner))?;
            let shape = Message::new(98, 0).short(5).short(0).bytes(b"SHAPE");
            let shape = self
                .ask(shape)?
                .filter(|answer| answer[8] == 1)
                .ok_or_else(|| failed("the screen cannot show part of a window"))?;
            let cut = Message::new(shape[9], 1)
                .long(0)
                .long(window)
                .long(0)
                .short(0)
                .short(down)
                .short(area.w)
                .short(area.h - down);
            self.send(cut)?;
        }
        self.send(Message::new(55, 0).long(context).long(window).long(0))?;
        self.send(Message::new(8, 0).long(window))?;
        self.stream.set_read_timeout(None)?;
        let window = Window {
            stream: self.stream,
            window,
            context,
            depth: self.depth,
            bytes: self.bytes,
            width: area.w,
            height: area.h,
            down: over.map_or(0, |(_, down)| down),
        };
        Ok((window, Events { input: self.input, delete }))
    }

    /// Asks to hear about every window that comes, goes or moves. Gives those already there.
    pub fn watch(&mut self) -> io::Result<Vec<u32>> {
        self.hear(self.root, CHILDREN_MASK)?;
        let answer = self.ask(Message::new(15, 0).long(self.root))?.unwrap_or_default();
        Ok((0..usize::from(short(&answer, 16))).map(|at| long(&answer, 32 + 4 * at)).collect())
    }

    /// Asks to hear when a window gets another title.
    pub fn watch_title(&mut self, window: u32) -> io::Result<()> {
        self.hear(window, PROPERTY_MASK)
    }

    fn hear(&mut self, window: u32, mask: u32) -> io::Result<()> {
        self.send(Message::new(2, 0).long(window).long(1 << 11).long(mask))
    }

    /// Waits for the next window that has changed.
    pub fn changed(&mut self) -> io::Result<u32> {
        loop {
            let event = match self.waiting.pop_front() {
                Some(event) => event,
                None => {
                    let mut event = [0; 32];
                    self.input.read_exact(&mut event)?;
                    event
                }
            };
            match event[0] & 0x7F {
                DESTROYED | UNMAPPED | MAPPED | CONFIGURE => return Ok(long(&event, 8)),
                PROPERTY if long(&event, 8) == ATOM_WM_NAME => return Ok(long(&event, 4)),
                _ => {}
            }
        }
    }

    pub fn look(&mut self, window: u32) -> io::Result<Option<Other>> {
        let Some(area) = self.area(window)? else { return Ok(None) };
        let Some(state) = self.ask(Message::new(3, 0).long(window))? else { return Ok(None) };
        let title = Message::new(20, 0).long(window).long(ATOM_WM_NAME).long(0).long(0).long(256);
        let Some(title) = self.ask(title)? else { return Ok(None) };
        let length = (long(&title, 16) as usize).min(title.len() - 32);
        Ok(Some(Other {
            title: String::from_utf8_lossy(&title[32..32 + length]).into_owned(),
            area,
            shown: state.get(26) == Some(&2),
        }))
    }

    /// The size of the whole screen, which changes when the Kindle is turned.
    pub fn screen(&mut self) -> io::Result<Rect> {
        self.area(self.root)?.ok_or_else(|| failed("the screen has no size"))
    }

    fn area(&mut self, window: u32) -> io::Result<Option<Rect>> {
        let answer = self.ask(Message::new(14, 0).long(window))?;
        Ok(answer.map(|answer| {
            let at = |offset| i32::from(short(&answer, offset) as i16);
            rect(at(12), at(14), at(16), at(18))
        }))
    }
}

/// A window that covers the whole screen.
pub fn open(title: &str) -> io::Result<(Window, Events)> {
    let screen = Connection::open()?;
    let whole = rect(0, 0, screen.width, screen.height);
    screen.window(title, whole, None)
}

/// A window that belongs to the one below it, and of which only what lies below `down` shows.
pub fn open_over(title: &str, area: Rect, owner: u32, down: i32) -> io::Result<(Window, Events)> {
    Connection::open()?.window(title, area, Some((owner, down)))
}

/// Closes the window too.
impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }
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
                .short(self.down + top)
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
