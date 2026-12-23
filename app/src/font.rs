//! Reads TrueType fonts: characters to glyphs, outlines, widths and kerning.
//!
//! Every read is bounds-checked and missing data reads as zero, so a damaged file draws nothing.

use crate::raster::{Mask, Point, Raster, point};

const MAX_COMPOSITE_DEPTH: usize = 5;
const MAX_POINTS: usize = 20_000;

pub struct Font {
    data: Vec<u8>,
    cmap: Cmap,
    glyf: usize,
    loca: usize,
    hmtx: usize,
    kerning: Vec<usize>,
    long_loca: bool,
    glyphs: u16,
    metrics: u16,
    units: f32,
    pub ascent: f32,
    pub descent: f32,
}

enum Cmap {
    Short(usize),
    Full(usize),
}

pub struct Glyph {
    pub mask: Mask,
    pub left: i32,
    pub top: i32,
}

struct Contour(Vec<(Point, bool)>);

fn u16_at(data: &[u8], at: usize) -> u16 {
    data.get(at..at + 2).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]))
}

fn i16_at(data: &[u8], at: usize) -> i16 {
    u16_at(data, at) as i16
}

fn u32_at(data: &[u8], at: usize) -> usize {
    usize::from(u16_at(data, at)) << 16 | usize::from(u16_at(data, at + 2))
}

impl Font {
    pub fn new(data: Vec<u8>) -> Option<Font> {
        if u32_at(&data, 0) != 0x0001_0000 {
            return None;
        }
        let tables = usize::from(u16_at(&data, 4));
        let table = |tag: &[u8; 4]| {
            (0..tables)
                .map(|index| 12 + index * 16)
                .find(|&at| data.get(at..at + 4) == Some(tag))
                .map(|at| u32_at(&data, at + 8))
                .filter(|&start| start < data.len())
        };
        let (head, hhea, maxp) = (table(b"head")?, table(b"hhea")?, table(b"maxp")?);
        let units = f32::from(u16_at(&data, head + 18));
        if units < 16.0 {
            return None;
        }
        Some(Font {
            cmap: Cmap::find(&data, table(b"cmap")?)?,
            glyf: table(b"glyf")?,
            loca: table(b"loca")?,
            hmtx: table(b"hmtx")?,
            kerning: table(b"GPOS").map(|gpos| pair_tables(&data, gpos)).unwrap_or_default(),
            long_loca: u16_at(&data, head + 50) != 0,
            glyphs: u16_at(&data, maxp + 4),
            metrics: u16_at(&data, hhea + 34).max(1),
            units,
            ascent: f32::from(i16_at(&data, hhea + 4)) / units,
            descent: f32::from(-i16_at(&data, hhea + 6)) / units,
            data,
        })
    }

    pub fn glyph(&self, c: char) -> Option<u16> {
        let glyph = match self.cmap {
            Cmap::Full(at) => lookup_full(&self.data, at, c as usize),
            Cmap::Short(at) => lookup_short(&self.data, at, u32::from(c)),
        };
        (glyph != 0 && glyph < self.glyphs).then_some(glyph)
    }

    /// Distance to the next letter, in ems.
    pub fn advance(&self, glyph: u16) -> f32 {
        let index = usize::from(glyph.min(self.metrics - 1));
        f32::from(u16_at(&self.data, self.hmtx + index * 4)) / self.units
    }

    /// Adjustment between two letters, in ems.
    pub fn kern(&self, left: u16, right: u16) -> f32 {
        let found = self.kerning.iter().find_map(|&at| pair_value(&self.data, at, left, right));
        f32::from(found.unwrap_or(0)) / self.units
    }

    pub fn draw(&self, glyph: u16, size: f32) -> Option<Glyph> {
        let mut contours = Vec::new();
        self.outline(glyph, 0, &mut contours);
        let scale = size / self.units;
        for Contour(points) in &mut contours {
            for (at, _) in points {
                *at = point(at.x * scale, -at.y * scale);
            }
        }
        let points = || contours.iter().flat_map(|c| c.0.iter().map(|(p, _)| *p));
        points().next()?;
        let low = |values: &mut dyn Iterator<Item = f32>| values.fold(f32::MAX, f32::min).floor();
        let high = |values: &mut dyn Iterator<Item = f32>| values.fold(f32::MIN, f32::max).ceil();
        let (left, top) = (low(&mut points().map(|p| p.x)), low(&mut points().map(|p| p.y)));
        let (right, bottom) = (high(&mut points().map(|p| p.x)), high(&mut points().map(|p| p.y)));
        if right - left > size * 8.0 || bottom - top > size * 8.0 {
            return None;
        }
        let mut raster = Raster::new((right - left) as usize + 1, (bottom - top) as usize + 1);
        for Contour(points) in &contours {
            trace(points, point(left, top), &mut raster);
        }
        Some(Glyph { mask: raster.finish(), left: left as i32, top: top as i32 })
    }

    fn location(&self, glyph: u16) -> Option<usize> {
        let index = usize::from(glyph);
        if glyph >= self.glyphs {
            return None;
        }
        let offset = |index: usize| match self.long_loca {
            true => u32_at(&self.data, self.loca + index * 4),
            false => usize::from(u16_at(&self.data, self.loca + index * 2)) * 2,
        };
        let (start, end) = (offset(index), offset(index + 1));
        (end > start).then_some(self.glyf + start)
    }

    fn outline(&self, glyph: u16, depth: usize, out: &mut Vec<Contour>) {
        let Some(at) = self.location(glyph) else { return };
        match i16_at(&self.data, at) {
            count @ 0.. => self.simple(at + 10, count as usize, out),
            _ if depth < MAX_COMPOSITE_DEPTH => self.composite(at + 10, depth, out),
            _ => {}
        }
    }

    fn simple(&self, at: usize, contours: usize, out: &mut Vec<Contour>) {
        let data = &self.data;
        if contours == 0 {
            return;
        }
        let total = usize::from(u16_at(data, at + (contours - 1) * 2)) + 1;
        let mut next = at + contours * 2;
        next += 2 + usize::from(u16_at(data, next));
        if total > MAX_POINTS {
            return;
        }
        let mut byte = || {
            next += 1;
            data.get(next - 1).copied().unwrap_or(0)
        };
        let mut flags = Vec::with_capacity(total);
        while flags.len() < total {
            let flag = byte();
            let repeat = if flag & 8 != 0 { usize::from(byte()) } else { 0 };
            flags.extend(std::iter::repeat_n(flag, (repeat + 1).min(total - flags.len())));
        }
        let mut axis = |short: u8, same: u8| -> Vec<f32> {
            let mut value = 0i32;
            let mut read = |flag: &u8| {
                value += match (flag & short != 0, flag & same != 0) {
                    (true, true) => i32::from(byte()),
                    (true, false) => -i32::from(byte()),
                    (false, true) => 0,
                    (false, false) => i32::from(i16::from_be_bytes([byte(), byte()])),
                };
                value as f32
            };
            flags.iter().map(&mut read).collect()
        };
        let xs = axis(2, 16);
        let ys = axis(4, 32);
        let mut start = 0;
        for contour in 0..contours {
            let end = usize::from(u16_at(data, at + contour * 2)) + 1;
            if end <= start || end > total {
                return;
            }
            let points = start..end;
            out.push(Contour(points.map(|i| (point(xs[i], ys[i]), flags[i] & 1 != 0)).collect()));
            start = end;
        }
    }

    fn composite(&self, mut at: usize, depth: usize, out: &mut Vec<Contour>) {
        let data = &self.data;
        for _ in 0..64 {
            let flags = u16_at(data, at);
            let part = u16_at(data, at + 2);
            at += 4;
            let (dx, dy) = if flags & 1 != 0 {
                at += 4;
                (i16_at(data, at - 4), i16_at(data, at - 2))
            } else {
                at += 2;
                let pair = u16_at(data, at - 2).to_be_bytes();
                (i16::from(pair[0] as i8), i16::from(pair[1] as i8))
            };
            let (dx, dy) = if flags & 2 != 0 { (f32::from(dx), f32::from(dy)) } else { (0.0, 0.0) };
            let mut fraction = || {
                at += 2;
                f32::from(i16_at(data, at - 2)) / 16384.0
            };
            let (a, b, c, d) = if flags & 0x80 != 0 {
                (fraction(), fraction(), fraction(), fraction())
            } else if flags & 0x40 != 0 {
                (fraction(), 0.0, 0.0, fraction())
            } else if flags & 8 != 0 {
                let scale = fraction();
                (scale, 0.0, 0.0, scale)
            } else {
                (1.0, 0.0, 0.0, 1.0)
            };
            let first = out.len();
            self.outline(part, depth + 1, out);
            for Contour(points) in &mut out[first..] {
                for (p, _) in points {
                    *p = point(p.x * a + p.y * c + dx, p.x * b + p.y * d + dy);
                }
            }
            if flags & 0x20 == 0 || out.len() > 1024 {
                return;
            }
        }
    }
}

/// Between two off-curve points, TrueType implies an on-curve point halfway.
fn trace(points: &[(Point, bool)], origin: Point, raster: &mut Raster) {
    let shift = |p: Point| point(p.x - origin.x, p.y - origin.y);
    let middle = |a: Point, b: Point| point((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
    let count = points.len();
    let (first, skip) = match points.iter().position(|(_, on)| *on) {
        Some(index) => (points[index].0, index + 1),
        None => (middle(points[count - 1].0, points[0].0), 0),
    };
    raster.move_to(shift(first));
    let mut control: Option<Point> = None;
    for index in 0..count {
        let (at, on) = points[(skip + index) % count];
        match (control, on) {
            (None, true) => raster.line_to(shift(at)),
            (None, false) => control = Some(at),
            (Some(bend), true) => {
                raster.curve_to(shift(bend), shift(at));
                control = None;
            }
            (Some(bend), false) => {
                raster.curve_to(shift(bend), shift(middle(bend, at)));
                control = Some(at);
            }
        }
    }
    if let Some(bend) = control {
        raster.curve_to(shift(bend), shift(first));
    }
    raster.close();
}

impl Cmap {
    fn find(data: &[u8], cmap: usize) -> Option<Cmap> {
        let mut short = None;
        for index in 0..usize::from(u16_at(data, cmap + 2)) {
            let record = cmap + 4 + index * 8;
            let at = cmap + u32_at(data, record + 4);
            let unicode = matches!(
                (u16_at(data, record), u16_at(data, record + 2)),
                (0, _) | (3, 0 | 1 | 10)
            );
            match u16_at(data, at) {
                12 if unicode => return Some(Cmap::Full(at)),
                4 if unicode => short = Some(Cmap::Short(at)),
                _ => {}
            }
        }
        short
    }
}

fn lookup_full(data: &[u8], at: usize, c: usize) -> u16 {
    let (mut low, mut high) = (0, u32_at(data, at + 12).min(data.len() / 12));
    while low < high {
        let middle = (low + high) / 2;
        let group = at + 16 + middle * 12;
        if c < u32_at(data, group) {
            high = middle;
        } else if c > u32_at(data, group + 4) {
            low = middle + 1;
        } else {
            return (u32_at(data, group + 8) + c - u32_at(data, group)) as u16;
        }
    }
    0
}

fn lookup_short(data: &[u8], at: usize, c: u32) -> u16 {
    let Ok(c) = u16::try_from(c) else { return 0 };
    let double = usize::from(u16_at(data, at + 6));
    let ends = at + 14;
    let starts = ends + double + 2;
    for segment in (0..double).step_by(2) {
        if u16_at(data, ends + segment) < c {
            continue;
        }
        let start = u16_at(data, starts + segment);
        if start > c {
            return 0;
        }
        let delta = u16_at(data, starts + double + segment);
        let range = starts + double * 2 + segment;
        let offset = usize::from(u16_at(data, range));
        if offset == 0 {
            return c.wrapping_add(delta);
        }
        let glyph = u16_at(data, range + offset + usize::from(c - start) * 2);
        return if glyph == 0 { 0 } else { glyph.wrapping_add(delta) };
    }
    0
}

/// Finds the pair adjustment tables that the font's `kern` feature refers to.
fn pair_tables(data: &[u8], gpos: usize) -> Vec<usize> {
    let word = |at: usize| usize::from(u16_at(data, at));
    let features = gpos + word(gpos + 6);
    let lookups = gpos + word(gpos + 8);
    let mut tables = Vec::new();
    for feature in 0..word(features) {
        let record = features + 2 + feature * 6;
        if data.get(record..record + 4) != Some(b"kern") {
            continue;
        }
        let feature = features + word(record + 4);
        for index in 0..word(feature + 2) {
            let lookup = lookups + word(lookups + 2 + word(feature + 4 + index * 2) * 2);
            let kind = word(lookup);
            for table in 0..word(lookup + 4) {
                let mut at = lookup + word(lookup + 6 + table * 2);
                let mut actual = kind;
                if kind == 9 {
                    actual = word(at + 2);
                    at += u32_at(data, at + 4);
                }
                if actual == 2 && !tables.contains(&at) {
                    tables.push(at);
                }
            }
        }
    }
    tables
}

fn covered(data: &[u8], at: usize, glyph: u16) -> Option<usize> {
    let count = usize::from(u16_at(data, at + 2));
    if u16_at(data, at) == 1 {
        return (0..count).find(|index| u16_at(data, at + 4 + index * 2) == glyph);
    }
    (0..count).map(|index| at + 4 + index * 6).find_map(|range| {
        let start = u16_at(data, range);
        (start..=u16_at(data, range + 2))
            .contains(&glyph)
            .then(|| usize::from(u16_at(data, range + 4)) + usize::from(glyph - start))
    })
}

fn class(data: &[u8], at: usize, glyph: u16) -> usize {
    if u16_at(data, at) == 1 {
        let start = u16_at(data, at + 2);
        let inside = glyph.checked_sub(start).filter(|offset| *offset < u16_at(data, at + 4));
        return inside.map_or(0, |o| usize::from(u16_at(data, at + 6 + usize::from(o) * 2)));
    }
    (0..usize::from(u16_at(data, at + 2)))
        .map(|index| at + 4 + index * 6)
        .find(|&range| (u16_at(data, range)..=u16_at(data, range + 2)).contains(&glyph))
        .map_or(0, |range| usize::from(u16_at(data, range + 4)))
}

fn pair_value(data: &[u8], at: usize, left: u16, right: u16) -> Option<i16> {
    const X_ADVANCE: u16 = 4;
    let word = |at: usize| usize::from(u16_at(data, at));
    let index = covered(data, at + word(at + 2), left)?;
    let (first, second) = (u16_at(data, at + 4), u16_at(data, at + 6));
    if first & X_ADVANCE == 0 {
        return None;
    }
    let skip = (first & (X_ADVANCE - 1)).count_ones() as usize * 2;
    let size = (first.count_ones() + second.count_ones()) as usize * 2;
    if word(at) == 1 {
        let set = at + word(at + 10 + index * 2);
        return (0..word(set))
            .map(|pair| set + 2 + pair * (2 + size))
            .find(|&pair| u16_at(data, pair) == right)
            .map(|pair| i16_at(data, pair + 2 + skip));
    }
    let row = class(data, at + word(at + 8), left);
    let column = class(data, at + word(at + 10), right);
    Some(i16_at(data, at + 16 + (row * word(at + 14) + column) * size + skip))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font() -> Font {
        Font::new(include_bytes!("../assets/Text.ttf").to_vec()).unwrap()
    }

    #[test]
    fn draws_letters_and_leaves_spaces_empty() {
        let font = font();
        let letter = font.draw(font.glyph('H').unwrap(), 100.0).unwrap();
        assert!((60..80).contains(&letter.mask.height), "{}", letter.mask.height);
        assert!(letter.mask.alpha.iter().filter(|&&a| a == 255).count() > 500);
        assert!(font.draw(font.glyph(' ').unwrap(), 100.0).is_none());
        assert!(font.advance(font.glyph(' ').unwrap()) > 0.1);
    }

    #[test]
    fn accented_letters_are_taller_than_plain_ones() {
        let font = font();
        let height = |c| font.draw(font.glyph(c).unwrap(), 100.0).unwrap().mask.height;
        assert!(height('É') > height('E') + 10);
    }

    #[test]
    fn kerning_tightens_loose_pairs_only() {
        let font = font();
        let kern = |a, b| font.kern(font.glyph(a).unwrap(), font.glyph(b).unwrap());
        assert!(kern('T', 'o') < -0.02, "{}", kern('T', 'o'));
        assert_eq!(kern('H', 'H'), 0.0);
    }

    #[test]
    fn damaged_files_never_panic() {
        let whole = include_bytes!("../assets/Text.ttf");
        assert!(Font::new(b"OTTO".to_vec()).is_none());
        for step in 1..60 {
            let mut data = whole.to_vec();
            for at in (step * 7..data.len()).step_by(step * 97 + 11) {
                data[at] = data[at].wrapping_mul(31).wrapping_add(step as u8);
            }
            data.truncate(whole.len() * step / 60 + 2000);
            let Some(font) = Font::new(data) else { continue };
            for c in "HéTo ß漢".chars() {
                let glyph = font.glyph(c).unwrap_or(5);
                font.advance(glyph);
                font.kern(glyph, 9);
                font.draw(glyph, 40.0);
            }
        }
    }
}
