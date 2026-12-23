//! Headphones plugged straight into the USB-C port, powered by the Kindle's battery.
//!
//! The Kindle has no driver switch for this. Spindle asks the port's chip to look for headphones,
//! and only once it has found some loads an add-on that turns the port around. Works with one
//! kernel only, and touches nothing on any other.

use crate::child;
use crate::kindle::{self, Change, Changes, Output};
use crate::report::note;
use std::fs::{self, File};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

/// The owner has turned this on if this file is on the drive.
pub const SWITCH: &str = "usb-c.txt";
pub const ADD_ON_FILE: &str = "port.ko";
const KERNEL: &str = "4.9.77-lab126 #1 SMP PREEMPT Thu Feb 12 06:35:21 UTC 2026";
const ADD_ON: &str = "spindle_port";
const ADD_ON_SHA256: &str = "a022c4ccebde61279e93a466b0b53fbea7e0ba1d6aedf4bceed1da871f0d0ed5";
const CHIPS: &str = "/sys/bus/i2c/drivers/max20342";
const DEVICES: &str = "/sys/bus/usb/devices";
const CARDS: &str = "/proc/asound/cards";

const POLL: Duration = Duration::from_secs(1);
/// How long the port may take to turn around. It normally takes a tenth of a second.
const TURN: Duration = Duration::from_secs(5);
const NOTICED: Duration = Duration::from_secs(2);
const TOOL_LIMIT: Duration = Duration::from_secs(10);

// Registers of the MAX20342. 0x00 to 0x05 are cleared by reading and belong to its driver.
const SUPPLY: u8 = 0x07;
const BATTERY: u8 = 0x08;
const MODE: u8 = 0x09;
const CONTROL: u8 = 0x15;
const ROLES: u8 = 0x21;
const LIMIT: u8 = 0x28;

const USUAL_CONTROL: u8 = 0xE2;
/// The Kindle only lets itself be charged, or also looks for something to supply.
const USUAL_ROLES: u8 = 0x89;
const LOOKING_ROLES: u8 = 0x8B;
/// At most 350 mA. The usual setting never switches off by itself when more is drawn.
const USUAL_LIMIT: u8 = 0x18;
const LOOKING_LIMIT: u8 = 0x14;
const LOW_POWER: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Trouble {
    /// They do not ask for battery power, or draw too much.
    Unpowered,
    /// They have power, but no sound device appeared.
    Silent,
    /// The port could not be put back.
    Stuck,
}

/// What the rest of Spindle asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    /// The owner may want to use headphones now.
    Look,
    /// The Kindle says that nothing is connected any more. It also says so after Spindle has let go
    /// of headphones, so this only goes on with a search that had to wait.
    Free,
    /// The search cannot begin, because something else has the port or the sound.
    Busy,
    /// Other headphones are connected. Headphones already in use here stay.
    Taken,
    /// The Kindle is about to sleep.
    Rest,
    /// The sound has stopped, so see at once whether the plug is still there.
    Check,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stage {
    /// Nothing is changed and nothing is looked at, until the owner does something.
    Resting,
    /// The same, until other headphones or a charger are gone.
    Waiting,
    /// The chip looks. Counts how often it has seen something that takes no power.
    ///
    /// The second number, here and below, counts headphones that were pulled out at once.
    Looking(u8, u8),
    /// The port is turned around and no sound device has appeared yet.
    Joining(u8, u8),
    /// Counts up to `SETTLED`.
    Attached(u8, u8),
    /// Everything is put back, to see whether a computer was taken for headphones.
    Checking(u8, Trouble),
}

/// What the port's chip and the kernel say.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Plug {
    Empty,
    /// A charger or a computer.
    Supply,
    /// Something wants to be supplied but does not take power from the battery.
    Idle,
    Powered,
    /// Powered, and there is a sound device.
    Sound,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Act {
    Look,
    Join,
    /// Puts everything back.
    LetGo,
    /// Headphones have appeared or gone.
    Tell,
    Explain(Trouble),
}

const DOUBTS: u8 = 2;
const PATIENCE: u8 = 8;
const SETTLED: u8 = 5;
/// Pulled out sooner than that so many times in a row, headphones or their plug do not work.
const EARLY: u8 = 3;

/// Decides what to do about what the port says. Anything doubtful ends in `Resting`, so nothing is
/// ever tried over and over.
pub fn next(stage: Stage, plug: Plug) -> (Stage, &'static [Act]) {
    use Stage::{Attached, Checking, Joining, Looking, Resting, Waiting};
    match (stage, plug) {
        (Resting | Waiting, _) => (stage, &[]),
        (Looking(_, early), Plug::Empty) => (Looking(0, early), &[]),
        (Looking(..), Plug::Supply) => (Waiting, &[Act::LetGo]),
        (Looking(doubts, early), Plug::Idle) if doubts + 1 < DOUBTS => {
            (Looking(doubts + 1, early), &[])
        }
        (Looking(..), Plug::Idle) => (Checking(0, Trouble::Unpowered), &[Act::LetGo]),
        (Looking(_, early), Plug::Powered | Plug::Sound) => (Joining(0, early), &[Act::Join]),
        (Joining(_, early), Plug::Sound) => (Attached(0, early), &[Act::Tell]),
        (Joining(polls, early), Plug::Powered) if polls + 1 < PATIENCE => {
            (Joining(polls + 1, early), &[])
        }
        (Joining(_, early), Plug::Empty) if early + 1 < EARLY => {
            (Looking(0, early + 1), &[Act::LetGo, Act::Look])
        }
        (Joining(..), _) => (Checking(0, Trouble::Silent), &[Act::LetGo]),
        (Attached(polls, early), Plug::Sound) if polls + 1 < SETTLED => {
            (Attached(polls + 1, early), &[])
        }
        (Attached(..), Plug::Sound) => (Attached(SETTLED, 0), &[]),
        (Attached(SETTLED, _), _) => (Looking(0, 0), &[Act::LetGo, Act::Tell, Act::Look]),
        // The sound device can be gone before the chip notices.
        (Attached(_, early), Plug::Empty | Plug::Powered) if early + 1 < EARLY => {
            (Looking(0, early + 1), &[Act::LetGo, Act::Tell, Act::Look])
        }
        (Attached(..), _) => (Checking(0, Trouble::Silent), &[Act::LetGo, Act::Tell]),
        (Checking(..), Plug::Supply) => (Waiting, &[]),
        (Checking(0, trouble), _) => (Checking(1, trouble), &[]),
        (Checking(_, trouble), _) => (Resting, explain(trouble)),
    }
}

fn explain(trouble: Trouble) -> &'static [Act] {
    match trouble {
        Trouble::Unpowered => &[Act::Explain(Trouble::Unpowered)],
        Trouble::Silent => &[Act::Explain(Trouble::Silent)],
        Trouble::Stuck => &[Act::Explain(Trouble::Stuck)],
    }
}

/// `Check` only makes the next look come sooner, so it is not decided here.
pub fn asked(stage: Stage, ask: Ask) -> (Stage, &'static [Act]) {
    use Stage::{Attached, Checking, Joining, Looking, Resting, Waiting};
    match (stage, ask) {
        (Resting | Waiting, Ask::Look) | (Waiting, Ask::Free) => (Looking(0, 0), &[Act::Look]),
        (Resting, Ask::Busy) => (Waiting, &[]),
        (Looking(..) | Joining(..), Ask::Taken) => (Waiting, &[Act::LetGo]),
        (Looking(..) | Joining(..) | Attached(..), Ask::Rest) => (Resting, &[Act::LetGo]),
        (Waiting, Ask::Rest) | (Checking(..), Ask::Taken | Ask::Rest) => (Resting, &[]),
        _ => (stage, &[]),
    }
}

/// Held while the port is being changed or put back.
static BUSY: Mutex<()> = Mutex::new(());

/// Lets nothing change the port any more. Returns false if a change is stuck, which is then left
/// to the guard.
pub fn finish() -> bool {
    soon(|| BUSY.try_lock().map(std::mem::forget).is_ok())
}

pub struct Port<'a> {
    pub switch: PathBuf,
    pub add_on: PathBuf,
    pub changes: &'a Mutex<Changes>,
    /// Told `None` when headphones have appeared or gone.
    pub tell: &'a dyn Fn(Option<Trouble>),
}

impl Port<'_> {
    /// Runs until nobody can ask any more. Sleeps without waking up while there is nothing to do.
    pub fn watch(&self, asks: &Receiver<Ask>) {
        let mut stage = Stage::Resting;
        loop {
            let idle = matches!(stage, Stage::Resting | Stage::Waiting);
            let ask = match stage {
                _ if idle => asks.recv().map_err(|_| RecvTimeoutError::Disconnected),
                _ => asks.recv_timeout(POLL),
            };
            let (mut wanted, mut acts) = match ask {
                Ok(Ask::Check) if idle => continue,
                Ok(Ask::Check) | Err(RecvTimeoutError::Timeout) => {
                    let (plug, chip) = plug(stage);
                    let step = next(stage, plug);
                    if !step.1.is_empty() {
                        note(&format!("USB-C: {plug:?} {chip:02x?} {:?}, {stage:?}", card()));
                    }
                    step
                }
                Ok(ask) => asked(stage, ask),
                Err(RecvTimeoutError::Disconnected) => return,
            };
            if idle && acts == [Act::Look] {
                if !self.allowed() {
                    continue;
                }
                // The Kindle may say that a charger is gone before its driver has noticed.
                if ask == Ok(Ask::Free) {
                    within(NOTICED, || !supplied());
                }
                if busy() {
                    (wanted, acts) = asked(stage, Ask::Busy);
                }
            }
            let mut done = true;
            for &act in acts {
                if done || act == Act::Tell {
                    done &= self.perform(act);
                }
            }
            stage = match done {
                true => wanted,
                // Whatever has the port now will leave it again.
                false if acts.contains(&Act::Look) && busy() => Stage::Waiting,
                false => Stage::Resting,
            };
        }
    }

    fn allowed(&self) -> bool {
        self.switch.exists() && right_kernel()
    }

    /// Returns false when it is better to stop here.
    fn perform(&self, act: Act) -> bool {
        match act {
            Act::Look => {
                if let Some(reason) = unusual() {
                    note(&format!("USB-C: left alone, {reason}"));
                    return false;
                }
                let done = self.change(Change::Looking, look);
                if !done {
                    note("USB-C: the chip refused to look");
                    self.let_go();
                }
                done
            }
            Act::Join => {
                let done = self.change(Change::Host, || join(&self.add_on));
                if !done {
                    self.let_go();
                    self.perform(Act::Explain(Trouble::Silent));
                }
                done
            }
            Act::LetGo => self.let_go(),
            Act::Tell => {
                (self.tell)(None);
                true
            }
            Act::Explain(trouble) => {
                note(&format!("USB-C headphones: {trouble:?}"));
                (self.tell)(Some(trouble));
                true
            }
        }
    }

    /// `changes` is free meanwhile, because the port may take long to answer.
    fn change(&self, change: Change, make: impl Fn() -> bool) -> bool {
        let _busy = BUSY.lock().unwrap();
        self.changes.lock().unwrap().write_down(change).is_ok() && make()
    }

    fn let_go(&self) -> bool {
        let done = {
            let _busy = BUSY.lock().unwrap();
            let mut left = self.changes.lock().unwrap().left(Change::is_port);
            let gone: Vec<_> = left.extract_if(.., |change| change.undo()).collect();
            self.changes.lock().unwrap().forget(&gone);
            left.is_empty()
        };
        if !done {
            self.perform(Act::Explain(Trouble::Stuck));
        }
        done
    }
}

fn busy() -> bool {
    matches!(kindle::output(), Some(Output::Bluetooth | Output::Usb)) || supplied()
}

fn supplied() -> bool {
    Chip::open().is_some_and(|chip| chip.supplied())
}

// ------------------------------------------------------------------ the port itself

/// Where a file of the system is. Tests have their own.
pub fn place(path: &str) -> PathBuf {
    #[cfg(debug_assertions)]
    if let Some(root) = std::env::var_os("SPINDLE_TEST_ROOT") {
        return Path::new(&root).join(path.trim_start_matches('/'));
    }
    path.into()
}

fn read(path: impl AsRef<Path>) -> Option<String> {
    Some(fs::read_to_string(path).ok()?.trim().to_owned())
}

/// Ends Spindle on the spot after the step a test names, as a full memory would.
fn passed(_step: &str) {
    #[cfg(debug_assertions)]
    if std::env::var("SPINDLE_TEST_END").is_ok_and(|end| end == _step) {
        let process = std::process::id().to_string();
        let _ = Command::new("kill").args(["-9", &process]).status();
    }
}

fn soon(ready: impl Fn() -> bool) -> bool {
    within(TURN, ready)
}

fn within(limit: Duration, ready: impl Fn() -> bool) -> bool {
    let end = Instant::now() + limit;
    while !ready() {
        if Instant::now() >= end {
            return false;
        }
        thread::sleep(Duration::from_millis(50));
    }
    true
}

pub fn right_kernel() -> bool {
    let line = |name: &str| read(place(&format!("/proc/sys/kernel/{name}"))).unwrap_or_default();
    format!("{} {}", line("osrelease"), line("version")) == KERNEL
}

/// The number of the sound card on the USB-C port.
pub fn card() -> Option<u32> {
    let cards = read(place(CARDS))?;
    let line = cards.lines().find(|line| line.contains("USB-Audio"))?;
    line.split_whitespace().next()?.parse().ok()
}

/// Also returns what the chip said, for the log.
fn plug(stage: Stage) -> (Plug, [u8; 3]) {
    let chip = Chip::open();
    let read = |register| chip.as_ref()?.read(register);
    let (Some(supply), Some(battery), Some(mode)) = (read(SUPPLY), read(BATTERY), read(MODE))
    else {
        return (Plug::Supply, [0xFF; 3]);
    };
    const SUPPLIED: u8 = 1;
    const ON: u8 = 4;
    const TOO_MUCH: u8 = 0b1010;
    let plug = match mode >> 4 & 7 {
        _ if supply & SUPPLIED != 0 => Plug::Supply,
        1 => Plug::Supply,
        2 if matches!(stage, Stage::Joining(..) | Stage::Attached(..)) && card().is_some() => {
            Plug::Sound
        }
        2 if battery & ON != 0 && battery & TOO_MUCH == 0 => Plug::Powered,
        2 => Plug::Idle,
        _ => Plug::Empty,
    };
    (plug, [supply, battery, mode])
}

/// The chip that looks after the port, on its I2C bus.
struct Chip {
    /// Where its driver shows and takes settings.
    folder: PathBuf,
    bus: File,
}

#[repr(C)]
struct Message {
    chip: u16,
    flags: u16,
    length: u16,
    data: *mut u8,
}

#[repr(C)]
struct Messages {
    list: *mut Message,
    count: u32,
}

impl Chip {
    fn folder() -> Option<PathBuf> {
        let entries = fs::read_dir(place(CHIPS)).ok()?;
        entries.flatten().map(|entry| entry.path()).find(|path| path.join("usb_swc").exists())
    }

    fn open() -> Option<Self> {
        let folder = Self::folder()?;
        let number = folder.file_name()?.to_str()?.split('-').next()?.to_owned();
        let bus = [format!("/dev/i2c/{number}"), format!("/dev/i2c-{number}")]
            .iter()
            .find_map(|path| File::options().read(true).write(true).open(place(path)).ok())?;
        Some(Self { folder, bus })
    }

    fn transfer(&self, list: &mut [Message]) -> bool {
        #[cfg(debug_assertions)]
        if std::env::var_os("SPINDLE_TEST_ROOT").is_some() {
            return stand_in(list);
        }
        unsafe extern "C" {
            fn ioctl(file: i32, request: std::ffi::c_ulong, ...) -> i32;
        }
        const I2C_RDWR: std::ffi::c_ulong = 0x0707;
        let mut messages = Messages { list: list.as_mut_ptr(), count: list.len() as u32 };
        // SAFETY: the list and the bytes its entries point to outlive the call.
        unsafe { ioctl(self.bus.as_raw_fd(), I2C_RDWR, &raw mut messages) >= 0 }
    }

    /// Asks again if the bus was disturbed, or music would stop for it.
    fn read(&self, register: u8) -> Option<u8> {
        let (mut register, mut value) = (register, 0);
        (0..3)
            .any(|_| {
                self.transfer(&mut [
                    Message { chip: ADDRESS, flags: 0, length: 1, data: &raw mut register },
                    Message { chip: ADDRESS, flags: READ, length: 1, data: &raw mut value },
                ])
            })
            .then_some(value)
    }

    /// Changes one of the two settings Spindle needs, and nothing else.
    fn write(&self, register: u8, value: u8) -> bool {
        let known = [
            (ROLES, USUAL_ROLES),
            (ROLES, LOOKING_ROLES),
            (LIMIT, USUAL_LIMIT),
            (LIMIT, LOOKING_LIMIT),
        ];
        let mut bytes = [register, value];
        known.contains(&(register, value))
            && self.transfer(&mut [Message {
                chip: ADDRESS,
                flags: 0,
                length: 2,
                data: bytes.as_mut_ptr(),
            }])
            && self.read(register) == Some(value)
    }

    fn setting(&self, name: &str) -> Option<String> {
        Some(read(self.folder.join(name))?.trim_start_matches("0b").to_owned())
    }

    fn set(&self, name: &str, value: &str) -> bool {
        fs::write(self.folder.join(name), value).is_ok()
    }

    fn low_power(&self) -> Option<bool> {
        self.read(CONTROL).map(|control| control & LOW_POWER != 0)
    }

    /// Whether the driver has noticed a charger or a computer.
    fn supplied(&self) -> bool {
        self.setting("online").as_deref() == Some("1")
    }
}

const ADDRESS: u16 = 0x35;
const READ: u16 = 1;

/// A chip made of small files, one for each register.
#[cfg(debug_assertions)]
fn stand_in(list: &mut [Message]) -> bool {
    let file = |register: u8| place(&format!("/chip/{register:02x}"));
    // SAFETY: each entry points to as many bytes as it says.
    let bytes = |message: &Message| unsafe {
        std::slice::from_raw_parts(message.data, usize::from(message.length)).to_vec()
    };
    match list {
        [ask, answer] if ask.chip == ADDRESS && answer.flags == READ => {
            let text = read(file(bytes(ask)[0])).unwrap_or_default();
            let Ok(value) = u8::from_str_radix(&text, 16) else { return false };
            // SAFETY: the entry points to one byte that can be written.
            unsafe { *answer.data = value };
            true
        }
        [order] if order.chip == ADDRESS && order.length == 2 => {
            let order = bytes(order);
            !place("/chip/refuses").exists()
                && fs::write(file(order[0]), format!("{:02x}", order[1])).is_ok()
        }
        _ => false,
    }
}

fn hosts() -> bool {
    fs::read_dir(place(DEVICES)).is_ok_and(|entries| {
        entries.flatten().any(|entry| entry.file_name().to_string_lossy().starts_with("usb"))
    })
}

fn loaded() -> bool {
    let modules = read(place("/proc/modules")).unwrap_or_default();
    modules.lines().any(|line| line.split(' ').next() == Some(ADD_ON))
}

/// Whether an add-on is there that nobody has written down. The `insmod` of a Spindle that was
/// killed may have finished later.
pub fn left_turned() -> bool {
    loaded() && right_kernel()
}

/// Waits a moment for an `insmod` that is still at work. Nothing can stop one inside the kernel.
pub fn turns_late() -> bool {
    right_kernel() && soon(loaded)
}

/// The first thing about the port that is not as it normally is.
fn unusual() -> Option<String> {
    let Some(chip) = Chip::open() else { return Some("no chip".into()) };
    for (register, usual) in [(ROLES, USUAL_ROLES), (LIMIT, USUAL_LIMIT), (CONTROL, USUAL_CONTROL)]
    {
        let value = chip.read(register);
        if value != Some(usual) {
            return Some(format!("setting {register:02x} is {value:02x?}"));
        }
    }
    for (name, usual) in [("usb_swc", "11"), ("online", "0")] {
        let value = chip.setting(name);
        if value.as_deref() != Some(usual) {
            return Some(format!("{name} is {value:?}"));
        }
    }
    (loaded() || hosts()).then(|| "already turned around".into())
}

fn look() -> bool {
    passed("look written down");
    let Some(chip) = Chip::open() else { return false };
    let limited = chip.write(LIMIT, LOOKING_LIMIT);
    passed("limit");
    let awake = limited && chip.set("low_power", "0") && soon(|| chip.low_power() == Some(false));
    passed("low power");
    let looking = awake && chip.write(ROLES, LOOKING_ROLES);
    passed("look");
    looking
}

/// Puts each setting back on its own, so that one that fails does not keep the others.
pub fn stop_looking() -> bool {
    if !right_kernel() {
        return true;
    }
    let Some(chip) = Chip::open() else { return false };
    let back =
        |register, ours, usual| chip.read(register) != Some(ours) || chip.write(register, usual);
    let roles = back(ROLES, LOOKING_ROLES, USUAL_ROLES);
    passed("roles back");
    let limit = back(LIMIT, LOOKING_LIMIT, USUAL_LIMIT);
    passed("limit back");
    let resting = || chip.low_power() == Some(true);
    let low_power = resting() || (chip.set("low_power", "1") && soon(resting));
    passed("low power back");
    let known = [ROLES, LIMIT].iter().all(|&register| chip.read(register).is_some());
    roles && limit && low_power && known
}

fn genuine(add_on: &Path) -> bool {
    fs::read(add_on).is_ok_and(|file| {
        let sum = ring::digest::digest(&ring::digest::SHA256, &file);
        sum.as_ref().iter().map(|byte| format!("{byte:02x}")).collect::<String>() == ADD_ON_SHA256
    })
}

fn join(add_on: &Path) -> bool {
    passed("host written down");
    if !right_kernel() || !genuine(add_on) {
        note("USB-C: the add-on does not fit");
        return false;
    }
    let Some(chip) = Chip::open() else { return false };
    let loaded = tool("insmod", add_on.as_ref()) && soon(hosts);
    passed("loaded");
    // The driver reads this as a binary number and does not know the `0b` it writes itself.
    let joined = loaded && chip.set("usb_swc", "10");
    passed("joined");
    joined
}

/// The driver switches the data lines for a computer itself, and back when it is unplugged.
pub fn leave() -> bool {
    if !right_kernel() {
        return true;
    }
    let Some(chip) = Chip::open() else { return false };
    let usual = || chip.supplied() || chip.setting("usb_swc").as_deref() == Some("11");
    let lines = usual() || (chip.set("usb_swc", "11") && soon(usual));
    passed("lines back");
    // An add-on that is still starting refuses to go.
    let end = Instant::now() + TURN;
    let gone = loop {
        if loaded() {
            tool("rmmod", ADD_ON.as_ref());
        }
        passed("unloaded");
        let gone = within(Duration::from_secs(1), || !loaded() && !hosts());
        if gone || Instant::now() >= end {
            break gone;
        }
    };
    lines && gone
}

fn tool(name: &str, argument: &std::ffi::OsStr) -> bool {
    let path = std::env::var("PATH").unwrap_or_default();
    let mut command = Command::new(name);
    command.arg(argument).env("PATH", format!("{path}:/sbin:/usr/sbin"));
    child::answer(&mut command, TOOL_LIMIT).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const PLUGS: [Plug; 5] = [Plug::Empty, Plug::Supply, Plug::Idle, Plug::Powered, Plug::Sound];

    fn describe(stage: Stage, port: &str) -> String {
        let (name, count, early, trouble) = match stage {
            Stage::Resting => ("resting", 0, 0, None),
            Stage::Waiting => ("waiting", 0, 0, None),
            Stage::Looking(count, early) => ("looking", count, early, None),
            Stage::Joining(count, early) => ("joining", count, early, None),
            Stage::Attached(count, early) => ("attached", count, early, None),
            Stage::Checking(count, trouble) => ("checking", count, 0, Some(trouble)),
        };
        let trouble =
            trouble.map_or("none".into(), |trouble| format!("{trouble:?}").to_lowercase());
        format!("count={count} early={early} port={port} stage={name} trouble={trouble}")
    }

    /// Prints every step, for `models/check.py` to compare with `models/Port.tla`.
    #[test]
    #[ignore = "prints a graph for models/check.py"]
    fn explore_port() {
        let mut seen = HashSet::new();
        let mut left = vec![(Stage::Resting, "usual")];
        while let Some((before, port)) = left.pop() {
            if !seen.insert((before, port)) {
                continue;
            }
            let idle = matches!(before, Stage::Resting | Stage::Waiting);
            let looks = PLUGS.iter().filter(|_| !idle);
            let asks = [Ask::Look, Ask::Free, Ask::Busy, Ask::Taken, Ask::Rest];
            let steps = looks
                .map(|&plug| (format!("{plug:?}"), next(before, plug)))
                .chain(asks.map(|ask| (format!("{ask:?}"), asked(before, ask))));
            for (event, (after, acts)) in steps {
                let mut now = port;
                let mut names = Vec::new();
                for act in acts {
                    names.push(match act {
                        Act::Look => "look".into(),
                        Act::Join => "join".into(),
                        Act::LetGo => "let go".into(),
                        Act::Tell => "tell".into(),
                        Act::Explain(trouble) => format!("explain {trouble:?}").to_lowercase(),
                    });
                    now = match act {
                        Act::Look => "looks",
                        Act::Join => "turned",
                        Act::LetGo => "usual",
                        Act::Tell | Act::Explain(_) => now,
                    };
                }
                names.sort_unstable();
                println!(
                    "step {}|{}|{}|{}",
                    describe(before, port),
                    event.to_lowercase(),
                    names.join(","),
                    describe(after, now)
                );
                left.push((after, now));
            }
        }
    }

    #[test]
    fn everything_is_put_back_before_looking_again() {
        let (_, acts) = next(Stage::Attached(SETTLED, 0), Plug::Empty);
        assert_eq!(acts, [Act::LetGo, Act::Tell, Act::Look]);
    }

    #[test]
    fn nothing_is_explained_once_bluetooth_or_sleep_has_come() {
        for polls in 0..3 {
            for ask in [Ask::Taken, Ask::Rest] {
                let stage = Stage::Checking(polls, Trouble::Silent);
                assert!(matches!(asked(stage, ask), (Stage::Resting, [])));
            }
        }
    }

    #[test]
    fn the_message_is_as_the_kernel_expects() {
        assert_eq!(std::mem::offset_of!(Message, flags), 2);
        assert_eq!(std::mem::offset_of!(Message, length), 4);
        assert_eq!(std::mem::offset_of!(Message, data), 8);
        assert_eq!(std::mem::offset_of!(Messages, count), size_of::<usize>());
        #[cfg(target_pointer_width = "32")]
        assert_eq!((size_of::<Message>(), size_of::<Messages>()), (12, 8));
    }

    #[test]
    fn the_add_on_is_the_one_in_the_repository() {
        assert!(genuine(Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../kindle/usb-c/port.ko"
        ))));
        assert!(!genuine(Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../kindle/usb-c/port.c"
        ))));
    }
}
