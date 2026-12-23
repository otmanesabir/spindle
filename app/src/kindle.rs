//! Talks to the Kindle through the command-line tools it ships with.

use crate::report::note;
use crate::{child, port};
use std::io::{self, BufRead, BufReader, Lines};
use std::net::{Ipv4Addr, UdpSocket};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const BLUETOOTH: &str = "com.lab126.btfd";
const AUDIO: &str = "com.lab126.audiomgrd";
const POWER: &str = "com.lab126.powerd";
const DRIVE: &str = "com.lab126.volumd";
const DISCOVERY_PORT: u16 = 5353;
/// How long one request keeps the Kindle awake, in seconds.
const AWAKE: &str = "300";
/// The Kindle's tools usually answer at once.
const PATIENCE: Duration = Duration::from_secs(10);
/// How soon a watching program that has ended is started again. Doubles up to `SELDOM`.
const AGAIN: Duration = Duration::from_secs(2);
const SELDOM: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Output(Output),
    /// A computer is about to use the drive, or has let go of it.
    Computer(bool),
    /// The Kindle is about to sleep and is asking whether it may.
    Sleeping,
    /// The screen is on again, or a charger has been unplugged.
    Awake,
    /// The charger is gone. It may also say so when Spindle has let go of headphones.
    NotCharging,
}

/// Where the Kindle sends sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Output {
    Nothing,
    Bluetooth,
    Usb,
}

/// Makes a program end with the thread that starts it, even if Spindle is killed.
pub fn end_with_us(command: &mut Command) -> &mut Command {
    unsafe extern "C" {
        fn prctl(option: i32, ...) -> i32;
    }
    const PR_SET_PDEATHSIG: i32 = 1;
    const SIGTERM: usize = 15;
    // SAFETY: prctl is async-signal-safe and this only sets a flag on the new process.
    unsafe {
        command.pre_exec(|| match prctl(PR_SET_PDEATHSIG, SIGTERM, 0, 0, 0) {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        })
    }
}

pub fn run(program: &str, arguments: &[&str]) -> Option<String> {
    let patience = PATIENCE;
    #[cfg(debug_assertions)]
    let patience = std::env::var_os("SPINDLE_TEST_IMPATIENT").map_or(patience, |_| patience / 10);
    let answer = child::answer(Command::new(program).args(arguments), patience);
    if answer.is_none() {
        note(&format!("{program} did not work"));
    }
    answer
}

fn get(service: &str, property: &str) -> Option<i32> {
    run("lipc-get-prop", &[service, property])?.parse().ok()
}

fn set(service: &str, property: &str, kind: &str, value: &str) -> bool {
    run("lipc-set-prop", &[kind, service, property, value]).is_some()
}

/// The charge in percent, and whether the Kindle is charging.
pub fn battery() -> Option<(u8, bool)> {
    let level = get(POWER, "battLevel").and_then(|level| u8::try_from(level).ok())?;
    Some((level, get(POWER, "isCharging") == Some(1)))
}

/// The Kindle's sound service does not notice headphones that Spindle has connected itself.
pub fn output() -> Option<Output> {
    if port::card().is_some() {
        return Some(Output::Usb);
    }
    Some(match get(AUDIO, "audioOutputConnected")? {
        1 => Output::Bluetooth,
        2 => Output::Usb,
        _ => Output::Nothing,
    })
}

pub fn stay_awake() {
    set(POWER, "deferSuspend", "-i", AWAKE);
}

/// Something Spindle changes on the Kindle and has to put back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    /// A port opened in the firewall.
    Door(Protocol, u16),
    /// Bluetooth was off and has been switched on.
    Bluetooth,
    /// The USB-C port's chip looks for headphones.
    Looking,
    /// The USB-C port is turned around, for headphones.
    Host,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Protocol {
    Tcp,
    Udp,
}

impl Protocol {
    fn option(self) -> &'static str {
        match self {
            Protocol::Tcp => "-p tcp ",
            Protocol::Udp => "-p udp ",
        }
    }
}

/// Changes are written down before they are made, so they can be undone even after a crash.
pub struct Changes {
    file: PathBuf,
    made: Vec<Change>,
}

fn rule(action: &str, protocol: Protocol, port: u16) -> bool {
    let (kind, port) = (protocol.option().trim_end().trim_start_matches("-p "), port.to_string());
    let rule = ["-i", "wlan0", "-p", kind, "--dport", &port, "-j", "ACCEPT"];
    run("iptables", &[&[action, "INPUT"], &rule[..]].concat()).is_some()
}

/// Whether the firewall says it has no rule of ours. Not being able to ask is a no.
fn closed(protocol: Protocol, port: u16) -> bool {
    let own = ["-i wlan0 ", protocol.option(), &format!("--dport {port} ")].map(str::to_owned);
    run("iptables", &["-S", "INPUT"]).is_some_and(|rules| {
        !rules.lines().any(|rule| own.iter().all(|part| rule.contains(part.as_str())))
    })
}

impl Change {
    /// Returns whether it worked.
    fn make(self) -> bool {
        match self {
            Change::Door(protocol, port) => rule("-I", protocol, port),
            // Headphones that fall quiet are disconnected after a while. The service reads the
            // setting that prevents this only while its radio is starting, so it comes first.
            Change::Bluetooth => {
                set(BLUETOOTH, "ensureBTconnection", "-i", "1");
                set(BLUETOOTH, "BTenable", "-s", "1:1")
            }
            // `port` makes these itself, because it has to look at the result.
            Change::Looking | Change::Host => true,
        }
    }

    pub fn is_port(self) -> bool {
        matches!(self, Change::Looking | Change::Host)
    }

    /// Returns whether the change is gone.
    pub fn undo(self) -> bool {
        match self {
            Change::Door(protocol, port) => rule("-D", protocol, port) || closed(protocol, port),
            Change::Bluetooth => {
                set(BLUETOOTH, "ensureBTconnection", "-i", "0");
                set(BLUETOOTH, "BTenable", "-s", "0:1")
            }
            Change::Looking => port::stop_looking(),
            Change::Host => port::leave(),
        }
    }

    fn write(self) -> String {
        match self {
            Change::Door(Protocol::Tcp, port) => format!("tcp {port}\n"),
            Change::Door(Protocol::Udp, port) => format!("udp {port}\n"),
            Change::Bluetooth => "bluetooth\n".into(),
            Change::Looking => "looking\n".into(),
            Change::Host => "host\n".into(),
        }
    }

    fn read(line: &str) -> Option<Self> {
        match line.split_once(' ') {
            Some(("tcp", port)) => Some(Change::Door(Protocol::Tcp, port.parse().ok()?)),
            Some(("udp", port)) => Some(Change::Door(Protocol::Udp, port.parse().ok()?)),
            None if line == "bluetooth" => Some(Change::Bluetooth),
            None if line == "looking" => Some(Change::Looking),
            None if line == "host" => Some(Change::Host),
            _ => None,
        }
    }
}

impl Changes {
    /// Picks up changes left behind by a run that did not end cleanly.
    pub fn open(file: PathBuf) -> Self {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        Self { file, made: text.lines().filter_map(Change::read).collect() }
    }

    fn save(&self) -> io::Result<()> {
        if self.made.is_empty() {
            return match std::fs::remove_file(&self.file) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            };
        }
        let text: String = self.made.iter().map(|change| change.write()).collect();
        let draft = self.file.with_extension("new");
        std::fs::write(&draft, text)?;
        std::fs::File::open(&draft)?.sync_all()?;
        std::fs::rename(draft, &self.file)
    }

    /// Nothing is changed unless it could be written down first. A change that failed, or that the
    /// owner has reversed, is made again.
    pub fn make(&mut self, change: Change) -> io::Result<()> {
        let again = self.made.contains(&change);
        self.write_down(change)?;
        let there =
            again && matches!(change, Change::Door(protocol, port) if !closed(protocol, port));
        match there || change.make() {
            true => Ok(()),
            false => Err(io::Error::other("the Kindle did not take a change")),
        }
    }

    /// What there is to put back, in that order. For the port it is the order tried on a Kindle.
    pub fn left(&self, which: impl Fn(Change) -> bool) -> Vec<Change> {
        self.made.iter().copied().filter(|&change| which(change)).collect()
    }

    /// Something that is there although nobody has written it down.
    pub fn found(&mut self, change: Change) {
        if !self.made.contains(&change) {
            self.made.push(change);
            let _ = self.save();
        }
    }

    pub fn forget(&mut self, gone: &[Change]) {
        self.made.retain(|change| !gone.contains(change));
        let _ = self.save();
    }

    pub fn write_down(&mut self, change: Change) -> io::Result<()> {
        if self.made.contains(&change) {
            return Ok(());
        }
        self.made.push(change);
        self.save().inspect_err(|_| {
            self.made.pop();
        })
    }

    /// Undoes the chosen changes. Whatever could not be undone stays written down.
    pub fn undo(&mut self, chosen: impl Fn(Change) -> bool) -> bool {
        self.made.retain(|&change| !chosen(change) || !change.undo());
        let _ = self.save();
        !self.made.iter().any(|&change| chosen(change))
    }

    pub fn switch_bluetooth_on(&mut self) -> io::Result<()> {
        match get(BLUETOOTH, "BTstate") {
            Some(0) => self.make(Change::Bluetooth),
            _ => Ok(()),
        }
    }

    /// Lets the Spotify app on the same Wi-Fi find the engine. The Kindle normally drops
    /// everything it did not ask for, so these ports are open only while pairing.
    pub fn open_doors(&mut self, port: u16) -> io::Result<()> {
        self.undo(|change| matches!(change, Change::Door(Protocol::Tcp, old) if old != port));
        self.make(Change::Door(Protocol::Udp, DISCOVERY_PORT))?;
        self.make(Change::Door(Protocol::Tcp, port))
    }

    pub fn close_doors(&mut self) -> bool {
        let door = |change| matches!(change, Change::Door(..));
        self.left(door).is_empty() || self.undo(door)
    }
}

/// Listens to the Kindle's services without polling.
pub struct Watcher(Vec<Arc<Watch>>);

/// One watching program, which is started again if it ends.
#[derive(Default)]
struct Watch {
    child: Mutex<Option<Child>>,
    ended: Condvar,
    stopping: AtomicBool,
}

impl Watch {
    fn start(&self, service: &str, names: &str) -> Option<Lines<BufReader<ChildStdout>>> {
        let mut command = Command::new("lipc-wait-event");
        command.args(["-m", service, names]);
        command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        // Checked under the lock, so nothing can start once `stop` has looked for it.
        let mut slot = self.child.lock().unwrap();
        if self.stopping.load(SeqCst) {
            return None;
        }
        let mut child = end_with_us(&mut command).spawn().ok()?;
        let lines = BufReader::new(child.stdout.take()?).lines();
        *slot = Some(child);
        Some(lines)
    }

    /// Clears up after the program and waits. Returns false when it is not to be started again.
    fn pause(&self, pause: Duration) -> bool {
        let mut slot = self.child.lock().unwrap();
        if let Some(mut child) = slot.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let (_slot, _) =
            self.ended.wait_timeout_while(slot, pause, |_| !self.stopping.load(SeqCst)).unwrap();
        !self.stopping.load(SeqCst)
    }

    fn stop(&self) {
        let mut slot = self.child.lock().unwrap();
        self.stopping.store(true, SeqCst);
        self.ended.notify_all();
        if let Some(mut child) = slot.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Watcher {
    pub fn start<T: Send + 'static>(events: &Sender<T>, wrap: fn(Event) -> T) -> Self {
        let watch = |service: &'static str,
                     names: &'static str,
                     read: fn(&str) -> Option<Event>| {
            let (watch, events) = (Arc::new(Watch::default()), events.clone());
            let ours = watch.clone();
            // The program ends with the thread that starts it, so this one stays.
            thread::spawn(move || {
                let mut pause = AGAIN;
                loop {
                    let start = Instant::now();
                    for line in ours.start(service, names).into_iter().flatten() {
                        let Ok(line) = line else { break };
                        if let Some(event) = read(&line)
                            && events.send(wrap(event)).is_err()
                        {
                            return;
                        }
                    }
                    pause = if start.elapsed() > SELDOM { AGAIN } else { (pause * 2).min(SELDOM) };
                    if !ours.pause(pause) {
                        return;
                    }
                    note(&format!("listens to {service} again"));
                    // Whatever happened in between was missed. Only this can be asked for.
                    if service == AUDIO {
                        let output = output().unwrap_or(Output::Nothing);
                        let _ = events.send(wrap(Event::Output(output)));
                    }
                }
            });
            watch
        };
        // The sound service is stopped when USB-C headphones are unplugged, so no answer means
        // that sound has nowhere to go.
        let sound = watch(AUDIO, "audioOutputChanged,StateChanged", |_| {
            Some(Event::Output(output().unwrap_or(Output::Nothing)))
        });
        let power = watch(POWER, "readyToSuspend,outOfScreenSaver,notCharging", |line| {
            Some(match line.split_whitespace().next()? {
                "readyToSuspend" => Event::Sleeping,
                "notCharging" => Event::NotCharging,
                _ => Event::Awake,
            })
        });
        let drive = watch(DRIVE, DRIVE_EVENTS, |line| {
            let name = line.split_whitespace().next()?;
            Some(Event::Computer(
                ["userstoreIsLikelyToUnMount", "userstoreUnAvailable"].contains(&name),
            ))
        });
        Self(vec![sound, power, drive])
    }
}

const DRIVE_EVENTS: &str = "userstoreIsLikelyToUnMount,userstoreUnAvailable,\
    userstoreNotUnMountingNevermind,userstoreAvailable";

impl Drop for Watcher {
    fn drop(&mut self) {
        self.0.iter().for_each(|watch| watch.stop());
    }
}

/// The port other devices reach a process on: its one listening socket that is not local-only.
pub fn public_port(process: u32) -> Option<u16> {
    let sockets: Vec<String> = std::fs::read_dir(format!("/proc/{process}/fd"))
        .ok()?
        .flatten()
        .filter_map(|entry| std::fs::read_link(entry.path()).ok()?.to_str().map(str::to_owned))
        .filter_map(|link| Some(link.strip_prefix("socket:[")?.strip_suffix(']')?.to_owned()))
        .collect();
    let tables = ["tcp", "tcp6"].map(|name| format!("/proc/{process}/net/{name}"));
    tables
        .iter()
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .find_map(|table| listening(&table, &sockets))
}

fn listening(table: &str, sockets: &[String]) -> Option<u16> {
    table.lines().skip(1).find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let (address, port) = fields.get(1)?.split_once(':')?;
        let open = *fields.get(3)? == "0A" && address.bytes().all(|b| b == b'0');
        let ours = sockets.iter().any(|socket| Some(&socket.as_str()) == fields.get(9));
        (open && ours).then(|| u16::from_str_radix(port, 16).ok())?
    })
}

/// Whether there is a route to the internet. Nothing is sent.
pub fn online() -> bool {
    #[cfg(debug_assertions)]
    if let Some(offline) = std::env::var_os("SPINDLE_TEST_OFFLINE") {
        return !std::path::Path::new(&offline).exists();
    }
    UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .and_then(|socket| socket.connect((Ipv4Addr::new(1, 1, 1, 1), 443)))
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_survive_a_crash_and_bad_lines_are_ignored() {
        let file = std::env::temp_dir().join(format!("spindle-changes-{}", std::process::id()));
        let all = [
            Change::Door(Protocol::Udp, 5353),
            Change::Door(Protocol::Tcp, 40_000),
            Change::Bluetooth,
            Change::Looking,
            Change::Host,
        ];
        let changes = Changes { file: file.clone(), made: all.to_vec() };
        changes.save().unwrap();
        assert_eq!(Changes::open(file.clone()).made, all);
        std::fs::write(&file, "tcp 99999\ntcp 1; reboot\nbluetooth\n\n").unwrap();
        assert_eq!(Changes::open(file.clone()).made, [Change::Bluetooth]);
        Changes { file: file.clone(), made: Vec::new() }.save().unwrap();
        assert!(!file.exists());
        let nowhere = std::path::PathBuf::from("/nonexistent/changes");
        assert!(Changes { file: nowhere, made: Vec::new() }.make(Change::Bluetooth).is_err());
    }

    #[test]
    fn finds_only_the_open_port_of_this_process() {
        let table = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
            0: 0100007F:24AF 00000000:0000 0A 00000000:00000000 00:00000000 00000000 0 0 11 1\n\
            1: 00000000:0016 00000000:0000 0A 00000000:00000000 00:00000000 00000000 0 0 12 1\n\
            2: 00000000:9A71 00000000:0000 01 00000000:00000000 00:00000000 00000000 0 0 13 1\n\
            3: 00000000:9A72 00000000:0000 0A 00000000:00000000 00:00000000 00000000 0 0 13 1\n";
        assert_eq!(listening(table, &["11".into(), "13".into()]), Some(0x9A72));
        assert_eq!(listening(table, &["11".into()]), None);
        let listener = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        assert_eq!(public_port(std::process::id()), Some(port));
    }
}
