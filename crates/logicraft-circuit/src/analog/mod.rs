use crate::circuit::{Kind, Point};

pub mod geometry;
pub mod logic;
pub mod op_amp;
pub mod parts;
pub mod semiconductor;
mod trace;
pub mod wiring;

pub use trace::{TraceChannel, TraceTarget, VoltageKey, VoltageNodes};

pub use parts::{Choice, MAX_GATE_INPUTS, MAX_SWITCH_THROWS, PORTS, Part};

const MAX_PIN_OFFSET: u32 = 10_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Parameters {
    value: u64,
    frequency: u64,
    series_resistance: u64,
    extra: [u64; parts::EXTRA_FIELDS],
    geometry: Option<[Point; PORTS]>,
    throws: u8,
    op_amp: Option<op_amp::OpAmpSettings>,
}

impl Parameters {
    pub fn new(kind: Kind) -> Self {
        let value = match kind {
            Kind::Analog(part) => part.parameter().map_or(0.0, |(_, value, _)| value),
            _ => 0.0,
        };
        let mut extra = [0; parts::EXTRA_FIELDS];
        if let Kind::Analog(part) = kind {
            for (slot, field) in extra.iter_mut().zip(part.extras()) {
                *slot = field.default.to_bits();
            }
        }
        Self {
            extra,
            geometry: None,
            // Parts with structural options pack their defaults here.
            throws: match kind {
                Kind::Analog(part) if !part.structure().is_empty() => part
                    .structure()
                    .iter()
                    .fold(0, |packed, field| packed | field.default() << field.shift),
                _ => 2,
            },
            op_amp: None,
            value: value.to_bits(),
            frequency: match kind {
                Kind::Analog(Part::Clock) => 100.0_f64,
                Kind::Analog(Part::Am) => 1000.0,
                Kind::Analog(Part::Fm) => 800.0,
                _ => 40.0,
            }
            .to_bits(),
            series_resistance: match kind {
                Kind::Analog(Part::Inductor) => 1.0_f64,
                Kind::Analog(Part::Led) => 0.042_f64,
                _ => 0.0_f64,
            }
            .to_bits(),
        }
    }

    pub fn value(self) -> f64 {
        f64::from_bits(self.value)
    }

    pub fn op_amp(self) -> op_amp::OpAmpSettings {
        self.op_amp.unwrap_or_default()
    }

    pub fn set_op_amp(&mut self, settings: op_amp::OpAmpSettings) {
        self.op_amp = (settings != op_amp::OpAmpSettings::default()).then_some(settings);
    }

    pub fn set_value(&mut self, part: Part, value: f64) {
        if let Some((_, _, range)) = part.parameter()
            && range.contains(&value)
        {
            self.value = value.to_bits();
        }
    }

    /// Sets a value for an internal solver primitive outside the editor's range.
    pub fn set_internal_value(&mut self, value: f64) {
        self.value = value.to_bits();
    }

    /// Sets a parameter for an internal solver primitive outside the editor's range.
    pub fn set_internal_extra(&mut self, index: usize, value: f64) {
        self.extra[index] = value.to_bits();
    }

    pub fn extra(self, index: usize) -> f64 {
        f64::from_bits(self.extra[index])
    }

    pub fn crt_size(self) -> [usize; 2] {
        [
            self.extra(0).round() as usize,
            self.extra(1).round() as usize,
        ]
    }

    pub fn set_extra(&mut self, part: Part, index: usize, value: f64) {
        if let Some(field) = part.extras().get(index)
            && (field.min..=field.max).contains(&value)
        {
            self.extra[index] = value.to_bits();
        }
    }

    pub fn geometry(self) -> Option<[Point; PORTS]> {
        self.geometry
    }

    pub fn clear_geometry(&mut self) {
        self.geometry = None;
    }

    pub fn set_geometry(&mut self, part: Part, pins: &[Point]) {
        if pins.len() == self.pins(part).len()
            && pins
                .iter()
                .all(|p| p.0.abs_diff(0) <= MAX_PIN_OFFSET && p.1.abs_diff(0) <= MAX_PIN_OFFSET)
        {
            let mut geometry = [Point(0, 0); PORTS];
            geometry[..pins.len()].copy_from_slice(pins);
            self.geometry = Some(geometry);
        }
    }

    /// Number of inputs of a multi-input gate.
    pub fn gate_inputs(self) -> u8 {
        self.throws.clamp(2, parts::MAX_GATE_INPUTS)
    }

    /// Changes a gate's input count and returns it to the standard layout.
    pub fn set_gate_inputs(&mut self, count: u8) {
        let count = count.clamp(2, parts::MAX_GATE_INPUTS);
        if count != self.throws {
            self.throws = count;
            self.geometry = None;
        }
    }

    /// Value of the part's structural option at `index`.
    pub fn structure(self, part: Part, index: usize) -> u8 {
        let field = part.structure()[index];
        field.clamp(self.throws >> field.shift & ((1 << field.width) - 1))
    }

    /// Changes a structural option. A change of pins returns the part to
    /// the standard layout.
    pub fn set_structure(&mut self, part: Part, index: usize, value: u8) {
        let field = part.structure()[index];
        let value = field.clamp(value);
        if value == self.structure(part, index) {
            return;
        }
        let mask = ((1u8 << field.width) - 1) << field.shift;
        self.throws = self.throws & !mask | value << field.shift;
        if field.pins {
            self.geometry = None;
        }
    }

    /// Number of output bits of a counter.
    pub fn counter_bits(self) -> u8 {
        self.structure(Part::Counter, 0)
    }

    /// Whether a counter shows its up/down pin.
    pub fn counter_direction(self) -> bool {
        self.structure(Part::Counter, 1) != 0
    }

    /// Whether a counter shows its inhibit pin.
    pub fn counter_inhibit(self) -> bool {
        self.structure(Part::Counter, 2) != 0
    }

    /// Whether a counter raises one output per count.
    pub fn counter_decoded(self) -> bool {
        self.structure(Part::Counter, 3) != 0
    }

    /// Changes a counter's pins and returns it to the standard layout.
    pub fn set_counter(&mut self, bits: u8, direction: bool) {
        self.set_structure(Part::Counter, 0, bits);
        self.set_structure(Part::Counter, 1, u8::from(direction));
    }

    /// Number of contact sets of a relay.
    pub fn relay_poles(self) -> u8 {
        self.structure(Part::Relay, 0)
    }

    /// Index into [`parts::RELAY_MODES`].
    pub fn relay_mode(self) -> u8 {
        self.structure(Part::Relay, 1)
    }

    /// Changes a relay's poles and operation.
    pub fn set_relay(&mut self, poles: u8, mode: u8) {
        self.set_structure(Part::Relay, 0, poles);
        self.set_structure(Part::Relay, 1, mode);
    }

    /// Number of asynchronous control pins a flip-flop shows.
    pub fn control_pins(self, part: Part) -> u8 {
        (self.throws - 2).min(part.max_control_pins())
    }

    /// Shows or hides a flip-flop's control pins and returns it to the
    /// standard layout.
    pub fn set_control_pins(&mut self, part: Part, count: u8) {
        let throws = 2 + count.min(part.max_control_pins());
        if part.is_flip_flop() && throws != self.throws {
            self.throws = throws;
            self.geometry = None;
        }
    }

    /// Values of the part's structural options, in order.
    pub fn structure_values(self, part: Part) -> Vec<u8> {
        (0..part.structure().len())
            .map(|index| self.structure(part, index))
            .collect()
    }

    /// The pins the part drives as logic outputs.
    pub fn logic_outputs(self, part: Part) -> Option<std::ops::Range<usize>> {
        part.logic_outputs(&self.structure_values(part))
    }

    pub fn pins(self, part: Part) -> &'static [(Point, &'static str)] {
        if !part.structure().is_empty() {
            part.structured_pins(&self.structure_values(part))
        } else if part == Part::Spdt {
            &parts::SPDT_PINS[..=usize::from(self.throws)]
        } else if part == Part::DFlipFlop {
            &parts::D_FLIP_FLOP_PINS[..4 + usize::from(self.control_pins(part))]
        } else if part == Part::JkFlipFlop {
            &parts::JK_FLIP_FLOP_PINS[..5 + usize::from(self.control_pins(part))]
        } else if part.is_gate() && part != Part::NotGate {
            parts::gate_pins(self.gate_inputs())
        } else {
            part.pins()
        }
    }

    pub fn throw_count(self) -> u8 {
        self.throws
    }

    pub fn set_throw_count(&mut self, count: u8) {
        let count = count.clamp(2, MAX_SWITCH_THROWS);
        if let Some(pins) = &mut self.geometry {
            let previous = usize::from(self.throws);
            // Imported geometries can have different directions and pitches.
            // Extend the existing row so wires on retained pins stay attached.
            let stride = pins[2] - pins[1];
            let mut stride = Point(stride.0 / 2, stride.1 / 2);
            if stride == Point(0, 0) {
                stride = Point(0, crate::circuit::GRID);
            }
            for pin in previous + 1..=usize::from(count) {
                let mut next = pins[pin - 1] + stride;
                while pins[..pin].contains(&next) {
                    next = next + stride;
                }
                pins[pin] = next;
            }
        }
        self.throws = count;
    }

    pub fn toggle_positions(self, part: Part) -> u64 {
        if part == Part::Spdt {
            self.throws.into()
        } else if part == Part::LogicInput && self.extra(1) != 0.0 {
            3
        } else {
            part.toggle_positions()
        }
    }

    pub fn max_switch_position(self, part: Part) -> u64 {
        match part {
            Part::Spdt if self.throws == 2 => 2, // Legacy disconnected position.
            Part::PushSwitch => 1,
            _ => self.toggle_positions(part).saturating_sub(1),
        }
    }

    pub fn series_resistance(self) -> f64 {
        f64::from_bits(self.series_resistance)
    }

    pub fn set_series_resistance(&mut self, value: f64) {
        if (0.0..=1e9).contains(&value) {
            self.series_resistance = value.to_bits();
        }
    }

    pub fn frequency(self) -> f64 {
        f64::from_bits(self.frequency)
    }

    pub fn set_frequency(&mut self, value: f64) {
        if (0.01..=1e6).contains(&value) {
            self.frequency = value.to_bits();
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Integration {
    Trapezoidal,
    BackwardEuler,
    ExactRcRl,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Settings {
    pub step_ns: u32,
    pub integration: Integration,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            step_ns: 5000,
            integration: Integration::Trapezoidal,
        }
    }
}

impl Settings {
    pub const STEP_RANGE: std::ops::RangeInclusive<u32> = 1..=10_000_000;

    pub fn step(self) -> f64 {
        self.step_ns as f64 * 1e-9
    }

    pub fn trapezoidal(self) -> bool {
        self.integration != Integration::BackwardEuler
    }
}
