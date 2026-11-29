//! Sample a negative-sync RGB raster from accepted analog solutions.

use super::Parameters;
use std::sync::Arc;

const SYNC_THRESHOLD: f64 = 1.4;
const FULL_SCALE: f64 = 0.7;

#[derive(Clone, Debug)]
pub struct RasterFrame {
    pub size: [usize; 2],
    /// Packed RGB, with red in bits 23–16.
    pub pixels: Arc<Vec<u32>>,
}

#[derive(Clone, Copy)]
struct Input {
    time: f64,
    levels: [f64; 5],
}

impl Input {
    fn rising(self, previous: Self, channel: usize) -> Option<f64> {
        let a = previous.levels[channel];
        let b = self.levels[channel];
        (a < SYNC_THRESHOLD && b >= SYNC_THRESHOLD)
            .then(|| previous.time + (self.time - previous.time) * (SYNC_THRESHOLD - a) / (b - a))
    }

    fn pixel(self, previous: Self, at: f64) -> u32 {
        let fraction = ((at - previous.time) / (self.time - previous.time)).clamp(0.0, 1.0);
        (0..3).fold(0, |packed, channel| {
            let value = previous.levels[channel]
                + (self.levels[channel] - previous.levels[channel]) * fraction;
            let intensity = (255.0 * (value / FULL_SCALE).clamp(0.0, 1.0)).round() as u32;
            (packed << 8) | intensity
        })
    }
}

#[derive(Clone)]
struct Row {
    y: usize,
    x: usize,
    start: f64,
}

#[derive(Clone)]
pub(super) struct Raster {
    pub(super) component: usize,
    pins: [Option<usize>; 6],
    size: [usize; 2],
    period: f64,
    back_porch: [usize; 2],
    last: Option<Input>,
    next_line: Option<usize>,
    row: Option<Row>,
    complete_rows: usize,
    drawing: Vec<u32>,
    pub(super) frame: Option<RasterFrame>,
}

impl Raster {
    /// A switch position can change MNA net indices without changing the
    /// physical screen. Keep completed pixels and scan timing across it.
    pub(super) fn preserve(&mut self, previous: &Self) {
        if self.component == previous.component
            && self.size == previous.size
            && self.period == previous.period
            && self.back_porch == previous.back_porch
        {
            let pins = self.pins;
            self.clone_from(previous);
            self.pins = pins;
        }
    }

    pub(super) fn new(
        component: usize,
        pins: [Option<usize>; 6],
        analog: Parameters,
        step: f64,
        remaining_pixels: &mut usize,
    ) -> Result<Self, &'static str> {
        let size = analog.crt_size();
        let pixels = size[0] * size[1];
        let period = 1e-6 / analog.extra(2);
        if step > period {
            return Err("Set the analog time step at or below the CRT pixel period.");
        }
        if pixels > *remaining_pixels {
            return Err("The CRT displays exceed the circuit's raster pixel budget.");
        }
        *remaining_pixels -= pixels;
        Ok(Self {
            component,
            pins,
            size,
            period,
            back_porch: [
                analog.extra(3).round() as usize,
                analog.extra(4).round() as usize,
            ],
            last: None,
            next_line: None,
            row: None,
            complete_rows: 0,
            drawing: vec![0; pixels],
            frame: None,
        })
    }

    pub(super) fn observe(&mut self, time: f64, solution: &[f64]) {
        let volts = |pin: usize| self.pins[pin].map_or(0.0, |index| solution[index]);
        let reference = volts(5);
        let input = Input {
            time,
            levels: std::array::from_fn(|pin| volts(pin) - reference),
        };
        let Some(previous) = self.last.replace(input) else {
            return;
        };
        if time <= previous.time {
            return;
        }

        let vertical = input.rising(previous, 4).map(|time| (time, true));
        let horizontal = input.rising(previous, 3).map(|time| (time, false));
        let edges = if horizontal.zip(vertical).is_some_and(|(h, v)| h.0 < v.0) {
            [horizontal, vertical]
        } else {
            [vertical, horizontal]
        };
        for (at, vertical) in edges.into_iter().flatten() {
            self.draw_until(previous, input, at);
            if vertical {
                if self.complete_rows == self.size[1] {
                    self.frame = Some(RasterFrame {
                        size: self.size,
                        pixels: Arc::new(self.drawing.clone()),
                    });
                }
                self.next_line = Some(0);
                self.complete_rows = 0;
                self.row = None;
            } else if let Some(line) = &mut self.next_line {
                self.row = line
                    .checked_sub(self.back_porch[1])
                    .filter(|&y| y < self.size[1])
                    .map(|y| Row {
                        y,
                        x: 0,
                        start: at + (self.back_porch[0] as f64 + 0.5) * self.period,
                    });
                *line = line.saturating_add(1);
            }
        }
        self.draw_until(previous, input, time);
    }

    fn draw_until(&mut self, previous: Input, input: Input, until: f64) {
        let Some(row) = &mut self.row else {
            return;
        };
        while row.x < self.size[0] {
            let at = row.start + row.x as f64 * self.period;
            if at > until {
                return;
            }
            self.drawing[row.y * self.size[0] + row.x] = input.pixel(previous, at);
            row.x += 1;
        }
        self.complete_rows += 1;
        self.row = None;
    }
}

#[cfg(test)]
mod tests {
    use super::{Parameters, Raster};
    use crate::analog::Part;
    use crate::circuit::Kind;

    #[test]
    fn vga_640_by_480_defaults_capture_the_first_and_last_active_pixels() {
        let analog = Parameters::new(Kind::Analog(Part::CrtDisplay));
        let half_pixel = 0.5e-6 / 25.175;
        let mut raster = Raster::new(
            0,
            [Some(0), Some(1), Some(2), Some(3), Some(4), None],
            analog,
            half_pixel,
            &mut 1_000_000,
        )
        .unwrap();
        // VGA DMT 04h at 60 Hz: 800 pixels × 525 lines, negative sync.
        // Change VSync at the first pixel of each affected line.
        for tick in 0..2 * 800 * (525 + 493) {
            let pixel = tick / 2 % 800;
            let line = tick / (2 * 800) % 525;
            let sync = |active| if active { 0.0 } else { 2.8 };
            raster.observe(
                tick as f64 * half_pixel,
                &[
                    if (line, pixel) == (0, 0) { 0.7 } else { 0.0 },
                    0.0,
                    if (line, pixel) == (479, 639) {
                        0.7
                    } else {
                        0.0
                    },
                    sync((656..752).contains(&pixel)),
                    sync((490..492).contains(&line)),
                ],
            );
        }
        let frame = raster.frame.unwrap();
        assert_eq!(frame.size, [640, 480]);
        assert_eq!(frame.pixels[0], 0xff0000);
        assert_eq!(frame.pixels[640 * 480 - 1], 0x0000ff);
        assert!(
            frame.pixels[1..640 * 480 - 1]
                .iter()
                .all(|&pixel| pixel == 0)
        );
    }
}
