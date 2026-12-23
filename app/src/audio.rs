//! Receives sound from the bridge and feeds the Kindle's own GStreamer.
//!
//! The Kindle's sink process runs only while there is sound, so the device can sleep when paused.

use crate::kindle::end_with_us;
use crate::port;
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

const FORMAT: u32 = 1;
const PCM: u32 = 2;
const CORK: u32 = 3;
const FLUSH: u32 = 5;
const PLAYED: u32 = 1;
const LATENCY: u32 = 2;

const MAX_MESSAGE: usize = 1 << 20;
/// Small enough that pausing is quick, large enough to ride out a busy moment.
const PIPE_BYTES: i32 = 16 * 1024;
const SINK_BUFFER: Duration = Duration::from_millis(300);
/// A sink that takes nothing for this long is stuck. It normally asks again within half a second.
const STUCK: Duration = Duration::from_secs(3);
/// How long the sink stays open after a pause.
const IDLE: Duration = Duration::from_secs(20);
/// A sink that dies this many times without lasting in between is treated as missing headphones.
const MAX_FAILURES: u32 = 3;
const LASTING: Duration = Duration::from_secs(1);

/// When Spotify's player last sent sound, in seconds after `started`.
static HEARD: AtomicU32 = AtomicU32::new(0);

fn started() -> Instant {
    static STARTED: OnceLock<Instant> = OnceLock::new();
    *STARTED.get_or_init(Instant::now)
}

/// When there was last any sound to play. It can say that it plays and send none.
pub fn heard() -> Instant {
    started() + Duration::from_secs(HEARD.load(Relaxed).into())
}

#[derive(Debug, PartialEq)]
pub enum Sound {
    /// The Kindle would not take the sound, usually because no headphones are connected.
    Refused,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    Kindle,
    /// Raw 16-bit sound, for tests.
    File(PathBuf),
}

/// Which program takes the sound.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// The Kindle's own, for Bluetooth.
    Mixer,
    /// The one for sound cards. The mixer does not notice a card on the USB-C port.
    Card(u32),
}

struct Sink {
    way: Way,
    since: Instant,
    child: Option<Child>,
    pipe: Box<dyn Write + Send>,
}

/// The way into the sink, which gives up instead of waiting for ever.
struct Pipe(ChildStdin);

impl Write for Pipe {
    fn write(&mut self, sound: &[u8]) -> io::Result<usize> {
        #[repr(C)]
        struct Waiting {
            file: i32,
            wanted: i16,
            found: i16,
        }
        unsafe extern "C" {
            fn poll(files: *mut Waiting, count: std::ffi::c_ulong, milliseconds: i32) -> i32;
        }
        const ROOM: i16 = 4;
        let mut waiting = Waiting { file: self.0.as_raw_fd(), wanted: ROOM, found: 0 };
        // SAFETY: the pointer is to one valid entry, as the count says.
        match unsafe { poll(&mut waiting, 1, STUCK.as_millis() as i32) } {
            0 => Err(io::ErrorKind::TimedOut.into()),
            _ => self.0.write(sound),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn way() -> Way {
    port::card().map_or(Way::Mixer, Way::Card)
}

fn mixer(rate: u32, channels: u32) -> Command {
    let form = format!(
        "audio/x-raw-int,endianness=1234,signed=true,width=16,depth=16,\
         rate={rate},channels={channels}"
    );
    let buffer = format!("buffer-time={}", SINK_BUFFER.as_micros());
    let mut command = Command::new("gst-launch-0.10");
    command.args(["-q", "fdsrc", "fd=0", "blocksize=16384", "!"]);
    command.args([&form, "!", "mixersink", &buffer]);
    command
}

/// Newer Kindles have only this version. Its queue would hold a second of sound if it could.
fn newer_mixer(rate: u32, channels: u32) -> Command {
    let form =
        format!("audio/x-raw,format=S16LE,layout=interleaved,rate={rate},channels={channels}");
    let mut command = Command::new("gst-launch-1.0");
    command.args(["-q", "fdsrc", "fd=0", "blocksize=16384", "!", &form, "!"]);
    command.args(["queue", "max-size-buffers=2", "!", "mixersink"]);
    command
}

fn card(number: u32, rate: u32, channels: u32) -> Command {
    let mut command = Command::new("aplay");
    command.args(["-q", "-t", "raw", "-f", "S16_LE"]);
    command.args(["-D", &format!("plughw:{number},0"), "-r", &rate.to_string()]);
    command.args(["-c", &channels.to_string()]);
    command.args(["-B", &SINK_BUFFER.as_micros().to_string()]);
    command
}

impl Output {
    fn open(&self, way: Way, rate: u32, channels: u32) -> io::Result<Sink> {
        if let Output::File(path) = self {
            let file = std::fs::File::options().create(true).append(true).open(path)?;
            return Ok(Sink { way, since: Instant::now(), child: None, pipe: Box::new(file) });
        }
        let start = |mut command: Command| {
            command.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
            end_with_us(&mut command).spawn()
        };
        let mut child = match way {
            Way::Mixer => start(mixer(rate, channels)).or_else(|error| match error.kind() {
                io::ErrorKind::NotFound => start(newer_mixer(rate, channels)),
                _ => Err(error),
            })?,
            Way::Card(number) => start(card(number, rate, channels))?,
        };
        let pipe = child.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
        prepare(&pipe);
        Ok(Sink { way, since: Instant::now(), child: Some(child), pipe: Box::new(Pipe(pipe)) })
    }
}

fn prepare(pipe: &impl AsRawFd) {
    unsafe extern "C" {
        fn fcntl(fd: i32, command: i32, ...) -> i32;
    }
    const F_SETFL: i32 = 4;
    const O_WRONLY_NONBLOCK: i32 = 0o4001;
    const F_SETPIPE_SZ: i32 = 1031;
    // SAFETY: the descriptor is open for both calls and the arguments are plain integers.
    unsafe {
        fcntl(pipe.as_raw_fd(), F_SETPIPE_SZ, PIPE_BYTES);
        fcntl(pipe.as_raw_fd(), F_SETFL, O_WRONLY_NONBLOCK);
    }
}

impl Drop for Sink {
    fn drop(&mut self) {
        self.pipe = Box::new(io::sink());
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub fn listen(path: &Path, output: Output, events: Sender<Sound>) -> io::Result<()> {
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    thread::Builder::new().name("audio".into()).spawn(move || {
        for link in listener.incoming() {
            let Ok(link) = link else {
                // Usually too many open files, which does not get better by asking again at once.
                thread::sleep(Duration::from_secs(1));
                continue;
            };
            let (output, events) = (output.clone(), events.clone());
            let _ = thread::Builder::new()
                .name("audio-stream".into())
                .spawn(move || serve(&link, &output, &events));
        }
    })?;
    Ok(())
}

fn word(data: &[u8], at: usize) -> u32 {
    data.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn reply(mut link: &UnixStream, kind: u32, value: u32) -> io::Result<()> {
    let mut message = [0; 8];
    message[..4].copy_from_slice(&kind.to_le_bytes());
    message[4..].copy_from_slice(&value.to_le_bytes());
    link.write_all(&message)
}

fn serve(mut link: &UnixStream, output: &Output, events: &Sender<Sound>) -> io::Result<()> {
    let mut sink: Option<Sink> = None;
    let mut form = (44_100, 2);
    let mut failures = 0;
    let mut quiet_since: Option<Instant> = None;
    // Where the sound goes until the next pause, so that it never moves by itself.
    let mut bound: Option<Way> = None;
    let mut body = Vec::new();
    loop {
        // Without sound, wake up in time to close the sink.
        let wait = match (&sink, quiet_since) {
            (Some(_), Some(since)) => Some(IDLE.saturating_sub(since.elapsed()).max(TICK)),
            _ => None,
        };
        link.set_read_timeout(wait)?;
        let mut head = [0; 8];
        match link.read(&mut head[..1]) {
            Ok(0) => return Ok(()),
            Ok(_) => {}
            Err(error) if timed_out(&error) => {
                sink = None;
                continue;
            }
            Err(error) => return Err(error),
        }
        link.set_read_timeout(None)?;
        link.read_exact(&mut head[1..])?;
        let size = word(&head, 4) as usize;
        if size > MAX_MESSAGE {
            return Err(io::ErrorKind::InvalidData.into());
        }
        body.resize(size, 0);
        link.read_exact(&mut body)?;
        match word(&head, 0) {
            FORMAT => {
                form = (word(&body, 0), word(&body, 4));
                if !(8_000..=192_000).contains(&form.0) || !(1..=2).contains(&form.1) {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                let queued = PIPE_BYTES as u64 * 1_000_000 / u64::from(form.0 * form.1 * 2);
                reply(link, LATENCY, SINK_BUFFER.as_micros() as u32 + queued as u32)?;
            }
            PCM => {
                HEARD.store(started().elapsed().as_secs() as u32, Relaxed);
                quiet_since = Some(Instant::now());
                let bound = *bound.get_or_insert_with(way);
                if sink.as_ref().is_some_and(|sink| sink.way != bound) {
                    sink = None;
                }
                while let Err(_error) = play(&mut sink, output, bound, form, &body) {
                    sink = None;
                    failures += 1;
                    if failures >= MAX_FAILURES {
                        let _ = events.send(Sound::Refused);
                        failures = 0;
                        break;
                    }
                    thread::sleep(Duration::from_millis(200));
                }
                match &sink {
                    Some(sink) if sink.since.elapsed() >= LASTING => failures = 0,
                    Some(_) => {}
                    // Without this the song would race ahead unheard until it is paused.
                    None => thread::sleep(length(size, form)),
                }
                reply(link, PLAYED, size as u32)?;
            }
            CORK => {
                quiet_since = Some(Instant::now());
                bound = None;
            }
            FLUSH => {}
            _ => {}
        }
    }
}

/// Two quiet seconds of 440 Hz, to try the headphones without Spotify.
pub fn tone(output: &Output) -> io::Result<()> {
    let form = (44_100, 2);
    let mut sound = Vec::new();
    for at in 0..form.0 * 2 {
        let height = (f64::from(at) * 440.0 * std::f64::consts::TAU / f64::from(form.0)).sin();
        let sample = ((height * 2_000.0) as i16).to_le_bytes();
        sound.extend([sample, sample].concat());
    }
    let mut sink = None;
    play(&mut sink, output, way(), form, &sound)?;
    thread::sleep(length(sound.len(), form) + SINK_BUFFER);
    if let Some(Sink { child: Some(child), .. }) = &mut sink
        && child.try_wait()?.is_some()
    {
        return Err(io::ErrorKind::BrokenPipe.into());
    }
    Ok(())
}

fn length(bytes: usize, (rate, channels): (u32, u32)) -> Duration {
    Duration::from_micros(bytes as u64 * 1_000_000 / u64::from(rate * channels * 2))
}

const TICK: Duration = Duration::from_millis(50);

fn timed_out(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut)
}

fn play(
    sink: &mut Option<Sink>,
    output: &Output,
    bound: Way,
    form: (u32, u32),
    sound: &[u8],
) -> io::Result<()> {
    if sink.is_none() {
        if way() != bound {
            return Err(io::ErrorKind::NotConnected.into());
        }
        *sink = Some(output.open(bound, form.0, form.1)?);
    }
    let open = sink.as_mut().ok_or(io::ErrorKind::BrokenPipe)?;
    if let Some(child) = &mut open.child
        && child.try_wait()?.is_some()
    {
        return Err(io::ErrorKind::BrokenPipe.into());
    }
    open.pipe.write_all(sound)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("spindle-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn send(mut link: &UnixStream, kind: u32, body: &[u8]) {
        link.write_all(&kind.to_le_bytes()).unwrap();
        link.write_all(&(body.len() as u32).to_le_bytes()).unwrap();
        link.write_all(body).unwrap();
    }

    fn receive(mut link: &UnixStream) -> (u32, u32) {
        let mut reply = [0; 8];
        link.read_exact(&mut reply).unwrap();
        (word(&reply, 0), word(&reply, 4))
    }

    fn form() -> Vec<u8> {
        [44_100u32.to_le_bytes(), 2u32.to_le_bytes()].concat()
    }

    #[test]
    fn sound_for_headphones_that_are_gone_goes_nowhere_else() {
        let folder = folder("gone");
        let output = Output::File(folder.join("sound"));
        let error = play(&mut None, &output, Way::Card(9), (44_100, 2), &[0; 4]).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotConnected);
        assert!(!folder.join("sound").exists());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn sound_reaches_the_output_and_is_acknowledged() {
        let folder = folder("audio");
        let (events, _received) = mpsc::channel();
        listen(&folder.join("socket"), Output::File(folder.join("out")), events).unwrap();
        let link = UnixStream::connect(folder.join("socket")).unwrap();
        send(&link, FORMAT, &form());
        assert_eq!(receive(&link), (LATENCY, 392_879));
        let sound: Vec<u8> = (0..4096).map(|i| i as u8).collect();
        for _ in 0..3 {
            send(&link, PCM, &sound);
            assert_eq!(receive(&link), (PLAYED, 4096));
        }
        assert_eq!(std::fs::read(folder.join("out")).unwrap(), sound.repeat(3));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn nonsense_closes_the_connection() {
        let folder = folder("nonsense");
        let (events, _received) = mpsc::channel();
        listen(&folder.join("socket"), Output::File(folder.join("out")), events).unwrap();
        let mut link = UnixStream::connect(folder.join("socket")).unwrap();
        link.write_all(&[2, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]).unwrap();
        assert_eq!(link.read(&mut [0; 8]).unwrap_or(0), 0);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
