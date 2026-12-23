//! Lets a tap on the Spindle book reach the player that is already running.
//!
//! The Kindle kills whatever a tapped book started as soon as the owner goes elsewhere. So the tap
//! only asks: the player runs on its own, and the asker waits for as long as the window is shown.

use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

const SHOW: u8 = b'o';
const STOP: u8 = b'x';
/// Tells the askers that a new version waits to be installed.
const UPDATED: u8 = b'u';
/// Ending includes putting settings back, with a limit of its own for each.
const STOP_LIMIT: Duration = Duration::from_secs(60);

/// Why the window went away.
pub enum End {
    Closed,
    Updated,
}

pub enum Request {
    /// Show the window. The asker waits until the connection closes.
    Show(UnixStream),
    Stop(UnixStream),
}

/// Fails if another player is already running.
pub fn listen(path: &Path, act: impl Fn(Request) + Send + 'static) -> io::Result<()> {
    if UnixStream::connect(path).is_ok() {
        return Err(io::Error::new(io::ErrorKind::AddrInUse, "Spindle is already running"));
    }
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    thread::Builder::new().name("control".into()).spawn(move || {
        for asker in listener.incoming() {
            let Ok(mut asker) = asker else {
                // Usually too many open files, which does not get better by asking again at once.
                thread::sleep(Duration::from_secs(1));
                continue;
            };
            let mut request = [0];
            let _ = asker.set_read_timeout(Some(Duration::from_secs(1)));
            match asker.read(&mut request) {
                Ok(1) if request[0] == SHOW => act(Request::Show(asker)),
                Ok(1) if request[0] == STOP => act(Request::Stop(asker)),
                _ => {}
            }
        }
    })?;
    Ok(())
}

/// Whether the asker is still there. The Kindle ends it when the owner goes elsewhere.
pub fn waits(mut asker: &UnixStream) -> bool {
    let _ = asker.set_nonblocking(true);
    matches!(asker.read(&mut [0]), Err(error) if error.kind() == io::ErrorKind::WouldBlock)
}

/// Sends a request and waits until it has been dealt with.
fn ask(mut player: UnixStream, request: u8) -> io::Result<End> {
    player.write_all(&[request])?;
    let mut answer = [0];
    match player.read(&mut answer) {
        Ok(1) if answer[0] == UPDATED => {
            let _ = player.read(&mut answer);
            Ok(End::Updated)
        }
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "Spindle did not end. Restart the Kindle and try again.",
        )),
        _ => Ok(End::Closed),
    }
}

/// It goes on once Spindle has ended.
pub fn tell_updated(asker: &mut UnixStream) {
    let _ = asker.write_all(&[UPDATED]);
}

pub fn stop(path: &Path) -> io::Result<()> {
    match UnixStream::connect(path) {
        Ok(player) => {
            player.set_read_timeout(Some(STOP_LIMIT))?;
            ask(player, STOP).map(|_| ())
        }
        Err(_) => Ok(()),
    }
}

/// Shows the running player, or starts one that outlives this process. One that has just ended is
/// tidied up after first, which `held` shows.
pub fn open(path: &Path, held: &Path) -> io::Result<End> {
    let tidying = || lock(held).is_err_and(|error| error.kind() == io::ErrorKind::AddrInUse);
    let (mut started, mut patience) = (false, 100);
    while patience > 0 {
        if let Ok(player) = UnixStream::connect(path) {
            return ask(player, SHOW);
        }
        if !started && !tidying() {
            detached("guard")?.spawn()?;
            (started, patience) = (true, 100);
        }
        thread::sleep(Duration::from_millis(100));
        patience -= 1;
    }
    Err(io::Error::other("Spindle did not start"))
}

fn detached(task: &str) -> io::Result<Command> {
    unsafe extern "C" {
        fn setsid() -> i32;
    }
    let mut command = Command::new(std::env::current_exe()?);
    command.arg(task).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe and only affects the new process.
    unsafe {
        command.pre_exec(|| {
            setsid();
            Ok(())
        });
    }
    Ok(command)
}

/// Holds a lock until the process ends, so two guards never work at the same time.
pub fn lock(path: &Path) -> io::Result<std::fs::File> {
    unsafe extern "C" {
        fn flock(file: i32, operation: i32) -> i32;
    }
    const EXCLUSIVE_NOW: i32 = 2 | 4;
    let file = std::fs::File::options().create(true).truncate(false).write(true).open(path)?;
    // SAFETY: the descriptor stays open for the whole call.
    match unsafe { flock(file.as_raw_fd(), EXCLUSIVE_NOW) } {
        0 => Ok(file),
        _ => Err(io::Error::new(io::ErrorKind::AddrInUse, "Spindle is already running")),
    }
}
