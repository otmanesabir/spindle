//! Fills outlines with exact area coverage, which gives smooth edges without supersampling.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

pub fn point(x: f32, y: f32) -> Point {
    Point { x, y }
}

fn between(a: Point, b: Point, t: f32) -> Point {
    point(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

/// A shape's opacity, one byte per pixel.
pub struct Mask {
    pub width: usize,
    pub height: usize,
    pub alpha: Vec<u8>,
}

pub struct Raster {
    width: usize,
    height: usize,
    cover: Vec<f32>,
    start: Point,
    pen: Point,
}

impl Raster {
    pub fn new(width: usize, height: usize) -> Self {
        let zero = point(0.0, 0.0);
        Self { width, height, cover: vec![0.0; width * height + 2], start: zero, pen: zero }
    }

    pub fn move_to(&mut self, to: Point) {
        self.close();
        self.start = to;
        self.pen = to;
    }

    pub fn line_to(&mut self, to: Point) {
        self.edge(self.pen, to);
        self.pen = to;
    }

    pub fn curve_to(&mut self, control: Point, to: Point) {
        let from = self.pen;
        let bend = (from.x - 2.0 * control.x + to.x).hypot(from.y - 2.0 * control.y + to.y);
        let steps = (bend.sqrt() * 1.5).ceil().clamp(1.0, 64.0);
        for step in 1..=steps as usize {
            let t = step as f32 / steps;
            self.line_to(between(between(from, control, t), between(control, to, t), t));
        }
    }

    pub fn close(&mut self) {
        if self.pen != self.start {
            self.line_to(self.start);
        }
    }

    /// Adds one edge's signed area to every row it crosses.
    fn edge(&mut self, a: Point, b: Point) {
        if a.y == b.y || ![a.x, a.y, b.x, b.y].iter().all(|v| v.is_finite()) {
            return;
        }
        let (sign, top, bottom) = if a.y < b.y { (1.0, a, b) } else { (-1.0, b, a) };
        let slope = (bottom.x - top.x) / (bottom.y - top.y);
        let limit = self.width as f32;
        let first = top.y.max(0.0);
        let last = bottom.y.min(self.height as f32);
        let mut y = first;
        while y < last {
            let row = y as usize;
            let next = ((row + 1) as f32).min(last);
            let height = (next - y) * sign;
            let at = |y: f32| (top.x + (y - top.y) * slope).clamp(0.0, limit);
            let (x0, x1) = (at(y), at(next));
            let (left, right) = (x0.min(x1), x0.max(x1));
            let line = row * self.width;
            let start = left as usize;
            let end = right.ceil() as usize;
            if end <= start + 1 {
                let middle = (left + right) / 2.0 - start as f32;
                self.add(line, start, height * (1.0 - middle));
                self.add(line, start + 1, height * middle);
            } else {
                let scale = height / (right - left);
                let mut before = 0.0;
                for x in start..end {
                    let inside = (x as f32 + 1.0).min(right) - (x as f32).max(left);
                    let centre = (x as f32).max(left) + inside / 2.0 - x as f32;
                    let area = inside * scale;
                    self.add(line, x, before + area * (1.0 - centre));
                    before = area * centre;
                }
                self.add(line, end, before);
            }
            y = next;
        }
    }

    /// Cover to the right of the last column falls outside the shape's own row.
    fn add(&mut self, line: usize, x: usize, value: f32) {
        if x < self.width {
            self.cover[line + x] += value;
        }
    }

    pub fn finish(mut self) -> Mask {
        self.close();
        let mut alpha = Vec::with_capacity(self.width * self.height);
        for row in self.cover[..self.width * self.height].chunks(self.width.max(1)) {
            let mut total = 0.0;
            alpha.extend(row.iter().map(|value| {
                total += value;
                (total.abs().min(1.0) * 255.0).round() as u8
            }));
        }
        Mask { width: self.width, height: self.height, alpha }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn polygon(size: usize, points: &[(f32, f32)]) -> Mask {
        let mut raster = Raster::new(size, size);
        raster.move_to(point(points[0].0, points[0].1));
        for &(x, y) in &points[1..] {
            raster.line_to(point(x, y));
        }
        raster.finish()
    }

    fn area(mask: &Mask) -> f32 {
        mask.alpha.iter().map(|&a| f32::from(a) / 255.0).sum()
    }

    #[test]
    fn covers_the_exact_area() {
        let square = polygon(10, &[(2.0, 2.0), (6.5, 2.0), (6.5, 7.0), (2.0, 7.0)]);
        assert!((area(&square) - 22.5).abs() < 0.05);
        assert_eq!((square.alpha[22], square.alpha[26], square.alpha[27]), (255, 128, 0));
        let triangle = polygon(20, &[(1.0, 1.0), (18.0, 4.0), (5.0, 17.0)]);
        assert!((area(&triangle) - 130.0).abs() < 0.6, "{}", area(&triangle));
    }

    #[test]
    fn shapes_past_the_edge_are_clipped() {
        let wide = polygon(8, &[(-50.0, -50.0), (50.0, -50.0), (50.0, 50.0), (-50.0, 50.0)]);
        assert!(wide.alpha.iter().all(|&a| a == 255));
        let away = polygon(8, &[(20.0, 1.0), (30.0, 1.0), (30.0, 5.0)]);
        assert!(away.alpha.iter().all(|&a| a == 0));
        polygon(8, &[(f32::NAN, 1.0), (f32::INFINITY, 1.0), (3.0, 5.0)]);
    }

    #[test]
    fn curves_close_to_a_circle() {
        let mut raster = Raster::new(40, 40);
        let (c, r) = (20.0, 15.0);
        raster.move_to(point(c + r, c));
        for step in 0..8 {
            let angle = |a: f32| a * std::f32::consts::FRAC_PI_4;
            let (mid, end) = (angle(step as f32 + 0.5), angle(step as f32 + 1.0));
            let reach = r / (std::f32::consts::FRAC_PI_8).cos();
            raster.curve_to(
                point(c + reach * mid.cos(), c + reach * mid.sin()),
                point(c + r * end.cos(), c + r * end.sin()),
            );
        }
        let mask = raster.finish();
        assert!((area(&mask) - std::f32::consts::PI * r * r).abs() < 3.0, "{}", area(&mask));
    }
}
