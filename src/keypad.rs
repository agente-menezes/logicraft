pub const KEYS: [&str; 12] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "*", "#"];
pub const KEY_BITS: u8 = KEYS.len() as u8;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum KeypadMode {
    #[default]
    Bus,
    Pins,
    Tone,
}

impl KeypadMode {
    pub const ALL: [Self; 3] = [Self::Bus, Self::Tone, Self::Pins];

    pub fn name(self) -> &'static str {
        match self {
            Self::Bus => "12-bit key bus",
            Self::Pins => "Individual pins",
            Self::Tone => "Telephone tone (PWM)",
        }
    }
}

pub fn key_cell(key: usize) -> (usize, usize) {
    let slot = match key {
        0 => 10,
        1..=9 => key - 1,
        10 => 9,
        _ => 11,
    };
    (slot / 3, slot % 3)
}

const CARRIER_PERIOD: f64 = 1.0 / 24_000.0;
const MINIMUM_TONE: f64 = 0.05;

#[derive(Default)]
pub struct Tone {
    next_edge: Option<f64>,
    stop_at: Option<f64>,
    start: f64,
    period_start: f64,
    frequencies: [f64; 2],
    high: bool,
}

impl Tone {
    pub fn select(&mut self, key: Option<u8>, now: f64) {
        *self = Self::default();
        if let Some(key) = key.filter(|&key| key < KEY_BITS) {
            let (row, column) = key_cell(usize::from(key));
            // ITU-T Q.23, Figure 1. https://www.itu.int/rec/T-REC-Q.23-198811-I/en
            self.frequencies = [[697., 770., 852., 941.][row], [1209., 1336., 1477.][column]];
            self.start = now;
            self.next_edge = Some(now);
        }
    }

    pub fn shift(&mut self, delay: f64) {
        if let Some(edge) = &mut self.next_edge {
            *edge += delay;
            self.start += delay;
            self.period_start += delay;
        }
        if let Some(stop) = &mut self.stop_at {
            *stop += delay;
        }
    }

    pub fn release(&mut self, now: f64) {
        if self.next_edge.is_some() {
            self.stop_at = Some(now.max(self.start + MINIMUM_TONE));
        }
    }

    pub fn deadline(&self) -> Option<f64> {
        self.next_edge
            .into_iter()
            .chain(self.stop_at)
            .min_by(f64::total_cmp)
    }

    pub fn tick(&mut self, now: f64) -> bool {
        if self.stop_at.is_some_and(|stop| now + 1e-9 >= stop) {
            *self = Self::default();
            return false;
        }
        if self.high {
            self.high = false;
            self.next_edge = Some(self.period_start + CARRIER_PERIOD);
        } else {
            self.high = true;
            self.period_start = now;
            let phase = std::f64::consts::TAU * (now - self.start);
            let [low, high] = self.frequencies;
            let duty = 0.5 + 0.20 * ((phase * low).sin() + (phase * high).sin());
            self.next_edge = Some(now + duty * CARRIER_PERIOD);
        }
        self.high
    }
}
