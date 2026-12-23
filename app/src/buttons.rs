//! The buttons on the cord of headphones in the USB-C port. The kernel already understands them.

use crate::port::place;
use crate::report::note;
use std::ffi::c_ulong;
use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Button {
    PlayPause,
    Next,
    Previous,
    Louder,
    Quieter,
}

const INPUTS: &str = "/sys/class/input";
/// The kernel's `struct input_event`: the time in two long numbers, a type, a code and a value.
const TIME: usize = 2 * size_of::<c_ulong>();
const EVENT: usize = TIME + 8;
const KEY: u16 = 1;
const PRESSED: i32 = 1;

fn button(code: u16) -> Option<Button> {
    match code {
        114 => Some(Button::Quieter),
        115 => Some(Button::Louder),
        163 => Some(Button::Next),
        164 => Some(Button::PlayPause),
        165 => Some(Button::Previous),
        _ => None,
    }
}

/// The code of a key that has just been pressed, not one that is held or let go.
fn pressed(event: &[u8; EVENT]) -> Option<u16> {
    let word = |at: usize| u16::from_le_bytes([event[TIME + at], event[TIME + at + 1]]);
    let value = i32::from(word(4)) | i32::from(word(6)) << 16;
    (word(0) == KEY && value == PRESSED).then(|| word(2))
}

/// Never the screen or the power button, which are not on USB.
fn on_usb(device: &Path) -> bool {
    device
        .iter()
        .filter_map(|part| part.to_str()?.strip_prefix("usb"))
        .any(|number| !number.is_empty() && number.bytes().all(|digit| digit.is_ascii_digit()))
}

fn find() -> Option<PathBuf> {
    let inputs = fs::read_dir(place(INPUTS)).ok()?;
    let events =
        inputs.flatten().filter(|input| input.file_name().as_encoded_bytes().starts_with(b"event"));
    events.filter_map(|event| event.path().canonicalize().ok()).find(|device| on_usb(device))
}

fn open() -> Option<File> {
    let device = find()?;
    let file = File::open(place("/dev/input").join(device.file_name()?)).ok()?;
    let keys = fs::read_to_string(device.join("device/capabilities/key")).unwrap_or_default();
    let form = fs::read(device.join("device/device/report_descriptor")).unwrap_or_default();
    note(&format!("USB-C: buttons {} {form:02x?}", keys.trim()));
    unsafe extern "C" {
        fn ioctl(file: i32, request: c_ulong, ...) -> i32;
    }
    const EVIOCGRAB: c_ulong = 0x4004_4590;
    // SAFETY: the file is open and the argument is a plain number.
    // It keeps the presses from the rest of the Kindle for as long as the file is open.
    if unsafe { ioctl(file.as_raw_fd(), EVIOCGRAB, 1) } < 0 {
        note("USB-C: the buttons are shared");
    }
    Some(file)
}

/// Passes on what is pressed until the headphones are gone.
pub fn watch(press: impl Fn(Button)) {
    // They appear a moment after the sound device.
    let found = (0..30).find_map(|_| {
        open().or_else(|| {
            thread::sleep(Duration::from_millis(100));
            None
        })
    });
    let Some(mut device) = found else {
        note("USB-C: no buttons");
        return;
    };
    let mut events = [0; 16 * EVENT];
    loop {
        let size = match device.read(&mut events) {
            Ok(0) => return,
            Ok(size) => size,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return,
        };
        for code in events[..size].as_chunks().0.iter().filter_map(pressed) {
            match button(code) {
                Some(button) => press(button),
                None => note(&format!("USB-C: button {code} is not known")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_new_press_counts() {
        let event = |kind: u16, code: u16, value: i32| {
            let mut event = vec![0xFF; TIME];
            event.extend([kind.to_le_bytes(), code.to_le_bytes()].concat());
            event.extend(value.to_le_bytes());
            <[u8; EVENT]>::try_from(event).unwrap()
        };
        assert_eq!(pressed(&event(1, 164, 1)), Some(164));
        for other in [event(1, 164, 0), event(1, 164, 2), event(4, 4, 1), event(0, 0, 0)] {
            assert_eq!(pressed(&other), None);
        }
    }

    #[test]
    fn only_headphones_are_listened_to() {
        let usb = "/sys/devices/platform/11211000.usb/11210000.xhci/usb1/1-1/1-1:1.3/\
                   0003:05AC:110B.0001/input/input2/event2";
        assert!(on_usb(Path::new(usb)));
        for other in [
            "/sys/devices/platform/11211000.usb/input/input0/event0",
            "/sys/devices/platform/1100f000.i2c/i2c-1/1-0024/input/input1/event1",
            "/sys/devices/virtual/input/input3/event3",
        ] {
            assert!(!on_usb(Path::new(other)), "{other}");
        }
    }
}
