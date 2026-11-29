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
    /// Input voltage above which an input reads high.
    pub threshold: f64,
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

    /// Approximate typical values for a two-input gate at 25 °C.
    pub fn profile(self, supply: f64) -> Profile {
        // (threshold, high, low, ohms, delay ns, 10–90 % edge ns)
        let (threshold, high, low, resistance, delay, edge) = match self {
            Self::Ideal => (0.5 * supply, supply, 0.0, 0.0, 0.0, 0.0),
            Self::Hc => (0.5 * supply, supply, 0.0, 50.0, 9.0, 7.0),
            Self::Hct => (1.4, supply, 0.0, 50.0, 11.0, 7.0),
            Self::Ls => (1.3, supply - 1.6, 0.25, 30.0, 9.5, 4.0),
            Self::Ac => (0.5 * supply, supply, 0.0, 15.0, 5.0, 2.5),
            Self::Act => (1.5, supply, 0.0, 15.0, 6.0, 2.5),
        };
        Profile {
            threshold,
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

/// The gate's logic function. An inverter reads only `a`.
pub fn evaluate(part: Part, a: bool, b: bool) -> bool {
    match part {
        Part::NotGate => !a,
        Part::AndGate => a && b,
        Part::NandGate => !(a && b),
        Part::OrGate => a || b,
        Part::NorGate => !(a || b),
        Part::XorGate => a != b,
        _ => false,
    }
}
