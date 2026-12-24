//! Draws the model for a 300 dpi e-ink screen and says what each part of it does when tapped.
//!
//! Lengths are in pixels at 1236 across and scale with the window. 118 pixels are one centimetre,
//! the smallest comfortable tap target.

use crate::draw::{BLACK, Canvas, Face, Fonts, GREY, LIGHT, Rect, WHITE, rect};
use crate::model::*;
use std::time::{Duration, Instant};

const DESIGN_WIDTH: f32 = 1236.0;
const MARGIN: i32 = 88;
const TOUCH: i32 = 132;
const ROW: i32 = 134;

pub struct Target {
    pub area: Rect,
    pub action: Action,
}

pub struct Screen {
    pub canvas: Canvas,
    pub targets: Vec<Target>,
}

impl Screen {
    pub fn hit(&self, x: i32, y: i32) -> Option<&Target> {
        self.targets.iter().rev().find(|target| target.area.contains(x, y))
    }
}

/// The side of the square artwork for a window this size.
pub fn artwork_side(width: i32, height: i32) -> usize {
    let scale = width as f32 / DESIGN_WIDTH;
    let wide = width - 2 * (MARGIN as f32 * scale) as i32;
    let tall = height - (588.0 * scale) as i32;
    wide.min(tall).max(1) as usize
}

fn about(update: &Update) -> Notice {
    let own = env!("CARGO_PKG_VERSION");
    let again = Some(("Try again".into(), Box::new(Action::LookForUpdate)));
    let (title, body, button) = match update {
        Update::Looking => ("Looking for an update".into(), String::new(), None),
        Update::Newest => {
            ("Spindle is up to date".into(), format!("This is version {own}, the newest."), None)
        }
        Update::Offered(offer) => (
            format!("Version {} is available", offer.version),
            format!("You have {own}. Music stops while Spindle updates."),
            Some(("Update".into(), Box::new(Action::InstallUpdate(offer.clone())))),
        ),
        Update::Installing(offer) => (
            format!("Updating to {}", offer.version),
            "Spindle opens again by itself. If it doesn’t, tap it in your library.".into(),
            None,
        ),
        Update::Failed(reason) => ("Spindle wasn’t updated".into(), reason.clone(), again),
    };
    Notice { title, body, button }
}

pub fn draw(model: &Model, fonts: &mut Fonts, width: i32, height: i32, now: Instant) -> Screen {
    let mut page = Page {
        canvas: Canvas::new(width, height),
        targets: Vec::new(),
        fonts,
        scale: width as f32 / DESIGN_WIDTH,
        width: DESIGN_WIDTH as i32,
        height: (height as f32 * DESIGN_WIDTH / width as f32) as i32,
    };
    match &model.view {
        View::Playing => page.playing(model, now),
        View::Library { shelf, page: number } => page.library(model, *shelf, *number),
        View::Tracks { collection, page: number } => page.tracks(model, collection, *number),
        View::Notice(notice) => {
            page.notice(notice);
            if model.signed_out {
                page.now_playing(model);
            }
        }
        View::Update(update) => {
            page.notice(&about(update));
            page.chevron(MARGIN + 14, 84, -1, BLACK);
            page.text(Face::Bold, 38, MARGIN + 48, 97, 400, BLACK, "Library");
            page.tap(rect(0, 0, 420, 150), Action::Show(model.places.last_shelf()));
        }
    }
    Screen { canvas: page.canvas, targets: page.targets }
}

const FULL_ROW: i32 = 268;
const SHORT_ROW: i32 = 150;

/// The height of the row below the Kindle's panel, if there is room for one.
pub fn row_height(width: i32, room: i32) -> Option<i32> {
    let height = |design: i32| (design as f32 * width as f32 / DESIGN_WIDTH).round() as i32;
    [FULL_ROW, SHORT_ROW].map(height).into_iter().find(|&height| height <= room)
}

/// The controls below the Kindle's panel, in the style of its own sliders.
pub fn row(model: &Model, fonts: &mut Fonts, width: i32, height: i32) -> Screen {
    let mut page = Page {
        canvas: Canvas::new(width, height),
        targets: Vec::new(),
        fonts,
        scale: width as f32 / DESIGN_WIDTH,
        width: DESIGN_WIDTH as i32,
        height: (height as f32 * DESIGN_WIDTH / width as f32) as i32,
    };
    page.row(model);
    Screen { canvas: page.canvas, targets: page.targets }
}

struct Page<'a> {
    canvas: Canvas,
    targets: Vec<Target>,
    fonts: &'a mut Fonts,
    scale: f32,
    width: i32,
    height: i32,
}

fn clock(time: Duration) -> String {
    let seconds = time.as_secs();
    match seconds / 3600 {
        0 => format!("{}:{:02}", seconds / 60, seconds % 60),
        hours => format!("{hours}:{:02}:{:02}", seconds / 60 % 60, seconds % 60),
    }
}

impl Page<'_> {
    fn px(&self, length: i32) -> i32 {
        (length as f32 * self.scale).round() as i32
    }

    fn area(&self, area: Rect) -> Rect {
        let (x, y) = (self.px(area.x), self.px(area.y));
        rect(x, y, self.px(area.right()) - x, self.px(area.bottom()) - y)
    }

    fn fill(&mut self, area: Rect, shade: u8) {
        let area = self.area(area);
        self.canvas.fill(rect(area.x, area.y, area.w.max(1), area.h.max(1)), shade);
    }

    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, face: Face, size: i32, x: i32, y: i32, width: i32, shade: u8, text: &str) {
        let pixels = size as f32 * self.scale;
        let text = self.fonts.fit(face, pixels, text, width as f32 * self.scale);
        let (x, y) = (self.px(x), self.px(y));
        self.canvas.text(self.fonts, face, pixels, x, y, shade, &text);
    }

    fn measure(&mut self, face: Face, size: i32, text: &str) -> i32 {
        let width = self.fonts.width(face, size as f32 * self.scale, text);
        (width / self.scale).ceil() as i32
    }

    fn text_right(&mut self, face: Face, size: i32, right: i32, y: i32, shade: u8, text: &str) {
        let width = self.measure(face, size, text);
        self.text(face, size, right - width, y, width + 8, shade, text);
    }

    fn stroke(&mut self, points: &[(i32, i32)], width: i32, shade: u8) {
        let at = |(x, y): (i32, i32)| (x as f32 * self.scale, y as f32 * self.scale);
        for pair in points.windows(2) {
            self.canvas.stroke(at(pair[0]), at(pair[1]), width as f32 * self.scale, shade);
        }
    }

    fn polygon(&mut self, points: &[(i32, i32)], shade: u8) {
        let points: Vec<_> =
            points.iter().map(|&(x, y)| (x as f32 * self.scale, y as f32 * self.scale)).collect();
        self.canvas.polygon(&points, shade);
    }

    fn circle(&mut self, x: i32, y: i32, radius: i32, shade: u8) {
        let scale = self.scale;
        self.canvas.circle(x as f32 * scale, y as f32 * scale, radius as f32 * scale, shade);
    }

    fn tap(&mut self, area: Rect, action: Action) {
        let area = self.area(area);
        self.targets.push(Target { area, action });
    }

    fn chevron(&mut self, x: i32, y: i32, direction: i32, shade: u8) {
        let reach = 13 * direction;
        self.stroke(&[(x - reach, y - 26), (x + reach, y), (x - reach, y + 26)], 6, shade);
    }

    fn close_button(&mut self) {
        let (x, y) = (self.width - MARGIN - 20, 84);
        self.stroke(&[(x - 20, y - 20), (x + 20, y + 20)], 6, BLACK);
        self.stroke(&[(x - 20, y + 20), (x + 20, y - 20)], 6, BLACK);
        self.tap(rect(x - TOUCH / 2, y - TOUCH / 2, TOUCH, TOUCH), Action::Quit);
    }

    fn status(&mut self, model: &Model) {
        let text = match (model.online, model.battery) {
            (false, _) => "Offline".to_owned(),
            (true, Some(level @ 0..=10)) => format!("Battery {level}%"),
            _ => return,
        };
        self.text_right(Face::Text, 34, self.width - MARGIN - TOUCH, 96, GREY, &text);
    }

    fn playing(&mut self, model: &Model, now: Instant) {
        self.chevron(MARGIN + 14, 84, -1, BLACK);
        let label = if model.signed_out { "Sign in" } else { "Library" };
        self.text(Face::Bold, 38, MARGIN + 48, 97, 400, BLACK, label);
        self.tap(rect(0, 0, 420, 150), Action::Show(model.places.last()));
        self.close_button();
        self.status(model);

        let player = &model.player;
        let Some(track) = &player.track else {
            self.idle(model);
            return;
        };
        let side = artwork_side(self.canvas.width, self.canvas.height) as i32;
        let left = (self.canvas.width - side) / 2;
        let top = self.px(150);
        match &player.artwork {
            Some(art) => self.canvas.picture(art, left, top),
            None => {
                self.canvas.fill(rect(left, top, side, side), 0xEE);
                let middle = (left + side / 2) as f32 / self.scale;
                let height = (top + side / 2) as f32 / self.scale;
                self.circle(middle as i32, height as i32, 150, WHITE);
                self.circle(middle as i32, height as i32, 18, LIGHT);
            }
        }

        let bottom = 150 + (side as f32 / self.scale) as i32;
        let width = self.width - 2 * MARGIN;
        self.text(Face::Title, 62, MARGIN, bottom + 82, width, BLACK, &track.title);
        let detail = match (&model.message, &player.elsewhere) {
            (Some(message), _) => message.clone(),
            (None, Some(device)) if device.is_empty() => "Press Play here to go on".into(),
            (None, Some(device)) => format!("Playing on {device}"),
            _ => track.artist.clone(),
        };
        let face = if model.message.is_some() { Face::Bold } else { Face::Text };
        self.text(face, 42, MARGIN, bottom + 138, width, GREY, &detail);
        match player.volume_shown(now) {
            Some(_) => self.volume(player.volume, bottom + 192),
            None => self.progress(player, track, bottom + 192, now),
        }
        match &player.elsewhere {
            Some(_) => self.wide_button("Play here", bottom + 256, Action::PlayHere),
            None => self.controls(player, bottom + 318),
        }
    }

    fn idle(&mut self, model: &Model) {
        let middle = self.height / 2;
        self.circle(self.width / 2, middle - 330, 170, 0xEE);
        self.circle(self.width / 2, middle - 330, 62, WHITE);
        self.circle(self.width / 2, middle - 330, 14, BLACK);
        self.centred(Face::Title, 64, middle, BLACK, "Nothing playing");
        let hint = model.message.as_deref().unwrap_or("Pick something from your library.");
        self.centred(Face::Text, 42, middle + 76, GREY, hint);
        self.wide_button("Open library", middle + 170, Action::Show(model.places.last()));
    }

    fn centred(&mut self, face: Face, size: i32, y: i32, shade: u8, text: &str) {
        let width = self.measure(face, size, text).min(self.width - 2 * MARGIN);
        self.text(face, size, (self.width - width) / 2, y, width + 8, shade, text);
    }

    fn wide_button(&mut self, label: &str, y: i32, action: Action) {
        let width = self.measure(Face::Bold, 42, label) + 128;
        let area = rect((self.width - width) / 2, y, width, 124);
        self.fill(area, BLACK);
        self.centred(Face::Bold, 42, y + 77, WHITE, label);
        self.tap(area, action);
    }

    fn progress(&mut self, player: &Player, track: &Track, y: i32, now: Instant) {
        // E-ink keeps every redraw visible for a moment, so the time moves in ten-second steps.
        let elapsed = player.elapsed(now);
        let shown = match player.playback {
            Playback::Playing => Duration::from_secs(elapsed.as_secs() / 10 * 10),
            _ => elapsed,
        };
        let width = self.width - 2 * MARGIN;
        let part = shown.as_secs_f32() / track.length.as_secs_f32().max(1.0);
        let reached = (width as f32 * part.min(1.0)) as i32;
        self.fill(rect(MARGIN, y - 1, width, 3), LIGHT);
        self.fill(rect(MARGIN, y - 3, reached, 6), BLACK);
        self.circle(MARGIN + reached.clamp(11, width - 11), y, 11, BLACK);
        self.text(Face::Text, 32, MARGIN, y + 54, 200, GREY, &clock(shown));
        self.text_right(Face::Text, 32, self.width - MARGIN, y + 54, GREY, &clock(track.length));
        const STEPS: i32 = 50;
        if player.elsewhere.is_some() {
            return;
        }
        for step in 0..STEPS {
            let (from, to) = (width * step / STEPS, width * (step + 1) / STEPS);
            let part = (1000 * step / STEPS) as u16;
            self.tap(rect(MARGIN + from, y - 44, to - from, 88), Action::Seek(part));
        }
    }

    /// Takes no taps: one meant for the song would make the music suddenly loud.
    fn volume(&mut self, percent: u8, y: i32) {
        const BLOCKS: i32 = 20;
        const GAP: i32 = 10;
        let width = self.width - 2 * MARGIN + GAP;
        for block in 0..BLOCKS {
            let (from, to) = (width * block / BLOCKS, width * (block + 1) / BLOCKS - GAP);
            let full = block * 100 < i32::from(percent) * BLOCKS;
            let (height, shade) = if full { (22, BLACK) } else { (6, LIGHT) };
            self.fill(rect(MARGIN + from, y - height / 2, to - from, height), shade);
        }
        self.text(Face::Bold, 32, MARGIN, y + 54, 300, BLACK, "Volume");
        self.text_right(Face::Bold, 32, self.width - MARGIN, y + 54, BLACK, &format!("{percent}%"));
    }

    fn speaker(&mut self, x: i32, y: i32) {
        self.fill(rect(x, y - 11, 16, 22), BLACK);
        self.polygon(
            &[(x + 12, y - 11), (x + 34, y - 29), (x + 34, y + 29), (x + 12, y + 11)],
            BLACK,
        );
    }

    fn play_symbol(&mut self, playback: Playback, x: i32, y: i32, shade: u8) {
        match playback {
            Playback::Playing => {
                self.fill(rect(x - 23, y - 27, 15, 54), shade);
                self.fill(rect(x + 8, y - 27, 15, 54), shade);
            }
            Playback::Loading => {
                for step in -1..=1 {
                    self.circle(x + step * 26, y, 7, shade);
                }
            }
            _ => self.polygon(&[(x - 19, y - 31), (x + 33, y), (x - 19, y + 31)], shade),
        }
    }

    /// Backwards for -1, forwards for 1.
    fn skip_symbol(&mut self, direction: i32, x: i32, y: i32) {
        let tip = x + direction * 22;
        let back = x - direction * 24;
        self.polygon(&[(back, y - 30), (tip, y), (back, y + 30)], BLACK);
        self.fill(rect(tip + direction.min(0) * 8, y - 30, 8, 60), BLACK);
    }

    fn row(&mut self, model: &Model) {
        const EDGE: i32 = 67;
        let player = &model.player;
        let Some(track) = &player.track else { return };
        let full = self.height > (FULL_ROW + SHORT_ROW) / 2;
        let y = 74;
        let gap = 138;
        let last = self.width - EDGE - 30 - if full { 0 } else { 2 * gap };
        let songs = last - 2 * gap - 90 - EDGE;
        self.text(Face::Bold, 40, EDGE, y - 14, songs, BLACK, &track.title);
        let detail = model.message.as_deref().unwrap_or(&track.artist);
        self.text(Face::Text, 34, EDGE, y + 30, songs, GREY, detail);

        let button = |x: i32| rect(x - gap / 2, y - 70, gap, 140);
        self.skip_symbol(-1, last - 2 * gap, y);
        self.tap(button(last - 2 * gap), Action::Previous);
        self.play_symbol(player.playback, last - gap, y, BLACK);
        self.tap(button(last - gap), Action::PlayPause);
        self.skip_symbol(1, last, y);
        self.tap(button(last), Action::Next);
        if full {
            self.slider(player.volume, EDGE, 208);
        } else {
            self.minus(last + gap, y);
            self.tap(button(last + gap), Action::Quieter);
            self.plus(last + 2 * gap, y);
            self.tap(button(last + 2 * gap), Action::Louder);
        }
        self.fill(rect(0, self.height - 3, self.width, 3), BLACK);
    }

    fn minus(&mut self, x: i32, y: i32) {
        self.fill(rect(x - 18, y - 2, 36, 4), BLACK);
    }

    fn plus(&mut self, x: i32, y: i32) {
        self.minus(x, y);
        self.fill(rect(x - 2, y - 18, 4, 36), BLACK);
    }

    fn slider(&mut self, percent: u8, edge: i32, y: i32) {
        const STEPS: i32 = 20;
        const KNOB: i32 = 32;
        let label = format!("Volume {percent}%");
        self.text(Face::Text, 34, edge, y - 46, 400, BLACK, &label);
        let (from, to) = (edge + 80, self.width - edge - 80);
        let at = |part: i32, of: i32| from + (to - from) * part / of;
        let knob = at(percent.min(100).into(), 100);
        self.fill(rect(from, y - 2, to - from, 4), BLACK);
        self.fill(rect(from, y - 6, knob - from, 12), BLACK);
        self.circle(knob, y, KNOB, BLACK);
        self.circle(knob, y, KNOB - 3, WHITE);
        self.minus(edge + 18, y);
        self.plus(self.width - edge - 18, y);
        let (top, height) = (y - 60, 118);
        let half = (to - from) / STEPS / 2;
        for step in 0..=STEPS {
            let area = rect(at(step, STEPS) - half, top, 2 * half + 1, height);
            self.tap(area, Action::Volume((step * 100 / STEPS) as u8));
        }
        self.tap(rect(0, top, from - half, height), Action::Quieter);
        self.tap(rect(to + half, top, self.width - to - half, height), Action::Louder);
    }

    fn controls(&mut self, player: &Player, y: i32) {
        let centre = self.width / 2;
        let button = |x: i32, half: i32| rect(x - half, y - 74, 2 * half, 148);

        self.circle(centre, y, 72, BLACK);
        self.play_symbol(player.playback, centre, y, WHITE);
        self.tap(button(centre, 86), Action::PlayPause);

        for (direction, action) in [(-1, Action::Previous), (1, Action::Next)] {
            let x = centre + direction * 212;
            self.skip_symbol(direction, x, y);
            self.tap(button(x, 90), action);
        }

        let (quieter, louder) = (MARGIN + 36, self.width - MARGIN - 36);
        self.speaker(MARGIN, y);
        self.fill(rect(MARGIN + 48, y - 3, 32, 6), BLACK);
        let right = self.width - MARGIN;
        self.speaker(right - 80, y);
        self.fill(rect(right - 32, y - 3, 32, 6), BLACK);
        self.fill(rect(right - 19, y - 16, 6, 32), BLACK);
        self.tap(button(quieter, 90), Action::Quieter);
        self.tap(button(louder, 90), Action::Louder);
    }

    fn heading(&mut self, title: &str) {
        self.text(Face::Title, 84, MARGIN, 262, self.width - 2 * MARGIN, BLACK, title);
    }

    fn library(&mut self, model: &Model, shelf: Shelf, number: usize) {
        self.chevron(MARGIN + 14, 84, -1, BLACK);
        self.text(Face::Bold, 38, MARGIN + 48, 97, 500, BLACK, "Now playing");
        self.tap(rect(0, 0, 520, 150), Action::Show(View::Playing));
        self.close_button();
        self.status(model);
        self.heading("Library");
        if model.updates {
            self.text_right(Face::Text, 38, self.width - MARGIN, 262, GREY, "Update Spindle");
            self.tap(rect(self.width - 400, 160, 400, 136), Action::LookForUpdate);
        }

        let mut x = MARGIN;
        for each in Shelf::ALL {
            let width = self.measure(Face::Bold, 42, each.name());
            let shade = if each == shelf { BLACK } else { GREY };
            let face = if each == shelf { Face::Bold } else { Face::Text };
            self.text(face, 42, x, 362, width + 8, shade, each.name());
            if each == shelf {
                self.fill(rect(x, 384, width, 6), BLACK);
            }
            let area = rect(x - 30, 300, width + 60, TOUCH);
            self.tap(area, Action::Show(model.places.shelf(each)));
            x += width + 64;
        }
        let empty = "Nothing here yet.";
        let Some(items) = self.loaded(&model.shelf, empty, 420) else {
            self.now_playing(model);
            return;
        };
        let top = 424;
        let (range, number, pages) = self.pages(items.len(), top, number);
        for (row, item) in items[range].iter().enumerate() {
            let y = top + row as i32 * ROW;
            let width = self.width - 2 * MARGIN - 50;
            self.text(Face::Title, 48, MARGIN, y + 62, width, BLACK, &item.title);
            self.text(Face::Text, 34, MARGIN, y + 106, width, GREY, &item.detail);
            self.chevron(self.width - MARGIN - 13, y + 67, 1, LIGHT);
            self.tap(rect(0, y, self.width, ROW), Action::Show(model.places.tracks(item)));
        }
        self.pager(number, pages, |page| View::Library { shelf, page });
        self.now_playing(model);
    }

    fn tracks(&mut self, model: &Model, collection: &Collection, number: usize) {
        self.chevron(MARGIN + 14, 84, -1, BLACK);
        self.text(Face::Bold, 38, MARGIN + 48, 97, 400, BLACK, "Library");
        self.tap(rect(0, 0, 420, 150), Action::Show(model.places.last_shelf()));
        self.close_button();
        self.status(model);

        let width = self.width - 2 * MARGIN - 370;
        self.text(Face::Title, 68, MARGIN, 246, width, BLACK, &collection.title);
        self.text(Face::Text, 36, MARGIN, 308, width, GREY, &collection.detail);
        let (x, y) = (self.width - MARGIN - 66, 246);
        self.circle(x, y, 66, BLACK);
        self.polygon(&[(x - 17, y - 28), (x + 30, y), (x - 17, y + 28)], WHITE);
        self.tap(
            rect(x - 90, y - 90, 180, 180),
            Action::Play { collection: collection.clone(), track: None },
        );
        self.shuffle_button(x - 180, y, model.player.shuffle);

        let Some(items) = self.loaded(&model.tracks, "No songs here.", 380) else {
            self.now_playing(model);
            return;
        };
        let top = 370;
        let (range, number, pages) = self.pages(items.len(), top, number);
        let first = range.start;
        let current = model.player.track.as_ref().map(|track| track.uri.as_str());
        for (row, track) in items[range].iter().enumerate() {
            let y = top + row as i32 * ROW;
            let playing = current == Some(&track.uri);
            let place = format!("{}", first + row + 1);
            if playing {
                self.polygon(&[(MARGIN, y + 34), (MARGIN + 26, y + 50), (MARGIN, y + 66)], BLACK);
            } else {
                self.text(Face::Text, 34, MARGIN, y + 60, 80, GREY, &place);
            }
            let face = if playing { Face::Bold } else { Face::Text };
            let width = self.width - 2 * MARGIN - 250;
            self.text(face, 44, MARGIN + 92, y + 60, width, BLACK, &track.title);
            self.text(Face::Text, 34, MARGIN + 92, y + 104, width, GREY, &track.artist);
            let right = self.width - MARGIN;
            self.text_right(Face::Text, 34, right, y + 60, GREY, &clock(track.length));
            self.tap(
                rect(0, y, self.width, ROW),
                Action::Play { collection: collection.clone(), track: Some(track.uri.clone()) },
            );
        }
        self.pager(number, pages, |page| View::Tracks { collection: collection.clone(), page });
        self.now_playing(model);
    }

    fn loaded<'m, T>(&mut self, load: &'m Load<Vec<T>>, empty: &str, y: i32) -> Option<&'m [T]> {
        let text = match load {
            Load::Ready(items) if !items.is_empty() => return Some(items),
            Load::Ready(_) => empty,
            Load::Waiting => "Loading…",
            Load::Failed(reason) => {
                self.wide_button("Try again", y + 260, Action::Retry);
                reason
            }
        };
        self.centred(Face::Text, 42, y + 200, GREY, text);
        None
    }

    /// Where the list ends: above the pager and the now-playing strip.
    fn list_bottom(&self) -> i32 {
        self.height - 300
    }

    /// What to show, and on which page of how many. A list can have become shorter meanwhile.
    fn pages(
        &self,
        items: usize,
        top: i32,
        number: usize,
    ) -> (std::ops::Range<usize>, usize, usize) {
        let rows = ((self.list_bottom() - top) / ROW).max(1) as usize;
        let pages = items.div_ceil(rows);
        let number = number.min(pages.saturating_sub(1));
        let start = number * rows;
        (start..(start + rows).min(items), number, pages)
    }

    fn pager(&mut self, number: usize, pages: usize, view: impl Fn(usize) -> View) {
        if pages < 2 {
            return;
        }
        let y = self.height - 222;
        let middle = self.width / 2;
        self.centred(Face::Text, 34, y + 12, GREY, &format!("{} of {pages}", number + 1));
        if number > 0 {
            self.chevron(middle - 150, y, -1, BLACK);
            self.tap(rect(0, y - 70, middle - 60, 140), Action::Show(view(number - 1)));
        }
        if number + 1 < pages {
            self.chevron(middle + 150, y, 1, BLACK);
            self.tap(rect(middle + 60, y - 70, middle - 60, 140), Action::Show(view(number + 1)));
        }
    }

    fn now_playing(&mut self, model: &Model) {
        let Some(track) = &model.player.track else { return };
        let top = self.height - 146;
        self.fill(rect(0, top, self.width, 3), BLACK);
        let width = self.width - 2 * MARGIN - 130;
        self.text(Face::Bold, 38, MARGIN, top + 62, width, BLACK, &track.title);
        let detail = model.message.as_deref().unwrap_or(&track.artist);
        self.text(Face::Text, 32, MARGIN, top + 106, width, GREY, detail);
        self.tap(rect(0, top, self.width, 146), Action::Show(View::Playing));
        let (x, y) = (self.width - MARGIN - 26, top + 74);
        if model.player.playback == Playback::Playing {
            self.fill(rect(x - 20, y - 26, 13, 52), BLACK);
            self.fill(rect(x + 7, y - 26, 13, 52), BLACK);
        } else {
            self.polygon(&[(x - 18, y - 28), (x + 28, y), (x - 18, y + 28)], BLACK);
        }
        self.tap(rect(x - 80, top, 160 + MARGIN, 146), Action::PlayPause);
    }

    fn shuffle_button(&mut self, x: i32, y: i32, on: bool) {
        let shade = if on { WHITE } else { BLACK };
        if on {
            self.circle(x, y, 66, BLACK);
        }
        for side in [-1, 1] {
            let (start, end) = (y - 19 * side, y + 19 * side);
            self.stroke(
                &[(x - 34, start), (x - 18, start), (x + 14, end), (x + 32, end)],
                6,
                shade,
            );
            self.stroke(&[(x + 22, end - 12), (x + 34, end), (x + 22, end + 12)], 6, shade);
        }
        self.tap(rect(x - 90, y - 90, 180, 180), Action::Shuffle);
    }

    fn notice(&mut self, notice: &Notice) {
        self.close_button();
        let width = self.width - 2 * MARGIN;
        let scale = self.scale;
        let mut y = 430;
        for line in
            self.fonts.wrap(Face::Title, 80.0 * scale, &notice.title, width as f32 * scale, 3)
        {
            self.text(Face::Title, 80, MARGIN, y, width, BLACK, &line);
            y += 98;
        }
        y += 14;
        for paragraph in notice.body.split('\n') {
            for line in
                self.fonts.wrap(Face::Text, 44.0 * scale, paragraph, width as f32 * scale, 12)
            {
                self.text(Face::Text, 44, MARGIN, y, width, BLACK, &line);
                y += 64;
            }
            y += 24;
        }
        if let Some((label, action)) = &notice.button {
            let wide = self.measure(Face::Bold, 42, label) + 128;
            let area = rect(MARGIN, y + 20, wide, 124);
            self.fill(area, BLACK);
            self.text(Face::Bold, 42, MARGIN + 64, y + 97, wide, WHITE, label);
            self.tap(area, Action::clone(action));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::artwork;
    use crate::jpeg::Image;
    use crate::update::Offer;
    use std::rc::Rc;

    const SIZE: (i32, i32) = (1236, 1648);

    fn track(number: usize, title: &str, artist: &str) -> Track {
        Track {
            uri: format!("spotify:track:{number}"),
            title: title.into(),
            artist: artist.into(),
            length: Duration::from_secs(154 + 37 * number as u64 % 200),
            artwork: None,
        }
    }

    /// An original picture: a pale sun over dark hills.
    fn cover() -> Image {
        let side = 640;
        let shade = |x: f32, y: f32| {
            let hills = 0.66 + 0.07 * (x * 7.0).sin() + 0.03 * (x * 17.0 + 1.0).sin();
            let near = 0.82 + 0.05 * (x * 5.0 + 2.0).cos();
            match () {
                _ if y > near => 18.0,
                _ if y > hills => 62.0 + 60.0 * (y - hills),
                _ if (x - 0.62).hypot(y - 0.36) < 0.17 => 250.0,
                _ => 120.0 + 110.0 * y,
            }
        };
        let at = |i: usize| i as f32 / side as f32;
        let pixels = (0..side * side).map(|i| shade(at(i % side), at(i / side)) as u8).collect();
        Image { width: side, height: side, pixels }
    }

    fn model(view: View) -> Model {
        let songs = [
            ("Paper Lanterns", "Marlow & the Tides"),
            ("Slow Weather", "Ines Okafor"),
            ("Kitchen Light", "Northbound"),
            ("Half a Map", "Marlow & the Tides"),
            ("The Long Way Down to the Harbour and Back Again Before Morning", "Ada Venn"),
            ("夜の図書館", "青木ミドリ"),
            ("Übergangsjacke", "Kaltfront Süd"),
            ("Тихий двор", "Лена Орлова"),
            ("Small Hours", "Ines Okafor"),
        ];
        let tracks: Vec<Track> =
            songs.iter().cycle().take(31).enumerate().map(|(i, s)| track(i, s.0, s.1)).collect();
        let shelf = [
            "Reading, quietly",
            "Sunday kitchen",
            "Rain on the window",
            "Long drives",
            "Focus",
            "Piano after dark",
            "Old favourites",
            "New this month",
            "Running",
            "Winter",
        ];
        let shelf = shelf.iter().enumerate().map(|(i, title)| Collection {
            uri: format!("spotify:playlist:{i}"),
            title: (*title).into(),
            detail: format!("{} songs", 18 + i * 13),
        });
        Model {
            view,
            player: Player {
                playback: Playback::Playing,
                track: Some(tracks[0].clone()),
                position: Some(Position { at: Duration::from_secs(63), when: Instant::now() }),
                volume: 30,
                volume_set: None,
                shuffle: false,
                artwork: Some(Rc::new(artwork(&cover(), artwork_side(SIZE.0, SIZE.1)))),
                elsewhere: None,
            },
            shelf: Load::Ready(shelf.collect()),
            tracks: Load::Ready(tracks),
            battery: Some(64),
            online: true,
            signed_out: false,
            updates: false,
            message: None,
            places: Places::default(),
        }
    }

    fn show(name: &str, model: &Model) -> Screen {
        let screen = draw(model, &mut Fonts::new(), SIZE.0, SIZE.1, Instant::now());
        save(name, &screen);
        screen
    }

    fn save(name: &str, screen: &Screen) {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../target/screens");
        std::fs::create_dir_all(folder).unwrap();
        let mut file =
            format!("P5 {} {} 255\n", screen.canvas.width, screen.canvas.height).into_bytes();
        file.extend_from_slice(&screen.canvas.pixels);
        std::fs::write(format!("{folder}/{name}.pgm"), file).unwrap();
        for target in &screen.targets {
            if !matches!(target.action, Action::Seek(_) | Action::Volume(_)) {
                assert!(target.area.w >= 118 && target.area.h >= 118, "{name}: {:?}", target.area);
            }
        }
    }

    fn collection() -> Collection {
        Collection {
            uri: "spotify:playlist:0".into(),
            title: "Reading, quietly".into(),
            detail: "31 songs".into(),
        }
    }

    #[test]
    fn every_screen_draws_with_large_targets() {
        show("playing", &model(View::Playing));
        let library = View::Library { shelf: Shelf::Playlists, page: 0 };
        show("library", &model(library.clone()));
        show("tracks", &model(View::Tracks { collection: collection(), page: 0 }));

        let mut long = model(View::Playing);
        let Load::Ready(tracks) = &long.tracks else { panic!() };
        long.player.track = Some(tracks[4].clone());
        long.player.artwork = None;
        long.player.playback = Playback::Paused;
        long.battery = Some(8);
        show("no-artwork", &long);

        let mut foreign = model(View::Playing);
        let Load::Ready(tracks) = &foreign.tracks else { panic!() };
        foreign.player.track = Some(tracks[5].clone());
        foreign.message = Some("Headphones disconnected".into());
        foreign.player.playback = Playback::Paused;
        show("disconnected", &foreign);

        let mut elsewhere = model(View::Playing);
        elsewhere.player.elsewhere = Some("Living room".into());
        show("elsewhere", &elsewhere);

        let mut louder = model(View::Playing);
        louder.player.volume = 45;
        louder.player.volume_set = Some(Instant::now());
        let screen = show("volume", &louder);
        assert!(!screen.targets.iter().any(|target| matches!(target.action, Action::Seek(_))));

        let mut idle = model(View::Playing);
        idle.player.track = None;
        show("idle", &idle);

        let mut offline = model(library.clone());
        offline.online = false;
        offline.shelf = Load::Failed("Spindle can’t reach Spotify.".into());
        show("offline", &offline);

        let mut updates = model(library.clone());
        let offered = |screen: Screen| {
            screen.targets.iter().any(|target| target.action == Action::LookForUpdate)
        };
        assert!(!offered(show("library", &updates)), "the owner did not ask for updates");
        updates.updates = true;
        assert!(offered(show("library-updates", &updates)));

        let offer = Offer::example("0.2.0");
        for (name, update) in [
            ("update-looking", Update::Looking),
            ("update-newest", Update::Newest),
            ("update-offered", Update::Offered(offer.clone())),
            ("update-installing", Update::Installing(offer)),
            ("update-failed", Update::Failed("The download was damaged.".into())),
        ] {
            let screen = show(name, &model(View::Update(update)));
            let back = screen.hit(100, 80).map(|target| target.action.clone());
            assert!(matches!(back, Some(Action::Show(View::Library { .. }))), "{name}");
        }

        show(
            "notice",
            &model(View::Notice(Notice {
                title: "Setup didn’t finish".into(),
                body: "There is not enough room for Spotify’s player.\nFree about 200 MB.".into(),
                button: Some(("Try again".into(), Box::new(Action::Retry))),
            })),
        );
    }

    #[test]
    fn taps_reach_the_right_control() {
        let screen = show("playing", &model(View::Playing));
        let hit = |x, y| screen.hit(x, y).map(|target| target.action.clone());
        let y = SIZE.1 - 588 + 150 + 318;
        assert_eq!(hit(618, y), Some(Action::PlayPause));
        assert_eq!(hit(406, y), Some(Action::Previous));
        assert_eq!(hit(830, y), Some(Action::Next));
        assert_eq!(hit(124, y), Some(Action::Quieter));
        assert_eq!(hit(1112, y), Some(Action::Louder));
        assert!(matches!(hit(618, y - 126), Some(Action::Seek(490..=510))));
        assert_eq!(hit(1128, 84), Some(Action::Quit));
        assert_eq!(hit(618, 600), None);
    }

    fn show_row(name: &str, model: &Model, height: i32) -> Screen {
        let screen = row(model, &mut Fonts::new(), 1236, height);
        save(name, &screen);
        screen
    }

    #[test]
    fn the_row_fits_the_room_below_the_panel() {
        assert_eq!(row_height(1236, 318), Some(268));
        assert_eq!(row_height(1236, 267), Some(150), "the short one");
        assert_eq!(row_height(1236, 149), None);
        assert_eq!(row_height(1072, 240), Some(232), "a smaller screen");
    }

    #[test]
    fn taps_on_the_row_reach_the_right_control() {
        let mut model = model(View::Playing);
        model.player.volume = 40;
        let full = show_row("row", &model, 268);
        let at = |screen: &Screen, x, y| screen.hit(x, y).map(|target| target.action.clone());
        assert_eq!(at(&full, 863, 74), Some(Action::Previous));
        assert_eq!(at(&full, 1001, 74), Some(Action::PlayPause));
        assert_eq!(at(&full, 1139, 74), Some(Action::Next));
        assert_eq!(at(&full, 300, 74), None, "the song");
        assert_eq!(at(&full, 85, 208), Some(Action::Quieter));
        assert_eq!(at(&full, 1151, 208), Some(Action::Louder));
        assert_eq!(at(&full, 147, 208), Some(Action::Volume(0)));
        assert_eq!(at(&full, 618, 208), Some(Action::Volume(50)));
        assert_eq!(at(&full, 1089, 208), Some(Action::Volume(100)));

        let short = show_row("row-short", &model, 150);
        assert_eq!(at(&short, 1001, 74), Some(Action::Quieter));
        assert_eq!(at(&short, 1139, 74), Some(Action::Louder));
        assert_eq!(at(&short, 725, 74), Some(Action::PlayPause));

        model.message = Some("Headphones disconnected".into());
        model.player.playback = Playback::Paused;
        model.player.track =
            Some(track(0, "A very long title that has to be cut somewhere", "Marlow"));
        show_row("row-message", &model, 268);
    }

    #[test]
    fn a_page_past_the_end_is_the_last_one() {
        let tracks = |page| View::Tracks { collection: collection(), page };
        let screen = show("past-end", &model(tracks(99)));
        let pages: Vec<_> = (0..99)
            .take_while(|page| {
                let next = Action::Show(tracks(page + 1));
                show("tracks", &model(tracks(*page))).targets.iter().any(|t| t.action == next)
            })
            .collect();
        let last = show("last", &model(tracks(pages.len())));
        assert!(pages.len() > 1 && screen.canvas.pixels == last.canvas.pixels);
        let back = Action::Show(tracks(pages.len() - 1));
        assert!(screen.targets.iter().any(|target| target.action == back));
        let mut empty = model(tracks(99));
        empty.tracks = Load::Ready(vec![track(0, "One", "Two")]);
        show("shorter", &empty);
    }

    #[test]
    fn the_way_back_leads_to_where_the_owner_was() {
        let shelf = |shelf, page| View::Library { shelf, page };
        let mut model = model(shelf(Shelf::Albums, 1));
        model.places.remember(&shelf(Shelf::Playlists, 1));
        model.places.remember(&model.view);
        let offers = |model: &Model, x, y, view: View| {
            let screen = show("way-back", model);
            let action = screen.hit(x, y).map(|target| target.action.clone());
            assert_eq!(action, Some(Action::Show(view)));
        };
        offers(&model, 200, 360, shelf(Shelf::Playlists, 1));
        let Load::Ready(items) = &model.shelf else { panic!() };
        let tracks = View::Tracks { collection: items[0].clone(), page: 2 };
        model.view = tracks.clone();
        model.places.remember(&model.view);
        offers(&model, 100, 80, shelf(Shelf::Albums, 1));
        model.view = View::Playing;
        offers(&model, 100, 80, tracks.clone());
        model.player.track = None;
        offers(&model, 618, SIZE.1 / 2 + 220, tracks.clone());
        model.view = shelf(Shelf::Playlists, 0);
        offers(&model, 500, 480, tracks);
    }

    #[test]
    fn the_screen_is_still_between_ten_second_steps() {
        let model = model(View::Playing);
        let mut fonts = Fonts::new();
        let start = model.player.position.unwrap().when;
        let mut at = |seconds| {
            let now = start + Duration::from_secs(seconds);
            draw(&model, &mut fonts, SIZE.0, SIZE.1, now).canvas
        };
        let first = at(0);
        assert!(at(6).changes(&first).is_empty());
        let areas = at(8).changes(&first);
        assert!(!areas.is_empty() && areas.iter().map(|area| area.h).sum::<i32>() < 90);
    }
}
