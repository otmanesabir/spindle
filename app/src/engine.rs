//! Runs Soloist, Spotify's own headless player, and talks to it over its local WebSocket.

use crate::child;
use crate::http;
use crate::json::Json;
use crate::kindle::end_with_us;
use crate::model::{Playback, Track};
use crate::ws;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const DEVICE_NAME: &str = "Spindle";
/// Starting the player for a short question. The first time, the Kindle reads it from storage.
const PLAYER_LIMIT: Duration = Duration::from_secs(60);
const LOADER: &str = "ld-linux-armhf.so.3";
const CACHE_MEGABYTES: &str = "100";
const EXPIRED: i32 = 10;
const MAX_RESTARTS: usize = 3;
const NEXT_TRY: Duration = Duration::from_secs(5);
const RESTART_WINDOW: Duration = Duration::from_secs(300);

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Whether an account is paired, and whether music plays on this device.
    Account {
        paired: bool,
        active: bool,
    },
    Active(bool),
    Playback(Playback),
    Track(Option<Track>),
    Position(Duration, Playback),
    Volume(u8),
    Shuffle(bool),
    Refused(String),
    /// The engine only starts once Spotify can be reached.
    Unreachable,
    /// The engine build is too old and has to be replaced.
    Expired,
    /// The engine keeps stopping; Spindle has given up restarting it.
    Broken,
}

#[derive(Clone)]
pub struct Paths {
    /// Holds Soloist, the bridge and, on the Kindle, a private C library.
    pub program: PathBuf,
    pub data: PathBuf,
    pub cache: PathBuf,
    pub socket: PathBuf,
}

pub struct Engine {
    paths: Paths,
    link: Mutex<Option<ws::Sender>>,
    child: Mutex<Option<Child>>,
    stopping: AtomicBool,
}

impl Paths {
    /// Soloist needs a newer C library than the Kindle's, so it runs under its own loader. The
    /// library path is an argument, not an environment variable, so no other program inherits it.
    pub fn command(&self) -> Command {
        let loader = self.program.join(LOADER);
        let soloist = self.program.join("soloist");
        let mut command = if loader.exists() {
            let mut command = Command::new(loader);
            command.arg("--library-path").arg(&self.program).arg(soloist);
            command
        } else {
            let mut command = Command::new(soloist);
            command.env("LD_LIBRARY_PATH", &self.program);
            command
        };
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        command
    }

    pub fn version(&self) -> Option<String> {
        child::answer(self.command().arg("--version"), PLAYER_LIMIT)
    }

    /// Hands the API key to Soloist, which stores it. It never appears on a command line.
    pub fn store_key(&self, key: &str) -> io::Result<bool> {
        let mut child = self
            .command()
            .args(["setup-api-key", "-D"])
            .arg(&self.data)
            .stdin(Stdio::piped())
            .spawn()?;
        if let Some(mut input) = child.stdin.take() {
            // If it has ended already, how it ended says more than this error.
            let _ = io::Write::write_all(&mut input, key.as_bytes());
        }
        Ok(child::wait(&mut child, PLAYER_LIMIT)?.success())
    }
}

impl Engine {
    pub fn start(paths: Paths, events: Sender<Event>) -> io::Result<Arc<Self>> {
        let engine = Arc::new(Self {
            paths,
            link: Mutex::default(),
            child: Mutex::default(),
            stopping: AtomicBool::new(false),
        });
        let runner = engine.clone();
        // The parent-death signal follows the thread that starts the engine, so this one stays.
        thread::Builder::new().name("engine".into()).spawn(move || runner.run(&events))?;
        Ok(engine)
    }

    fn run(&self, events: &Sender<Event>) {
        let mut starts: Vec<Instant> = Vec::new();
        while !self.stopping.load(SeqCst) {
            starts.retain(|start| start.elapsed() < RESTART_WINDOW);
            if starts.len() > MAX_RESTARTS {
                let _ = events.send(Event::Broken);
                return;
            }
            thread::sleep(Duration::from_secs(starts.len() as u64 * 2));
            self.wait_for_spotify(events);
            starts.push(Instant::now());
            let _ = self.session(events);
            self.link.lock().unwrap().take();
            if self.finish() == Some(EXPIRED) && !self.stopping.load(SeqCst) {
                let _ = events.send(Event::Expired);
                return;
            }
        }
    }

    /// Without a connection Soloist starts logged out, and stays so when the connection is back.
    fn wait_for_spotify(&self, events: &Sender<Event>) {
        let mut told = false;
        while !self.stopping.load(SeqCst) && !http::reachable() {
            if !told {
                told = true;
                let _ = events.send(Event::Unreachable);
            }
            let until = Instant::now() + NEXT_TRY;
            while !self.stopping.load(SeqCst) && Instant::now() < until {
                thread::sleep(Duration::from_secs(1));
            }
        }
    }

    fn session(&self, events: &Sender<Event>) -> io::Result<()> {
        let port_file = self.paths.data.join("ws.port");
        let _ = std::fs::remove_file(&port_file);
        let mut command = self.paths.command();
        command
            .args([
                "-n",
                DEVICE_NAME,
                "--integrator-name",
                "spindle",
                "-z",
                CACHE_MEGABYTES,
                "-i",
                "30",
            ])
            .args(["-w", "127.0.0.1:0", "-D"])
            .arg(&self.paths.data)
            .arg("-C")
            .arg(&self.paths.cache)
            .env("SPINDLE_AUDIO_SOCKET", &self.paths.socket);
        end_with_us(&mut command);
        {
            // Checked under the lock, so nothing can start once `stop` has looked for it.
            let mut child = self.child.lock().unwrap();
            if self.stopping.load(SeqCst) {
                return Ok(());
            }
            *child = Some(command.spawn()?);
        }
        let address = self.address(&port_file)?;
        let (sender, mut receiver) = ws::connect(address)?;
        *self.link.lock().unwrap() = Some(sender);
        if self.stopping.load(SeqCst) {
            return Ok(());
        }
        loop {
            let message = receiver.receive()?;
            let Some(json) = Json::parse(&message) else { continue };
            for event in read(&json) {
                if events.send(event).is_err() {
                    return Ok(());
                }
            }
        }
    }

    fn address(&self, port_file: &Path) -> io::Result<SocketAddr> {
        for _ in 0..300 {
            let port = std::fs::read_to_string(port_file).ok();
            if let Some(port) = port.and_then(|port| port.trim().parse().ok()) {
                return Ok((Ipv4Addr::LOCALHOST, port).into());
            }
            if self.stopping.load(SeqCst) || self.exited() {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        Err(io::ErrorKind::TimedOut.into())
    }

    fn exited(&self) -> bool {
        let mut child = self.child.lock().unwrap();
        child.as_mut().is_none_or(|child| !matches!(child.try_wait(), Ok(None)))
    }

    /// Stops the engine if it still runs and returns its exit code. The lock is kept until the
    /// engine is gone, because two of them must never share a data folder.
    fn finish(&self) -> Option<i32> {
        let mut slot = self.child.lock().unwrap();
        let mut child = slot.take()?;
        for _ in 0..10 {
            if let Ok(Some(status)) = child.try_wait() {
                return status.code();
            }
            thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        child.wait().ok()?.code()
    }

    pub fn stop(&self) {
        self.stopping.store(true, SeqCst);
        if let Some(link) = self.link.lock().unwrap().take() {
            link.close();
        }
        self.finish();
    }

    pub fn process(&self) -> Option<u32> {
        self.child.lock().unwrap().as_ref().map(Child::id)
    }

    fn send<const N: usize>(&self, command: &str, fields: [(&str, Json); N]) -> bool {
        let mut message = Json::object([("type", "command".into()), ("command", command.into())]);
        if let Json::Object(entries) = &mut message {
            entries.extend(fields.into_iter().map(|(name, value)| (name.to_owned(), value)));
        }
        let mut link = self.link.lock().unwrap();
        link.as_mut().is_some_and(|link| link.send(&message.to_string()).is_ok())
    }

    pub fn resume(&self) -> bool {
        self.send("play", [])
    }

    pub fn play(&self, uri: &str) -> bool {
        self.send("play", [("uri", uri.into())])
    }

    pub fn pause(&self) -> bool {
        self.send("pause", [])
    }

    pub fn next(&self) -> bool {
        self.send("skip_next", [])
    }

    pub fn previous(&self) -> bool {
        self.send("skip_prev", [])
    }

    pub fn activate(&self) -> bool {
        self.send("activate", [])
    }

    pub fn seek(&self, to: Duration) -> bool {
        self.send("seek", [("position_ms", (to.as_millis() as u32).into())])
    }

    pub fn volume(&self, percent: u8) -> bool {
        self.send("set_volume", [("volume", u32::from(percent.min(100)).into())])
    }

    pub fn shuffle(&self, on: bool) -> bool {
        self.send("set_shuffle", [("enabled", on.into())])
    }
}

fn playback(status: &Json) -> Playback {
    match status.text() {
        Some("playing") => Playback::Playing,
        Some("paused") => Playback::Paused,
        Some("buffering") => Playback::Loading,
        _ => Playback::Stopped,
    }
}

fn track(item: &Json) -> Option<Track> {
    let uri = item.at("uri").text().filter(|uri| !uri.is_empty())?;
    let details = item.at("decorations");
    let artists: Vec<_> = details
        .at("creators")
        .list()
        .iter()
        .filter_map(|creator| creator.at("entity.decorations.identity.name").text())
        .collect();
    let covers = details.at("visual_identity.cover").list();
    let cover = ["xlarge", "large", "default", "small"]
        .iter()
        .find_map(|size| covers.iter().find(|cover| cover.at("size").text() == Some(size)))
        .or(covers.last());
    Some(Track {
        uri: uri.to_owned(),
        title: details.at("identity.name").string(),
        artist: artists.join(", "),
        length: Duration::from_millis(details.at("playback.duration_ms").count().unwrap_or(0)),
        artwork: cover.and_then(|cover| cover.at("url").text()).map(str::to_owned),
    })
}

/// Where the song is now, allowing for the time since Soloist measured it.
fn position(json: &Json, now: Duration) -> Option<Event> {
    let at = Duration::from_millis(json.at("position_ms").count()?);
    let measured = Duration::from_millis(json.at("timestamp_ms").count()?);
    let moving = json.at("speed").number().unwrap_or(0.0) > 0.0;
    let since = now.saturating_sub(measured).min(Duration::from_secs(5));
    Some(match moving {
        true => Event::Position(at + since, Playback::Playing),
        false => Event::Position(at, Playback::Paused),
    })
}

fn read(json: &Json) -> Vec<Event> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let percent = |value: &Json| value.count().map(|volume| Event::Volume(volume.min(100) as u8));
    let shuffle = |options: &Json| match options.at("shuffle") {
        Json::Bool(on) => Some(Event::Shuffle(*on)),
        _ => None,
    };
    match json.at("type").text().unwrap_or("") {
        "auth_state" => vec![Event::Account {
            paired: json.at("logged_in").is_true(),
            active: json.at("is_active").is_true(),
        }],
        "playback_state" => [
            Some(Event::Active(json.at("is_active").is_true())),
            Some(Event::Track(track(json.at("item")))),
            position(json.at("position"), now),
            Some(Event::Playback(playback(json.at("status")))),
            percent(json.at("volume")),
            shuffle(json.at("options")),
        ]
        .into_iter()
        .flatten()
        .collect(),
        "track_changed" => vec![Event::Track(track(json.at("item")))],
        "playback_changed" => vec![Event::Playback(playback(json.at("status")))],
        "position_sync" => position(json.at("position"), now).into_iter().collect(),
        "volume_changed" => percent(json.at("volume")).into_iter().collect(),
        "device_changed" => vec![Event::Active(json.at("is_active").is_true())],
        "options_changed" => shuffle(json.at("options")).into_iter().collect(),
        "error" => vec![Event::Refused(json.at("message").string())],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::OpenOptionsExt;

    const STATE: &str = r#"{"type":"playback_state","status":"playing","is_active":true,"volume":40,
        "item":{"uri":"spotify:track:1","entity_type":"track","decorations":{
            "identity":{"name":"Paper Lanterns"},"playback":{"duration_ms":154000},
            "creators":[{"entity":{"decorations":{"identity":{"name":"Marlow"}}}},
                        {"entity":{"decorations":{"identity":{"name":"Ada Venn"}}}}],
            "visual_identity":{"cover":[{"url":"https://example.com/s","size":"small"},
                                        {"url":"https://example.com/l","size":"large"}]}}},
        "position":{"position_ms":9000,"timestamp_ms":1000,"speed":0.0},
        "options":{"shuffle":true,"repeat":"off"}}"#;

    /// An engine whose program is a shell script.
    fn engine(name: &str, script: &str) -> Engine {
        let program = std::env::temp_dir().join(format!("spindle-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&program).unwrap();
        let mut file = std::fs::File::options();
        let file = file.write(true).create(true).truncate(true).mode(0o700);
        let mut file = file.open(program.join("soloist")).unwrap();
        io::Write::write_all(&mut file, format!("#!/bin/sh\n{script}\n").as_bytes()).unwrap();
        let paths = Paths {
            data: program.clone(),
            cache: program.join("cache"),
            socket: program.join("socket"),
            program,
        };
        Engine {
            paths,
            link: Mutex::default(),
            child: Mutex::default(),
            stopping: AtomicBool::new(false),
        }
    }

    #[test]
    fn an_engine_that_will_not_stop_is_gone_afterwards() {
        let engine = engine("stubborn", "trap '' TERM; while :; do sleep 0.1; done");
        let child = engine.paths.command().spawn().unwrap();
        let process = PathBuf::from(format!("/proc/{}", child.id()));
        *engine.child.lock().unwrap() = Some(child);
        engine.stop();
        assert!(!process.exists());
        std::fs::remove_dir_all(&engine.paths.program).unwrap();
    }

    #[test]
    fn nothing_starts_once_the_engine_was_stopped() {
        let engine = engine("late", "echo 0 > \"$(dirname \"$0\")/started\"; sleep 0.3");
        engine.stop();
        let (events, _received) = std::sync::mpsc::channel();
        engine.session(&events).unwrap();
        assert!(engine.process().is_none());
        std::fs::remove_dir_all(&engine.paths.program).unwrap();
    }

    #[test]
    fn reads_a_full_state() {
        let events = read(&Json::parse(STATE).unwrap());
        let track = Track {
            uri: "spotify:track:1".into(),
            title: "Paper Lanterns".into(),
            artist: "Marlow, Ada Venn".into(),
            length: Duration::from_secs(154),
            artwork: Some("https://example.com/l".into()),
        };
        assert_eq!(
            events,
            [
                Event::Active(true),
                Event::Track(Some(track)),
                Event::Position(Duration::from_secs(9), Playback::Paused),
                Event::Playback(Playback::Playing),
                Event::Volume(40),
                Event::Shuffle(true),
            ]
        );
    }

    #[test]
    fn sparse_and_unknown_messages_are_harmless() {
        let read = |text| read(&Json::parse(text).unwrap());
        assert_eq!(read(r#"{"type":"track_changed","item":{"uri":""}}"#), [Event::Track(None)]);
        assert_eq!(read(r#"{"type":"queue_changed","upcoming":[]}"#), []);
        assert_eq!(read(r#"{"type":"position_sync"}"#), []);
        assert_eq!(read("[]"), []);
        let bare = read(r#"{"type":"track_changed","item":{"uri":"spotify:track:2"}}"#);
        assert!(matches!(&bare[0], Event::Track(Some(track)) if track.title.is_empty()));
    }

    #[test]
    fn position_allows_for_delay_but_not_a_wrong_clock() {
        let json = r#"{"position_ms":9000,"timestamp_ms":100000,"speed":1.0}"#;
        let json = Json::parse(json).unwrap();
        let at = |now| position(&json, Duration::from_millis(now)).unwrap();
        assert_eq!(at(100_400), Event::Position(Duration::from_millis(9400), Playback::Playing));
        assert_eq!(at(50_000), Event::Position(Duration::from_secs(9), Playback::Playing));
        assert_eq!(at(900_000_000), Event::Position(Duration::from_secs(14), Playback::Playing));
    }
}
