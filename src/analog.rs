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
#[path = "analog_parts.rs"]
mod parts;
#[path = "analog_transistors.rs"]
mod transistors;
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
    pub const STEP_RANGE: std::ops::RangeInclusive<u32> = 100..=10_000_000;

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
            || matches!(self.kind, Part::OpAmp | Part::AnalogSwitch)
            || self.changing_model()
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
        let waveform = match self.kind {
            Part::AcVoltage | Part::AcRail => (TAU * phase).sin(),
            Part::SawVoltage => 2.0 * phase - 1.0,
            Part::TriangleVoltage => 1.0 - 4.0 * (phase - 0.5).abs(),
            Part::SquareVoltage | Part::SquareRail | Part::PulseVoltage | Part::Clock => {
                let duty = self.extra[2] / 100.0;
                let edge = (self.extra[3] * 1e-6 * self.frequency).min(2.0 * duty.min(1.0 - duty));
                let high = if duty <= 0.0 || duty >= 1.0 {
                    duty
                } else if edge == 0.0 {
                    f64::from(phase <= duty)
                } else {
                    let half = edge / 2.0;
                    if phase < half {
                        0.5 + phase / edge
                    } else if phase < duty - half {
                        1.0
                    } else if phase < duty + half {
                        0.5 - (phase - duty) / edge
                    } else if phase < 1.0 - half {
                        0.0
                    } else {
                        0.5 + (phase - 1.0) / edge
                    }
                };
                if self.kind == Part::PulseVoltage {
                    high
                } else {
                    2.0 * high - 1.0
                }
            }
            _ => unreachable!("periodic source without a waveform"),
        };
        waveform * self.value + self.extra[0]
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
            let reverse = ((-voltage - self.zener_offset()) / THERMAL_VOLTAGE)
                .min(80.0)
                .exp();
            current -= leakage * reverse;
            slope += leakage * reverse / THERMAL_VOLTAGE;
        }
        (current, slope)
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
        let closed =
            (difference(self.controls, solution) >= self.extra[1]) ^ (self.extra[2] != 0.0);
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

impl Matrix {
    fn zero(size: usize) -> Self {
        Self {
            size,
            cells: vec![0.0; size * size],
        }
    }

    fn add(&mut self, row: Option<usize>, column: Option<usize>, value: f64) {
        if let (Some(row), Some(column)) = (row, column) {
            self.cells[row * self.size + column] += value;
        }
    }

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
        #[cfg(target_os = "macos")]
        if matches!(self.kernel, LuKernel::Accelerate(_))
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
    compounds: Vec<Option<compounds::Compound>>,
    lines: Vec<Option<models::Line>>,
    points: Arc<HashMap<Point, Option<usize>>>,
    base: Matrix,
    factor: Option<Lu>,
    exact: Option<Box<exact::OnePole>>,
    reduce_diode: bool,
    diode_reduction: Option<Box<diode_reduction::Reduction>>,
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
            compounds: Vec::new(),
            lines: Vec::new(),
            points: Arc::default(),
            base: Matrix::zero(0),
            factor: None,
            exact: None,
            reduce_diode,
            diode_reduction: None,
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
        solver.time_dependent = solver.branches.iter().flatten().any(|branch| {
            branch.kind.periodic()
                || branch.kind.capacitive()
                || matches!(branch.kind, Part::Sweep | Part::Inductor)
                || branch.time_dependent_model()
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
        for component in components {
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
                part if part.transistor() => {
                    terminals = [pins[1], pins[2]];
                    controls = [pins[0], None];
                    0.0
                }
                Part::OpAmp | Part::Comparator => {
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
        let exact_branch = (self.settings.integration == Integration::ExactRcRl)
            .then(|| exact::storage_branch(&branches))
            .flatten();
        for (index, branch) in branches.iter().enumerate() {
            let Some(branch) = branch else { continue };
            let node_index = |pin: Option<usize>| pin.map_or(0, |i| i + 1);
            let mut connect =
                |[a, b]: [Option<usize>; 2]| connected.join_lowest(node_index(a), node_index(b));
            if branch.conductance > 0.0 {
                if Some(index) != exact_branch {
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
            branch.stamp_model(&mut matrix, &mut connect, self.settings);
            if branch.kind.junction()
                || branch.kind == Part::AnalogSwitch
                || branch.kind.transistor()
            {
                if branch.kind.bipolar() {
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
        if let Some(index) = exact_branch {
            self.exact =
                exact::OnePole::new(&matrix, &self.branches, index, self.settings).map(Box::new);
            let branch = self.branches[index].as_ref().unwrap();
            matrix.conductance(branch.terminals, branch.conductance);
        }
        if !self.nonlinear {
            if self.exact.is_none() {
                self.factor = Some(matrix.factor().ok_or(SINGULAR_CIRCUIT)?);
            }
        } else if self.reduce_diode {
            self.diode_reduction =
                diode_reduction::Reduction::new(&matrix, &self.branches, &mut self.correction)
                    .map(Box::new);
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
        let time = self.time + self.settings.step();
        let exact = if let Some(one_pole) = &mut self.exact {
            let step = one_pole.advance(&self.branches, &mut self.candidate);
            if step.is_none() {
                self.exact = None;
                self.factor = self.base.factor();
                if self.factor.is_none() {
                    self.error = Some(SINGULAR_CIRCUIT);
                    return false;
                }
            }
            step
        } else {
            None
        };
        if exact.is_none() && !self.solve_numeric_step() {
            return false;
        }
        std::mem::swap(&mut self.solution, &mut self.candidate);
        for (index, (branch, line)) in self.branches.iter_mut().zip(&mut self.lines).enumerate() {
            let Some(branch) = branch else { continue };
            if let Some(storage) = exact.as_ref().filter(|storage| storage.index == index) {
                branch.last_voltage = storage.voltage;
                branch.last_current = storage.current;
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
                && let Some(current) =
                    branch.finish_model(v, &self.solution, self.settings, self.time)
            {
                current
            } else if let Some(source) = branch.source {
                self.solution[source]
            } else if branch.kind.junction() {
                branch.diode(v).0
            } else if branch.kind.transistor() {
                branch
                    .transistor_model(branch.transistor_voltages(&self.solution))
                    .main_current()
            } else if branch.kind == Part::AnalogSwitch {
                branch.switch_conductance(&self.solution) * v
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
            if branch.kind == Part::PolarCapacitor && branch.last_voltage < -branch.extra[1] {
                self.error = Some("Polarized capacitor exceeded its maximum reverse voltage.");
                return false;
            }
            if branch.kind == Part::Sweep {
                branch.advance_sweep(self.settings.step());
            }
        }
        self.time = time;
        self.trace_count += 1;
        // A quiescent circuit may only take one step after a switch or manual step.
        if !self.time_dependent || self.trace_count >= self.trace_stride {
            self.trace_count = 0;
            self.record();
        }
        true
    }

    fn solve_numeric_step(&mut self) -> bool {
        self.rhs.fill(0.0);
        for (branch, line) in self.branches.iter_mut().zip(&self.lines) {
            let Some(branch) = branch else { continue };
            if branch.step_model {
                branch.prepare_model(self.settings);
            }
            if let Some(source) = branch.source {
                self.rhs[source] = branch.source_voltage(self.time);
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
        } else if !self.solve_reduced_diode() && !self.solve_nonlinear() {
            self.error = Some(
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
                &self.rhs,
                &mut self.candidate,
                &mut self.correction,
            )
        })
    }

    fn solve_nonlinear(&mut self) -> bool {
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
        for _ in 0..100 {
            let mut matrix = self.base.clone();
            let mut rhs = self.rhs.clone();
            for ((branch, guess), transistor_bias) in self
                .branches
                .iter()
                .zip(&mut junction_voltage)
                .zip(&mut transistor_voltages)
            {
                let Some(branch) = branch else {
                    continue;
                };
                if branch.kind.junction() {
                    let voltage = branch.limit_diode(branch.voltage(&self.candidate), *guess);
                    *guess = voltage;
                    let (current, slope) = branch.diode(voltage);
                    let slope = slope + branch.extra[0] * 0.01;
                    matrix.conductance(branch.terminals, slope);
                    stamp_current(&mut rhs, branch.terminals, current - slope * voltage);
                } else if branch.kind.transistor() {
                    let target = branch.transistor_voltages(&self.candidate);
                    *transistor_bias = branch.limit_transistor(target, *transistor_bias);
                    branch.transistor_model(*transistor_bias).stamp(
                        branch.transistor_pins(),
                        *transistor_bias,
                        &mut matrix,
                        &mut rhs,
                    );
                } else if branch.kind == Part::AnalogSwitch {
                    matrix
                        .conductance(branch.terminals, branch.switch_conductance(&self.candidate));
                } else if branch.kind == Part::OpAmp {
                    let (gain, offset) =
                        branch.opamp_tangent(difference(branch.controls, &self.candidate));
                    let [plus, minus] = branch.controls;
                    matrix.add(branch.source, plus, -gain);
                    matrix.add(branch.source, minus, gain);
                    rhs[branch.source.unwrap()] = offset;
                }
                if branch.step_model {
                    branch.stamp_changing_model(
                        &mut matrix,
                        &mut rhs,
                        &self.candidate,
                        self.settings,
                    );
                }
            }
            let Some(mut factor) = matrix.factor() else {
                return false;
            };
            if !factor.solve_checked(&matrix, &rhs, &mut next, &mut self.correction) {
                return false;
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
            let converged = self
                .branches
                .iter()
                .zip(&junction_voltage)
                .zip(&transistor_voltages)
                .all(|((branch, guess), transistor_bias)| {
                    let Some(branch) = branch else {
                        return true;
                    };
                    if branch.kind.junction() {
                        let actual = branch.voltage(&next);
                        let (current, slope) = branch.diode(*guess);
                        let predicted =
                            (slope + branch.extra[0] * 0.01).mul_add(actual - guess, current);
                        let actual_current = branch.diode(actual).0;
                        (actual - guess).abs() <= 0.01 && current_agrees(actual_current, predicted)
                    } else if branch.kind.transistor() {
                        branch.transistor_converged(
                            branch.transistor_voltages(&next),
                            *transistor_bias,
                        )
                    } else if branch.kind == Part::AnalogSwitch {
                        branch.switch_conductance(&next)
                            == branch.switch_conductance(&self.candidate)
                    } else if branch.kind == Part::OpAmp {
                        branch.opamp_tangent(difference(branch.controls, &next))
                            == branch.opamp_tangent(difference(branch.controls, &self.candidate))
                    } else {
                        !branch.step_model
                            || branch.model_converged(&self.candidate, &next, self.settings)
                    }
                });
            std::mem::swap(&mut self.candidate, &mut next);
            if converged {
                return true;
            }
        }
        false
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

pub fn format_quantity(value: f64, unit: &str) -> String {
    const PREFIXES: [(f64, &str); 21] = [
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
    let magnitude = value.abs();
    if !value.is_finite() {
        return "—".into();
    }
    if magnitude == 0.0 {
        return format!("0.00 {unit}");
    }

    for (scale, prefix) in PREFIXES {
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

    #[cfg(target_os = "macos")]
    #[test]
    fn lapack_solves_unsymmetric_equations_and_refines_with_the_same_scales() {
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
        let mut circuit = series(Part::AcVoltage, Part::Capacitor);
        let mut trapezoidal = solve(&circuit);
        circuit.analog.as_mut().unwrap().integration = Integration::ExactRcRl;
        let mut fallback = solve(&circuit);
        assert!(fallback.exact.is_none());
        for _ in 0..64 {
            assert!(trapezoidal.advance() && fallback.advance());
            assert_eq!(trapezoidal.solution, fallback.solution);
        }

        // An ideal voltage source fixes this capacitor's voltage directly.
        circuit.nodes = vec![
            node(Part::DcRail, A),
            node(Part::Capacitor, A),
            node(Part::Ground, B),
        ];
        let mut fallback = solve(&circuit);
        assert!(fallback.exact.is_none());
        assert!(fallback.advance());
        assert_eq!(fallback.sample().voltage(A), Some(5.0));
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
