//! Short animations that answer an action: water falling on a plant when
//! it's watered, sparkles when it's done or newly planted.

use std::time::{Duration, Instant};

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Water,
    Sparkle,
}

pub struct Effect {
    /// The habit's name: positions change when habits move.
    pub habit: String,
    pub kind: Kind,
    start: Instant,
}

impl Effect {
    pub fn new(habit: &str, kind: Kind) -> Effect {
        Effect::after(habit, kind, Duration::ZERO)
    }

    /// An effect that starts after `delay`, to follow another.
    pub fn after(habit: &str, kind: Kind, delay: Duration) -> Effect {
        Effect {
            habit: habit.to_string(),
            kind,
            start: Instant::now() + delay,
        }
    }

    fn length(&self) -> Duration {
        match self.kind {
            Kind::Water => Duration::from_millis(900),
            Kind::Sparkle => Duration::from_millis(1100),
        }
    }

    /// How far along it is, from 0 to 1: None before it starts or once over.
    pub fn progress(&self, now: Instant) -> Option<f32> {
        let t = now.checked_duration_since(self.start)?.as_secs_f32() / self.length().as_secs_f32();
        (t <= 1.0).then_some(t)
    }

    pub fn finished(&self, now: Instant) -> bool {
        now > self.start + self.length()
    }
}

/// Small hash for scattering drops and sparkles the same way each frame.
fn mix(seed: u64, k: u64) -> u64 {
    let mut x = seed ^ k.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 31;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^ (x >> 29)
}

/// Paint one frame of `kind` at progress `t` over `area`: the air and plant
/// rows of a garden cell.
pub fn paint(buf: &mut Buffer, area: Rect, kind: Kind, t: f32, seed: u64) {
    if area.width < 3 || area.height < 2 {
        return;
    }
    let mut put = |x: u16, y: u16, c: char, fg: Color, bold: bool| {
        if area.contains(ratatui::layout::Position::new(x, y))
            && let Some(cell) = buf.cell_mut((x, y))
        {
            cell.set_char(c).set_fg(fg);
            if bold {
                cell.modifier.insert(Modifier::BOLD);
            }
        }
    };
    let (w, h) = (area.width as f32, area.height as f32);
    match kind {
        Kind::Water => {
            // Drops fall from the top, a little staggered, and splash on
            // the way down.
            for k in 0..7u64 {
                let r = mix(seed, k);
                let x = area.x + 1 + (r % (area.width as u64 - 2)) as u16;
                let delay = (k as f32) * 0.07;
                let fall = (t - delay) / 0.55;
                if !(0.0..1.0).contains(&fall) {
                    continue;
                }
                let y = area.y + (fall * h) as u16;
                let c = if fall < 0.85 { '¦' } else { '.' };
                put(x, y, c, Color::LightCyan, true);
                if y > area.y && fall < 0.85 {
                    put(x, y - 1, '\'', Color::Cyan, false);
                }
            }
        }
        Kind::Sparkle => {
            // A ring of sparkles grows out of the middle of the plant.
            let (cx, cy) = (area.x as f32 + w / 2.0, area.y as f32 + h * 0.55);
            let radius = 0.8 + t * (h * 0.6);
            let (c, fg) = match t {
                t if t < 0.4 => ('✦', Color::Yellow),
                t if t < 0.75 => ('+', Color::LightYellow),
                _ => ('·', Color::Gray),
            };
            for k in 0..8u64 {
                let a = k as f32 * std::f32::consts::TAU / 8.0 + (seed % 7) as f32 * 0.1;
                // Cells are about twice as tall as wide.
                let x = cx + a.cos() * radius * 2.0;
                let y = cy - a.sin() * radius;
                if x >= 0.0 && y >= 0.0 {
                    put(x as u16, y as u16, c, fg, true);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_runs_from_start_to_end() {
        let e = Effect::new("Read", Kind::Water);
        let start = e.start;
        assert_eq!(e.progress(start), Some(0.0));
        assert!(e.progress(start + Duration::from_millis(450)).unwrap() > 0.4);
        assert_eq!(e.progress(start + Duration::from_secs(2)), None);
        assert!(e.finished(start + Duration::from_secs(2)));

        let later = Effect::after("Read", Kind::Sparkle, Duration::from_millis(300));
        assert_eq!(later.progress(start), None);
        assert!(!later.finished(start));
    }

    #[test]
    fn painting_stays_inside_the_area() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 30, 12));
        let area = Rect::new(5, 2, 14, 7);
        for kind in [Kind::Water, Kind::Sparkle] {
            for i in 0..=20 {
                paint(&mut buf, area, kind, i as f32 / 20.0, 42);
            }
        }
        for y in 0..12 {
            for x in 0..30 {
                let inside = (5..19).contains(&x) && (2..9).contains(&y);
                if !inside {
                    assert_eq!(buf[(x, y)].symbol(), " ", "painted outside at {x},{y}");
                }
            }
        }
    }
}
