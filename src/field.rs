//! The background of the window: short lines that turn to the mouse, light up and glow for a moment after it is gone.

/// Free space for one line, in unscaled units like everything here.
const PITCH: f32 = 10.0;
/// Half as long and half as wide as a line is.
const LONG: f32 = 3.5;
const WIDE: f32 = 0.6;
/// How far the mouse reaches.
const REACH: f32 = 170.0;
/// Seconds until about a third of the glow is left.
const GLOW: f32 = 0.4;
/// The wave of a click: how fast it grows, how wide it is and how long it lasts.
const WAVE: (f32, f32, f32) = (760.0, 34.0, 0.7);
/// How the lines lie when nothing happens, like the cut in the logo.
const REST: f32 = -std::f32::consts::FRAC_PI_4;

#[derive(Clone, Copy)]
struct Line {
    glow: f32,
    angle: f32,
}

#[derive(Default)]
pub struct Field {
    lines: Vec<Line>,
    columns: usize,
    waves: Vec<(f32, f32, f32)>,
}

impl Field {
    /// Covers a window of this size.
    pub fn resize(&mut self, width: f32, height: f32) {
        let (columns, rows) = ((width / PITCH).ceil() as usize, (height / PITCH).ceil() as usize);
        if self.columns != columns || self.lines.len() != columns * rows {
            self.columns = columns;
            self.lines = vec![Line { glow: 0.0, angle: REST }; columns * rows];
        }
    }

    pub fn click(&mut self, x: f32, y: f32) {
        self.waves.push((x, y, 0.0));
    }

    fn middle(&self, n: usize) -> (f32, f32) {
        ((n % self.columns) as f32 * PITCH + PITCH / 2.0, (n / self.columns) as f32 * PITCH + PITCH / 2.0)
    }

    /// Goes on by some seconds. Returns the area that looks different now, or nothing when all is quiet.
    pub fn step(&mut self, seconds: f32, mouse: Option<(f32, f32)>) -> Option<[f32; 4]> {
        let fade = (-seconds / GLOW).exp();
        let turn = 1.0 - (-seconds * 16.0).exp();
        for w in &mut self.waves {
            w.2 += seconds;
        }
        self.waves.retain(|w| w.2 < WAVE.2);
        let mut changed: Option<[f32; 4]> = None;
        for n in 0..self.lines.len() {
            let (x, y) = self.middle(n);
            let mut light = 0.0f32;
            let mut to = REST;
            if let Some((mx, my)) = mouse {
                let (dx, dy) = (mx - x, my - y);
                let far = (dx * dx + dy * dy).sqrt();
                if far < REACH {
                    light = (1.0 - far / REACH).powf(1.6);
                    to = dy.atan2(dx);
                }
            }
            for (wx, wy, age) in &self.waves {
                let (dx, dy) = (wx - x, wy - y);
                let off = ((dx * dx + dy * dy).sqrt() - age * WAVE.0).abs();
                if off < WAVE.1 {
                    light = light.max((1.0 - off / WAVE.1) * (1.0 - age / WAVE.2));
                    to = dy.atan2(dx);
                }
            }
            let line = &mut self.lines[n];
            let before = *line;
            line.glow = light.max(line.glow * fade);
            if line.glow < 0.004 {
                line.glow = 0.0;
            }
            // A line looks the same after half a turn, so it never needs more than a quarter.
            let half = std::f32::consts::PI;
            let way = (to - line.angle + half / 2.0).rem_euclid(half) - half / 2.0;
            line.angle = if way.abs() < 0.01 { to } else { line.angle + way * turn };
            if line.glow != before.glow || way.abs() >= 0.01 {
                let [l, t, r, b] = changed.unwrap_or([x, y, x, y]);
                changed = Some([l.min(x), t.min(y), r.max(x), b.max(y)]);
            }
        }
        if changed.is_none() && !self.waves.is_empty() {
            return Some([0.0; 4]);
        }
        changed.map(|[l, t, r, b]| [l - PITCH, t - PITCH, r + PITCH, b + PITCH])
    }

    /// Draws the lines that are in an area of the picture. `shade` tells how bright one is, from 0 to 255, by its place and glow.
    pub fn draw(&self, pixels: &mut [u32], width: usize, area: [i32; 4], scale: f32, shade: impl Fn(f32, f32, f32) -> f32) {
        if self.columns == 0 || width == 0 {
            return;
        }
        let height = pixels.len() / width;
        let [l, t, r, b] = [area[0].max(0), area[1].max(0), area[2].min(width as i32), area[3].min(height as i32)];
        let (long, wide) = (LONG * scale, WIDE * scale);
        let reach = long + 1.5;
        for (n, line) in self.lines.iter().enumerate() {
            let (x, y) = self.middle(n);
            let (px, py) = (x * scale, y * scale);
            if px + reach < l as f32 || px - reach > r as f32 || py + reach < t as f32 || py - reach > b as f32 {
                continue;
            }
            let light = shade(x, y, line.glow);
            let (sin, cos) = line.angle.sin_cos();
            for row in ((py - reach) as i32).max(t)..((py + reach) as i32 + 1).min(b) {
                for column in ((px - reach) as i32).max(l)..((px + reach) as i32 + 1).min(r) {
                    let (dx, dy) = (column as f32 + 0.5 - px, row as f32 + 0.5 - py);
                    let (along, across) = ((dx * cos + dy * sin).abs(), (dy * cos - dx * sin).abs());
                    let cover = (long + 0.5 - along).clamp(0.0, 1.0) * (wide + 0.5 - across).clamp(0.0, 1.0);
                    if cover > 0.0 {
                        let pixel = &mut pixels[row as usize * width + column as usize];
                        let under = (*pixel & 0xFF) as f32;
                        let gray = (under + (light - under) * cover).clamp(0.0, 255.0) as u32;
                        *pixel = gray << 16 | gray << 8 | gray;
                    }
                }
            }
        }
    }
}

/// How much of the logo is at a place (0 or 1): a disc around 0,0 that is cut in two, with both halves moved along the cut.
pub fn logo(x: f32, y: f32, radius: f32) -> f32 {
    let half = std::f32::consts::FRAC_1_SQRT_2;
    // Along the cut, and away from it.
    let (along, away) = ((x - y) * half, (x + y) * half);
    let along = along + radius * 0.13 * away.signum();
    let away = away.abs() - radius * 0.1;
    (away >= 0.0 && along * along + away * away <= radius * radius) as i32 as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_lights_up_at_the_mouse_and_gets_quiet_again() {
        let mut f = Field::default();
        f.resize(1000.0, 700.0);
        assert_eq!(f.step(0.016, None), None, "nothing to draw without a mouse");
        let [l, t, r, b] = f.step(0.016, Some((500.0, 300.0))).unwrap();
        assert!(l > 300.0 && t > 100.0 && r < 700.0 && b < 500.0, "only around the mouse");
        let steps = (0..1000).take_while(|_| f.step(0.016, None).is_some()).count();
        assert!(steps > 20 && steps < 300, "{steps}");
        assert!(f.lines.iter().all(|l| l.glow == 0.0 && l.angle.sin().abs() > 0.7));
    }

    #[test]
    fn a_wave_ends() {
        let mut f = Field::default();
        f.resize(400.0, 300.0);
        f.click(10.0, 10.0);
        assert!((0..1000).take_while(|_| f.step(0.016, None).is_some()).count() < 300);
        assert!(f.waves.is_empty());
    }

    #[test]
    fn it_draws_only_in_its_area() {
        let mut f = Field::default();
        f.resize(200.0, 100.0);
        let mut pixels = vec![0u32; 200 * 100];
        f.draw(&mut pixels, 200, [50, 20, 120, 60], 1.0, |_, _, _| 255.0);
        let lit: Vec<_> = (0..pixels.len()).filter(|n| pixels[*n] != 0).map(|n| (n % 200, n / 200)).collect();
        assert!(lit.len() > 100 && lit.iter().all(|(x, y)| (50..120).contains(x) && (20..60).contains(y)));
        // Bigger than the window, which happens while it is resized.
        f.draw(&mut pixels, 200, [-50, -50, 900, 900], 1.5, |_, _, _| 255.0);
    }

    #[test]
    fn the_logo_is_cut() {
        assert_eq!([(0.0, 0.0), (-30.0, -30.0), (30.0, 30.0), (100.0, 100.0)].map(|(x, y)| logo(x, y, 100.0)), [0.0, 1.0, 1.0, 0.0]);
    }
}
