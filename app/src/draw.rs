//! A greyscale canvas with text, icons and pictures prepared for a 16-shade screen.

use crate::font::{Font, Glyph};
use crate::jpeg::Image;
use crate::raster::{Mask, Raster, point};
use std::collections::HashMap;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

pub const BLACK: u8 = 0;
pub const GREY: u8 = 0x33;
pub const LIGHT: u8 = 0xAA;
pub const WHITE: u8 = 0xFF;

const FONT_FOLDER: &str = "/usr/java/lib/fonts";
/// Fonts already on the Kindle, tried in order for characters the bundled ones lack.
const DEVICE_FONTS: [&str; 9] = [
    "TBGothicMed_213.ttf",
    "STHeitiMedium.ttf",
    "STHeitiTC.ttf",
    "code2000.ttf",
    "NotoSansHebrew-Regular.ttf",
    "NotoNaskhArabicUI-Regular.ttf",
    "NotoSansDevanagari-Regular.ttf",
    "NotoSansTamil-Regular.ttf",
    "Kindle_Symbol.ttf",
];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

pub fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect { x, y, w, h }
}

impl Rect {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }

    pub fn right(&self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    Title,
    Text,
    Bold,
}

pub struct Fonts {
    folder: PathBuf,
    loaded: Vec<Option<Font>>,
    glyphs: HashMap<(usize, u16, u32), Option<Glyph>>,
}

/// Fallback fonts are large, so only the parts that are used are brought into memory, and the
/// Kindle can drop them again. They sit on the system partition, which never changes while it runs.
fn map(path: &Path) -> Option<&'static [u8]> {
    unsafe extern "C" {
        fn mmap(at: *mut u8, size: usize, access: i32, kind: i32, file: i32, from: i64) -> *mut u8;
    }
    const READ: i32 = 1;
    const PRIVATE: i32 = 2;
    let file = File::open(path).ok()?;
    let size = usize::try_from(file.metadata().ok()?.len()).ok().filter(|&size| size > 0)?;
    // SAFETY: a new read-only mapping of an open file, which is never unmapped.
    unsafe {
        let start = mmap(std::ptr::null_mut(), size, READ, PRIVATE, file.as_raw_fd(), 0);
        (start.addr() != usize::MAX).then(|| std::slice::from_raw_parts(start, size))
    }
}

impl Fonts {
    pub fn new() -> Self {
        let folder = std::env::var_os("SPINDLE_FONTS").map_or(FONT_FOLDER.into(), PathBuf::from);
        let bundled: [&[u8]; 3] = [
            include_bytes!("../assets/Title.ttf"),
            include_bytes!("../assets/Text.ttf"),
            include_bytes!("../assets/Bold.ttf"),
        ];
        let loaded = bundled.iter().map(|data| Font::new(data)).collect();
        Self { folder, loaded, glyphs: HashMap::new() }
    }

    /// Opens each of the Kindle's fonts the first time something needs it.
    fn load(&mut self, index: usize) -> Option<&Font> {
        while self.loaded.len() <= index {
            let name = DEVICE_FONTS.get(self.loaded.len() - 3)?;
            self.loaded.push(map(&self.folder.join(name)).and_then(Font::new));
        }
        self.loaded[index].as_ref()
    }

    fn find(&mut self, face: Face, c: char) -> Option<(usize, u16)> {
        let first = face as usize;
        let others = (0..3 + DEVICE_FONTS.len()).filter(|&index| index != first);
        std::iter::once(first)
            .chain(others)
            .find_map(|index| Some((index, self.load(index)?.glyph(c)?)))
    }

    fn layout(&mut self, face: Face, size: f32, text: &str) -> (Vec<(usize, u16, f32)>, f32) {
        let mut placed = Vec::new();
        let mut x = 0.0;
        let mut previous: Option<(usize, u16)> = None;
        for c in text.chars().filter(|c| !ignorable(*c)) {
            let c = if c.is_whitespace() || c.is_control() { ' ' } else { c };
            let Some((index, glyph)) = self.find(face, c).or_else(|| self.find(face, '·')) else {
                continue;
            };
            let Some(font) = self.load(index) else { continue };
            if let Some((_, left)) = previous.filter(|(before, _)| *before == index) {
                x += font.kern(left, glyph) * size;
            }
            placed.push((index, glyph, x));
            x += font.advance(glyph) * size;
            previous = Some((index, glyph));
        }
        (placed, x)
    }

    pub fn width(&mut self, face: Face, size: f32, text: &str) -> f32 {
        self.layout(face, size, text).1
    }

    /// Shortens text with an ellipsis until it fits.
    pub fn fit(&mut self, face: Face, size: f32, text: &str, width: f32) -> String {
        if self.width(face, size, text) <= width {
            return text.to_owned();
        }
        let ends: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
        let (mut low, mut high) = (0, ends.len());
        let short = |end: usize| format!("{}…", text[..end].trim_end());
        while low + 1 < high {
            let middle = (low + high) / 2;
            if self.width(face, size, &short(ends[middle])) <= width {
                low = middle;
            } else {
                high = middle;
            }
        }
        short(ends.get(low).copied().unwrap_or(0))
    }

    /// Breaks text into at most `lines` lines, shortening the last.
    pub fn wrap(
        &mut self,
        face: Face,
        size: f32,
        text: &str,
        width: f32,
        lines: usize,
    ) -> Vec<String> {
        let mut rest = text.trim();
        let mut out = Vec::new();
        while !rest.is_empty() {
            if out.len() + 1 == lines {
                out.push(self.fit(face, size, rest, width));
                break;
            }
            let mut end = 0;
            let mut forced = 0;
            for (at, c) in rest.char_indices() {
                let next = at + c.len_utf8();
                if self.width(face, size, rest[..next].trim_end()) > width {
                    break;
                }
                forced = next;
                let after = rest[next..].chars().next();
                if after.is_none_or(char::is_whitespace) || wide(c) || after.is_some_and(wide) {
                    end = next;
                }
            }
            let first = rest.chars().next().map_or(0, char::len_utf8);
            let cut = if end > 0 { end } else { forced.max(first) };
            out.push(rest[..cut].trim_end().to_owned());
            rest = rest[cut..].trim_start();
        }
        out
    }

    fn glyph(&mut self, index: usize, glyph: u16, size: f32) -> Option<&Glyph> {
        let key = (index, glyph, size.to_bits());
        if !self.glyphs.contains_key(&key) {
            if self.glyphs.len() > 3000 {
                self.glyphs.clear();
            }
            let drawn = self.load(index).and_then(|font| font.draw(glyph, size));
            self.glyphs.insert(key, drawn);
        }
        self.glyphs[&key].as_ref()
    }
}

/// Joiners, direction marks and variation selectors have no shape of their own.
fn ignorable(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}'
        | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{AD}')
}

/// Chinese, Japanese and Korean lines may break between any two characters.
fn wide(c: char) -> bool {
    matches!(c, '\u{2E80}'..='\u{9FFF}' | '\u{AC00}'..='\u{D7AF}' | '\u{F900}'..='\u{FAFF}'
        | '\u{FF00}'..='\u{FF60}')
}

#[derive(Clone)]
pub struct Canvas {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u8>,
}

impl Canvas {
    pub fn new(width: i32, height: i32) -> Self {
        Self { width, height, pixels: vec![WHITE; (width * height) as usize] }
    }

    pub fn clip(&self, area: Rect) -> Rect {
        let (x, y) = (area.x.clamp(0, self.width), area.y.clamp(0, self.height));
        let (right, bottom) =
            (area.right().clamp(x, self.width), area.bottom().clamp(y, self.height));
        rect(x, y, right - x, bottom - y)
    }

    fn rows(&mut self, area: Rect) -> impl Iterator<Item = &mut [u8]> {
        let area = self.clip(area);
        let (x, w) = (area.x as usize, area.w as usize);
        self.pixels
            .chunks_mut(self.width.max(1) as usize)
            .skip(area.y as usize)
            .take(area.h as usize)
            .map(move |row| &mut row[x..x + w])
    }

    pub fn fill(&mut self, area: Rect, shade: u8) {
        self.rows(area).for_each(|row| row.fill(shade));
    }

    pub fn invert(&mut self, area: Rect) {
        self.rows(area).flatten().for_each(|pixel| *pixel = !*pixel);
    }

    pub fn mask(&mut self, mask: &Mask, x: i32, y: i32, shade: u8) {
        let area = self.clip(rect(x, y, mask.width as i32, mask.height as i32));
        if area.w == 0 || area.h == 0 {
            return;
        }
        let (skip_x, skip_y) = ((area.x - x) as usize, (area.y - y) as usize);
        let lines = mask.alpha.chunks(mask.width.max(1)).skip(skip_y);
        for (row, line) in self.rows(area).zip(lines) {
            for (pixel, &alpha) in row.iter_mut().zip(&line[skip_x..]) {
                let (from, alpha) = (i32::from(*pixel), i32::from(alpha));
                *pixel = (from + (i32::from(shade) - from) * alpha / 255) as u8;
            }
        }
    }

    /// Draws text with its baseline at `y` and returns where it ends.
    #[allow(clippy::too_many_arguments)]
    pub fn text(
        &mut self,
        fonts: &mut Fonts,
        face: Face,
        size: f32,
        x: i32,
        y: i32,
        shade: u8,
        text: &str,
    ) -> i32 {
        let (placed, width) = fonts.layout(face, size, text);
        for (index, glyph, offset) in placed {
            if let Some(glyph) = fonts.glyph(index, glyph, size) {
                let left = x + offset.round() as i32 + glyph.left;
                self.mask(&glyph.mask, left, y + glyph.top, shade);
            }
        }
        x + width.ceil() as i32
    }

    pub fn polygon(&mut self, points: &[(f32, f32)], shade: u8) {
        let left = points.iter().map(|p| p.0).fold(f32::MAX, f32::min).floor();
        let top = points.iter().map(|p| p.1).fold(f32::MAX, f32::min).floor();
        let right = points.iter().map(|p| p.0).fold(f32::MIN, f32::max).ceil();
        let bottom = points.iter().map(|p| p.1).fold(f32::MIN, f32::max).ceil();
        let mut raster = Raster::new((right - left) as usize + 1, (bottom - top) as usize + 1);
        raster.move_to(point(points[0].0 - left, points[0].1 - top));
        for &(x, y) in &points[1..] {
            raster.line_to(point(x - left, y - top));
        }
        self.mask(&raster.finish(), left as i32, top as i32, shade);
    }

    pub fn circle(&mut self, x: f32, y: f32, radius: f32, shade: u8) {
        let points: Vec<_> = (0..48)
            .map(|step| (step as f32 * std::f32::consts::TAU / 48.0).sin_cos())
            .map(|(sin, cos)| (x + radius * cos, y + radius * sin))
            .collect();
        self.polygon(&points, shade);
    }

    /// A straight stroke with square ends.
    pub fn stroke(&mut self, from: (f32, f32), to: (f32, f32), width: f32, shade: u8) {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let scale = width / 2.0 / dx.hypot(dy).max(0.001);
        let (nx, ny) = (-dy * scale, dx * scale);
        self.polygon(
            &[
                (from.0 + nx, from.1 + ny),
                (to.0 + nx, to.1 + ny),
                (to.0 - nx, to.1 - ny),
                (from.0 - nx, from.1 - ny),
            ],
            shade,
        );
    }

    pub fn picture(&mut self, picture: &Image, x: i32, y: i32) {
        let area = rect(x, y, picture.width as i32, picture.height as i32);
        if self.clip(area) != area {
            return;
        }
        for (row, line) in self.rows(area).zip(picture.pixels.chunks(picture.width.max(1))) {
            row.copy_from_slice(line);
        }
    }

    /// The areas that differ from `before`, as full-width bands trimmed left and right.
    pub fn changes(&self, before: &Canvas) -> Vec<Rect> {
        if (self.width, self.height) != (before.width, before.height) {
            return vec![rect(0, 0, self.width, self.height)];
        }
        const GAP: i32 = 24;
        let width = self.width.max(1) as usize;
        let mut areas: Vec<Rect> = Vec::new();
        for (y, (new, old)) in
            self.pixels.chunks(width).zip(before.pixels.chunks(width)).enumerate()
        {
            if new == old {
                continue;
            }
            let differs = |(a, b): (&u8, &u8)| a != b;
            let left = new.iter().zip(old).position(differs).unwrap_or(0) as i32;
            let right = new.iter().zip(old).rposition(differs).unwrap_or(0) as i32 + 1;
            let y = y as i32;
            match areas.last_mut() {
                Some(area) if y - area.bottom() < GAP => {
                    let x = area.x.min(left);
                    *area = rect(x, area.y, area.right().max(right) - x, y + 1 - area.y);
                }
                _ => areas.push(rect(left, y, right - left, 1)),
            }
        }
        areas
    }
}

/// Resizes a picture to a square and dithers it to the screen's 16 shades.
pub fn artwork(image: &Image, side: usize) -> Image {
    let crop = image.width.min(image.height);
    let (left, top) = ((image.width - crop) / 2, (image.height - crop) / 2);
    let weights = resample(crop, side);
    let mut narrow = vec![0f32; side * crop];
    for y in 0..crop {
        let row = &image.pixels[(top + y) * image.width + left..][..crop];
        for (x, (start, parts)) in weights.iter().enumerate() {
            narrow[y * side + x] =
                parts.iter().zip(&row[*start..]).map(|(w, &p)| w * f32::from(p)).sum();
        }
    }
    let mut pixels = Vec::with_capacity(side * side);
    let mut error = vec![0f32; side + 2];
    for (start, parts) in &weights {
        let mut ahead = 0.0;
        let mut below = vec![0f32; side + 2];
        for x in 0..side {
            let value: f32 =
                parts.iter().enumerate().map(|(i, w)| w * narrow[(start + i) * side + x]).sum();
            let wanted = value + ahead + error[x + 1];
            let shade = (wanted / 17.0).round().clamp(0.0, 15.0) * 17.0;
            let miss = (wanted - shade).clamp(-17.0, 17.0);
            ahead = miss * 7.0 / 16.0;
            below[x] += miss * 3.0 / 16.0;
            below[x + 1] += miss * 5.0 / 16.0;
            below[x + 2] += miss / 16.0;
            pixels.push(shade as u8);
        }
        error = below;
    }
    Image { width: side, height: side, pixels }
}

/// For each output pixel, the first input pixel and a weight for each input it blends.
fn resample(from: usize, to: usize) -> Vec<(usize, Vec<f32>)> {
    let ratio = from as f32 / to as f32;
    let reach = ratio.max(1.0);
    (0..to)
        .map(|index| {
            let centre = (index as f32 + 0.5) * ratio - 0.5;
            let start = (centre - reach).ceil().max(0.0) as usize;
            let end = ((centre + reach).floor() as usize).min(from - 1);
            let weight = |at: usize| (1.0 - (at as f32 - centre).abs() / reach).max(0.0);
            let total: f32 = (start..=end).map(weight).sum::<f32>().max(f32::MIN_POSITIVE);
            (start, (start..=end).map(|at| weight(at) / total).collect())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_text_is_shortened_to_fit() {
        let mut fonts = Fonts::new();
        let title = "A Very Long Title That Cannot Possibly Fit On One Line";
        let short = fonts.fit(Face::Title, 60.0, title, 500.0);
        assert!(short.ends_with('…') && fonts.width(Face::Title, 60.0, &short) <= 500.0);
        assert_eq!(fonts.fit(Face::Title, 60.0, "Short", 500.0), "Short");
        let lines = fonts.wrap(Face::Title, 60.0, title, 500.0, 2);
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|line| fonts.width(Face::Title, 60.0, line) <= 500.0));
        let word = "Donaudampfschifffahrtsgesellschaft";
        let broken = fonts.wrap(Face::Title, 60.0, word, 300.0, 9);
        assert_eq!(broken.concat(), word);
        assert!(fonts.wrap(Face::Title, 60.0, "", 300.0, 2).is_empty());
    }

    #[test]
    fn changes_cover_exactly_what_differs() {
        let before = Canvas::new(300, 200);
        let mut after = before.clone();
        assert!(after.changes(&before).is_empty());
        after.fill(rect(10, 20, 30, 5), BLACK);
        after.fill(rect(200, 150, 10, 10), BLACK);
        assert_eq!(after.changes(&before), [rect(10, 20, 30, 5), rect(200, 150, 10, 10)]);
    }

    #[test]
    fn drawing_off_the_edge_is_safe() {
        let mut canvas = Canvas::new(50, 50);
        canvas.fill(rect(-10, -10, 20, 20), BLACK);
        canvas.fill(rect(45, 45, 100, 100), BLACK);
        canvas.fill(rect(500, 500, 10, 10), BLACK);
        canvas.circle(0.0, 50.0, 20.0, BLACK);
        canvas.text(&mut Fonts::new(), Face::Title, 80.0, -90, 20, BLACK, "Edge");
        assert_eq!((canvas.pixels[0], canvas.pixels[2499]), (BLACK, BLACK));
    }

    #[test]
    fn artwork_keeps_its_brightness_in_sixteen_shades() {
        let pixels: Vec<u8> = (0..64 * 48).map(|i| (i % 64 * 4) as u8).collect();
        let image = Image { width: 64, height: 48, pixels };
        for side in [30, 48, 200] {
            let art = artwork(&image, side);
            assert!(art.pixels.iter().all(|shade| shade % 17 == 0));
            let mean = art.pixels.iter().map(|&p| f32::from(p)).sum::<f32>() / (side * side) as f32;
            assert!((mean - 126.0).abs() < 3.0, "{side}: {mean}");
        }
    }
}
