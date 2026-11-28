//! Rust implementation of CircuitJS1's modified nodal analysis and transient
//! companion models. See docs/analog.md for upstream references.

use crate::circuit::connections::{NetGroups, NetPoints};
use crate::circuit::{Circuit, Kind, Node, Point, Wire};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

const MAX_UNKNOWNS: usize = 512;
// Below this size, the portable factorization avoids LAPACK setup overhead.
const DENSE_KERNEL_MIN_SIZE: usize = 24;
pub(crate) const TRACE_SAMPLES: usize = 2048;
pub const TRACE_CHANNELS: usize = 4;
const FLOATING_CONDUCTANCE: f64 = 1.0 / 1e8;
const THERMAL_VOLTAGE: f64 = 0.025865;
const SINGULAR_CIRCUIT: &str = "Singular circuit matrix. Check voltage source loops and shorts.";
const CAPACITOR_REVERSE_VOLTAGE: &str = "Polarized capacitor exceeded its maximum reverse voltage.";

#[cfg(target_os = "macos")]
#[path = "analog_accelerate.rs"]
mod accelerate;
#[path = "analog_compounds.rs"]
mod compounds;
#[path = "analog_diode_reduction.rs"]
mod diode_reduction;
#[path = "analog_exact.rs"]
mod exact;
#[path = "analog_examples.rs"]
pub mod examples;
#[path = "analog_geometry.rs"]
pub(crate) mod geometry;
#[cfg(test)]
#[path = "analog_model_tests.rs"]
mod model_tests;
#[path = "analog_models.rs"]
mod models;
#[path = "analog_newton_reduction.rs"]
mod newton_reduction;
#[path = "analog_op_amp.rs"]
pub mod op_amp;
#[path = "analog_parts.rs"]
mod parts;
#[path = "analog_semiconductor.rs"]
pub mod semiconductor;
#[path = "analog_semiconductor_solver.rs"]
mod semiconductor_solver;
#[path = "analog_sparse_lu.rs"]
mod sparse_lu;
#[path = "analog_transistors.rs"]
mod transistors;
#[path = "analog_waveform.rs"]
mod waveform;
#[path = "analog_wire_flow.rs"]
pub mod wire_flow;
pub use parts::{MAX_SWITCH_THROWS, PORTS, Part};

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
            throws: 2,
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

    pub fn extra(self, index: usize) -> f64 {
        f64::from_bits(self.extra[index])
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
                .all(|p| p.0.abs_diff(0) <= 10000 && p.1.abs_diff(0) <= 10000)
        {
            let mut geometry = [Point(0, 0); PORTS];
            geometry[..pins.len()].copy_from_slice(pins);
            self.geometry = Some(geometry);
        }
    }

    pub fn pins(self, part: Part) -> &'static [(Point, &'static str)] {
        if part == Part::Spdt {
            &parts::SPDT_PINS[..=usize::from(self.throws)]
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
            let stride = pins[2].sub(pins[1]);
            let mut stride = Point(stride.0 / 2, stride.1 / 2);
            if stride == Point(0, 0) {
                stride = Point(0, crate::circuit::GRID);
            }
            for pin in previous + 1..=usize::from(count) {
                let mut next = pins[pin - 1].add(stride);
                while pins[..pin].contains(&next) {
                    next = next.add(stride);
                }
                pins[pin] = next;
            }
        }
        self.throws = count;
    }

    pub fn toggle_positions(self, part: Part) -> u64 {
        if part == Part::Spdt {
            self.throws.into()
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

impl Integration {
    pub const ALL: [Self; 3] = [Self::Trapezoidal, Self::BackwardEuler, Self::ExactRcRl];

    pub fn key(self) -> &'static str {
        match self {
            Self::Trapezoidal => "trapezoidal",
            Self::BackwardEuler => "backwardEuler",
            Self::ExactRcRl => "exactRcRl",
        }
    }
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

    fn trapezoidal(self) -> bool {
        self.integration != Integration::BackwardEuler
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraceTarget {
    Voltage(Point),
    VoltageBetween(Point, Point),
    Current(usize),
}

impl TraceTarget {
    pub fn unit(self) -> &'static str {
        match self {
            Self::Voltage(_) | Self::VoltageBetween(_, _) => "V",
            Self::Current(_) => "A",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TraceChannel {
    pub target: TraceTarget,
    pub label: String,
}

pub type TraceChannels = [Option<TraceChannel>; TRACE_CHANNELS];

#[derive(Clone, Debug, PartialEq)]
pub struct TraceRow {
    pub time: f64,
    pub values: [Option<f64>; TRACE_CHANNELS],
}

#[derive(Clone, Default)]
pub struct Sample {
    pub time: f64,
    pub active: bool,
    pub switches: Vec<Option<u64>>,
    pub(crate) voltage_nodes: Arc<HashMap<Point, Option<usize>>>,
    pub(crate) node_values: Vec<f64>,
    pub currents: Vec<Option<f64>>,
    pub error: Option<&'static str>,
    pub floating: usize,
    pub wire_flow: Vec<wire_flow::Segment>,
    pub pin_currents: Vec<[f64; PORTS]>,
    pub trace_channels: TraceChannels,
    pub trace: VecDeque<TraceRow>,
}

impl Sample {
    pub fn part_reading(&self, index: usize, node: &Node) -> Option<(&'static str, f64)> {
        let Kind::Analog(part) = node.kind else {
            return None;
        };
        let voltage = |pin| self.voltage(node.positioned_pins().nth(pin)?.1);
        let difference = || Some(voltage(0)? - voltage(1)?);
        let current = || self.currents.get(index).copied().flatten();
        Some(match part {
            Part::Probe | Part::AnalogOutput => ("V", voltage(0)?),
            Part::DifferentialProbe | Part::Battery => ("V", difference()?),
            Part::Ammeter | Part::Led => ("A", current()?),
            Part::Lamp => ("W", difference()? * current()?),
            Part::Ohmmeter => ("Ω", -difference()? / current()?),
            _ => return None,
        })
    }

    pub fn measurement(&self, target: TraceTarget) -> Option<f64> {
        match target {
            TraceTarget::Voltage(point) => self.voltage(point),
            TraceTarget::VoltageBetween(a, b) => Some(self.voltage(a)? - self.voltage(b)?),
            TraceTarget::Current(index) => self.currents.get(index).copied().flatten(),
        }
    }

    pub fn wire_current(&self, wire: Wire, coordinate: f32) -> Option<f64> {
        let Point(dx, dy) = wire.1.sub(wire.0);
        let axis = |Point(x, y)| if dx.abs() >= dy.abs() { x } else { y };
        self.wire_flow
            .iter()
            .filter_map(|segment| {
                if !wire.contains(segment.start) || !wire.contains(segment.end) {
                    return None;
                }
                let a = axis(segment.start);
                let b = axis(segment.end);
                let (low, high) = (a.min(b), a.max(b));
                ((low as f32..=high as f32).contains(&coordinate)).then_some((low, segment.current))
            })
            .max_by_key(|&(low, _)| low)
            .map(|(_, current)| current)
    }

    pub fn voltage(&self, point: Point) -> Option<f64> {
        if self.error.is_some() {
            return None;
        }
        node_voltage(&self.voltage_nodes, &self.node_values, point)
    }
}

fn node_voltage(
    nodes: &HashMap<Point, Option<usize>>,
    values: &[f64],
    point: Point,
) -> Option<f64> {
    nodes
        .get(&point)
        .map(|index| index.map_or(0.0, |i| values[i]))
}

#[derive(Clone, Copy)]
struct Branch {
    kind: Part,
    terminals: [Option<usize>; 2],
    controls: [Option<usize>; 2],
    secondary: Option<([Option<usize>; 2], f64)>,
    internal: Option<([Option<usize>; 2], f64)>,
    source: Option<usize>,
    sense_source: Option<usize>,
    optical_transfer: bool,
    op_amp: Option<op_amp::OpAmpSettings>,
    op_amp_rails: [Option<usize>; 2],
    op_amp_drive: Option<usize>,
    step_model: bool,
    conductance: f64,
    series_resistance: f64,
    history_scale: f64,
    position: Option<u64>,
    closed: bool,
    value: f64,
    frequency: f64,
    extra: [f64; parts::EXTRA_FIELDS],
    sweep_phase: f64,
    sweep_frequency: f64,
    sweep_direction: f64,
    last_voltage: f64,
    last_current: f64,
    state: [f64; 4],
}

impl Branch {
    fn reverse_voltage_fault(&self) -> bool {
        self.kind == Part::PolarCapacitor && self.last_voltage < -self.extra[1]
    }

    fn voltage(&self, x: &[f64]) -> f64 {
        let [a, b] = self.terminals.map(|pin| pin.map_or(0.0, |i| x[i]));
        a - b
    }

    fn history(&self, trapezoidal: bool) -> f64 {
        match self.kind {
            Part::Capacitor | Part::PolarCapacitor => {
                -self.conductance * self.last_voltage
                    - if trapezoidal {
                        self.history_scale * self.last_current
                    } else {
                        0.0
                    }
            }
            Part::Inductor => {
                self.history_scale * self.last_current
                    + if trapezoidal {
                        self.conductance * self.last_voltage
                    } else {
                        0.0
                    }
            }
            Part::Current | Part::Ohmmeter => self.value * 1e-3,
            _ => 0.0,
        }
    }

    fn companion_current(&self, voltage: f64, trapezoidal: bool) -> f64 {
        if self.kind.capacitive() {
            let memory = if trapezoidal {
                -self.history_scale * self.last_current
            } else {
                0.0
            };
            self.conductance
                .mul_add(voltage - self.last_voltage, memory)
        } else {
            self.conductance.mul_add(voltage, self.history(trapezoidal))
        }
    }
    fn nonlinear(&self) -> bool {
        self.kind.junction()
            || self.kind.transistor()
            || self.kind.semiconductor_family().is_some()
            || matches!(self.kind, Part::OpAmp | Part::AnalogSwitch)
            || self
                .op_amp
                .is_some_and(|model| model.has_limits() || model.enabled(op_amp::Effect::SlewRate))
            || self.changing_model()
    }

    fn op_amp_rail_voltages(&self, solution: &[f64]) -> [f64; 2] {
        self.op_amp_rails
            .map(|pin| pin.map_or(0.0, |index| solution[index]))
    }

    fn op_amp_constraint(
        &self,
        model: &op_amp::OpAmpSettings,
        solution: &[f64],
    ) -> op_amp::Constraint {
        model.constraint(
            difference(self.controls, solution),
            self.voltage(solution),
            -solution[self.source.unwrap()],
            self.op_amp_rail_voltages(solution),
            self.op_amp_drive.map(|index| solution[index]),
        )
    }

    fn stamp_op_amp(&self, matrix: &mut impl Stamp, constraint: op_amp::Constraint) -> f64 {
        use op_amp::Constraint;
        match constraint {
            Constraint::Gain(gain) => {
                if gain.is_none() {
                    matrix.add(self.source, self.terminals[0], -1.0);
                }
                let [plus, minus] = self.controls;
                let gain = gain.unwrap_or(1.0);
                matrix.add(self.source, plus, -gain);
                matrix.add(self.source, minus, gain);
                0.0
            }
            Constraint::TrackDrive => {
                matrix.add(self.source, self.op_amp_drive, -1.0);
                0.0
            }
            Constraint::Swing { high, headroom } => {
                let rail = self.op_amp_rails[usize::from(!high)];
                matrix.add(self.source, rail, -1.0);
                if high { -headroom } else { headroom }
            }
            Constraint::Current(current) => {
                matrix.add(self.source, self.terminals[0], -1.0);
                matrix.add(self.source, self.source, -1.0);
                current
            }
        }
    }

    fn op_amp_drive_constraint(
        &self,
        model: &op_amp::OpAmpSettings,
        solution: &[f64],
        step: f64,
        seed: bool,
    ) -> op_amp::DriveConstraint {
        model.drive_constraint(
            difference(self.controls, solution),
            solution[self.op_amp_drive.unwrap()],
            self.state[0],
            step,
            seed,
        )
    }

    fn stamp_op_amp_drive(&self, matrix: &mut impl Stamp, constraint: op_amp::DriveConstraint) {
        let row = self.op_amp_drive;
        let [plus, minus] = self.controls;
        matrix.add(row, row, constraint.drive);
        matrix.add(row, plus, constraint.differential);
        matrix.add(row, minus, -constraint.differential);
    }

    fn source_voltage(&self, time: f64) -> f64 {
        use std::f64::consts::TAU;
        if !self.kind.is_voltage_source() {
            return 0.0;
        }
        if self.step_model
            && let Some(voltage) = self.extended_source(time)
        {
            return voltage;
        }
        if self.kind == Part::Sweep {
            return self.value * self.sweep_phase.sin();
        }
        if !self.kind.periodic() {
            return self.value;
        }
        let phase = (self.frequency * time + self.extra[1] / 360.0).rem_euclid(1.0);
        let waveform = if matches!(self.kind, Part::AcVoltage | Part::AcRail) {
            (TAU * phase).sin()
        } else {
            self.piecewise_waveform()
                .expect("periodic source without a waveform")
                .value(phase)
        };
        waveform * self.value + self.extra[0]
    }

    fn piecewise_waveform(&self) -> Option<waveform::Piecewise> {
        waveform::Piecewise::new(
            self.kind,
            self.extra[2] / 100.0,
            self.extra[3] * 1e-6 * self.frequency,
        )
    }

    fn advance_sweep(&mut self, dt: f64) {
        let [start, end, duration, logarithmic, bidirectional] = self.extra;
        self.sweep_phase = (self.sweep_phase + std::f64::consts::TAU * self.sweep_frequency * dt)
            .rem_euclid(std::f64::consts::TAU);
        if start >= end {
            return;
        }
        let fraction = self.sweep_direction * dt / duration;
        self.sweep_frequency = if logarithmic == 0.0 {
            self.sweep_frequency + (end - start) * fraction
        } else {
            self.sweep_frequency * (end / start).powf(fraction)
        };
        if self.sweep_direction > 0.0 && self.sweep_frequency >= end {
            if bidirectional != 0.0 {
                self.sweep_direction = -1.0;
            } else {
                self.sweep_frequency = start;
            }
        } else if self.sweep_direction < 0.0 && self.sweep_frequency <= start {
            self.sweep_direction = 1.0;
        }
    }

    fn diode(&self, voltage: f64) -> (f64, f64) {
        if self.kind == Part::TunnelDiode {
            return models::tunnel_diode(voltage);
        }
        let leakage = self.extra[0];
        let scale = self.extra[1] * THERMAL_VOLTAGE;
        let (mut current, mut slope) = exponential(voltage, leakage, scale);
        if self.kind == Part::Zener && voltage < 0.0 {
            let (reverse, _) = self.zener_reverse_law(voltage);
            current -= reverse;
            slope += reverse / THERMAL_VOLTAGE;
        }
        (current, slope)
    }

    fn zener_reverse_law(&self, voltage: f64) -> (f64, bool) {
        let exponent = (-voltage - self.zener_offset()) / THERMAL_VOLTAGE;
        (self.extra[0] * exponent.min(80.0).exp(), exponent >= 80.0)
    }

    fn zener_offset(&self) -> f64 {
        self.value - THERMAL_VOLTAGE * (0.005 / self.extra[0] - 1.0).ln()
    }

    fn limit_diode(&self, target: f64, previous: f64) -> f64 {
        if self.kind == Part::TunnelDiode {
            return target.clamp(previous - 1.0, previous + 1.0);
        }
        if self.kind == Part::Zener && target < 0.0 {
            let offset = self.zener_offset();
            -(limit_forward(
                -target - offset,
                -previous - offset,
                self.extra[0],
                THERMAL_VOLTAGE,
            ) + offset)
        } else {
            limit_forward(
                target,
                previous,
                self.extra[0],
                self.extra[1] * THERMAL_VOLTAGE,
            )
        }
    }

    fn opamp_tangent(&self, input: f64) -> (f64, f64) {
        let lower = self.extra[0].min(self.extra[1]);
        let upper = self.extra[0].max(self.extra[1]);
        let midpoint = (lower + upper) * 0.5;
        let projected = midpoint + self.value * input;
        if projected < lower || projected > upper {
            let limit = projected.clamp(lower, upper);
            let slope = 1e-4;
            (slope, limit - slope * (limit - midpoint) / self.value)
        } else {
            (self.value, midpoint)
        }
    }

    fn switch_conductance(&self, solution: &[f64]) -> f64 {
        self.switch_conductance_for(self.switch_selected(difference(self.controls, solution)))
    }

    fn switch_selected(&self, voltage: f64) -> bool {
        (voltage >= self.extra[1]) ^ (self.extra[2] != 0.0)
    }

    fn switch_conductance_for(&self, closed: bool) -> f64 {
        if closed {
            self.value.recip()
        } else if self.extra[3] != 0.0 {
            0.0
        } else {
            self.extra[0].recip()
        }
    }
}

fn exponential(voltage: f64, saturation: f64, scale: f64) -> (f64, f64) {
    let exponent = (voltage / scale).min(80.0);
    (
        saturation * exponent.exp_m1(),
        saturation * exponent.exp() / scale,
    )
}

fn limit_forward(target: f64, old: f64, saturation: f64, scale: f64) -> f64 {
    let critical = scale * (scale / (std::f64::consts::SQRT_2 * saturation)).ln();
    if target > critical && target - old > 2.0 * scale {
        let old = old.max(0.0);
        old + scale * ((target - old) / scale).ln_1p()
    } else {
        target
    }
}

fn difference(terminals: [Option<usize>; 2], vector: &[f64]) -> f64 {
    let [a, b] = terminals.map(|terminal| terminal.map_or(0.0, |index| vector[index]));
    a - b
}

fn current_agrees(actual: f64, predicted: f64) -> bool {
    actual.is_finite()
        && predicted.is_finite()
        && (actual - predicted).abs() <= 1e-11 + 1e-8 * actual.abs().max(predicted.abs())
}

#[derive(Clone)]
struct Matrix {
    size: usize,
    cells: Vec<f64>,
}

trait Stamp {
    fn add(&mut self, row: Option<usize>, column: Option<usize>, value: f64);

    fn conductance(&mut self, [a, b]: [Option<usize>; 2], g: f64) {
        if a == b {
            return;
        }
        self.add(a, a, g);
        self.add(b, b, g);
        self.add(a, b, -g);
        self.add(b, a, -g);
    }

    fn voltage_source(&mut self, [a, b]: [Option<usize>; 2], source: usize) {
        if a == b {
            return;
        }
        self.add(a, Some(source), 1.0);
        self.add(b, Some(source), -1.0);
        self.add(Some(source), a, 1.0);
        self.add(Some(source), b, -1.0);
    }

    fn vccs(&mut self, [a, b]: [Option<usize>; 2], [p, n]: [Option<usize>; 2], g: f64) {
        if a == b || p == n {
            return;
        }
        self.add(a, p, g);
        self.add(a, n, -g);
        self.add(b, p, -g);
        self.add(b, n, g);
    }

    fn cccs(&mut self, [a, b]: [Option<usize>; 2], sense: Option<usize>, gain: f64) {
        if a != b {
            self.add(a, sense, gain);
            self.add(b, sense, -gain);
        }
    }
}

impl Stamp for Matrix {
    fn add(&mut self, row: Option<usize>, column: Option<usize>, value: f64) {
        if let (Some(row), Some(column)) = (row, column) {
            self.cells[row * self.size + column] += value;
        }
    }
}

impl Matrix {
    fn zero(size: usize) -> Self {
        Self {
            size,
            cells: vec![0.0; size * size],
        }
    }

    fn factor(&self) -> Option<Lu> {
        if self.size < DENSE_KERNEL_MIN_SIZE {
            let kernel = self.factor_portable(self.row_maxima()?)?;
            return Some(Lu {
                kernel,
                residual: None,
            });
        }

        let (scales, residual) = ResidualRows::new(self)?;
        #[cfg(target_os = "macos")]
        if let Some(factor) = accelerate::Factor::new(&residual, &scales) {
            return Some(Lu {
                kernel: LuKernel::Accelerate(factor),
                residual: Some(residual),
            });
        }
        let kernel = self.factor_portable(scales)?;
        Some(Lu {
            kernel,
            residual: Some(residual),
        })
    }

    fn factor_cached(&self) -> Option<Lu> {
        let mut factor = self.factor()?;
        if self.size >= DENSE_KERNEL_MIN_SIZE {
            let sparse = match &factor.kernel {
                LuKernel::Portable { matrix, swaps } => {
                    sparse_lu::Factor::new(swaps, &[], |row, column| {
                        matrix.cells[row * matrix.size + column]
                    })
                }
                #[cfg(target_os = "macos")]
                LuKernel::Accelerate(kernel) => kernel.sparse(),
                LuKernel::Sparse(_) => unreachable!(),
            };
            if let Some(sparse) = sparse {
                factor.kernel = LuKernel::Sparse(sparse);
            }
        }
        Some(factor)
    }

    fn row_maxima(&self) -> Option<Vec<f64>> {
        if self.cells.iter().any(|v| !v.is_finite()) {
            return None;
        }
        self.cells
            .chunks(self.size.max(1))
            .map(|row| {
                let max = row.iter().fold(0.0_f64, |max, v| max.max(v.abs()));
                (max > 0.0).then_some(max)
            })
            .collect()
    }

    fn check_residual(&self, rhs: &[f64], x: &[f64], out: &mut [f64]) -> bool {
        let mut accurate = true;
        for ((row, &rhs), correction) in self.cells.chunks(self.size.max(1)).zip(rhs).zip(out) {
            let entries = row.iter().copied().enumerate().filter(|&(_, a)| a != 0.0);
            accurate &= check_row(rhs, x, entries, correction);
        }
        accurate
    }

    fn factor_portable(&self, mut scales: Vec<f64>) -> Option<LuKernel> {
        let n = self.size;
        let mut matrix = self.clone();
        let mut swaps = Vec::with_capacity(n);
        for k in 0..n {
            let pivot = (k..n).max_by(|&a, &b| {
                let score = |row: usize| matrix.cells[row * n + k].abs() / scales[row];
                score(a).total_cmp(&score(b))
            })?;
            let diagonal = matrix.cells[pivot * n + k];
            if !diagonal.is_finite() || diagonal.abs() / scales[pivot] <= f64::EPSILON {
                return None;
            }
            swaps.push(pivot);
            if pivot != k {
                scales.swap(k, pivot);
                for j in 0..n {
                    matrix.cells.swap(k * n + j, pivot * n + j);
                }
            }
            for i in k + 1..n {
                let index = i * n + k;
                if matrix.cells[index] == 0.0 {
                    continue;
                }
                matrix.cells[index] /= diagonal;
                let scale = matrix.cells[index];
                for j in k + 1..n {
                    matrix.cells[i * n + j] =
                        (-scale).mul_add(matrix.cells[k * n + j], matrix.cells[i * n + j]);
                }
            }
        }
        Some(LuKernel::Portable { matrix, swaps })
    }
}

struct ResidualRows {
    offsets: Vec<usize>,
    entries: Vec<(usize, f64)>,
}

impl ResidualRows {
    fn new(matrix: &Matrix) -> Option<(Vec<f64>, Self)> {
        let mut scales = Vec::with_capacity(matrix.size);
        let mut offsets = Vec::with_capacity(matrix.size + 1);
        let mut entries = Vec::with_capacity(matrix.size * 4);
        for row in matrix.cells.chunks(matrix.size.max(1)) {
            offsets.push(entries.len());
            let mut max = 0.0_f64;
            for (column, &a) in row.iter().enumerate() {
                if a != 0.0 {
                    if !a.is_finite() {
                        return None;
                    }
                    max = max.max(a.abs());
                    entries.push((column, a));
                }
            }
            if max == 0.0 {
                return None;
            }
            scales.push(max);
        }
        offsets.push(entries.len());
        Some((scales, Self { offsets, entries }))
    }

    fn check(&self, rhs: &[f64], x: &[f64], out: &mut [f64]) -> bool {
        let mut accurate = true;
        for (i, correction) in out.iter_mut().enumerate() {
            let entries = self.entries[self.offsets[i]..self.offsets[i + 1]]
                .iter()
                .copied();
            accurate &= check_row(rhs[i], x, entries, correction);
        }
        accurate
    }
}

fn check_row(
    rhs: f64,
    x: &[f64],
    entries: impl Iterator<Item = (usize, f64)>,
    correction: &mut f64,
) -> bool {
    let mut sum = rhs;
    let mut rounding = 0.0;
    let mut magnitude = sum.abs();
    for (column, a) in entries {
        let value = x[column];
        let term = -a * value;
        let next = sum + term;
        rounding += if sum.abs() >= term.abs() {
            (sum - next) + term
        } else {
            (term - next) + sum
        };
        rounding += (-a).mul_add(value, -term);
        magnitude += term.abs();
        sum = next;
    }
    *correction = sum + rounding;
    correction.is_finite()
        && magnitude.is_finite()
        && correction.abs() <= 16.0 * f64::EPSILON * magnitude
}

struct Lu {
    kernel: LuKernel,
    residual: Option<ResidualRows>,
}

enum LuKernel {
    Portable {
        matrix: Matrix,
        swaps: Vec<usize>,
    },
    #[cfg(target_os = "macos")]
    Accelerate(accelerate::Factor),
    Sparse(sparse_lu::Factor),
}

impl Lu {
    fn check_residual(&self, matrix: &Matrix, rhs: &[f64], x: &[f64], out: &mut [f64]) -> bool {
        match &self.residual {
            Some(rows) => rows.check(rhs, x, out),
            None => matrix.check_residual(rhs, x, out),
        }
    }

    fn solve_checked(
        &mut self,
        matrix: &Matrix,
        rhs: &[f64],
        x: &mut [f64],
        correction: &mut [f64],
    ) -> bool {
        if self.refine(matrix, rhs, x, correction) {
            return true;
        }
        let use_portable = match self.kernel {
            LuKernel::Portable { .. } => false,
            #[cfg(target_os = "macos")]
            LuKernel::Accelerate(_) => true,
            LuKernel::Sparse(_) => true,
        };
        if use_portable
            && let Some(kernel) = matrix
                .row_maxima()
                .and_then(|scales| matrix.factor_portable(scales))
        {
            self.kernel = kernel;
            return self.refine(matrix, rhs, x, correction);
        }
        false
    }

    fn refine(&self, matrix: &Matrix, rhs: &[f64], x: &mut [f64], correction: &mut [f64]) -> bool {
        let check =
            |x: &[f64], correction: &mut [f64]| self.check_residual(matrix, rhs, x, correction);
        x.copy_from_slice(rhs);
        if !self.kernel.solve(x) {
            return false;
        }
        for _ in 0..2 {
            if x.iter().any(|value| !value.is_finite()) {
                return false;
            }
            if check(x, correction) {
                return true;
            }
            if !self.kernel.solve(correction) {
                return false;
            }
            for (value, delta) in x.iter_mut().zip(correction.iter()) {
                *value += delta;
            }
        }
        x.iter().all(|value| value.is_finite()) && check(x, correction)
    }
}

impl LuKernel {
    fn solve(&self, x: &mut [f64]) -> bool {
        let (matrix, swaps) = match self {
            Self::Portable { matrix, swaps } => (matrix, swaps),
            #[cfg(target_os = "macos")]
            Self::Accelerate(factor) => return factor.solve(x),
            Self::Sparse(factor) => return factor.solve(x),
        };
        let n = matrix.size;
        for (k, &pivot) in swaps.iter().enumerate() {
            x.swap(k, pivot);
        }
        for i in 0..n {
            for j in 0..i {
                x[i] = (-matrix.cells[i * n + j]).mul_add(x[j], x[i]);
            }
        }
        for i in (0..n).rev() {
            for j in i + 1..n {
                x[i] = (-matrix.cells[i * n + j]).mul_add(x[j], x[i]);
            }
            x[i] /= matrix.cells[i * n + i];
        }
        true
    }
}

fn stamp_current(rhs: &mut [f64], [a, b]: [Option<usize>; 2], current: f64) {
    if a == b {
        return;
    }
    if let Some(a) = a {
        rhs[a] -= current;
    }
    if let Some(b) = b {
        rhs[b] += current;
    }
}

pub struct Solver {
    flow_topology: wire_flow::Topology,
    flow_shunts: Vec<(usize, usize)>,
    settings: Settings,
    branches: Vec<Option<Branch>>,
    semiconductor_devices: Vec<semiconductor_solver::Device>,
    compounds: Vec<Option<compounds::Compound>>,
    lines: Vec<Option<models::Line>>,
    points: Arc<HashMap<Point, Option<usize>>>,
    base: Matrix,
    factor: Option<Lu>,
    exact: Option<Box<exact::Plan>>,
    exact_switched: Option<Box<exact::SwitchedPlan>>,
    exact_variable: Option<Box<exact::VariablePlan>>,
    exact_op_amp: Option<Box<op_amp::ExactDrive>>,
    reduce_diode: bool,
    diode_reduction: Option<Box<diode_reduction::Reduction>>,
    newton_reduction: Option<Box<newton_reduction::Reduction>>,
    newton_reduction_pending: bool,
    #[cfg(test)]
    reduced_newton_steps: u64,
    nonlinear: bool,
    time_dependent: bool,
    solution: Vec<f64>,
    rhs: Vec<f64>,
    candidate: Vec<f64>,
    correction: Vec<f64>,

    time: f64,
    error: Option<&'static str>,
    floating: usize,
    trace_channels: TraceChannels,
    trace: VecDeque<TraceRow>,
    trace_stride: u32,
    trace_count: u32,
}

impl Solver {
    pub fn new(circuit: &Circuit, settings: Settings) -> Self {
        Self::with_diode_reduction(circuit, settings, false)
    }

    #[cfg(any(test, feature = "internals"))]
    pub fn experimental_diode_reduction(circuit: &Circuit, settings: Settings) -> Self {
        Self::with_diode_reduction(circuit, settings, true)
    }

    fn with_diode_reduction(circuit: &Circuit, settings: Settings, reduce_diode: bool) -> Self {
        let mut solver = Self {
            flow_topology: wire_flow::Topology::default(),
            flow_shunts: Vec::new(),
            settings,
            branches: Vec::new(),
            semiconductor_devices: Vec::new(),
            compounds: Vec::new(),
            lines: Vec::new(),
            points: Arc::default(),
            base: Matrix::zero(0),
            factor: None,
            exact: None,
            exact_switched: None,
            exact_variable: None,
            exact_op_amp: None,
            reduce_diode,
            diode_reduction: None,
            newton_reduction: None,
            newton_reduction_pending: false,
            #[cfg(test)]
            reduced_newton_steps: 0,
            nonlinear: false,
            time_dependent: false,
            solution: Vec::new(),
            rhs: Vec::new(),
            candidate: Vec::new(),
            correction: Vec::new(),

            time: 0.0,
            error: None,
            floating: 0,
            trace_channels: TraceChannels::default(),
            trace: VecDeque::new(),
            trace_stride: (20e-6 / settings.step()).ceil().max(1.0) as u32,
            trace_count: 0,
        };
        solver.error = solver.compile(circuit).err();
        solver.time_dependent = solver
            .semiconductor_devices
            .iter()
            .any(|device| device.active())
            || solver.branches.iter().flatten().any(|branch| {
                branch.kind.periodic()
                    || branch.kind.capacitive()
                    || matches!(branch.kind, Part::Sweep | Part::Inductor)
                    || branch.time_dependent_model()
                    || branch.op_amp_drive.is_some()
            });
        solver
    }

    fn compile(&mut self, circuit: &Circuit) -> Result<(), &'static str> {
        let mut points = NetPoints::new(1); // ID zero represents ground.
        for wire in &circuit.wires {
            points.intern(wire.0);
            points.intern(wire.1);
        }
        let pins: Vec<[usize; PORTS]> = circuit
            .nodes
            .iter()
            .map(|node| {
                let mut ids = [0; PORTS];
                for (id, (_, point)) in ids.iter_mut().zip(node.positioned_pins()) {
                    *id = points.intern(point);
                }
                ids
            })
            .collect();
        let (points, mut closure) = points.finish();
        let mut ordered: Vec<_> = points.into_iter().collect();
        ordered.sort_unstable_by_key(|&(point, _)| point);
        let mut segments = HashSet::new();
        for wire in &circuit.wires {
            let (start, end) = (wire.0.min(wire.1), wire.0.max(wire.1));
            let low = ordered.partition_point(|&(point, _)| point < start);
            let high = ordered.partition_point(|&(point, _)| point <= end);
            let mut previous: Option<usize> = None;
            // Sorted points follow the segment in order, including vertical wires.
            for &(point, id) in &ordered[low..high] {
                if wire.contains(point) {
                    if let Some(a) = previous {
                        closure.join_lowest(a, id);
                        segments.insert((a.min(id), a.max(id)));
                    }
                    previous = Some(id);
                }
            }
        }
        if circuit.nodes.iter().any(|node| {
            node.kind == Kind::Analog(Part::ConfigurableOpAmp)
                && node.analog.op_amp().requires_supplies()
        }) {
            let mut contacts = vec![0_u32; closure.len()];
            for &id in pins.iter().flatten().filter(|&&id| id != 0) {
                contacts[closure.root(id)] += 1;
            }
            for (node, ids) in circuit.nodes.iter().zip(&pins) {
                if node.kind != Kind::Analog(Part::ConfigurableOpAmp)
                    || !node.analog.op_amp().requires_supplies()
                {
                    continue;
                }
                for (index, diagnostic) in [
                    (
                        3,
                        "Configurable op-amp requires a positive supply connection for the enabled effects.",
                    ),
                    (
                        4,
                        "Configurable op-amp requires a negative supply connection for the enabled effects.",
                    ),
                ] {
                    if contacts[closure.root(ids[index])] == 1 {
                        return Err(diagnostic);
                    }
                }
            }
        }
        let mut grounds = HashSet::new();
        let mut explicit_ground = false;
        let mut rail = false;
        let mut fallback = None;
        for (node, pins) in circuit.nodes.iter().zip(&pins) {
            let Kind::Analog(kind) = node.kind else {
                continue;
            };
            explicit_ground |= kind == Part::Ground;
            rail |= kind.is_voltage_source() && kind.terminals() == 1;
            if kind == Part::Ground {
                grounds.insert(pins[0]);
                closure.join_lowest(0, pins[0]);
            } else if kind.is_voltage_source() && kind.terminals() == 2 {
                fallback.get_or_insert(pins[1]);
            }
        }
        if !explicit_ground
            && !rail
            && let Some(fallback) = fallback
        {
            closure.join_lowest(0, fallback);
        }

        let mut indices = HashMap::new();
        let mut physical_points = vec![Point(0, 0); closure.len()];
        for &(point, id) in &ordered {
            physical_points[id] = point;
        }
        self.flow_topology =
            wire_flow::Topology::new(physical_points, pins.clone(), segments, grounds);
        let mut flow_vertices = Vec::new();
        let mut resolve = |id| {
            let root = closure.root(id);
            let next = indices.len();
            (root != 0).then(|| *indices.entry(root).or_insert(next))
        };
        let points = ordered
            .into_iter()
            .map(|(point, id)| {
                let net = resolve(id);
                if let Some(index) = net {
                    if index == flow_vertices.len() {
                        flow_vertices.push(id);
                    }
                }
                (point, net)
            })
            .collect();
        self.points = Arc::new(points);
        let pins = pins
            .into_iter()
            .map(|row| row.map(&mut resolve))
            .collect::<Vec<_>>();
        let node_count = indices.len();
        let mut next_index = node_count;
        let (components, compounds) = compounds::expand(circuit, pins, &mut next_index);
        self.compounds = compounds;
        let physical_count = next_index;
        let mut branches = Vec::with_capacity(components.len());
        for (index, component) in components.into_iter().enumerate() {
            let Some(compounds::Primitive {
                kind,
                analog,
                initial,
                pins,
                optical_transfer,
            }) = component
            else {
                branches.push(None);
                continue;
            };
            let extra = std::array::from_fn(|i| analog.extra(i));
            let value = analog.value();
            let dt = self.settings.step();
            let integration = if self.settings.trapezoidal() {
                2.0
            } else {
                1.0
            };
            let series_resistance = analog.series_resistance();
            let mut terminals = [pins[0], pins[1]];
            let mut controls = [None; 2];
            if let Some(family) = kind.semiconductor_family() {
                let model = circuit
                    .nodes
                    .get(index)
                    .and_then(Node::semiconductor_settings)
                    .unwrap_or_else(|| semiconductor::Settings::new(family));
                self.semiconductor_devices
                    .push(semiconductor_solver::Device::new(
                        index,
                        model,
                        [pins[0], pins[1], pins[2]],
                    ));
            }
            let op_amp = (kind == Part::ConfigurableOpAmp).then(|| analog.op_amp());
            let op_amp_drive = op_amp.filter(|model| model.is_dynamic()).map(|_| {
                let index = next_index;
                next_index += 1;
                index
            });
            let op_amp_rails = if op_amp.is_some() {
                [pins[3], pins[4]]
            } else {
                [None; 2]
            };
            let mut secondary = None;
            let mut internal = None;
            let position = kind.mechanical().then_some(initial);
            let closed = match kind {
                Part::Spdt => initial < u64::from(analog.throw_count()),
                Part::PushSwitch | Part::Switch => initial != 0,
                _ => false,
            };
            let companion = match kind {
                Part::Resistor => 1.0 / value,
                part if part.capacitive() => integration * value * 1e-6 / dt,
                Part::Inductor => dt / (integration * value),
                Part::Photoresistor => 1.0 / ((10001.0 - value) * 10.0).round().max(1.0),
                Part::Thermistor => {
                    let [r25, r50, ..]: [f64; parts::EXTRA_FIELDS] = extra;
                    let k25 = 298.15_f64.recip();
                    let beta = (r25.ln() - r50.ln()) / (k25 - 323.15_f64.recip());
                    (r25 * (beta * ((273.15 + value).recip() - k25)).exp())
                        .round()
                        .max(1.0)
                        .recip()
                }
                Part::DifferentialProbe if value > 0.0 => value.recip(),
                Part::Potentiometer => {
                    let position = extra[0] / 100.0;
                    terminals = [pins[0], pins[2]];
                    secondary = Some(([pins[1], pins[2]], (value * (1.0 - position)).recip()));
                    (value * position).recip()
                }
                Part::AnalogSwitch => {
                    controls = [pins[2], None];
                    0.0
                }
                Part::Vcvs | Part::Vccs | Part::Ccvs | Part::Cccs => {
                    terminals = [pins[2], pins[3]];
                    controls = [pins[0], pins[1]];
                    0.0
                }
                part if part.transistor()
                    || matches!(part, Part::ConfigurableBjt | Part::ConfigurableMosfet) =>
                {
                    terminals = [pins[1], pins[2]];
                    controls = [pins[0], None];
                    0.0
                }
                Part::OpAmp | Part::ConfigurableOpAmp | Part::Comparator => {
                    terminals = [pins[2], None];
                    controls = [pins[1], pins[0]];
                    0.0
                }
                Part::Schmitt
                | Part::InvertingSchmitt
                | Part::DelayBuffer
                | Part::TriStateBuffer => {
                    terminals = [pins[1], None];
                    controls = [pins[0], pins[2]];
                    0.0
                }
                Part::CciiPlus | Part::CciiMinus => {
                    terminals = [pins[0], None];
                    controls = [pins[1], pins[2]];
                    0.0
                }
                Part::AnalogSwitchSpdt => {
                    controls = [pins[2], pins[3]];
                    0.0
                }
                Part::Transformer | Part::Gyrator | Part::TransmissionLine => {
                    controls = [pins[2], pins[3]];
                    if kind == Part::TransmissionLine {
                        value.recip()
                    } else {
                        0.0
                    }
                }
                Part::TappedTransformer | Part::Relay => {
                    controls = [pins[2], pins[3]];
                    secondary = Some(([pins[3], pins[4]], 0.0));
                    if kind == Part::Relay {
                        (value / dt + extra[0]).recip()
                    } else {
                        0.0
                    }
                }
                Part::Crystal => {
                    models::crystal_conductance(value, extra, dt, self.settings.trapezoidal())
                }
                part if part.mechanical() => {
                    if kind == Part::Spdt && closed {
                        terminals[1] = pins[1 + initial as usize];
                    }
                    if closed && value > 0.0 {
                        value.recip()
                    } else {
                        0.0
                    }
                }
                part if part.junction() && part != Part::Varactor && series_resistance > 0.0 => {
                    let pin = Some(next_index);
                    next_index += 1;
                    internal = Some(([pin, terminals[1]], series_resistance.recip()));
                    terminals[1] = pin;
                    0.0
                }
                _ => 0.0,
            };
            let sense_source = (matches!(kind, Part::Ccvs | Part::Cccs)
                && controls[0] != controls[1])
                .then(|| {
                    let index = next_index;
                    next_index += 1;
                    index
                });
            let source = (kind.is_voltage_source()
                || matches!(
                    kind,
                    Part::Vcvs
                        | Part::OpAmp
                        | Part::ConfigurableOpAmp
                        | Part::Ccvs
                        | Part::CciiPlus
                        | Part::CciiMinus
                        | Part::Schmitt
                        | Part::InvertingSchmitt
                        | Part::DelayBuffer
                )
                || (closed && value == 0.0 || kind == Part::Ammeter)
                    && terminals[0] != terminals[1])
                .then(|| {
                    let index = next_index;
                    next_index += 1;
                    index
                });
            let dynamic_resistance = (kind.capacitive() || kind == Part::Inductor)
                .then_some(series_resistance)
                .unwrap_or(0.0);
            let history_scale = 1.0 / (1.0 + companion * dynamic_resistance);
            branches.push(Some(Branch {
                kind,
                terminals,
                controls,
                source,
                sense_source,
                optical_transfer,
                op_amp,
                op_amp_rails,
                op_amp_drive,
                step_model: kind.has_step_model(),
                conductance: companion * history_scale,
                secondary,
                internal,
                series_resistance: dynamic_resistance,
                history_scale,
                position,
                closed,
                value,
                extra,
                frequency: analog.frequency(),
                sweep_phase: 0.0,
                sweep_frequency: extra[0],
                sweep_direction: 1.0,
                last_voltage: if kind.capacitive() { extra[0] } else { 0.0 },
                state: match kind {
                    Part::Battery => [extra[3] / 100.0, 0.0, 0.0, 0.0],
                    Part::Lamp => [300.0, 0.0, 0.0, 0.0],
                    Part::Noise => [branches.len() as f64 + 1.0, 0.0, 0.0, 0.0],
                    _ => [0.0; 4],
                },
                last_current: if kind == Part::Inductor {
                    extra[0]
                } else {
                    0.0
                },
            }));
        }
        let size = next_index;
        if size > MAX_UNKNOWNS {
            return Err("Analog matrix exceeds 512 unknowns.");
        }
        let mut connected = NetGroups::new(size + 1);
        let mut matrix = Matrix::zero(size);
        let exact_branches = (self.settings.integration == Integration::ExactRcRl)
            .then(|| exact::storage_branches(&branches))
            .flatten();
        for (index, branch) in branches.iter().enumerate() {
            let Some(branch) = branch else { continue };
            let clamp = exact_branches
                .as_ref()
                .is_some_and(|indices| indices.binary_search(&index).is_ok());
            let node_index = |pin: Option<usize>| pin.map_or(0, |i| i + 1);
            let mut connect =
                |[a, b]: [Option<usize>; 2]| connected.join_lowest(node_index(a), node_index(b));
            if branch.conductance > 0.0 {
                if !clamp {
                    matrix.conductance(branch.terminals, branch.conductance);
                }
                connect(branch.terminals);
            }
            for (pins, g) in [branch.secondary, branch.internal].into_iter().flatten() {
                if g > 0.0 {
                    matrix.conductance(pins, g);
                    connect(pins);
                }
            }
            if let Some(source) = branch.source {
                matrix.voltage_source(branch.terminals, source);
                if branch.kind == Part::Battery {
                    matrix.add(Some(source), Some(source), -branch.extra[0]);
                }
                if let Some(model) = branch.op_amp.filter(|model| !model.has_limits()) {
                    let constraint = if branch.op_amp_drive.is_some() {
                        op_amp::Constraint::TrackDrive
                    } else {
                        op_amp::Constraint::Gain(model.gain())
                    };
                    branch.stamp_op_amp(&mut matrix, constraint);
                }
                if branch.kind == Part::Vcvs {
                    let [plus, minus] = branch.controls;
                    matrix.add(Some(source), plus, -branch.value);
                    matrix.add(Some(source), minus, branch.value);
                }
                connect(branch.terminals);
            }
            if branch.kind == Part::Vccs {
                matrix.vccs(branch.terminals, branch.controls, branch.value);
            }
            branch.stamp_model(&mut matrix, &mut connect, self.settings, clamp);
            if branch.kind.junction()
                || branch.kind == Part::AnalogSwitch
                || branch.kind.transistor()
                || branch.kind.semiconductor_family().is_some()
            {
                if branch.kind.bipolar() || branch.kind == Part::ConfigurableBjt {
                    connect([branch.controls[0], branch.terminals[0]]);
                } else if matches!(branch.kind, Part::Njfet | Part::Pjfet | Part::Triode) {
                    connect([branch.controls[0], branch.terminals[1]]);
                }
                connect(branch.terminals);
            }
            if branch.kind == Part::AnalogSwitch && branch.extra[3] != 0.0 {
                for pin in branch.terminals {
                    matrix.conductance([pin, None], branch.extra[0].recip());
                    connect([pin, None]);
                }
            }
            self.nonlinear |= branch.nonlinear();
        }
        let internal_pins = branches
            .iter()
            .flatten()
            .filter_map(|branch| branch.internal.and_then(|(pins, _)| pins[0]));
        for i in (0..physical_count).chain(internal_pins) {
            if connected.root(i + 1) == i + 1 {
                matrix.conductance([Some(i), None], FLOATING_CONDUCTANCE);
                if let Some(&point) = flow_vertices.get(i) {
                    self.flow_shunts.push((point, i));
                }
                self.floating += 1;
            }
        }
        let mut line_samples_remaining = 1_000_000;
        self.lines = branches
            .iter()
            .map(|branch| {
                branch
                    .filter(|branch| branch.kind == Part::TransmissionLine)
                    .map(|branch| {
                        models::Line::new(
                            branch.extra[0],
                            self.settings,
                            &mut line_samples_remaining,
                        )
                    })
                    .transpose()
            })
            .collect::<Result<_, _>>()?;
        self.branches = branches;
        self.solution.resize(size, 0.0);
        self.rhs.resize(size, 0.0);
        self.candidate.resize(size, 0.0);
        self.correction.resize(size, 0.0);
        if let Some(indices) = exact_branches {
            let devices: Vec<_> = self
                .branches
                .iter()
                .enumerate()
                .filter_map(|(index, branch)| {
                    let kind = branch.as_ref()?.kind;
                    (exact::held_switch(kind) || exact::controlled_switch(kind)).then_some(index)
                })
                .collect();
            let variable: Vec<_> = self
                .branches
                .iter()
                .enumerate()
                .filter_map(|(index, branch)| {
                    exact::held_resistance(branch.as_ref()?.kind).then_some(index)
                })
                .collect();
            match variable.as_slice() {
                [] if devices.is_empty() => {
                    self.exact = exact::Plan::new(&matrix, &self.branches, &indices, self.settings)
                        .map(Box::new);
                }
                [] => {
                    self.exact_switched =
                        exact::SwitchedPlan::new(&matrix, &indices, &self.branches, devices)
                            .map(Box::new);
                }
                &[device] if devices.is_empty() => {
                    self.exact_variable = exact::VariablePlan::new(
                        &matrix,
                        &self.branches,
                        &indices,
                        device,
                        self.settings,
                    )
                    .map(Box::new);
                }
                _ => {}
            }
            for index in indices {
                let branch = self.branches[index].as_ref().unwrap();
                matrix.conductance(branch.terminals, branch.conductance);
                if exact::storage_count(branch) > 1 || branch.kind == Part::Battery {
                    branch.stamp_model(&mut matrix, &mut |_| {}, self.settings, false);
                }
            }
        }
        if self.settings.integration == Integration::ExactRcRl {
            self.exact_op_amp = op_amp::ExactDrive::new(&matrix, &self.branches).map(Box::new);
        }
        for branch in self.branches.iter().flatten() {
            if branch.op_amp_drive.is_some() && !branch.nonlinear() {
                let model = branch.op_amp.unwrap();
                branch
                    .stamp_op_amp_drive(&mut matrix, model.linear_drive(0.0, self.settings.step()));
            }
        }
        if !self.nonlinear {
            if self.exact.is_none() {
                self.factor = Some(matrix.factor_cached().ok_or_else(|| {
                    if self.branches.iter().flatten().any(|branch| {
                        branch.op_amp.is_some_and(|model| model.gain().is_none())
                    }) {
                        "Ideal configurable op-amp constraints are incompatible or underdetermined. Check the feedback connections."
                    } else {
                        SINGULAR_CIRCUIT
                    }
                })?);
            }
        } else {
            let hybrid = self.settings.integration == Integration::ExactRcRl;
            if self.reduce_diode || hybrid {
                self.diode_reduction = diode_reduction::Reduction::new(
                    &matrix,
                    &self.branches,
                    &self.semiconductor_devices,
                    &mut self.correction,
                )
                .map(Box::new);
            }
            if hybrid && self.diode_reduction.is_none() {
                if self.exact.is_some()
                    || self.exact_switched.is_some()
                    || self.exact_variable.is_some()
                {
                    self.newton_reduction_pending = true;
                } else {
                    self.newton_reduction =
                        newton_reduction::Reduction::new(&matrix, &self.branches).map(Box::new);
                }
            }
        }
        self.base = matrix;
        Ok(())
    }

    pub fn after_switch(&self, circuit: &Circuit) -> Self {
        let mut next = Self::with_diode_reduction(circuit, self.settings, self.reduce_diode);
        for (old, new) in self.branches.iter().zip(&mut next.branches) {
            if let (Some(old), Some(new)) = (old, new) {
                new.last_current = old.last_current;
                new.last_voltage = old.last_voltage;
                new.sweep_phase = old.sweep_phase;
                new.sweep_frequency = old.sweep_frequency;
                new.sweep_direction = old.sweep_direction;
                new.state = old.state;
                if new.op_amp_drive.is_some() && old.op_amp_drive.is_none() {
                    new.state[0] = old.last_voltage;
                }
                if matches!(old.kind, Part::Fuse | Part::SparkGap | Part::Relay) {
                    new.closed = old.closed;
                    new.position = old.position;
                }
            }
        }
        for (old, new) in self.lines.iter().zip(&mut next.lines) {
            if let (Some(old), Some(new)) = (old, new) {
                new.preserve(old);
            }
        }
        for device in &mut next.semiconductor_devices {
            if let Ok(index) = self
                .semiconductor_devices
                .binary_search_by_key(&device.index, |old| old.index)
            {
                device.preserve(&self.semiconductor_devices[index], &self.solution);
            }
        }
        next.time = self.time;
        next.trace_channels.clone_from(&self.trace_channels);
        next.trace.clone_from(&self.trace);
        next.trace_count = self.trace_count;
        next
    }

    pub fn active(&self) -> bool {
        self.error.is_none() && self.time_dependent
    }

    pub fn advance(&mut self) -> bool {
        if self.error.is_some() {
            return false;
        }
        let time_step = self.settings.step();
        let held_models_prepared = self.exact_switched.is_some() || self.exact_variable.is_some();
        let exact = if let Some(plan) = &mut self.exact {
            let ready = plan.ready(&self.branches, self.time);
            let step = if ready {
                plan.advance(
                    &mut self.branches,
                    &self.lines,
                    &mut self.candidate,
                    self.time,
                    time_step,
                )
            } else {
                None
            };
            if step.is_none() {
                if ready || self.factor.is_some() {
                    self.exact = None;
                }
                if !self.nonlinear && self.factor.is_none() {
                    self.factor = self.base.factor_cached();
                }
                if !self.nonlinear && self.factor.is_none() {
                    self.error = Some(SINGULAR_CIRCUIT);
                    return false;
                }
            }
            step
        } else if let Some(plan) = &mut self.exact_switched {
            plan.advance(
                &mut self.branches,
                &self.lines,
                &mut self.candidate,
                self.time,
                self.settings,
            )
        } else if let Some(plan) = &mut self.exact_variable {
            plan.advance(
                &mut self.branches,
                &self.lines,
                &mut self.candidate,
                self.time,
                self.settings,
            )
        } else if let Some(plan) = &self.exact_op_amp {
            plan.advance(&self.branches, &mut self.candidate, time_step)
                .then_some(self.time + time_step)
        } else {
            None
        };
        if exact.is_none() && !self.solve_numeric_step(held_models_prepared) {
            return false;
        }
        std::mem::swap(&mut self.solution, &mut self.candidate);
        for (branch, line) in self.branches.iter_mut().zip(&mut self.lines) {
            let Some(branch) = branch else { continue };
            if let Some(model) = &branch.op_amp {
                let rails = branch.op_amp_rail_voltages(&self.solution);
                if !model.valid_rails(rails) {
                    self.error = Some("Configurable op-amp supplies leave no valid output swing.");
                    return false;
                }
                let [plus, minus] = branch
                    .controls
                    .map(|pin| pin.map_or(0.0, |i| self.solution[i]));
                if let Some(error) = model.common_mode_fault(0.5 * plus + 0.5 * minus, rails) {
                    self.error = Some(error);
                    return false;
                }
                if let Some(drive) = branch.op_amp_drive {
                    branch.state[0] = self.solution[drive];
                }
            }
            let exact_battery = exact.is_some() && branch.kind == Part::Battery;
            if exact.is_some() && exact::storage_count(branch) != 0 && !exact_battery {
                if branch.kind == Part::Crystal {
                    branch.last_current = branch.state[2] + branch.state[3];
                    if !branch.last_current.is_finite() {
                        self.error = Some("Analog solution exceeded the numeric range.");
                        return false;
                    }
                }
                if branch.reverse_voltage_fault() {
                    self.error = Some(CAPACITOR_REVERSE_VOLTAGE);
                    return false;
                }
                continue;
            }
            let v = branch.voltage(&self.solution);
            branch.last_current = if let Some(line) = line {
                match line.finish(branch, v, &self.solution) {
                    Ok(current) => current,
                    Err(error) => {
                        self.error = Some(error);
                        return false;
                    }
                }
            } else if branch.step_model
                && !exact_battery
                && let Some(current) = branch.finish_model(
                    v,
                    &self.solution,
                    self.settings,
                    self.time,
                    exact.map(|_| exact::sampled_control(branch)),
                )
            {
                current
            } else if let Some(source) = branch.source {
                if branch.op_amp.is_some() {
                    -self.solution[source]
                } else {
                    self.solution[source]
                }
            } else if branch.kind.junction() {
                branch.diode(v).0
            } else if branch.kind.transistor() {
                branch
                    .transistor_model(branch.transistor_voltages(&self.solution))
                    .main_current()
            } else if branch.kind == Part::AnalogSwitch {
                let conductance = if exact.is_some() {
                    branch.switch_conductance_for(exact::sampled_control(branch) != 0)
                } else {
                    branch.switch_conductance(&self.solution)
                };
                conductance * v
            } else if branch.kind == Part::Vccs {
                branch.value * difference(branch.controls, &self.solution)
            } else {
                branch.companion_current(v, self.settings.trapezoidal())
            };
            branch.last_voltage = (-branch.series_resistance).mul_add(branch.last_current, v);
            if !branch.last_current.is_finite() || !branch.last_voltage.is_finite() {
                self.error = Some("Analog solution exceeded the numeric range.");
                return false;
            }
            if branch.reverse_voltage_fault() {
                self.error = Some(CAPACITOR_REVERSE_VOLTAGE);
                return false;
            }
            if exact_battery {
                branch.advance_battery_charge(branch.last_current, time_step);
            }
            if branch.kind == Part::Sweep {
                branch.advance_sweep(self.settings.step());
            }
        }
        for device in &mut self.semiconductor_devices {
            let Some(current) = device.accept(&self.solution, self.settings) else {
                self.error = Some("Semiconductor solution exceeded the numeric range.");
                return false;
            };
            let branch = self.branches[device.index].as_mut().unwrap();
            branch.last_current = current;
            branch.last_voltage = branch.voltage(&self.solution);
        }
        self.time = exact.unwrap_or(self.time + time_step);
        self.trace_count += 1;
        // A quiescent circuit may only take one step after a switch or manual step.
        if !self.time_dependent || self.trace_count >= self.trace_stride {
            self.trace_count = 0;
            self.record();
        }
        true
    }

    fn solve_numeric_step(&mut self, held_models_prepared: bool) -> bool {
        if self.newton_reduction_pending {
            self.newton_reduction_pending = false;
            self.newton_reduction =
                newton_reduction::Reduction::new(&self.base, &self.branches).map(Box::new);
        }
        self.rhs.fill(0.0);
        for (branch, line) in self.branches.iter_mut().zip(&self.lines) {
            let Some(branch) = branch else { continue };
            if branch.step_model
                && !(held_models_prepared
                    && (exact::held_switch(branch.kind) || exact::held_resistance(branch.kind)))
            {
                branch.prepare_model(self.settings);
            }
            if let Some(source) = branch.source {
                self.rhs[source] = branch.source_voltage(self.time);
            }
            if let Some(drive) = branch.op_amp_drive
                && !branch.nonlinear()
            {
                let model = branch.op_amp.unwrap();
                self.rhs[drive] = model
                    .linear_drive(branch.state[0], self.settings.step())
                    .rhs;
            }
            stamp_current(
                &mut self.rhs,
                branch.terminals,
                branch.history(self.settings.trapezoidal()),
            );
            if branch.step_model {
                branch.stamp_model_history(&mut self.rhs, self.settings);
            }
            if let Some(line) = line {
                line.stamp(branch, &mut self.rhs);
            }
        }
        if let Some(factor) = &mut self.factor {
            if !factor.solve_checked(
                &self.base,
                &self.rhs,
                &mut self.candidate,
                &mut self.correction,
            ) {
                self.error =
                    Some("Analog solution could not satisfy the circuit equations accurately.");
                return false;
            }
        } else if !self.solve_reduced_diode()
            && !(self.newton_reduction.is_some() && self.solve_nonlinear(true))
            && !self.solve_nonlinear(false)
        {
            self.error.get_or_insert(
                "Analog solution did not converge. Check the circuit or reduce the time step.",
            );
            return false;
        }
        true
    }

    fn solve_reduced_diode(&mut self) -> bool {
        self.diode_reduction.as_mut().is_some_and(|reduction| {
            reduction.solve(
                &self.base,
                &self.branches,
                &self.semiconductor_devices,
                self.settings,
                &self.rhs,
                &mut self.candidate,
                &mut self.correction,
            )
        })
    }

    fn solve_nonlinear(&mut self, reduced: bool) -> bool {
        let reduction = if reduced {
            self.newton_reduction.as_deref_mut()
        } else {
            None
        };
        let mut reduction = reduction;
        if let Some(plan) = &mut reduction
            && !plan.prepare(&self.rhs)
        {
            return false;
        }
        self.candidate.copy_from_slice(&self.solution);
        let mut junction_voltage = self
            .branches
            .iter()
            .map(|branch| branch.map_or(0.0, |b| b.last_voltage))
            .collect::<Vec<_>>();
        let mut transistor_voltages = self
            .branches
            .iter()
            .map(|branch| {
                branch
                    .filter(|b| b.kind.transistor())
                    .map_or([0.0; 3], |b| b.transistor_voltages(&self.solution))
            })
            .collect::<Vec<_>>();
        let mut next = vec![0.0; self.rhs.len()];
        let mut semiconductor_trials: Vec<_> = self
            .semiconductor_devices
            .iter()
            .map(|device| device.trial(&self.solution))
            .collect();
        let mut try_limit = false;
        let mut limit_attempts = 0;
        for _ in 0..100 {
            let mut rhs = self.rhs.clone();
            if let Some(plan) = &mut reduction {
                let mut matrix = plan.stamp();
                Self::stamp_nonlinear(
                    &self.branches,
                    self.settings,
                    &self.candidate,
                    &mut junction_voltage,
                    &mut transistor_voltages,
                    &mut matrix,
                    &mut rhs,
                    false,
                );
                for (device, trial) in self
                    .semiconductor_devices
                    .iter()
                    .zip(&mut semiconductor_trials)
                {
                    device.stamp(trial, &self.candidate, self.settings, &mut matrix, &mut rhs);
                }
                let Some(matrix) = matrix.finish() else {
                    return false;
                };
                if !plan.solve(&matrix, &rhs, &mut next) {
                    return false;
                }
            } else {
                let mut matrix = self.base.clone();
                Self::stamp_nonlinear(
                    &self.branches,
                    self.settings,
                    &self.candidate,
                    &mut junction_voltage,
                    &mut transistor_voltages,
                    &mut matrix,
                    &mut rhs,
                    try_limit,
                );
                for (device, trial) in self
                    .semiconductor_devices
                    .iter()
                    .zip(&mut semiconductor_trials)
                {
                    device.stamp(trial, &self.candidate, self.settings, &mut matrix, &mut rhs);
                }
                let Some(mut factor) = matrix.factor() else {
                    if !try_limit
                        && limit_attempts < 2
                        && self.branches.iter().flatten().any(|branch| {
                            branch.op_amp.is_some_and(|model| {
                                model.gain().is_none()
                                    && (model.has_limits()
                                        || model.enabled(op_amp::Effect::SlewRate))
                            })
                        })
                    {
                        try_limit = true;
                        limit_attempts += 1;
                        continue;
                    }
                    return false;
                };
                if !factor.solve_checked(&matrix, &rhs, &mut next, &mut self.correction) {
                    return false;
                }
            }
            if try_limit {
                try_limit = false;
                // Recheck the seed against the device's normal constraints.
                std::mem::swap(&mut self.candidate, &mut next);
                continue;
            }
            // A saturated amplifier's tangent can jump across both rails. Put
            // the next iterate inside its linear region so feedback can settle.
            let damping = self
                .branches
                .iter()
                .flatten()
                .fold(1.0_f64, |step, branch| {
                    if branch.kind != Part::OpAmp {
                        return step;
                    }
                    let before = difference(branch.controls, &self.candidate);
                    let after = difference(branch.controls, &next);
                    let half_range = (branch.extra[1] - branch.extra[0]).abs() * 0.5;
                    if before.is_sign_positive() != after.is_sign_positive()
                        && before.abs().min(after.abs()) * branch.value > half_range
                    {
                        step.min(before / (before - after))
                    } else {
                        step
                    }
                });
            if damping < 1.0 {
                for (value, &target) in self.candidate.iter_mut().zip(&next) {
                    *value = damping.mul_add(target - *value, *value);
                }
                continue;
            }
            let settings = self.settings;
            let converged = |next: &[f64]| {
                let branches_converged = self
                    .branches
                    .iter()
                    .zip(&junction_voltage)
                    .zip(&transistor_voltages)
                    .all(|((branch, guess), transistor_bias)| {
                        let Some(branch) = branch else {
                            return true;
                        };
                        if branch.kind.junction() {
                            let actual = branch.voltage(next);
                            let (current, slope) = branch.diode(*guess);
                            let predicted =
                                (slope + branch.extra[0] * 0.01).mul_add(actual - guess, current);
                            let actual_current = branch.diode(actual).0;
                            (actual - guess).abs() <= 0.01
                                && current_agrees(actual_current, predicted)
                        } else if branch.kind.transistor() {
                            branch.transistor_converged(
                                branch.transistor_voltages(next),
                                *transistor_bias,
                            )
                        } else if branch.kind == Part::AnalogSwitch {
                            branch.switch_conductance(next)
                                == branch.switch_conductance(&self.candidate)
                        } else if branch.kind == Part::OpAmp {
                            branch.opamp_tangent(difference(branch.controls, next))
                                == branch
                                    .opamp_tangent(difference(branch.controls, &self.candidate))
                        } else if let Some(model) = &branch.op_amp {
                            (!model.has_limits()
                                || branch.op_amp_constraint(model, next)
                                    == branch.op_amp_constraint(model, &self.candidate))
                                && (branch.op_amp_drive.is_none()
                                    || branch.op_amp_drive_constraint(
                                        model,
                                        next,
                                        settings.step(),
                                        false,
                                    ) == branch.op_amp_drive_constraint(
                                        model,
                                        &self.candidate,
                                        settings.step(),
                                        false,
                                    ))
                        } else {
                            !branch.step_model
                                || branch.model_converged(&self.candidate, next, settings)
                        }
                    });
                let semiconductors_converged = self
                    .semiconductor_devices
                    .iter()
                    .zip(&semiconductor_trials)
                    .all(|(device, trial)| device.converged(trial, next, settings));
                branches_converged && semiconductors_converged
            };
            if converged(&next) {
                // Only the accepted Newton step needs the full residual check.
                // A repair can change nonlinear port voltages, so recheck it.
                if let Some(plan) = &mut reduction {
                    let Some(repaired) = plan.certify(&rhs, &mut next, &mut self.correction) else {
                        return false;
                    };
                    if repaired && !converged(&next) {
                        std::mem::swap(&mut self.candidate, &mut next);
                        continue;
                    }
                }
                std::mem::swap(&mut self.candidate, &mut next);
                #[cfg(test)]
                if reduced {
                    self.reduced_newton_steps += 1;
                }
                return true;
            }
            std::mem::swap(&mut self.candidate, &mut next);
        }
        false
    }

    fn stamp_nonlinear(
        branches: &[Option<Branch>],
        settings: Settings,
        candidate: &[f64],
        junction_voltage: &mut [f64],
        transistor_voltages: &mut [[f64; 3]],
        matrix: &mut impl Stamp,
        rhs: &mut [f64],
        try_op_amp_limit: bool,
    ) {
        for ((branch, guess), transistor_bias) in branches
            .iter()
            .zip(junction_voltage)
            .zip(transistor_voltages)
        {
            let Some(branch) = branch else {
                continue;
            };
            if branch.kind.junction() {
                let voltage = branch.limit_diode(branch.voltage(candidate), *guess);
                *guess = voltage;
                let (current, slope) = branch.diode(voltage);
                let slope = slope + branch.extra[0] * 0.01;
                matrix.conductance(branch.terminals, slope);
                stamp_current(rhs, branch.terminals, current - slope * voltage);
            } else if branch.kind.transistor() {
                let target = branch.transistor_voltages(candidate);
                *transistor_bias = branch.limit_transistor(target, *transistor_bias);
                branch.transistor_model(*transistor_bias).stamp(
                    branch.transistor_pins(),
                    *transistor_bias,
                    matrix,
                    rhs,
                );
            } else if branch.kind == Part::AnalogSwitch {
                matrix.conductance(branch.terminals, branch.switch_conductance(candidate));
            } else if branch.kind == Part::OpAmp {
                let (gain, offset) = branch.opamp_tangent(difference(branch.controls, candidate));
                let [plus, minus] = branch.controls;
                matrix.add(branch.source, plus, -gain);
                matrix.add(branch.source, minus, gain);
                rhs[branch.source.unwrap()] = offset;
            } else if let Some(model) = &branch.op_amp {
                if model.has_limits() {
                    let constraint = if try_op_amp_limit
                        && model.gain().is_none()
                        && branch.op_amp_drive.is_none()
                    {
                        model.limiting_constraint(difference(branch.controls, candidate))
                    } else {
                        branch.op_amp_constraint(model, candidate)
                    };
                    rhs[branch.source.unwrap()] = branch.stamp_op_amp(matrix, constraint);
                }
                if let Some(drive) = branch.op_amp_drive
                    && branch.nonlinear()
                {
                    let constraint = branch.op_amp_drive_constraint(
                        model,
                        candidate,
                        settings.step(),
                        try_op_amp_limit,
                    );
                    branch.stamp_op_amp_drive(matrix, constraint);
                    rhs[drive] = constraint.rhs;
                }
            }
            if branch.step_model {
                branch.stamp_changing_model(matrix, rhs, candidate, settings);
            }
        }
    }

    pub fn trace_channels(&self) -> &TraceChannels {
        &self.trace_channels
    }

    pub fn add_trace(&mut self, channel: TraceChannel) {
        if !self.traceable(channel.target)
            || self
                .trace_channels
                .iter()
                .flatten()
                .any(|existing| existing.target == channel.target)
        {
            return;
        }
        if let Some(slot) = self.trace_channels.iter_mut().find(|slot| slot.is_none()) {
            *slot = Some(channel);
            self.record();
        }
    }

    pub fn remove_trace(&mut self, slot: usize) {
        if let Some(channel) = self.trace_channels.get_mut(slot) {
            *channel = None;
            for row in &mut self.trace {
                row.values[slot] = None;
            }
            if self.trace_channels.iter().all(Option::is_none) {
                self.trace.clear();
            }
        }
    }

    pub fn set_traces(&mut self, channels: TraceChannels) {
        self.trace_channels =
            channels.map(|channel| channel.filter(|channel| self.traceable(channel.target)));
        self.trace.clear();
        self.trace_count = 0;
        self.record();
    }

    fn traceable(&self, target: TraceTarget) -> bool {
        match target {
            TraceTarget::Voltage(point) => self.points.contains_key(&point),
            TraceTarget::VoltageBetween(a, b) => {
                self.points.contains_key(&a) && self.points.contains_key(&b)
            }
            TraceTarget::Current(index) => self.compounds.get(index).is_some_and(|compound| {
                compound.is_some()
                    || self.branches.get(index).is_some_and(|branch| {
                        branch.is_some_and(|branch| branch.kind.current_direction().is_some())
                    })
            }),
        }
    }

    fn branch_current(&self, index: usize) -> Option<f64> {
        if let Some(compound) = self.compounds.get(index)?.as_ref() {
            return Some(self.pin_currents(index)[compound.current_pin]);
        }
        self.branches
            .get(index)
            .copied()
            .flatten()
            .filter(|branch| {
                branch.kind.current_direction().is_some()
                    && !(branch.closed && branch.source.is_none() && branch.conductance == 0.0)
            })
            .map(|branch| branch.last_current)
    }

    fn pin_currents(&self, index: usize) -> [f64; PORTS] {
        if let Some(compound) = self.compounds[index].as_ref() {
            return compound.pin_currents(&self.branches, &self.solution);
        }
        if let Ok(device) = self
            .semiconductor_devices
            .binary_search_by_key(&index, |device| device.index)
        {
            return self.semiconductor_devices[device].pin_currents();
        }
        self.branches[index].map_or([0.0; PORTS], |branch| branch.pin_currents(&self.solution))
    }

    fn record(&mut self) {
        if self.error.is_some() || self.trace_channels.iter().all(Option::is_none) {
            return;
        }
        let voltage = |point| node_voltage(&self.points, &self.solution, point);
        let values = std::array::from_fn(|i| match self.trace_channels[i].as_ref()?.target {
            TraceTarget::Voltage(point) => voltage(point),
            TraceTarget::VoltageBetween(a, b) => Some(voltage(a)? - voltage(b)?),
            TraceTarget::Current(index) => self.branch_current(index),
        });
        if let Some(row) = self.trace.back_mut()
            && row.time == self.time
        {
            row.values = values;
        } else {
            if self.trace.len() == TRACE_SAMPLES {
                self.trace.pop_front();
            }
            self.trace.push_back(TraceRow {
                time: self.time,
                values,
            });
        }
    }

    #[cfg(test)]
    pub fn sample(&self) -> Sample {
        self.sample_with_flow(false)
    }

    pub fn sample_with_flow(&self, flow: bool) -> Sample {
        let available = self.error.is_none();
        let (wire_flow, pin_currents) = if available && flow {
            self.flow_topology.measure(
                &self.branches[..self.compounds.len()],
                (0..self.compounds.len()).map(|index| self.pin_currents(index)),
                &self.solution,
                &self.flow_shunts,
                FLOATING_CONDUCTANCE,
            )
        } else {
            (Vec::new(), Vec::new())
        };
        Sample {
            wire_flow,
            pin_currents,
            time: self.time,
            active: self.active(),
            switches: self
                .branches
                .iter()
                .zip(&self.compounds)
                .map(|(branch, compound)| {
                    branch
                        .and_then(|branch| branch.position)
                        .or_else(|| compound.as_ref().and_then(|compound| compound.position))
                })
                .collect(),
            voltage_nodes: Arc::clone(&self.points),
            node_values: if available {
                self.solution.clone()
            } else {
                Vec::new()
            },
            currents: (0..self.compounds.len())
                .map(|index| {
                    if available {
                        self.branch_current(index)
                    } else {
                        None
                    }
                })
                .collect(),
            error: self.error,
            floating: self.floating,
            trace_channels: self.trace_channels.clone(),
            trace: self.trace.clone(),
        }
    }
}

pub(crate) const SI_PREFIXES: [(f64, &str); 21] = [
    (1e30, "Q"),
    (1e27, "R"),
    (1e24, "Y"),
    (1e21, "Z"),
    (1e18, "E"),
    (1e15, "P"),
    (1e12, "T"),
    (1e9, "G"),
    (1e6, "M"),
    (1e3, "k"),
    (1.0, ""),
    (1e-3, "m"),
    (1e-6, "µ"),
    (1e-9, "n"),
    (1e-12, "p"),
    (1e-15, "f"),
    (1e-18, "a"),
    (1e-21, "z"),
    (1e-24, "y"),
    (1e-27, "r"),
    (1e-30, "q"),
];

pub fn format_quantity(value: f64, unit: &str) -> String {
    let magnitude = value.abs();
    if !value.is_finite() {
        return "—".into();
    }
    if magnitude == 0.0 {
        return format!("0.00 {unit}");
    }

    for (scale, prefix) in SI_PREFIXES {
        // Promote values that would otherwise round to 1000.00 of the smaller unit.
        let scaled = value / scale;
        let absolute = scaled.abs();
        if absolute >= 0.999_995 {
            if absolute < 999.995 {
                return format!("{scaled:.2} {prefix}{unit}");
            }
            break;
        }
    }
    format!("{value:.2e} {unit}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::{Node, Wire};

    const A: Point = Point(0, 0);
    const B: Point = Point(80, 0);
    const C: Point = Point(160, 0);

    fn node(part: Part, point: Point) -> Node {
        Node::new(Kind::Analog(part), point, "")
    }

    fn series(part: Part, load: Part) -> Circuit {
        let mut circuit = Circuit::analog_circuit();
        let mut source = node(part, A);
        source.rotation = 3;
        circuit.nodes = vec![
            source,
            node(Part::Resistor, A),
            node(load, B),
            node(Part::Ground, C),
            node(Part::Ground, Point(0, 80)),
        ];
        circuit
    }

    fn solve(circuit: &Circuit) -> Solver {
        Solver::new(circuit, circuit.analog.unwrap())
    }

    fn approx(actual: f64, expected: f64, tolerance: f64) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{actual} vs {expected}"
        );
    }

    #[test]
    fn quantities_use_two_decimals_and_normalized_si_prefixes() {
        for (value, unit, expected) in [
            (-0.0, "V", "0.00 V"),
            (0.00035, "A", "350.00 µA"),
            (-0.00035, "V", "-350.00 µV"),
            (999.994, "Ω", "999.99 Ω"),
            (999.995, "Ω", "1.00 kΩ"),
            (999.999e-9, "s", "1.00 µs"),
            (199_000.0, "Hz", "199.00 kHz"),
            (2e9, "Hz", "2.00 GHz"),
            (2e-27, "A", "2.00 rA"),
            (1e-33, "V", "1.00e-33 V"),
            (f64::NAN, "A", "—"),
        ] {
            assert_eq!(format_quantity(value, unit), expected);
        }
    }

    #[test]
    fn matrix_checks_each_equation_at_its_own_scale() {
        let mut matrix = Matrix::zero(2);
        matrix.cells = vec![1e-28, 0.0, 0.0, 1e24];
        let rhs = [2e-28, -3e24];
        let mut x = [0.0; 2];
        let mut correction = [0.0; 2];
        let mut factor = matrix.factor().unwrap();
        assert!(factor.solve_checked(&matrix, &rhs, &mut x, &mut correction));
        approx(x[0], 2.0, 1e-15);
        approx(x[1], -3.0, 1e-15);
        assert!(!matrix.check_residual(&rhs, &[0.0, -3.0], &mut correction));

        matrix.cells = vec![1.0, 2.0, 3.0, 6.0];
        assert!(matrix.factor().is_none());

        let large = 2.0_f64.powi(53);
        let matrix = Matrix {
            size: 3,
            cells: vec![large, 1.0, -large, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        };
        let mut correction = [0.0; 3];
        let (_, residual) = ResidualRows::new(&matrix).unwrap();
        assert!(residual.check(&[1.0; 3], &[1.0; 3], &mut correction));
        assert_eq!(correction, [0.0; 3]);
    }

    fn scaled_cyclic_matrix() -> (Matrix, [f64; 64], [f64; 64]) {
        const N: usize = 64;
        let mut matrix = Matrix::zero(N);
        let expected: [f64; N] = std::array::from_fn(|i| (i % 7) as f64 - 3.0);
        let rhs: [f64; N] = std::array::from_fn(|i| {
            let column = (i + 1) % N;
            let scale = 2.0_f64.powi(i as i32 - 32);
            matrix.add(Some(i), Some(i), scale);
            matrix.add(Some(i), Some(column), 8.0 * scale);
            scale * (expected[i] + 8.0 * expected[column])
        });
        (matrix, rhs, expected)
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn lapack_solves_unsymmetric_equations_and_refines_with_the_same_scales() {
        let (matrix, rhs, expected) = scaled_cyclic_matrix();
        const N: usize = 64;
        let mut factor = matrix.factor().unwrap();
        assert!(matches!(factor.kernel, LuKernel::Accelerate(_)));
        let mut solution = [0.0; N];
        let mut correction = [0.0; N];
        assert!(factor.solve_checked(&matrix, &rhs, &mut solution, &mut correction));
        assert!(matches!(factor.kernel, LuKernel::Accelerate(_)));
        for (actual, expected) in solution.into_iter().zip(expected) {
            approx(actual, expected, 1e-14);
        }
        // Correction solves use original row numbers even after LAPACK pivots.
        solution[0] += 0.125;
        assert!(
            !factor
                .residual
                .as_ref()
                .unwrap()
                .check(&rhs, &solution, &mut correction)
        );
        assert!(factor.kernel.solve(&mut correction));
        approx(correction[0], -0.125, 1e-14);
        assert!(correction[1..].iter().all(|v| v.abs() < 1e-14));
    }

    #[test]
    fn cached_sparse_lu_keeps_pivots_row_scales_and_checked_residuals() {
        let (mut matrix, rhs, expected) = scaled_cyclic_matrix();
        const N: usize = 64;
        let LuKernel::Portable {
            matrix: portable,
            swaps,
        } = matrix
            .factor_portable(matrix.row_maxima().unwrap())
            .unwrap()
        else {
            unreachable!();
        };
        let sparse =
            sparse_lu::Factor::new(&swaps, &[], |row, column| portable.cells[row * N + column])
                .unwrap();
        let mut solution = rhs;
        assert!(sparse.solve(&mut solution));
        for (actual, expected) in solution.into_iter().zip(expected) {
            approx(actual, expected, 1e-14);
        }

        let mut cached = matrix.factor_cached().unwrap();
        assert!(matches!(cached.kernel, LuKernel::Sparse(_)));
        let mut solution = [0.0; N];
        let mut correction = [0.0; N];
        assert!(cached.solve_checked(&matrix, &rhs, &mut solution, &mut correction));
        assert!(matches!(cached.kernel, LuKernel::Sparse(_)));
        for (actual, expected) in solution.into_iter().zip(expected) {
            approx(actual, expected, 1e-14);
        }
        solution[N - 1] -= 0.125;
        assert!(!cached.check_residual(&matrix, &rhs, &solution, &mut correction));
        assert!(cached.kernel.solve(&mut correction));
        approx(correction[N - 1], 0.125, 1e-14);
        assert!(correction[..N - 1].iter().all(|v| v.abs() < 1e-14));

        matrix.cells.fill(1.0);
        for i in 0..N {
            matrix.add(Some(i), Some(i), 2.0);
        }
        assert!(!matches!(
            matrix.factor_cached().unwrap().kernel,
            LuKernel::Sparse(_)
        ));
    }

    #[test]
    fn shorted_passive_branches_do_not_erase_weaker_stamps() {
        let pin = Some(0);
        let mut matrix = Matrix::zero(1);
        matrix.conductance([pin, None], 1e-12);
        matrix.conductance([pin, pin], 1e12);
        let mut rhs = [1e-12];
        stamp_current(&mut rhs, [pin, pin], 1e12);
        assert_eq!(matrix.cells, [1e-12]);
        assert_eq!(rhs, [1e-12]);
    }

    #[test]
    fn capacitor_retains_small_current_at_large_initial_voltage() {
        let initial = 1000.0_f64;
        let voltage = initial.next_up();
        let capacitance = 1e9;
        let mut circuit = Circuit::analog_circuit();
        circuit.analog.as_mut().unwrap().integration = Integration::BackwardEuler;
        let mut source = node(Part::DcRail, A);
        source.analog.set_value(Part::DcRail, voltage);
        let mut capacitor = node(Part::Capacitor, A);
        capacitor.analog.set_value(Part::Capacitor, capacitance);
        capacitor.analog.set_extra(Part::Capacitor, 0, initial);
        circuit.nodes = vec![source, capacitor, node(Part::Ground, B)];
        let mut solver = solve(&circuit);
        assert!(solver.advance(), "{:?}", solver.sample().error);
        let expected = 1e-6 * capacitance / solver.settings.step() * (voltage - initial);
        approx(solver.sample().currents[1].unwrap(), expected, 1e-16);
        assert!(solver.advance(), "{:?}", solver.sample().error);
        approx(solver.sample().currents[1].unwrap(), 0.0, 1e-16);
    }

    #[test]
    fn solves_dc_divider_and_tracks_current_direction() {
        let mut circuit = series(Part::DcVoltage, Part::Resistor);
        let probe = Point(40, 20);
        circuit.nodes.push(node(Part::Probe, probe));
        circuit.wires = vec![Wire(Point(0, 20), B), Wire(Point(0, 20), probe)];
        let mut solver = solve(&circuit);
        assert!(solver.advance());
        let sample = solver.sample();
        approx(sample.voltage(B).unwrap(), 2.5, 1e-9);
        approx(sample.voltage(probe).unwrap(), 2.5, 1e-9);
        approx(sample.currents[0].unwrap(), -2.5e-3, 1e-12);
        approx(sample.currents[1].unwrap(), 2.5e-3, 1e-12);
        approx(sample.currents[2].unwrap(), 2.5e-3, 1e-12);
    }

    #[test]
    fn matches_rc_charge_and_rl_current_under_both_integrators() {
        for integration in [Integration::BackwardEuler, Integration::Trapezoidal] {
            for part in [Part::Capacitor, Part::Inductor] {
                let mut circuit = series(Part::DcVoltage, part);
                circuit.analog.as_mut().unwrap().integration = integration;
                if part == Part::Inductor {
                    circuit.nodes[2].analog.set_series_resistance(250.0);
                }
                let mut solver = solve(&circuit);
                for _ in 0..200 {
                    assert!(solver.advance());
                }
                let sample = solver.sample();
                if part == Part::Capacitor {
                    let expected = 5.0 * (1.0 - (-sample.time / 0.01).exp());
                    approx(sample.voltage(B).unwrap(), expected, 0.002);
                } else {
                    let expected = 5.0 / 1250.0 * (1.0 - (-sample.time * 1250.0).exp());
                    approx(sample.currents[2].unwrap(), expected, 1e-5);
                }
            }
        }
    }

    #[test]
    fn exact_rc_and_rl_preserve_storage_across_live_switches() {
        for part in [Part::Capacitor, Part::Inductor] {
            let capacitor = part == Part::Capacitor;
            let mut circuit = series(Part::DcVoltage, part);
            circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
            let initial = if capacitor { 1.25 } else { 0.001 };
            let value = if capacitor { 0.0008 } else { 0.00125 };
            circuit.nodes[2].analog.set_value(part, value);
            circuit.nodes[2].analog.set_extra(part, 0, initial);
            circuit.nodes[2].analog.set_series_resistance(250.0);
            let mut switch = node(Part::Switch, A);
            switch.analog.set_value(Part::Switch, 1000.0);
            circuit.nodes.push(switch);
            let mut solver = solve(&circuit);
            let dt = solver.settings.step();
            let mut start = initial;
            let mut resistance = 1000.0;
            let mut steps = 0;
            for step in 0..16 {
                if step == 1 {
                    circuit.nodes[5].initial = 1;
                    let time = solver.time;
                    solver = solver.after_switch(&circuit);
                    assert_eq!(solver.time, time);
                    resistance = 500.0;
                    steps = 0;
                }
                assert!(solver.exact.is_some());
                assert!(solver.advance(), "{:?}", solver.error);
                steps += 1;
                let total_r = resistance + 250.0;
                let (steady, tau) = if capacitor {
                    (5.0, total_r * value * 1e-6)
                } else {
                    (5.0 / total_r, value / total_r)
                };
                let departure = (start - steady) * (-(steps as f64) * dt / tau).exp();
                let state = steady + departure;
                let current = if capacitor {
                    -departure / total_r
                } else {
                    state
                };
                let voltage = 5.0 - resistance * current;
                let sample = solver.sample_with_flow(true);
                approx(sample.voltage(B).unwrap(), voltage, 2e-14);
                approx(sample.currents[2].unwrap(), current, 5e-17);
                approx(sample.pin_currents[2][0], current, 5e-17);
                approx(sample.currents[0].unwrap(), -current, 5e-17);
                if step == 0 {
                    start = state;
                }
            }
        }
    }

    #[test]
    fn exact_rc_rl_tracks_sub_ulp_steps_and_undamped_ramps() {
        let mut circuit = series(Part::DcVoltage, Part::Capacitor);
        circuit.analog = Some(Settings {
            step_ns: 100,
            integration: Integration::ExactRcRl,
        });
        circuit.nodes[0].analog.set_value(Part::DcVoltage, 10_000.0);
        circuit.nodes[1].analog.set_value(Part::Resistor, 1e6);
        circuit.nodes[2].analog.set_value(Part::Capacitor, 1e6);
        circuit.nodes[2]
            .analog
            .set_extra(Part::Capacitor, 0, 9999.0);
        let mut solver = solve(&circuit);
        assert!(solver.exact.is_some());
        for _ in 0..2048 {
            assert!(solver.advance());
        }
        let expected = 9999.0 - (-2048.0 * solver.settings.step() / 1e6).exp_m1();
        assert!(expected > 9999.0);
        approx(solver.sample().voltage(B).unwrap(), expected, 2e-12);

        let mut current = node(Part::Current, B);
        current.analog.set_value(Part::Current, -10.0);
        circuit.nodes[2].analog.set_value(Part::Capacitor, 10.0);
        circuit.nodes[2].analog.set_extra(Part::Capacitor, 0, 0.0);
        circuit.nodes.drain(..2);
        circuit.nodes.push(current);
        let mut solver = solve(&circuit);
        assert!(solver.exact.is_some());
        for _ in 0..200 {
            assert!(solver.advance());
        }
        approx(solver.sample().voltage(B).unwrap(), 0.02, 1e-15);
        approx(solver.sample().currents[0].unwrap(), 0.01, 1e-15);

        let mut inductor = node(Part::Inductor, A);
        inductor.analog.set_value(Part::Inductor, 0.001);
        inductor.analog.set_extra(Part::Inductor, 0, -1.0);
        inductor.analog.set_series_resistance(0.0);
        circuit.analog.as_mut().unwrap().step_ns = 5000;
        circuit.nodes = vec![node(Part::DcRail, A), inductor, node(Part::Ground, B)];
        let mut solver = solve(&circuit);
        assert!(solver.exact.is_some());
        for _ in 0..200 {
            assert!(solver.advance());
        }
        approx(solver.sample().currents[1].unwrap(), 4.0, 1e-14);
    }

    #[test]
    fn exact_rc_rl_uses_trapezoidal_for_unsupported_or_singular_ports() {
        let mut circuit = series(Part::DcRail, Part::Capacitor);
        circuit.nodes[1] = node(Part::Varactor, A);
        circuit.nodes.push(node(Part::Diode, B));
        let mut trapezoidal = solve(&circuit);
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut fallback = solve(&circuit);
        assert!(fallback.exact.is_none() && fallback.diode_reduction.is_none());
        for _ in 0..64 {
            assert!(trapezoidal.advance() && fallback.advance());
            assert_eq!(trapezoidal.solution, fallback.solution);
        }

        // An ideal square-wave edge can impose a discontinuous capacitor voltage.
        circuit.nodes = vec![
            node(Part::SquareRail, A),
            node(Part::Capacitor, A),
            node(Part::Ground, B),
        ];
        let mut fallback = solve(&circuit);
        assert!(fallback.exact.is_none());
        assert!(fallback.advance());
        assert_eq!(fallback.sample().voltage(A), Some(5.0));
    }

    #[test]
    fn exact_rc_rl_integrates_multiple_sine_sources_across_a_switch() {
        use std::f64::consts::TAU;

        let sources = [(4_000.0, 2.0, 30.0, 1.0), (11_000.0, 3.0, 120.0, -0.5)];
        for part in [Part::Capacitor, Part::Inductor] {
            let capacitor = part == Part::Capacitor;
            let mut circuit = series(Part::AcVoltage, part);
            circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
            let mid = Point(-80, 80);
            circuit.nodes[0].rotation = 0;
            circuit.nodes[0]
                .analog
                .set_geometry(Part::AcVoltage, &[A, mid]);
            let mut second = node(Part::AcVoltage, A);
            second.analog.set_geometry(Part::AcVoltage, &[mid, C]);
            circuit.nodes.push(second);
            for (index, (frequency, amplitude, phase, bias)) in [0, 5].into_iter().zip(sources) {
                let source = &mut circuit.nodes[index].analog;
                source.set_frequency(frequency);
                source.set_value(Part::AcVoltage, amplitude);
                source.set_extra(Part::AcVoltage, 0, bias);
                source.set_extra(Part::AcVoltage, 1, phase);
            }
            let initial = if capacitor { 0.5 } else { 0.0005 };
            let value = 0.01;
            circuit.nodes[2].analog.set_value(part, value);
            circuit.nodes[2].analog.set_extra(part, 0, initial);
            circuit.nodes[2].analog.set_series_resistance(0.0);
            let mut switch = node(Part::Switch, A);
            switch.analog.set_value(Part::Switch, 1000.0);
            circuit.nodes.push(switch);

            let mut solver = solve(&circuit);
            let mut resistance = 1000.0;
            let mut initial = initial;
            let mut start_time = 0.0;
            let mut previous = initial;
            for step in 0..200 {
                if step == 47 {
                    circuit.nodes[6].initial = 1;
                    start_time = solver.time;
                    initial = previous;
                    resistance = 500.0;
                    solver = solver.after_switch(&circuit);
                }
                assert!(solver.advance());
                assert!(solver.exact.is_some());
                let time = solver.time;
                let (tau, scale) = if capacitor {
                    (resistance * value * 1e-6, 1.0)
                } else {
                    (value / resistance, resistance.recip())
                };
                let particular = |time: f64| {
                    sources
                        .iter()
                        .map(|&(frequency, amplitude, phase, bias)| {
                            let omega = TAU * frequency;
                            let lag = (omega * tau).atan();
                            let magnitude = amplitude / 1.0_f64.hypot(omega * tau);
                            bias + magnitude * (omega * time + TAU * phase / 360.0 - lag).sin()
                        })
                        .sum::<f64>()
                        * scale
                };
                let expected = particular(time)
                    + (initial - particular(start_time)) * (-(time - start_time) / tau).exp();
                let source = sources
                    .iter()
                    .map(|&(f, a, p, b)| b + a * (TAU * (f * time + p / 360.0)).sin())
                    .sum::<f64>();
                let sample = solver.sample();
                let actual = if capacitor {
                    sample.voltage(B).unwrap()
                } else {
                    sample.currents[2].unwrap()
                };
                approx(actual, expected, 3e-13 * scale);
                approx(sample.voltage(A).unwrap(), source, 3e-13);
                let current = if capacitor {
                    (source - expected) / resistance
                } else {
                    expected
                };
                approx(sample.currents[2].unwrap(), current, 5e-16);
                previous = expected;
            }
        }
    }

    #[test]
    fn exact_rl_resolves_small_sinusoidal_increments_with_no_resistance() {
        let mut circuit = Circuit::analog_circuit();
        circuit.analog = Some(Settings {
            step_ns: 100,
            integration: Integration::ExactRcRl,
        });
        let mut source = node(Part::AcRail, A);
        let frequency = 0.1;
        source.analog.set_frequency(frequency);
        let mut inductor = node(Part::Inductor, A);
        inductor.analog.set_series_resistance(0.0);
        circuit.nodes = vec![source, inductor, node(Part::Ground, B)];
        let mut solver = solve(&circuit);
        let omega = std::f64::consts::TAU * frequency;
        for _ in 0..32 {
            assert!(solver.advance());
            assert!(solver.exact.is_some());
            let expected = 10.0 / omega * (omega * solver.time * 0.5).sin().powi(2);
            approx(
                solver.sample().currents[1].unwrap(),
                expected,
                16.0 * f64::EPSILON * expected,
            );
        }
    }

    #[test]
    fn exact_rc_accepts_linear_voltage_controlled_sources() {
        let output = Point(240, 0);
        let ground = Point(320, 0);
        for kind in [Part::Vcvs, Part::Vccs] {
            let mut circuit = Circuit::analog_circuit();
            circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
            let mut device = node(kind, A);
            let mut resistor = node(Part::Resistor, C);
            resistor.analog.set_value(Part::Resistor, 100.0);
            let mut capacitor = node(Part::Capacitor, output);
            capacitor.analog.set_value(Part::Capacitor, 0.01);
            if kind == Part::Vcvs {
                device.analog.set_geometry(kind, &[A, B, C, ground]);
                device.analog.set_value(kind, 2.0);
            } else {
                device.analog.set_geometry(kind, &[A, B, output, ground]);
                device.analog.set_value(kind, -0.02);
                resistor
                    .analog
                    .set_geometry(Part::Resistor, &[Point(80, 0), Point(160, 0)]);
            }
            circuit.nodes = vec![
                node(Part::DcRail, A),
                device,
                resistor,
                capacitor,
                node(Part::Ground, B),
                node(Part::Ground, ground),
            ];
            let mut solver = solve(&circuit);
            for _ in 0..10 {
                assert!(solver.advance());
                assert!(solver.exact.is_some());
                let decay = (-solver.time / 1e-6).exp();
                approx(
                    solver.sample().voltage(output).unwrap(),
                    10.0 * (1.0 - decay),
                    2e-14,
                );
                approx(solver.sample().currents[3].unwrap(), 0.1 * decay, 2e-16);
            }
        }
    }

    #[test]
    fn exact_rl_integrates_periodic_ramps_and_pulses_over_many_edges() {
        let frequency = 1e6;
        let phase = 0.2;
        for kind in [
            Part::SquareVoltage,
            Part::SquareRail,
            Part::PulseVoltage,
            Part::Clock,
            Part::TriangleVoltage,
            Part::SawVoltage,
        ] {
            for step_ns in [1750, 10_000_000] {
                let mut circuit = Circuit::analog_circuit();
                circuit.analog = Some(Settings {
                    step_ns,
                    integration: Integration::ExactRcRl,
                });
                let mut source = node(kind, A);
                if kind.terminals() == 2 {
                    source.analog.set_geometry(kind, &[A, B]);
                }
                source.analog.set_value(kind, 5.0);
                source.analog.set_frequency(frequency);
                source.analog.set_extra(kind, 0, 0.0);
                source.analog.set_extra(kind, 1, phase * 360.0);
                source.analog.set_extra(kind, 2, 30.0);
                source.analog.set_extra(kind, 3, 0.1);
                let mut inductor = node(Part::Inductor, A);
                inductor.analog.set_series_resistance(0.0);
                circuit.nodes = vec![source, inductor, node(Part::Ground, B)];
                let primitive = |cycles: f64| {
                    let p = cycles.fract();
                    match kind {
                        Part::SawVoltage => p * (p - 1.0),
                        Part::TriangleVoltage => p.min(1.0 - p) * (2.0 * p - 1.0),
                        _ => {
                            let high = if p <= 0.05 {
                                0.5 * p + 5.0 * p * p
                            } else if p <= 0.25 {
                                p - 0.0125
                            } else if p <= 0.35 {
                                let x = p - 0.25;
                                0.2375 + x - 5.0 * x * x
                            } else {
                                0.2875 + 5.0 * (p - 0.95).max(0.0).powi(2)
                            };
                            let integral = 0.3 * cycles.floor() + high;
                            if kind == Part::PulseVoltage {
                                integral
                            } else {
                                2.0 * integral - cycles
                            }
                        }
                    }
                };
                let mut solver = solve(&circuit);
                for _ in 0..12 {
                    assert!(solver.advance());
                    assert!(solver.exact.is_some(), "{kind:?}");
                    let expected = (primitive(phase + frequency * solver.time) - primitive(phase))
                        * 5.0
                        / frequency;
                    approx(solver.sample().currents[1].unwrap(), expected, 2e-15);
                }
            }
        }
    }

    #[test]
    fn exact_rc_matches_a_damped_sawtooth_ramp_before_and_after_wrap() {
        let mut circuit = series(Part::SawVoltage, Part::Capacitor);
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        circuit.nodes[0].analog.set_frequency(80_000.0);
        circuit.nodes[2].analog.set_value(Part::Capacitor, 0.001);
        let tau = 1e-6;
        let period = 12.5e-6;
        let ramp = |initial: f64, elapsed: f64| {
            let slope = 10.0 / period;
            -5.0 + slope * (elapsed - tau) + (initial + 5.0 + slope * tau) * (-elapsed / tau).exp()
        };
        let mut solver = solve(&circuit);
        for step in 0..24 {
            if step == 6 {
                solver = solver.after_switch(&circuit);
            }
            assert!(solver.advance());
            assert!(solver.exact.is_some());
            let wraps = (solver.time / period).floor();
            let initial = ramp(0.0, period) * (-(-wraps * period / tau).exp_m1())
                / (-(-period / tau).exp_m1());
            let expected = ramp(initial, solver.time - wraps * period);
            approx(solver.sample().voltage(B).unwrap(), expected, 2e-13);
        }
    }

    #[test]
    fn exact_linear_network_preserves_lc_voltage_current_and_energy() {
        let mut circuit = Circuit::analog_circuit();
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut capacitor = node(Part::Capacitor, A);
        capacitor.analog.set_value(Part::Capacitor, 1.0);
        capacitor.analog.set_extra(Part::Capacitor, 0, 1.0);
        let mut inductor = node(Part::Inductor, A);
        inductor.analog.set_value(Part::Inductor, 1e-6);
        inductor.analog.set_series_resistance(0.0);
        circuit.nodes = vec![capacitor, inductor, node(Part::Ground, B)];
        let mut solver = solve(&circuit);
        for step in 0..1024 {
            if step == 37 {
                solver = solver.after_switch(&circuit);
            }
            assert!(solver.advance());
            assert!(solver.exact.is_some());
            let sample = solver.sample();
            let voltage = sample.voltage(A).unwrap();
            let current = sample.currents[1].unwrap();
            let (sine, cosine) = ((step + 1) as f64 * 5.0).sin_cos();
            approx(voltage, cosine, 2e-12);
            approx(current, sine, 2e-12);
            approx(voltage * voltage + current * current, 1.0, 2e-12);
            approx(sample.currents[0].unwrap(), -current, 2e-14);
        }
    }

    #[test]
    fn exact_linear_network_matches_critically_damped_and_sine_driven_rlc() {
        for sinusoidal in [false, true] {
            let mut circuit = Circuit::analog_circuit();
            circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
            let kind = if sinusoidal {
                Part::AcRail
            } else {
                Part::DcRail
            };
            let mut source = node(kind, A);
            let frequency = 1e6 / std::f64::consts::TAU;
            let phase = 0.37;
            source.analog.set_frequency(frequency);
            source
                .analog
                .set_extra(kind, 1, phase * 360.0 / std::f64::consts::TAU);
            let mut resistor = node(Part::Resistor, A);
            resistor
                .analog
                .set_value(Part::Resistor, if sinusoidal { 1.0 } else { 1.5 });
            let mut inductor = node(Part::Inductor, B);
            inductor.analog.set_value(Part::Inductor, 1e-6);
            inductor
                .analog
                .set_series_resistance(if sinusoidal { 0.0 } else { 0.25 });
            let mut capacitor = node(Part::Capacitor, C);
            capacitor.analog.set_value(Part::Capacitor, 1.0);
            capacitor
                .analog
                .set_series_resistance(if sinusoidal { 0.0 } else { 0.25 });
            if sinusoidal {
                inductor
                    .analog
                    .set_extra(Part::Inductor, 0, 5.0 * phase.sin());
                capacitor
                    .analog
                    .set_extra(Part::Capacitor, 0, -5.0 * phase.cos());
            }
            circuit.nodes = vec![
                source,
                resistor,
                inductor,
                capacitor,
                node(Part::Ground, Point(240, 0)),
            ];
            let mut solver = solve(&circuit);
            for step in 0..128 {
                if step == 11 {
                    solver = solver.after_switch(&circuit);
                }
                assert!(solver.advance());
                assert!(solver.exact.is_some());
                let elapsed = solver.time * 1e6;
                let (voltage, current) = if sinusoidal {
                    let (sine, cosine) = (elapsed + phase).sin_cos();
                    (-5.0 * cosine, 5.0 * sine)
                } else {
                    let decay = (-elapsed).exp();
                    (5.0 * (1.0 - (1.0 + elapsed) * decay), 5.0 * elapsed * decay)
                };
                let sample = solver.sample();
                let reported_voltage = voltage + if sinusoidal { 0.0 } else { 0.25 * current };
                approx(sample.voltage(C).unwrap(), reported_voltage, 5e-12);
                approx(sample.currents[2].unwrap(), current, 5e-12);
                approx(sample.currents[3].unwrap(), current, 5e-12);
            }
        }
    }

    #[test]
    fn hybrid_parallel_capacitors_share_voltage_and_split_current() {
        let mut circuit = series(Part::DcVoltage, Part::Capacitor);
        circuit.nodes.truncate(2);
        let count = 20;
        for index in 0..count {
            let sign = if index % 2 == 0 { 1.0 } else { -1.0 };
            let mut capacitor = node(Part::Capacitor, A);
            let pins = if sign > 0.0 { [B, C] } else { [C, B] };
            capacitor.analog.set_geometry(Part::Capacitor, &pins);
            capacitor.analog.set_value(Part::Capacitor, 0.0002);
            capacitor.analog.set_extra(Part::Capacitor, 0, sign * 0.3);
            circuit.nodes.push(capacitor);
        }
        circuit
            .nodes
            .extend([node(Part::Ground, C), node(Part::Ground, Point(0, 80))]);
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut solver = solve(&circuit);
        assert!(solver.exact.is_some());
        for _ in 0..24 {
            assert!(solver.advance());
            let sample = solver.sample();
            let voltage = 5.0 - 4.7 * (-sample.time / 4e-6).exp();
            approx(sample.voltage(B).unwrap(), voltage, 5e-14);
            let share = (5.0 - voltage) / (1000.0 * f64::from(count));
            for index in 0..count as usize {
                let sign = if index % 2 == 0 { 1.0 } else { -1.0 };
                approx(sample.currents[index + 2].unwrap(), sign * share, 1e-16);
            }
        }
        assert!(solver.factor.is_none());
    }

    #[test]
    fn hybrid_parallel_capacitors_take_a_numerical_step_for_incompatible_charge() {
        let mut circuit = series(Part::DcVoltage, Part::Capacitor);
        let mut charged = node(Part::Capacitor, B);
        charged.analog.set_extra(Part::Capacitor, 0, 2.0);
        circuit.nodes.push(charged);
        let mut numerical = solve(&circuit);
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut hybrid = solve(&circuit);
        assert!(hybrid.exact.is_some());
        assert!(hybrid.advance() && numerical.advance());
        let first = hybrid.sample().voltage(B).unwrap();
        approx(first, numerical.sample().voltage(B).unwrap(), 1e-14);
        assert!(hybrid.factor.is_some());
        assert!(hybrid.advance());
        let expected = 5.0 + (first - 5.0) * (-hybrid.settings.step() / 0.02).exp();
        approx(hybrid.sample().voltage(B).unwrap(), expected, 1e-14);
    }

    #[test]
    fn hybrid_capacitors_directly_across_an_ideal_source_report_analytic_current() {
        let mut circuit = Circuit::analog_circuit();
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut source = node(Part::AcRail, A);
        source.analog.set_frequency(40_000.0);
        let mut reversed = node(Part::Capacitor, A);
        reversed.analog.set_geometry(Part::Capacitor, &[B, A]);
        circuit.nodes = vec![
            source,
            node(Part::Capacitor, A),
            reversed,
            node(Part::Ground, B),
        ];
        let mut solver = solve(&circuit);
        for step in 0..18 {
            if step == 9 {
                solver = solver.after_switch(&circuit);
            }
            assert!(solver.advance());
            assert!(solver.exact.is_some() && solver.factor.is_none());
            let sample = solver.sample();
            let omega = std::f64::consts::TAU * 40_000.0;
            let (sine, cosine) = (omega * sample.time).sin_cos();
            let current = 5e-5 * omega * cosine;
            approx(sample.voltage(A).unwrap(), 5.0 * sine, 5e-14);
            approx(sample.currents[1].unwrap(), current, 1e-13);
            approx(sample.currents[2].unwrap(), -current, 1e-13);
            approx(sample.currents[0].unwrap(), -2.0 * current, 2e-13);
        }
    }

    #[test]
    fn hybrid_direct_dc_capacitor_preserves_the_numerical_startup_impulse() {
        let mut circuit = Circuit::analog_circuit();
        circuit.nodes = vec![
            node(Part::DcRail, A),
            node(Part::Capacitor, A),
            node(Part::Ground, B),
        ];
        let mut numerical = solve(&circuit);
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut hybrid = solve(&circuit);
        assert!(hybrid.exact.is_some());
        assert!(hybrid.advance() && numerical.advance());
        assert_eq!(hybrid.sample().currents, numerical.sample().currents);
        assert!(hybrid.sample().currents[1].unwrap() > 0.0);
        assert!(hybrid.advance());
        assert_eq!(hybrid.sample().currents[1], Some(0.0));
        assert_eq!(hybrid.sample().currents[0], Some(0.0));
        assert_eq!(hybrid.sample().voltage(A), Some(5.0));
    }

    #[test]
    fn exact_linear_network_integrates_off_grid_pulse_edges_in_coupled_rlc() {
        let mut circuit = Circuit::analog_circuit();
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let frequency = 86_000.0;
        let period = 1.0 / frequency;
        let rise = 0.8e-6;
        let duty = 0.3;
        let mut pulse = node(Part::PulseVoltage, A);
        pulse
            .analog
            .set_geometry(Part::PulseVoltage, &[A, Point(240, 0)]);
        pulse.analog.set_frequency(frequency);
        pulse.analog.set_extra(Part::PulseVoltage, 2, duty * 100.0);
        pulse.analog.set_extra(Part::PulseVoltage, 3, rise * 1e6);
        let mut resistor = node(Part::Resistor, A);
        resistor.analog.set_value(Part::Resistor, 2.0);
        let mut inductor = node(Part::Inductor, B);
        inductor.analog.set_value(Part::Inductor, 1e-6);
        inductor.analog.set_series_resistance(0.0);
        let mut capacitor = node(Part::Capacitor, C);
        capacitor.analog.set_value(Part::Capacitor, 1.0);
        circuit.nodes = vec![
            pulse,
            resistor,
            inductor,
            capacitor,
            node(Part::Ground, Point(240, 0)),
        ];
        let mut solver = solve(&circuit);

        for step in 0..64 {
            if step == 17 {
                solver = solver.after_switch(&circuit);
            }
            assert!(solver.advance());
            assert!(solver.exact.is_some());
            let sample = solver.sample();
            let response = |edge: f64| {
                let time = (sample.time - edge).max(0.0);
                let z = time * 1e6;
                let decay = (-z).exp();
                [
                    1.0 - (1.0 + z) * decay,
                    z * decay,
                    time - 2e-6 + (time + 2e-6) * decay,
                ]
            };
            // Superposition of the initial half-height step and the slope
            // changes of a trapezoidal pulse. The ramp response is the
            // integral of the critically damped step response.
            let [voltage_step, current_step, ramp] = response(0.0);
            let slope = 5.0 / rise;
            let mut voltage = 2.5 * voltage_step + slope * ramp;
            let mut current = 2.5 * current_step + slope * 1e-6 * voltage_step;
            for index in 0..=(sample.time / period).floor() as usize {
                let origin = index as f64 * period;
                for (offset, sign) in [
                    (0.5 * rise, -1.0),
                    (duty * period - 0.5 * rise, -1.0),
                    (duty * period + 0.5 * rise, 1.0),
                    (period - 0.5 * rise, 1.0),
                ] {
                    let [step, _, ramp] = response(origin + offset);
                    voltage += sign * slope * ramp;
                    current += sign * slope * 1e-6 * step;
                }
            }
            approx(sample.voltage(C).unwrap(), voltage, 1e-10);
            approx(sample.currents[2].unwrap(), current, 1e-11);
        }
    }

    #[test]
    fn exact_coupled_rlc_superposes_sine_and_triangle_sources() {
        let mut circuit = Circuit::analog_circuit();
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let ground = Point(240, 0);
        let between = Point(0, 80);
        let mut sine = node(Part::AcVoltage, A);
        sine.analog.set_geometry(Part::AcVoltage, &[A, between]);
        sine.analog.set_frequency(31_000.0);
        let mut triangle = node(Part::TriangleVoltage, A);
        triangle
            .analog
            .set_geometry(Part::TriangleVoltage, &[between, ground]);
        triangle.analog.set_frequency(86_000.0);
        let mut resistor = node(Part::Resistor, A);
        resistor.analog.set_value(Part::Resistor, 2.0);
        let mut inductor = node(Part::Inductor, B);
        inductor.analog.set_value(Part::Inductor, 1e-6);
        inductor.analog.set_series_resistance(0.0);
        let mut capacitor = node(Part::Capacitor, C);
        capacitor.analog.set_value(Part::Capacitor, 1.0);
        circuit.nodes = vec![
            sine,
            triangle,
            resistor,
            inductor,
            capacitor,
            node(Part::Ground, ground),
        ];
        let mut combined = solve(&circuit);
        let mut single = [Part::AcVoltage, Part::TriangleVoltage].map(|part| {
            let mut circuit = circuit.clone();
            let disabled = circuit
                .nodes
                .iter_mut()
                .find(|node| node.kind == Kind::Analog(part))
                .unwrap();
            disabled.analog.set_value(part, 0.0);
            solve(&circuit)
        });
        for _ in 0..64 {
            assert!(combined.advance() && combined.exact.is_some());
            let spectra = single.each_mut().map(|solver| {
                assert!(solver.advance() && solver.exact.is_some());
                solver.sample()
            });
            let sample = combined.sample();
            for point in [A, B, C, between] {
                let sum = spectra
                    .iter()
                    .map(|component| component.voltage(point).unwrap())
                    .sum();
                approx(sample.voltage(point).unwrap(), sum, 4e-14);
            }
            let sum = spectra
                .iter()
                .map(|component| component.currents[3].unwrap())
                .sum();
            approx(sample.currents[3].unwrap(), sum, 4e-14);
        }
    }

    #[test]
    fn exact_linear_network_preserves_a_three_capacitor_ladders_common_mode() {
        let mut circuit = Circuit::analog_circuit();
        circuit.analog = Some(Settings {
            step_ns: 100,
            integration: Integration::ExactRcRl,
        });
        for point in [A, B] {
            let mut resistor = node(Part::Resistor, point);
            resistor.analog.set_value(Part::Resistor, 1.0);
            circuit.nodes.push(resistor);
        }
        for (point, initial) in [(A, 2.25), (B, 0.5), (C, 0.25)] {
            let mut capacitor = node(Part::Capacitor, point);
            capacitor.rotation = 3;
            capacitor.analog.set_value(Part::Capacitor, 1.0);
            capacitor.analog.set_extra(Part::Capacitor, 0, initial);
            circuit.nodes.push(capacitor);
            circuit
                .nodes
                .push(node(Part::Ground, point.add(Point(0, 80))));
        }
        let mut solver = solve(&circuit);
        for _ in 0..128 {
            assert!(solver.advance());
            assert!(solver.exact.is_some());
            let slow = (-solver.time * 1e6).exp();
            let fast = (-solver.time * 3e6).exp();
            let sample = solver.sample();
            approx(sample.voltage(A).unwrap(), 1.0 + slow + 0.25 * fast, 1e-14);
            approx(sample.voltage(B).unwrap(), 1.0 - 0.50 * fast, 1e-14);
            approx(sample.voltage(C).unwrap(), 1.0 - slow + 0.25 * fast, 1e-14);
        }
    }

    #[test]
    fn exact_linear_modes_check_polarized_capacitor_reverse_voltage() {
        for coupled in [false, true] {
            let mut circuit = Circuit::analog_circuit();
            circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
            let mut capacitor = node(Part::PolarCapacitor, A);
            capacitor.analog.set_value(Part::PolarCapacitor, 1.0);
            capacitor.analog.set_extra(Part::PolarCapacitor, 0, -2.0);
            capacitor.analog.set_extra(Part::PolarCapacitor, 1, 0.1);
            circuit.nodes = vec![capacitor, node(Part::Ground, B)];
            if coupled {
                let mut inductor = node(Part::Inductor, A);
                inductor.analog.set_value(Part::Inductor, 1e-6);
                inductor.analog.set_series_resistance(0.0);
                circuit.nodes.push(inductor);
            }
            let mut solver = solve(&circuit);
            assert!(solver.exact.is_some());
            assert!(!solver.advance());
            assert_eq!(solver.sample().error, Some(CAPACITOR_REVERSE_VOLTAGE));
        }
    }

    #[test]
    fn solves_current_source_and_nonlinear_diode() {
        let mut circuit = series(Part::DcVoltage, Part::Diode);
        let mut solver = solve(&circuit);
        assert!(solver.advance(), "{:?}", solver.sample().error);
        let sample = solver.sample();
        let voltage = sample.voltage(B).unwrap();
        assert!((0.50..0.55).contains(&voltage), "{voltage}");
        approx(sample.currents[2].unwrap(), (5.0 - voltage) / 1000.0, 1e-9);

        circuit.nodes[0] = node(Part::Current, B);
        circuit.nodes.remove(1);
        circuit.nodes[1] = node(Part::Resistor, B);
        let mut solver = solve(&circuit);
        assert!(solver.advance());
        approx(solver.sample().voltage(B).unwrap(), -10.0, 1e-9);
    }

    #[test]
    fn reduced_newton_preserves_nonlinear_waveforms_and_switch_history() {
        let mut circuit = Circuit::analog_circuit();
        let point = |stage| Point(stage * 80, 0);
        let mut drive = node(Part::AcRail, A);
        drive.analog.set_frequency(800.0);
        circuit.nodes.push(drive);
        for stage in 0..16 {
            let mut resistor = node(Part::Resistor, point(stage));
            resistor.analog.set_value(Part::Resistor, 100.0);
            let mut capacitor = node(Part::Capacitor, point(stage + 1));
            capacitor.rotation = 3;
            capacitor.analog.set_value(Part::Capacitor, 0.01);
            circuit.nodes.extend([
                resistor,
                capacitor,
                node(Part::Ground, point(stage + 1).add(Point(0, 80))),
            ]);
        }
        let gate = Point(80, -80);
        let control = Point(0, -80);
        let ground = Point(160, 80);
        let mut oscillator = node(Part::SquareRail, control);
        oscillator.analog.set_frequency(4_000.0);
        oscillator.analog.set_value(Part::SquareRail, 2.5);
        oscillator.analog.set_extra(Part::SquareRail, 0, 2.5);
        let mut buffer = node(Part::DelayBuffer, A);
        buffer
            .analog
            .set_geometry(Part::DelayBuffer, &[control, gate]);
        buffer.analog.set_value(Part::DelayBuffer, 20.0);
        let mut mosfet = node(Part::Nmos, A);
        mosfet.analog.set_geometry(Part::Nmos, &[gate, C, ground]);
        let mut zener = node(Part::Zener, B);
        zener.rotation = 3;
        zener.analog.set_value(Part::Zener, 2.0);
        let mut switch = node(Part::Switch, A);
        switch.analog.set_value(Part::Switch, 100.0);
        circuit
            .nodes
            .extend([oscillator, buffer, mosfet, zener, switch]);
        let mut full = solve(&circuit);
        let hybrid_settings = Settings {
            integration: Integration::ExactRcRl,
            ..circuit.analog.unwrap()
        };
        let mut reduced = Solver::new(&circuit, hybrid_settings);
        assert!(reduced.newton_reduction.is_some());
        let mut gates = (false, false);
        let mut accepted = 0;
        for step in 0..192 {
            if step == 63 {
                circuit.nodes.last_mut().unwrap().initial = 1;
                accepted += reduced.reduced_newton_steps;
                full = full.after_switch(&circuit);
                reduced = reduced.after_switch(&circuit);
            }
            assert!(
                full.advance() && reduced.advance(),
                "{step}: {:?} {:?}",
                full.error,
                reduced.error
            );
            let reference = full.sample();
            let sample = reduced.sample();
            assert_eq!(sample.time, reference.time);
            for point in [A, B, C, gate, point(15)] {
                approx(
                    sample.voltage(point).unwrap(),
                    reference.voltage(point).unwrap(),
                    1e-8,
                );
            }
            for (current, expected) in sample.currents.iter().zip(reference.currents) {
                if let (Some(current), Some(expected)) = (current, expected) {
                    approx(*current, expected, 1e-9);
                } else {
                    assert_eq!(*current, expected);
                }
            }
            let high = sample.voltage(gate).unwrap() > 2.5;
            gates.0 |= high;
            gates.1 |= !high;
        }
        assert!(gates.0 && gates.1);
        assert!(accepted + reduced.reduced_newton_steps > 180);
    }

    #[test]
    fn reduced_newton_keeps_amplifier_feedback_through_saturation() {
        let mut circuit = Circuit::analog_circuit();
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut source = node(Part::SquareRail, A);
        source.analog.set_value(Part::SquareRail, 7.5);
        source.analog.set_frequency(20_000.0);
        source.analog.set_extra(Part::SquareRail, 0, 12.5);
        let mut amplifier = node(Part::OpAmp, A);
        amplifier.analog.set_geometry(Part::OpAmp, &[C, A, C]);
        circuit.nodes.extend([source, amplifier]);
        for stage in 0..12 {
            let at = C.add(Point(stage * 80, 0));
            let load = at.add(Point(80, 0));
            let mut capacitor = node(Part::Capacitor, load);
            capacitor.rotation = 3;
            circuit.nodes.extend([
                node(Part::Resistor, at),
                capacitor,
                node(Part::Ground, load.add(Point(0, 80))),
            ]);
        }
        let mut solver = solve(&circuit);
        assert!(solver.newton_reduction.is_some());
        let saturated = (15.0 + 1e-4 * (20.0 - 15.0 / 100000.0)) / (1.0 + 1e-4);
        for index in 0..80 {
            let input = solver.branches[0]
                .as_ref()
                .unwrap()
                .source_voltage(solver.time);
            assert!(solver.advance(), "{index}: {:?}", solver.error);
            let expected = if input > 15.0 {
                saturated
            } else {
                5.0 * 100000.0 / 100001.0
            };
            approx(solver.sample().voltage(C).unwrap(), expected, 1e-10);
        }
        assert_eq!(solver.reduced_newton_steps, 80);
        assert!(solver.newton_reduction.as_ref().unwrap().port_factor_reuses >= 60);
    }

    #[test]
    fn diode_reduction_matches_transient_voltages_and_currents_across_switch_events() {
        for load in [Part::Diode, Part::Led] {
            for integration in [Integration::Trapezoidal, Integration::BackwardEuler] {
                let mut circuit = series(Part::SquareVoltage, load);
                circuit.analog.as_mut().unwrap().integration = integration;
                circuit.nodes[0].analog.set_frequency(5_000.0);
                let feed = Point(-80, 0);
                circuit.nodes[0].rotation = 0;
                circuit.nodes[0]
                    .analog
                    .set_geometry(Part::SquareVoltage, &[feed, Point(0, 80)]);
                let mut switch = node(Part::Switch, feed);
                switch.initial = 1;
                circuit.nodes.push(switch);
                let mut capacitor = node(Part::Capacitor, B);
                capacitor.analog.set_value(Part::Capacitor, 0.02);
                capacitor.analog.set_extra(Part::Capacitor, 0, -0.3);
                circuit.nodes.push(capacitor);

                let mut reference = solve(&circuit);
                let mut reduced =
                    Solver::experimental_diode_reduction(&circuit, circuit.analog.unwrap());
                assert!(reduced.diode_reduction.is_some());
                let mut forward = false;
                let mut reverse = false;
                for step in 0..240 {
                    if step == 73 || step == 116 {
                        circuit.nodes[5].initial ^= 1;
                        reference = reference.after_switch(&circuit);
                        reduced = reduced.after_switch(&circuit);
                        assert!(reduced.diode_reduction.is_some());
                    }
                    assert!(reference.advance(), "{:?}", reference.error);
                    assert!(reduced.advance(), "{:?}", reduced.error);
                    let expected = reference.sample_with_flow(false);
                    let actual = reduced.sample_with_flow(false);
                    assert_eq!(actual.time, expected.time);
                    for point in [feed, A, B, C] {
                        approx(
                            actual.voltage(point).unwrap(),
                            expected.voltage(point).unwrap(),
                            1e-8,
                        );
                    }
                    for (actual, expected) in actual.currents.iter().zip(expected.currents) {
                        match (*actual, expected) {
                            (Some(actual), Some(expected)) => approx(actual, expected, 1e-10),
                            (actual, expected) => assert_eq!(actual, expected),
                        }
                    }
                    let diode_current = actual.currents[2].unwrap();
                    forward |= diode_current > 0.0;
                    reverse |= diode_current < 0.0;
                    approx(
                        actual.currents[1].unwrap(),
                        diode_current + actual.currents[6].unwrap(),
                        1e-11,
                    );
                }
                assert!(forward && reverse);
            }
        }
    }

    #[test]
    fn diode_reduction_defers_to_newton_for_singular_open_port_or_multiple_junctions() {
        let mut circuit = series(Part::DcVoltage, Part::Diode);
        circuit.nodes.push(node(Part::Led, B));
        let mut solver = Solver::experimental_diode_reduction(&circuit, circuit.analog.unwrap());
        assert!(solver.diode_reduction.is_none());
        assert!(solver.advance());

        circuit.nodes.pop();
        circuit.nodes[1] = node(Part::Current, A);
        let mut solver = Solver::experimental_diode_reduction(&circuit, circuit.analog.unwrap());
        assert!(solver.diode_reduction.is_none());
        assert!(solver.advance());
        approx(solver.sample().currents[2].unwrap(), 0.01, 1e-10);
    }

    #[test]
    fn switch_preserves_scope_history_and_records_static_changes_immediately() {
        for load in [Part::Resistor, Part::Capacitor] {
            let mut circuit = series(Part::DcVoltage, load);
            circuit.nodes[1] = node(Part::Switch, A);
            let mut solver = solve(&circuit);
            assert_eq!(solver.active(), load == Part::Capacitor);
            solver.add_trace(TraceChannel {
                target: TraceTarget::Voltage(B),
                label: "B".into(),
            });
            for _ in 0..8 {
                assert!(solver.advance());
            }
            let open = solver.sample();
            assert_eq!(open.voltage(B), Some(0.0));
            circuit.nodes[1].initial = 1;
            let mut closed = solver.after_switch(&circuit);
            assert!(closed.advance());
            let closed = closed.sample();
            assert!(closed.time > open.time);
            approx(closed.voltage(B).unwrap(), 5.0, 1e-9);
            assert_eq!(closed.switches[1], Some(1));

            if load == Part::Resistor {
                assert_eq!(closed.trace.len(), open.trace.len() + 1);
                assert!(
                    closed
                        .trace
                        .iter()
                        .take(open.trace.len())
                        .eq(open.trace.iter())
                );
                let reading = closed.trace.back().unwrap();
                assert_eq!(reading.time, closed.time);
                approx(reading.values[0].unwrap(), 5.0, 1e-9);
            } else {
                assert_eq!(closed.trace, open.trace);
            }
        }
    }

    #[test]
    fn scope_aligns_channels_without_backfilling_and_reuses_empty_slots() {
        let circuit = series(Part::DcVoltage, Part::Resistor);
        let mut solver = solve(&circuit);
        assert!(solver.advance());
        let channel = |target| TraceChannel {
            target,
            label: String::new(),
        };
        solver.add_trace(channel(TraceTarget::Voltage(B)));
        for _ in 0..8 {
            assert!(solver.advance());
        }
        solver.add_trace(channel(TraceTarget::Current(2)));
        solver.add_trace(channel(TraceTarget::Current(2)));
        let before = solver.sample();
        assert_eq!(before.trace_channels.iter().flatten().count(), 2);
        assert_eq!(
            before.trace.front().unwrap().values,
            [Some(2.5), None, None, None]
        );
        let last = before.trace.back().unwrap();
        approx(last.values[0].unwrap(), 2.5, 1e-9);
        approx(last.values[1].unwrap(), 0.0025, 1e-12);
        assert_eq!(last.time, before.time);

        solver.remove_trace(0);
        solver.add_trace(channel(TraceTarget::Voltage(A)));
        let after = solver.sample();
        assert_eq!(after.trace.front().unwrap().values[0], None);
        assert_eq!(after.trace.back().unwrap().values[0], Some(5.0));
        for _ in 0..(TRACE_SAMPLES * 5) {
            assert!(solver.advance());
        }
        let bounded = solver.sample();
        assert_eq!(bounded.trace.len(), TRACE_SAMPLES);
        assert!(bounded.trace[1].time > bounded.trace[0].time);
    }

    #[test]
    fn generator_waveforms_have_expected_phase_levels_and_ground_reference() {
        let cases = [
            (Part::DcRail, [5.0; 4]),
            (Part::VariableRail, [5.0; 4]),
            (Part::AcRail, [0.0, 5.0, 0.0, -5.0]),
            (Part::SquareVoltage, [5.0, 5.0, -5.0, -5.0]),
            (Part::SquareRail, [5.0, 5.0, -5.0, -5.0]),
            (Part::TriangleVoltage, [-5.0, 0.0, 5.0, 0.0]),
            (Part::SawVoltage, [-5.0, -2.5, 0.0, 2.5]),
            (Part::PulseVoltage, [5.0, 5.0, 0.0, 0.0]),
        ];
        for (kind, expected) in cases {
            let mut circuit = Circuit::analog_circuit();
            circuit.analog.as_mut().unwrap().step_ns = 2_500_000;
            let mut supply = node(kind, A);
            if kind.periodic() {
                supply.analog.set_frequency(100.0);
                supply.analog.set_extra(kind, 2, 40.0);
            }
            circuit.nodes = vec![supply, node(Part::Resistor, A), node(Part::Ground, B)];
            let mut solver = solve(&circuit);
            for voltage in expected {
                assert!(solver.advance(), "{kind:?} {:?}", solver.sample().error);
                let sample = solver.sample();
                approx(sample.voltage(A).unwrap(), voltage, 1e-9);
                approx(sample.currents[1].unwrap(), voltage / 1000.0, 1e-10);
            }
        }
        let mut circuit = Circuit::analog_circuit();
        circuit.analog.as_mut().unwrap().step_ns = 1_000_000;
        let mut sweep = node(Part::Sweep, A);
        for (i, value) in [10.0, 20.0, 0.01, 0.0, 1.0].into_iter().enumerate() {
            sweep.analog.set_extra(Part::Sweep, i, value);
        }
        circuit.nodes.push(sweep);
        let mut solver = solve(&circuit);
        for step in 0..24 {
            assert!(solver.advance());
            let integrated_frequency = (0..step)
                .map(|elapsed| {
                    let segment = elapsed % 20;
                    if segment < 10 {
                        10 + segment
                    } else {
                        30 - segment
                    }
                })
                .sum::<i32>();
            let expected =
                5.0 * (std::f64::consts::TAU * 0.001 * f64::from(integrated_frequency)).sin();
            approx(solver.sample().voltage(A).unwrap(), expected, 1e-10);
        }
    }

    #[test]
    fn sensors_meters_and_junctions_match_their_electrical_models() {
        for (kind, configured, ohms) in [
            (Part::Photoresistor, 100.0, 99_010.0),
            (Part::Photoresistor, 10_000.1, 9.0),
            (Part::Thermistor, 25.0, 10_000.0),
            (Part::Thermistor, 50.0, 3605.0),
            (Part::DifferentialProbe, 1000.0, 1000.0),
        ] {
            let mut circuit = series(Part::DcVoltage, kind);
            circuit.nodes[2].analog.set_value(kind, configured);
            let mut solver = solve(&circuit);
            assert!(solver.advance());
            let sample = solver.sample();
            approx(
                sample.voltage(B).unwrap(),
                5.0 * ohms / (1000.0 + ohms),
                1e-9,
            );
            approx(sample.currents[2].unwrap(), 5.0 / (1000.0 + ohms), 1e-10);
        }

        for kind in [Part::Ammeter, Part::Led, Part::Zener] {
            let mut circuit = series(Part::DcVoltage, kind);
            if kind == Part::Zener {
                circuit.nodes[0].analog.set_value(Part::DcVoltage, -10.6);
            }
            let mut solver = solve(&circuit);
            assert!(solver.advance(), "{kind:?}: {:?}", solver.sample().error);
            let sample = solver.sample();
            let v = sample.voltage(B).unwrap();
            let current = sample.currents[2].unwrap();
            match kind {
                Part::Ammeter => {
                    approx(v, 0.0, 1e-10);
                    approx(current, 5e-3, 1e-10);
                }
                Part::Led => {
                    let drop = v - current * 0.042;
                    let shockley = 93.2e-12 * (drop / (3.73 * 0.025865)).exp_m1();
                    approx(current, shockley, 1e-10);
                    approx(current, (5.0 - v) / 1000.0, 1e-10);
                }
                Part::Zener => {
                    approx(v, -5.6, 1e-5);
                    approx(current, -0.005, 1e-7);
                }
                _ => unreachable!(),
            }
        }
    }

    #[test]
    fn controlled_sources_obey_gain_polarity_and_output_limits() {
        for (kind, expected_voltage, expected_current) in [
            (Part::Vcvs, 6.0, -0.06),
            (Part::Vccs, -4.0, 0.04),
            (Part::OpAmp, 15.0002, -0.150002),
        ] {
            let mut circuit = Circuit::analog_circuit();
            let mut source = node(Part::DcRail, A);
            source.analog.set_value(Part::DcRail, 2.0);
            let mut device = node(kind, A);
            let pins = if kind == Part::OpAmp {
                vec![B, A, C]
            } else {
                vec![A, B, C, Point(240, 0)]
            };
            device.analog.set_geometry(kind, &pins);
            if kind == Part::Vcvs {
                device.analog.set_value(kind, 3.0);
            }
            let mut load = node(Part::Resistor, C);
            load.analog.set_value(Part::Resistor, 100.0);
            circuit.nodes = vec![
                source,
                device,
                load,
                node(Part::Ground, B),
                node(Part::Ground, Point(240, 0)),
            ];
            let mut solver = solve(&circuit);
            assert!(solver.advance());
            let sample = solver.sample();
            approx(sample.voltage(C).unwrap(), expected_voltage, 1e-6);
            approx(sample.currents[1].unwrap(), expected_current, 1e-7);
        }
    }

    #[test]
    fn voltage_follower_recovers_from_saturation_after_a_source_edge() {
        let mut circuit = Circuit::analog_circuit();
        let mut source = node(Part::SquareRail, A);
        source.analog.set_value(Part::SquareRail, 7.5);
        source.analog.set_frequency(20_000.0);
        source.analog.set_extra(Part::SquareRail, 0, 12.5);
        let mut amplifier = node(Part::OpAmp, A);
        amplifier.analog.set_geometry(Part::OpAmp, &[B, A, C]);
        circuit.nodes = vec![
            source,
            amplifier,
            node(Part::Resistor, C),
            node(Part::Ground, Point(240, 0)),
        ];
        circuit.wires = vec![Wire(B, C)];
        let mut solver = solve(&circuit);
        assert!(solver.advance(), "{:?}", solver.sample().error);
        let saturated = (15.0 + 1e-4 * (20.0 - 15.0 / 100000.0)) / (1.0 + 1e-4);
        approx(solver.sample().voltage(C).unwrap(), saturated, 1e-10);
        for _ in 0..8 {
            assert!(solver.advance(), "{:?}", solver.sample().error);
        }
        approx(
            solver.sample().voltage(C).unwrap(),
            5.0 * 100000.0 / 100001.0,
            1e-10,
        );
    }

    #[test]
    fn analog_switch_meets_its_threshold_and_momentary_switch_releases() {
        let mut circuit = series(Part::DcVoltage, Part::Resistor);
        let control = Point(80, 80);
        let mut switch = node(Part::AnalogSwitch, A);
        switch
            .analog
            .set_geometry(Part::AnalogSwitch, &[A, B, control]);
        circuit.nodes[1] = switch;
        let mut drive = node(Part::DcRail, control);
        for (control_voltage, on) in [(0.0, false), (2.4999, false), (2.5, true), (5.0, true)] {
            drive.analog.set_value(Part::DcRail, control_voltage);
            circuit.nodes.truncate(5);
            circuit.nodes.push(drive.clone());
            let mut solver = solve(&circuit);
            assert!(solver.advance());
            let sample = solver.sample();
            let expected = if on {
                5.0 / (1.0 + 20.0 * (1.0 / 1000.0 + 1e-10))
            } else {
                0.0
            };
            approx(sample.voltage(B).unwrap(), expected, 1e-9);
        }

        circuit.nodes[1] = node(Part::PushSwitch, A);
        for position in [0, 1, 0] {
            circuit.nodes[1].initial = position;
            let mut solver = solve(&circuit);
            assert!(solver.advance());
            approx(
                solver.sample().voltage(B).unwrap(),
                5.0 * position as f64,
                1e-9,
            );
        }
    }

    #[test]
    fn mosfet_channel_and_body_diode_follow_their_bias() {
        let cases = [
            (5.0, 1.0, false, 0.066),
            (5.0, 5.0, false, 0.18375),
            (0.0, 5.0, false, 5e-8),
            (
                0.0,
                -0.6,
                true,
                -6e-9 - 1.7143528192808883e-7 * (0.6 / (2.0 * THERMAL_VOLTAGE)).exp_m1(),
            ),
        ];
        for (gate, drain, body, expected) in cases {
            let mut circuit = Circuit::analog_circuit();
            let mut mos = node(Part::Nmos, A);
            mos.analog.set_geometry(Part::Nmos, &[A, B, C]);
            mos.analog.set_extra(Part::Nmos, 1, 0.1);
            mos.analog.set_extra(Part::Nmos, 2, f64::from(body));
            let mut gate_bias = node(Part::DcRail, A);
            let mut drain_bias = node(Part::DcRail, B);
            gate_bias.analog.set_value(Part::DcRail, gate);
            drain_bias.analog.set_value(Part::DcRail, drain);
            circuit.nodes = vec![mos, gate_bias, drain_bias, node(Part::Ground, C)];
            let mut solver = solve(&circuit);
            assert!(solver.advance(), "{gate} V gate, {drain} V drain");
            let measured = solver.sample().currents[0].unwrap();
            approx(measured, expected, 1e-8);
        }
    }

    #[test]
    fn ideal_wire_currents_split_at_junctions_and_reverse_with_the_supply() {
        let mut circuit = Circuit::analog_circuit();
        let tee = Point(80, 0);
        let end = Point(200, 0);
        let mut load_a = node(Part::Resistor, tee);
        load_a.rotation = 3;
        let mut load_b = node(Part::Resistor, end);
        load_b.rotation = 3;
        circuit.nodes = vec![
            node(Part::DcRail, A),
            load_a,
            load_b,
            node(Part::Ground, Point(80, 80)),
            node(Part::Ground, Point(200, 80)),
        ];
        circuit.wires = vec![Wire(A, end)];
        for sign in [1.0, -1.0] {
            circuit.nodes[0].analog.set_value(Part::DcRail, sign * 5.0);
            let mut solver = solve(&circuit);
            assert!(solver.advance());
            let frame = solver.sample_with_flow(true);
            let measured = |a, b| {
                frame
                    .wire_flow
                    .iter()
                    .find(|wire| wire.start == a && wire.end == b)
                    .unwrap()
                    .current
            };
            assert_eq!(frame.wire_flow.len(), 2);
            approx(measured(A, tee), sign * 0.01, 1e-12);
            approx(measured(tee, end), sign * 0.005, 1e-12);
            approx(frame.pin_currents[0][0], -sign * 0.01, 1e-12);
            approx(frame.pin_currents[1][0], sign * 0.005, 1e-12);
            approx(frame.pin_currents[3][0], sign * 0.005, 1e-12);
            assert!(solver.sample().wire_flow.is_empty());
        }
    }

    #[test]
    fn crossing_wires_stay_separate_until_a_junction_is_added() {
        let mut circuit = Circuit::analog_circuit();
        let (rail, end) = (Point(-80, 80), Point(80, -80));
        let (top, bottom) = (Point(0, -80), Point(0, 80));
        let junction = Point(0, 0);
        circuit.nodes = vec![node(Part::DcRail, rail)];
        circuit.wires = vec![Wire(end, rail), Wire(bottom, top)];

        let mut solver = solve(&circuit);
        assert!(solver.advance());
        let before = solver.sample();
        approx(before.voltage(end).unwrap(), 5.0, 1e-12);
        approx(before.voltage(top).unwrap(), 0.0, 1e-12);
        assert_eq!(before.voltage(junction), None);

        // An imported wire can end at a junction without explicitly splitting either wire.
        circuit.wires.push(Wire(Point(80, 0), junction));
        let mut solver = solve(&circuit);
        assert!(solver.advance());
        let after = solver.sample();
        for point in [top, bottom, junction, Point(80, 0)] {
            approx(after.voltage(point).unwrap(), 5.0, 1e-12);
        }
        assert_eq!(before.voltage(junction), None);
        approx(before.voltage(top).unwrap(), 0.0, 1e-12);
    }

    #[test]
    fn ideal_wire_loops_animate_the_feeder_with_a_unique_current() {
        let mut circuit = Circuit::analog_circuit();
        let (a, b, c, d) = (Point(60, 0), Point(60, -40), Point(140, -40), Point(140, 0));
        let mut load = node(Part::Resistor, d);
        load.rotation = 3;
        circuit.nodes = vec![
            node(Part::DcRail, A),
            load,
            node(Part::Ground, Point(140, 80)),
        ];
        circuit.wires = vec![Wire(A, a), Wire(a, b), Wire(b, c), Wire(c, d), Wire(d, a)];
        let mut solver = solve(&circuit);
        assert!(solver.advance());
        let frame = solver.sample_with_flow(true);
        assert_eq!(frame.wire_flow.len(), 1);
        let feeder = frame.wire_flow[0];
        assert_eq!((feeder.start, feeder.end), (A, a));
        approx(feeder.current, 0.005, 1e-12);
    }

    #[test]
    fn reports_shorted_sources_and_round_trips_the_analog_document() {
        let mut circuit = series(Part::AcVoltage, Part::Inductor);
        circuit.analog = Some(Settings {
            step_ns: 400,
            integration: Integration::BackwardEuler,
        });
        circuit.nodes[0].analog.set_frequency(120.125);
        circuit.nodes[0].analog.set_value(Part::AcVoltage, 3.75);
        circuit.nodes[2].analog.set_value(Part::Inductor, 0.0125);
        circuit.nodes[2].analog.set_series_resistance(345.0);
        let mut switch = node(Part::Switch, Point(0, 200));
        switch.initial = 1;
        circuit.nodes.push(switch);
        let json = circuit.to_json();
        let loaded = Circuit::from_json(&json).unwrap();
        assert_eq!(loaded.analog, circuit.analog);
        assert_eq!(loaded.nodes, circuit.nodes);
        assert_eq!(loaded.wires, circuit.wires);
        assert_eq!(loaded.to_json(), json);

        circuit.wires.push(Wire(A, Point(0, 80)));
        let mut solver = solve(&circuit);
        solver.add_trace(TraceChannel {
            target: TraceTarget::Voltage(A),
            label: "A".into(),
        });
        assert!(!solver.advance());
        assert!(solver.sample().error.unwrap().contains("Singular"));
        assert_eq!(solver.sample().voltage(A), None);
    }
}
