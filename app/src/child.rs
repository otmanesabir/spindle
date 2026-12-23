//! Runs other programs without ever waiting for one that hangs.

use crate::kindle::end_with_us;
use std::io::{self, Read};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Ends the program if it has not finished in time.
pub fn wait(child: &mut Child, limit: Duration) -> io::Result<ExitStatus> {
    let end = Instant::now() + limit;
    let mut pause = Duration::from_millis(2);
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if Instant::now() >= end {
            let _ = child.kill();
            // One that is stuck in the kernel does not end even then, so this only looks once more.
            thread::sleep(pause);
            let _ = child.try_wait();
            return Err(io::ErrorKind::TimedOut.into());
        }
        thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(50));
    }
}

/// What a program prints, if it succeeds in time. Only for the short answers that fit in a pipe.
pub fn answer(command: &mut Command, limit: Duration) -> Option<String> {
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = end_with_us(command).spawn().ok()?;
    let mut output = child.stdout.take()?;
    let success = wait(&mut child, limit).ok()?.success();
    let mut text = Vec::new();
    output.read_to_end(&mut text).ok()?;
    success.then(|| String::from_utf8_lossy(&text).trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str, limit: u64) -> Option<String> {
        answer(Command::new("sh").args(["-c", script]), Duration::from_millis(limit))
    }

    #[test]
    fn a_program_that_hangs_is_ended() {
        assert_eq!(shell("echo ' yes '", 5000).as_deref(), Some("yes"));
        assert_eq!(shell("echo no; exit 1", 5000), None);
        let start = Instant::now();
        assert_eq!(shell("exec sleep 60", 200), None);
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
