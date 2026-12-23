//! Decodes the brightness of baseline and progressive JPEGs.
//!
//! The screen is greyscale, so colour is read past but never reconstructed. Album art comes from
//! the network and is untrusted: sizes are capped, reads are checked and damage is not fatal.

const MAX_SIDE: usize = 2048;

const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

#[derive(Clone)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

#[derive(Default)]
struct Huffman {
    /// For each code length: the first code, the count, and where its symbols start.
    lengths: [(u32, u32, usize); 16],
    symbols: Vec<u8>,
}

impl Huffman {
    fn new(counts: &[u8], symbols: &[u8]) -> Self {
        let mut lengths = [(0, 0, 0); 16];
        let (mut code, mut start) = (0u32, 0usize);
        for (length, &count) in lengths.iter_mut().zip(counts) {
            *length = (code, u32::from(count), start);
            code = (code + u32::from(count)) << 1;
            start += usize::from(count);
        }
        Self { lengths, symbols: symbols.to_vec() }
    }
}

struct Component {
    id: u8,
    across: usize,
    down: usize,
    table: usize,
    /// Blocks per line in memory, padded to whole units.
    stride: usize,
    /// Blocks that hold picture, used by scans of a single component.
    columns: usize,
    rows: usize,
    /// Only for the brightness; the other components are read past.
    blocks: Vec<[i16; 64]>,
}

struct Frame {
    width: usize,
    height: usize,
    progressive: bool,
    units_across: usize,
    units_down: usize,
    components: Vec<Component>,
}

struct Scan {
    start: usize,
    end: usize,
    high: u8,
    low: u8,
}

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    held: u32,
    count: u32,
    /// Set at a marker; from there on the scan reads zeros.
    ended: bool,
}

impl Bits<'_> {
    fn bit(&mut self) -> u32 {
        if self.count == 0 {
            self.held = 0;
            self.count = 8;
            if !self.ended {
                match (self.data.get(self.at), self.data.get(self.at + 1)) {
                    (Some(0xFF), Some(0)) => {
                        self.held = 0xFF;
                        self.at += 2;
                    }
                    (Some(0xFF), _) | (None, _) => self.ended = true,
                    (Some(&byte), _) => {
                        self.held = u32::from(byte);
                        self.at += 1;
                    }
                }
            }
        }
        self.count -= 1;
        self.held >> self.count & 1
    }

    fn bits(&mut self, count: u8) -> i32 {
        (0..count).fold(0, |value, _| value << 1 | self.bit() as i32)
    }

    /// Reads a signed value stored in JPEG's "extended" form.
    fn signed(&mut self, count: u8) -> i32 {
        let value = self.bits(count);
        if count > 0 && value < 1 << (count - 1) { value - (1 << count) + 1 } else { value }
    }

    fn symbol(&mut self, table: &Huffman) -> u8 {
        let mut code = 0;
        for &(first, count, start) in &table.lengths {
            code = code << 1 | self.bit();
            if code >= first && code - first < count {
                return table.symbols.get(start + (code - first) as usize).copied().unwrap_or(0);
            }
        }
        0
    }

    /// Moves past a restart marker. Returns false when the scan is over.
    fn restart(&mut self) -> bool {
        self.count = 0;
        while let Some(pair) = self.data.get(self.at..self.at + 2) {
            match pair {
                [0xFF, 0xD0..=0xD7] => {
                    self.at += 2;
                    self.ended = false;
                    return true;
                }
                [0xFF, 0 | 0xFF] => self.at += 1,
                [0xFF, _] => return false,
                _ => self.at += 1,
            }
        }
        false
    }
}

pub fn decode(data: &[u8]) -> Option<Image> {
    if data.get(..2) != Some(&[0xFF, 0xD8]) {
        return None;
    }
    let mut at = 2;
    let mut quantisers = [[1u16; 64]; 4];
    let mut dc: [Huffman; 4] = Default::default();
    let mut ac: [Huffman; 4] = Default::default();
    let mut frame: Option<Frame> = None;
    let mut interval = 0;
    let mut scans = 0;
    while let Some(&[mark, kind]) = data.get(at..at + 2) {
        if mark != 0xFF || matches!(kind, 0 | 0xFF | 0xD0..=0xD7) {
            at += 1;
            continue;
        }
        if kind == 0xD9 {
            break;
        }
        let size = data.get(at + 2..at + 4)?;
        let size = usize::from(u16::from_be_bytes([size[0], size[1]]));
        let Some(body) = data.get(at + 4..at + 2 + size) else { break };
        at += 2 + size;
        match kind {
            0xDB => read_quantisers(body, &mut quantisers)?,
            0xC4 => read_huffman(body, &mut dc, &mut ac)?,
            0xDD => interval = usize::from(u16::from_be_bytes([*body.first()?, *body.get(1)?])),
            0xC0..=0xC2 if frame.is_none() => frame = Some(read_frame(body, kind == 0xC2)?),
            0xC3 | 0xC5..=0xCF => return None,
            0xDA => {
                scans += 1;
                if scans > 64 {
                    return None;
                }
                let mut bits = Bits { data, at, held: 0, count: 0, ended: false };
                read_scan(body, frame.as_mut()?, &dc, &ac, interval, &mut bits)?;
                at = bits.at;
            }
            _ => {}
        }
    }
    let frame = frame.filter(|_| scans > 0)?;
    let table = &quantisers[frame.components[0].table];
    Some(render(&frame, table))
}

fn read_quantisers(mut body: &[u8], tables: &mut [[u16; 64]; 4]) -> Option<()> {
    while let Some((&head, rest)) = body.split_first() {
        let wide = usize::from(head >> 4 != 0) + 1;
        let values = rest.get(..64 * wide)?;
        let table = tables.get_mut(usize::from(head & 15))?;
        for (index, &position) in ZIGZAG.iter().enumerate() {
            table[usize::from(position)] = match wide {
                1 => u16::from(values[index]),
                _ => u16::from_be_bytes([values[index * 2], values[index * 2 + 1]]),
            };
        }
        body = &rest[64 * wide..];
    }
    Some(())
}

fn read_huffman(mut body: &[u8], dc: &mut [Huffman; 4], ac: &mut [Huffman; 4]) -> Option<()> {
    while !body.is_empty() {
        let counts = body.get(1..17)?;
        let total: usize = counts.iter().map(|&count| usize::from(count)).sum();
        let table = Huffman::new(counts, body.get(17..17 + total)?);
        let group = if body[0] >> 4 == 0 { &mut *dc } else { &mut *ac };
        *group.get_mut(usize::from(body[0] & 15))? = table;
        body = &body[17 + total..];
    }
    Some(())
}

fn read_frame(body: &[u8], progressive: bool) -> Option<Frame> {
    let word =
        |at: usize| Some(usize::from(u16::from_be_bytes([*body.get(at)?, *body.get(at + 1)?])));
    let (height, width) = (word(1)?, word(3)?);
    let count = usize::from(*body.get(5)?);
    if body[0] != 8 || !matches!(count, 1 | 3) {
        return None;
    }
    if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
        return None;
    }
    let parts: Vec<&[u8]> = body.get(6..6 + count * 3)?.chunks(3).collect();
    let factors = |part: &[u8]| (usize::from(part[1] >> 4), usize::from(part[1] & 15));
    if parts.iter().any(|p| !matches!(factors(p), (1 | 2 | 4, 1 | 2 | 4)) || p[2] > 3) {
        return None;
    }
    let most_across = parts.iter().map(|p| factors(p).0).max()?;
    let most_down = parts.iter().map(|p| factors(p).1).max()?;
    // Brightness has the full resolution in every ordinary JPEG.
    if factors(parts[0]) != (most_across, most_down) {
        return None;
    }
    let units_across = width.div_ceil(8 * most_across);
    let units_down = height.div_ceil(8 * most_down);
    let components = parts
        .iter()
        .enumerate()
        .map(|(index, part)| {
            let (across, down) = factors(part);
            let stride = units_across * across;
            Component {
                id: part[0],
                across,
                down,
                table: usize::from(part[2]),
                stride,
                columns: (width * across).div_ceil(8 * most_across),
                rows: (height * down).div_ceil(8 * most_down),
                blocks: vec![[0; 64]; if index == 0 { stride * units_down * down } else { 0 }],
            }
        })
        .collect();
    Some(Frame { width, height, progressive, units_across, units_down, components })
}

fn read_scan(
    body: &[u8],
    frame: &mut Frame,
    dc: &[Huffman; 4],
    ac: &[Huffman; 4],
    interval: usize,
    bits: &mut Bits,
) -> Option<()> {
    let count = usize::from(*body.first()?);
    let parts = body.get(1..1 + count * 2)?;
    let tail = body.get(1 + count * 2..4 + count * 2)?;
    let mut chosen = Vec::new();
    for part in parts.chunks(2) {
        let index = frame.components.iter().position(|c| c.id == part[0])?;
        let tables = (dc.get(usize::from(part[1] >> 4))?, ac.get(usize::from(part[1] & 15))?);
        chosen.push((index, tables.0, tables.1));
    }
    let scan = match frame.progressive {
        true => Scan {
            start: usize::from(tail[0]),
            end: usize::from(tail[1]),
            high: tail[2] >> 4,
            low: tail[2] & 15,
        },
        false => Scan { start: 0, end: 63, high: 0, low: 0 },
    };
    if scan.end > 63 || scan.start > scan.end || scan.low > 13 || chosen.is_empty() {
        return None;
    }
    if chosen.iter().all(|&(index, ..)| index > 0) {
        return Some(());
    }
    let single = chosen.len() == 1;
    let (across, down) = match single {
        true => {
            let component = &frame.components[chosen[0].0];
            (component.columns, component.rows)
        }
        false => (frame.units_across, frame.units_down),
    };
    let mut last = [0i32; 4];
    let mut run = 0u32;
    let mut colour = [0; 64];
    for unit in 0..across * down {
        if interval > 0 && unit > 0 && unit % interval == 0 {
            if !bits.restart() {
                return Some(());
            }
            last = [0; 4];
            run = 0;
        }
        if bits.ended {
            break;
        }
        let (column, row) = (unit % across, unit / across);
        for (slot, &(index, dc, ac)) in chosen.iter().enumerate() {
            let component = &mut frame.components[index];
            let (wide, tall) = if single { (1, 1) } else { (component.across, component.down) };
            for part in 0..wide * tall {
                let x = column * wide + part % wide;
                let y = row * tall + part / wide;
                let block = match index {
                    0 => component.blocks.get_mut(y * component.stride + x)?,
                    _ => &mut colour,
                };
                let last = last.get_mut(slot)?;
                match frame.progressive {
                    true => progressive_block(block, &scan, bits, dc, ac, last, &mut run),
                    false => baseline_block(block, bits, dc, ac, last),
                }
            }
        }
    }
    bits.count = 0;
    Some(())
}

fn baseline_block(
    block: &mut [i16; 64],
    bits: &mut Bits,
    dc: &Huffman,
    ac: &Huffman,
    last: &mut i32,
) {
    let size = bits.symbol(dc).min(15);
    *last += bits.signed(size);
    block[0] = *last as i16;
    let mut index = 1;
    while index < 64 {
        let symbol = bits.symbol(ac);
        let (zeros, size) = (usize::from(symbol >> 4), symbol & 15);
        if size == 0 {
            if zeros < 15 {
                break;
            }
            index += 16;
            continue;
        }
        index += zeros;
        let value = bits.signed(size);
        if index < 64 {
            block[usize::from(ZIGZAG[index])] = value as i16;
        }
        index += 1;
    }
}

fn progressive_block(
    block: &mut [i16; 64],
    scan: &Scan,
    bits: &mut Bits,
    dc: &Huffman,
    ac: &Huffman,
    last: &mut i32,
    run: &mut u32,
) {
    let one = 1i16 << scan.low;
    if scan.start == 0 {
        if scan.high == 0 {
            let size = bits.symbol(dc).min(15);
            *last += bits.signed(size);
            block[0] = (*last << scan.low) as i16;
        } else if bits.bit() == 1 {
            block[0] |= one;
        }
        return;
    }
    if scan.high == 0 {
        if *run > 0 {
            *run -= 1;
            return;
        }
        let mut index = scan.start;
        while index <= scan.end {
            let symbol = bits.symbol(ac);
            let (zeros, size) = (symbol >> 4, symbol & 15);
            if size == 0 {
                if zeros < 15 {
                    *run = (1 << zeros) - 1 + bits.bits(zeros) as u32;
                    return;
                }
                index += 16;
                continue;
            }
            index += usize::from(zeros);
            let value = bits.signed(size) << scan.low;
            if index < 64 {
                block[usize::from(ZIGZAG[index])] = value as i16;
            }
            index += 1;
        }
        return;
    }
    let refine = |value: &mut i16, bits: &mut Bits| {
        if bits.bit() == 1 && *value & one == 0 {
            *value = value.saturating_add(if *value > 0 { one } else { -one });
        }
    };
    let mut index = scan.start;
    if *run == 0 {
        while index <= scan.end {
            let symbol = bits.symbol(ac);
            let (mut zeros, size) = (symbol >> 4, symbol & 15);
            let mut new = 0;
            if size > 0 {
                new = if bits.bit() == 1 { one } else { -one };
            } else if zeros < 15 {
                *run = (1 << zeros) + bits.bits(zeros) as u32;
                break;
            }
            while index <= scan.end {
                let value = &mut block[usize::from(ZIGZAG[index])];
                index += 1;
                if *value != 0 {
                    refine(value, bits);
                } else if zeros == 0 {
                    *value = new;
                    break;
                } else {
                    zeros -= 1;
                }
            }
            if bits.ended {
                return;
            }
        }
    }
    if *run > 0 {
        for &position in &ZIGZAG[index..=scan.end.max(index).min(63)] {
            let value = &mut block[usize::from(position)];
            if index <= scan.end && *value != 0 {
                refine(value, bits);
            }
        }
        *run -= 1;
    }
}

fn render(frame: &Frame, table: &[u16; 64]) -> Image {
    let luma = &frame.components[0];
    let mut basis = [[0f32; 8]; 8];
    for (x, row) in basis.iter_mut().enumerate() {
        for (u, value) in row.iter_mut().enumerate() {
            let scale = if u == 0 { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
            let angle = (2 * x + 1) as f32 * u as f32 * std::f32::consts::PI / 16.0;
            *value = scale * angle.cos() / 2.0;
        }
    }
    let mut pixels = vec![0; frame.width * frame.height];
    for row in 0..luma.rows {
        for column in 0..luma.columns {
            let block = &luma.blocks[row * luma.stride + column];
            let samples = inverse(block, table, &basis);
            for (dy, line) in samples.iter().enumerate() {
                let y = row * 8 + dy;
                for (dx, &sample) in line.iter().enumerate() {
                    let x = column * 8 + dx;
                    if x < frame.width && y < frame.height {
                        pixels[y * frame.width + x] = sample;
                    }
                }
            }
        }
    }
    Image { width: frame.width, height: frame.height, pixels }
}

fn inverse(block: &[i16; 64], table: &[u16; 64], basis: &[[f32; 8]; 8]) -> [[u8; 8]; 8] {
    let mut rows = [[0f32; 8]; 8];
    for v in 0..8 {
        let line: [f32; 8] =
            std::array::from_fn(|u| f32::from(block[v * 8 + u]) * f32::from(table[v * 8 + u]));
        if line.iter().all(|&value| value == 0.0) {
            continue;
        }
        for (x, basis) in basis.iter().enumerate() {
            rows[v][x] = line.iter().zip(basis).map(|(value, wave)| value * wave).sum();
        }
    }
    std::array::from_fn(|y| {
        std::array::from_fn(|x| {
            let value: f32 = (0..8).map(|v| rows[v][x] * basis[y][v]).sum();
            (value + 128.0).round().clamp(0.0, 255.0) as u8
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLES: [(&str, &[u8]); 4] = [
        ("baseline", include_bytes!("../tests/baseline.jpg")),
        ("progressive", include_bytes!("../tests/progressive.jpg")),
        ("restarts", include_bytes!("../tests/restarts.jpg")),
        ("grey", include_bytes!("../tests/grey.jpg")),
    ];

    #[test]
    fn matches_a_reference_decoder() {
        for (name, data) in SAMPLES {
            let image = decode(data).unwrap_or_else(|| panic!("{name} did not decode"));
            let path = format!("{}/tests/{name}.raw", env!("CARGO_MANIFEST_DIR"));
            let expected = std::fs::read(path).unwrap();
            assert_eq!((image.width, image.height), (157, 93), "{name}");
            let worst =
                image.pixels.iter().zip(&expected).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(worst <= 2, "{name} differs by {worst}");
        }
    }

    #[test]
    fn damaged_files_never_panic() {
        assert!(decode(b"").is_none());
        assert!(decode(b"\xFF\xD8\xFF\xD9").is_none());
        for (_, data) in SAMPLES {
            for seed in 1..400usize {
                let mut copy = data.to_vec();
                for step in 0..seed % 7 + 1 {
                    let at = (seed * 7919 + step * 104_729) % copy.len();
                    copy[at] = (seed * 31 + step * 17) as u8;
                }
                copy.truncate(copy.len() - seed * 3 % copy.len());
                decode(&copy);
            }
        }
    }

    #[test]
    fn refuses_huge_pictures() {
        let mut copy = SAMPLES[0].1.to_vec();
        let at = copy.windows(2).position(|pair| pair == [0xFF, 0xC0]).unwrap();
        copy[at + 5..at + 9].copy_from_slice(&[0xFF; 4]);
        assert!(decode(&copy).is_none());
    }
}
