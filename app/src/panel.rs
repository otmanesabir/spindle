//! Notices the panel that opens when the owner swipes down from the top of the Kindle's screen.
//!
//! It is a window of the Kindle's own app. Spindle only looks at its title, place and size.

use crate::draw::Rect;
use crate::report::note;
use crate::x11::{Connection, Other};
use std::io;

/// The Kindle's window manager reads this. The window is a system dialog like the panel, but
/// takes no keyboard focus from it (NKF). The area up to its last line stays clear of the grey
/// that covers everything else (LB). Only a part of it is ever drawn (HC), and nothing flashes
/// when it comes or goes (FS, FH).
pub const TITLE: &str = "L:D_N:spindle_ID:system_NKF:true_LB:ON_HC:true_FS:S_FH:S";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Panel {
    pub window: u32,
    pub area: Rect,
    /// How much of the screen is left below it.
    pub room: i32,
}

fn hidden(title: &str) -> bool {
    title.split('_').any(|part| part.starts_with("HIDE:") && part != "HIDE:false")
}

/// A sheet from the top of the screen that fills its width and most of its height.
fn panel(window: u32, other: &Other, screen: Rect) -> Option<Panel> {
    let Other { title, area, shown } = other;
    let sheet = (title.starts_with("L:D_") || title.starts_with("L:C_")) && title != TITLE;
    let fits =
        (area.x, area.y, area.w) == (0, 0, screen.w) && (screen.h / 2..screen.h).contains(&area.h);
    let room = screen.h - area.h;
    (*shown && sheet && fits && !hidden(title)).then_some(Panel { window, area: *area, room })
}

/// Tells whenever the panel opens, changes or closes.
pub fn watch(tell: impl Fn(Option<Panel>)) -> io::Result<()> {
    let mut screen = Connection::open()?;
    let mut open = None;
    let mut there = screen.watch()?.into_iter();
    loop {
        let window = match there.next() {
            Some(window) => window,
            None => screen.changed()?,
        };
        // First, so that no title is missed. Some windows get theirs only later.
        screen.watch_title(window)?;
        let other = screen.look(window)?;
        let found = match &other {
            Some(other) if other.title.starts_with("L:") => panel(window, other, screen.screen()?),
            _ => None,
        };
        let now = match (found, open) {
            (None, Some(Panel { window: gone, .. })) if gone == window => None,
            (None, _) => continue,
            (found, _) => found,
        };
        if now != open {
            if let (Some(Panel { area, .. }), Some(other)) = (now, &other) {
                note(&format!("a panel of {} by {} opened: {}", area.w, area.h, other.title));
            }
            open = now;
            tell(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::rect;

    #[test]
    fn only_a_sheet_from_the_top_with_room_below_is_the_panel() {
        let screen = rect(0, 0, 1236, 1648);
        let is = |title: &str, area, shown| {
            panel(7, &Other { title: title.into(), area, shown }, screen).map(|panel| panel.room)
        };
        let sheet = rect(0, 0, 1236, 1330);
        assert_eq!(is("L:D_N:any_ID:system", sheet, true), Some(318));
        assert_eq!(is("L:C_N:any_HIDE:false", sheet, true), Some(318));
        assert_eq!(is("L:D_N:any", sheet, false), None, "not shown");
        assert_eq!(is("L:D_N:any_HIDE:true", sheet, true), None, "hidden");
        assert_eq!(is("L:D_N:any_HIDE:background", sheet, true), None, "hidden");
        assert_eq!(is("L:A_N:application_ID:book", sheet, true), None, "an app");
        assert_eq!(is(TITLE, sheet, true), None, "Spindle's own");
        assert_eq!(is("L:D_N:dialog", rect(100, 300, 1036, 900), true), None, "a dialog");
        assert_eq!(is("L:C_N:topBar", rect(0, 0, 1236, 150), true), None, "a bar");
        assert_eq!(is("L:D_N:any", rect(0, 318, 1236, 1330), true), None, "a sheet from below");
        assert_eq!(is("L:D_N:any", screen, true), None, "all of the screen");
    }
}
