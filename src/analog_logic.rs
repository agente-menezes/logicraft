//! Behavioural logic gates for analog circuits.
//!
//! A gate reads its inputs against a threshold once per accepted time step
//! and drives its output from a voltage source behind the family's output
//! resistance. The new level appears on the following step, so gates in a
//! feedback loop settle or oscillate without an algebraic loop.
use super::Part;

/// Electrical profile of a 74-series logic family.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Family {
    /// Rail-to-rail output with no resistance, delay or edge time.
    Ideal,
    Hc,
    Hct,
    Ls,
    Ac,
    Act,
}

/// Levels and timing of a gate at one supply voltage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Profile {
    /// Voltage a low input must exceed to read high.
    pub rising: f64,
    /// Voltage a high input must stay above to keep reading high.
    pub falling: f64,
    /// Unloaded output levels in volts.
    pub high: f64,
    pub low: f64,
    /// Output resistance in ohms. Zero drives the output pin directly.
    pub resistance: f64,
    /// Propagation delay in seconds.
    pub delay: f64,
    /// Fastest output change in volts per second.
    pub slew: f64,
}

impl Family {
    pub const ALL: [Self; 6] = [
        Self::Ideal,
        Self::Hc,
        Self::Hct,
        Self::Ls,
        Self::Ac,
        Self::Act,
    ];
    pub const NAMES: &[&str] = &["Ideal", "74HC", "74HCT", "74LS", "74AC", "74ACT"];

    /// The family stored as a field value. Unknown values select `Ideal`.
    pub fn from_field(value: f64) -> Self {
        Self::ALL
            .get(value.max(0.0).round() as usize)
            .copied()
            .unwrap_or(Self::Ideal)
    }

    pub fn field(self) -> f64 {
        Self::ALL.iter().position(|&family| family == self).unwrap() as f64
    }

    /// Approximate typical values for a two-input gate at 25 °C. Schmitt
    /// inputs replace the single threshold with a rising and a falling one.
    pub fn profile(self, supply: f64, schmitt: bool) -> Profile {
        // (threshold, high, low, ohms, delay ns, 10–90 % edge ns)
        let (threshold, high, low, resistance, delay, edge) = match self {
            Self::Ideal => (0.5 * supply, supply, 0.0, 0.0, 0.0, 0.0),
            Self::Hc => (0.5 * supply, supply, 0.0, 50.0, 9.0, 7.0),
            Self::Hct => (1.4, supply, 0.0, 50.0, 11.0, 7.0),
            Self::Ls => (1.3, supply - 1.6, 0.25, 30.0, 9.5, 4.0),
            Self::Ac => (0.5 * supply, supply, 0.0, 15.0, 5.0, 2.5),
            Self::Act => (1.5, supply, 0.0, 15.0, 6.0, 2.5),
        };
        let (rising, falling) = match (schmitt, self) {
            (false, _) => (threshold, threshold),
            (true, Self::Ideal) => (0.55 * supply, 0.35 * supply),
            (true, Self::Hc | Self::Ac) => (0.53 * supply, 0.31 * supply),
            (true, Self::Hct | Self::Act) => (1.5, 0.9),
            (true, Self::Ls) => (1.6, 0.8),
        };
        Profile {
            rising,
            falling,
            high: high.max(low),
            low,
            resistance,
            delay: delay * 1e-9,
            slew: if edge > 0.0 {
                0.8 * (high - low).abs().max(1e-3) / (edge * 1e-9)
            } else {
                f64::INFINITY
            },
        }
    }
}

pub(super) const MAX_INPUTS: usize = super::parts::MAX_GATE_INPUTS as usize;

/// The gate's logic function over the low `count` bits of `levels`.
pub fn evaluate(part: Part, levels: u8, count: usize) -> bool {
    let all = levels == (1u16 << count).wrapping_sub(1) as u8;
    let any = levels != 0;
    match part {
        Part::NotGate | Part::NorGate => !any,
        Part::AndGate => all,
        Part::NandGate => !all,
        Part::OrGate => any,
        Part::XorGate => levels.count_ones() % 2 == 1,
        _ => false,
    }
}

/// One logic part: the nets it reads and the branch that drives its output.
#[derive(Clone)]
pub(super) struct Device {
    pub kind: Part,
    pub inputs: [Option<usize>; MAX_INPUTS],
    pub count: usize,
    /// Index of the branch that holds the output voltage.
    pub output: usize,
    pub rising: f64,
    pub falling: f64,
    /// Levels read on the previous step, for input hysteresis.
    pub levels: u8,
}

impl Device {
    /// Reads the inputs of an accepted step and returns the output level.
    pub fn read(&mut self, solution: &[f64]) -> bool {
        let mut levels = 0;
        for (index, pin) in self.inputs[..self.count].iter().enumerate() {
            let voltage = pin.map_or(0.0, |node| solution[node]);
            let was_high = self.levels >> index & 1 != 0;
            let threshold = if was_high { self.falling } else { self.rising };
            levels |= u8::from(voltage > threshold) << index;
        }
        self.levels = levels;
        evaluate(self.kind, levels, self.count)
    }
}
