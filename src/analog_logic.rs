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

pub(super) const MAX_OUTPUTS: usize = 12;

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

/// One logic part: the nets of its pins and the branches that drive its
/// outputs.
#[derive(Clone)]
pub(super) struct Device {
    pub kind: Part,
    /// Nets in pin order. A gate lists only its inputs.
    pins: [Option<usize>; super::PORTS],
    pin_count: usize,
    /// Indices of the branches that hold the output voltages. A gate has
    /// one, a flip-flop two and a counter one per bit.
    pub outputs: [usize; MAX_OUTPUTS],
    rising: f64,
    falling: f64,
    /// Asynchronous inputs assert when low.
    active_low: bool,
    falling_edge: bool,
    /// A counter wraps at this value. Zero uses the full range.
    modulus: u16,
    /// A counter's output bits or a relay's poles.
    bits: usize,
    /// A counter raises the one output that matches its value, a D
    /// flip-flop toggles and a thyristor conducts both ways.
    variant: bool,
    /// A counter's optional direction and inhibit pins, or a register's
    /// optional reset and set pins.
    direction_pin: Option<usize>,
    inhibit_pin: Option<usize>,
    /// A counter's value.
    pub count: u16,
    /// A thyristor's gate resistance in ohms. Its trigger and holding
    /// currents in amperes take the place of the two thresholds.
    resistance: f64,
    /// Levels read on the previous step, for input hysteresis.
    pub levels: u16,
    /// Bit 0 holds the stored output, bit 1 the previous clock level and
    /// bit 2 a trigger that arrived during reset.
    pub state: u8,
}

const STORED: u8 = 1;
const CLOCK: u8 = 2;
const SUPPRESSED: u8 = 4;

impl Device {
    pub fn new(
        kind: Part,
        analog: super::Parameters,
        nets: &[Option<usize>],
        outputs: [usize; MAX_OUTPUTS],
    ) -> Self {
        let all = analog.pins(kind).len();
        let pin_count = if kind.is_gate() { all - 1 } else { all };
        if kind == Part::Relay {
            return Self {
                kind,
                pins: [None; super::PORTS],
                pin_count: 0,
                outputs,
                rising: 0.0,
                falling: 0.0,
                active_low: false,
                falling_edge: false,
                modulus: 0,
                bits: usize::from(analog.relay_poles()),
                variant: false,
                direction_pin: None,
                inhibit_pin: None,
                resistance: 0.0,
                count: 0,
                levels: 0,
                state: 0,
            };
        }
        let mut pins = [None; super::PORTS];
        pins[..pin_count].copy_from_slice(&nets[..pin_count]);
        let (profile, start_high) = if kind == Part::Timer555 {
            (Family::Ideal.profile(5.0, false), analog.extra(0) != 0.0)
        } else {
            let schmitt = kind.is_gate() && analog.extra(3) != 0.0;
            (
                Family::from_field(analog.extra(0)).profile(analog.extra(1), schmitt),
                analog.extra(2) != 0.0,
            )
        };
        let counter = kind == Part::Counter;
        // Optional counter pins follow the clock, the reset and the outputs.
        let optional = 2 + if counter {
            usize::from(analog.counter_bits())
        } else {
            0
        };
        // A register's reset and set pins follow its data pins and clock.
        let register = kind == Part::Register;
        let (reset, set) = if register {
            (analog.structure(kind, 1) != 0, analog.structure(kind, 2) != 0)
        } else {
            (false, false)
        };
        let controls = if register {
            2 * usize::from(analog.structure(kind, 0)) + 1
        } else {
            0
        };
        let thyristor = kind == Part::Scr;
        let (rising, falling) = if thyristor {
            (analog.value() * 1e-3, analog.extra(0) * 1e-3)
        } else {
            (profile.rising, profile.falling)
        };
        Self {
            kind,
            pins,
            pin_count,
            outputs,
            rising,
            falling,
            resistance: if thyristor { analog.extra(1) } else { 0.0 },
            active_low: (kind.is_flip_flop() || matches!(kind, Part::Counter | Part::Register))
                && analog.extra(3) != 0.0,
            falling_edge: matches!(kind, Part::JkFlipFlop | Part::Counter)
                && analog.extra(4) != 0.0,
            modulus: if kind == Part::Counter {
                analog.extra(2).clamp(0.0, 1024.0) as u16
            } else {
                0
            },
            bits: analog
                .structure_values(kind)
                .first()
                .map_or(0, |size| usize::from(*size)),
            variant: match kind {
                Part::Counter => analog.counter_decoded(),
                Part::DFlipFlop => analog.extra(4) != 0.0,
                Part::Scr => analog.structure(kind, 0) != 0,
                Part::Register => analog.extra(2) != 0.0,
                Part::Multiplexer => analog.structure(kind, 1) != 0,
                _ => false,
            },
            direction_pin: if register {
                reset.then_some(controls)
            } else {
                (counter && analog.counter_direction()).then_some(optional)
            },
            inhibit_pin: if register {
                set.then_some(controls + usize::from(reset))
            } else {
                (counter && analog.counter_inhibit())
                    .then_some(optional + usize::from(analog.counter_direction()))
            },
            count: 0,
            levels: 0,
            state: if kind.is_gate() || kind == Part::Counter {
                0
            } else {
                u8::from(start_high)
            },
        }
    }

    /// Reads the pins of an accepted step and sets the outputs for the next.
    pub fn step(&mut self, solution: &[f64], branches: &mut [Option<super::Branch>], dt: f64) {
        let voltage = |pin: usize| self.pins[pin].map_or(0.0, |node| solution[node]);
        if self.kind == Part::Relay {
            // Each further pole takes the coil state, from which it works
            // out the same contact position on the next step.
            let Some(coil) = branches[self.outputs[0]] else {
                return;
            };
            for &pole in &self.outputs[1..self.bits] {
                if let Some(pole) = &mut branches[pole] {
                    pole.last_current = coil.last_current;
                    pole.state = coil.state;
                    pole.closed = coil.closed;
                    pole.position = coil.position;
                }
            }
            return;
        }
        if self.kind == Part::Ujt {
            // The lower bar conducts 0.28 mS plus 5.75 S per ampere of
            // emitter current.
            use super::compounds::{UJT_HIGH, UJT_LOW};
            let emitter = branches[self.outputs[0]].map_or(0.0, |junction| junction.last_current);
            let resistance = (0.00028 + 5.75 * emitter.max(0.0)).recip();
            if let Some(bar) = &mut branches[self.outputs[1]] {
                bar.state[0] = ((UJT_HIGH - resistance) / (UJT_HIGH - UJT_LOW)).clamp(0.0, 1.0);
            }
            return;
        }
        if self.kind == Part::Vco {
            // Pins: input, output, the two capacitor pins, R1, R2. The
            // capacitor charges while the output is low and the output
            // changes at 4.5 V and 0.5 V.
            let capacitor = voltage(3) - voltage(2);
            let mut high = self.state & STORED != 0;
            if !high && capacitor > 4.5 {
                high = true;
            } else if high && capacitor < 0.5 {
                high = false;
            }
            self.state = u8::from(high);
            if let Some(output) = &mut branches[self.outputs[0]] {
                output.drive_gate(high, dt);
            }
            for (index, &switch) in self.outputs[1..5].iter().enumerate() {
                if let Some(switch) = &mut branches[switch] {
                    switch.closed = (index < 2) != high;
                }
            }
            return;
        }
        if self.kind == Part::Scr {
            // Pins: anode, cathode, gate.
            let Some(switch) = &mut branches[self.outputs[0]] else {
                return;
            };
            let gate = (voltage(2) - voltage(1)) / self.resistance;
            let main = switch.last_current;
            let (trigger, holding) = (self.rising, self.falling);
            let conducting = if !self.variant {
                // Gate current and forward current both keep the device on.
                gate / trigger + main / holding > 1.0
            } else {
                gate.abs() > trigger || switch.closed && main.abs() >= holding
            };
            switch.closed = conducting;
            return;
        }
        if self.kind == Part::Timer555 {
            let [trigger, threshold, supply, control, reset, ground] =
                [1, 2, 3, 4, 6, 7].map(voltage);
            let mut high = self.state & STORED != 0;
            if threshold > control {
                high = false;
            }
            let triggered = 0.5 * (control + ground) > trigger;
            if triggered || self.state & SUPPRESSED != 0 {
                high = true;
            }
            let held = reset < 0.7 + ground;
            if held {
                high = false;
            }
            self.state = u8::from(high) | if held && triggered { SUPPRESSED } else { 0 };
            if let Some(output) = &mut branches[self.outputs[0]] {
                output.hold_gate_voltage(if high { supply } else { ground });
            }
            if let Some(discharge) = &mut branches[self.outputs[1]] {
                discharge.drive_gate(!high, dt);
            }
            return;
        }
        let mut levels = 0;
        for pin in 0..self.pin_count {
            let was_high = self.levels >> pin & 1 != 0;
            let threshold = if was_high { self.falling } else { self.rising };
            levels |= u16::from(voltage(pin) > threshold) << pin;
        }
        self.levels = levels;
        let level = |pin: usize| levels >> pin & 1 != 0;
        let asserted = |pin: usize| pin < self.pin_count && level(pin) != self.active_low;
        let bits = self.bits;
        let mask = (1u16 << bits) - 1;
        let drive = |branches: &mut [Option<super::Branch>], stage: usize, high: bool| {
            if let Some(branch) = &mut branches[self.outputs[stage]] {
                branch.drive_gate(high, dt);
            }
        };
        match self.kind {
            Part::Register => {
                // Pins: inputs, outputs, the clock, then the optional
                // reset and set. Set wins over reset.
                let clock = level(2 * bits);
                if clock && (self.variant || self.state & CLOCK == 0) {
                    self.count = levels & mask;
                }
                if self.direction_pin.is_some_and(asserted) {
                    self.count = 0;
                }
                if self.inhibit_pin.is_some_and(asserted) {
                    self.count = mask;
                }
                self.state = if clock { CLOCK } else { 0 };
                for bit in 0..bits {
                    drive(branches, bit, self.count >> bit & 1 != 0);
                }
                return;
            }
            Part::Multiplexer if !self.variant => {
                // Pins: inputs, select lines, the output.
                let selected = usize::from(levels >> (1 << bits) & mask);
                drive(branches, 0, level(selected));
                return;
            }
            Part::Multiplexer => {
                // Pins: outputs, select lines, the input.
                let outputs = 1 << bits;
                let selected = usize::from(levels >> outputs & mask);
                let input = level(outputs + bits);
                for output in 0..outputs {
                    drive(branches, output, input && output == selected);
                }
                return;
            }
            Part::Adc => {
                // Pins: data bits, the analog input, the reference. The
                // code is the input as a fraction of the reference,
                // rounded down.
                let (input, reference) = (voltage(bits), voltage(bits + 1));
                let code = if reference > 0.0 {
                    (f64::from(mask) * input / reference).clamp(0.0, f64::from(mask)) as u16
                } else {
                    0
                };
                for bit in 0..bits {
                    drive(branches, bit, code >> bit & 1 != 0);
                }
                return;
            }
            Part::Dac => {
                // Pins: data bits, the analog output, the reference.
                let level = f64::from(levels & mask) / f64::from(mask) * voltage(bits + 1);
                if let Some(output) = &mut branches[self.outputs[0]] {
                    output.hold_gate_voltage(level);
                }
                return;
            }
            _ => {}
        }
        if self.kind == Part::Counter {
            // Pins: clock, reset, the outputs from the highest down, then
            // the optional direction and inhibit pins.
            let clock = level(0);
            let was = self.state & CLOCK != 0;
            let edge = if self.falling_edge { !clock && was } else { clock && !was };
            // A decoded counter steps through its outputs.
            let range = if self.variant { bits as i32 } else { 1i32 << bits };
            if edge && !self.inhibit_pin.is_some_and(level) {
                let step = if self.direction_pin.is_some_and(level) { -1 } else { 1 };
                let mut value = i32::from(self.count) + step;
                if self.modulus != 0 {
                    value = value.rem_euclid(i32::from(self.modulus));
                }
                self.count = value.rem_euclid(range) as u16;
            }
            if asserted(1) {
                self.count = 0;
            }
            self.state = if clock { CLOCK } else { 0 };
            for (row, &output) in self.outputs[..bits].iter().enumerate() {
                let index = bits - 1 - row;
                let high = if self.variant {
                    usize::from(self.count) == index
                } else {
                    self.count >> index & 1 != 0
                };
                if let Some(branch) = &mut branches[output] {
                    branch.drive_gate(high, dt);
                }
            }
            return;
        }
        let [q, complement] = match self.kind {
            Part::DFlipFlop => {
                // Pins: D, Q, complement, clock, reset, set.
                let (set, reset) = (asserted(5), asserted(4));
                let clock = level(3);
                let mut q = self.state & STORED != 0;
                let outputs = if set || reset {
                    q = set;
                    [set, reset]
                } else {
                    if clock && self.state & CLOCK == 0 {
                        q = if self.variant { q != level(0) } else { level(0) };
                    }
                    [q, !q]
                };
                self.state = u8::from(q) | if clock { CLOCK } else { 0 };
                outputs
            }
            Part::JkFlipFlop => {
                // Pins: J, clock, K, Q, complement, reset.
                let clock = level(1);
                let was = self.state & CLOCK != 0;
                let edge = if self.falling_edge { !clock && was } else { clock && !was };
                let mut q = self.state & STORED != 0;
                if edge {
                    q = match (level(0), level(2)) {
                        (true, true) => !q,
                        (true, false) => true,
                        (false, true) => false,
                        (false, false) => q,
                    };
                }
                if asserted(5) {
                    q = false;
                }
                self.state = u8::from(q) | if clock { CLOCK } else { 0 };
                [q, !q]
            }
            _ => {
                let level = evaluate(self.kind, levels as u8, self.pin_count);
                if let Some(branch) = &mut branches[self.outputs[0]] {
                    branch.drive_gate(level, dt);
                }
                return;
            }
        };
        for (&output, level) in self.outputs.iter().zip([q, complement]) {
            if let Some(branch) = &mut branches[output] {
                branch.drive_gate(level, dt);
            }
        }
    }
}

