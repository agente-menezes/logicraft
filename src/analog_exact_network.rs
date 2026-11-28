use super::super::waveform::Piecewise;
use super::super::{Branch, Part, Settings, models};
use super::ports::{Clamped, FixedCapacitor, Member, Port, winding_rates};
use super::{Harmonic, harmonics, held_voltage};
use std::f64::consts::TAU;

#[path = "analog_exact_forcing.rs"]
mod forcing;

const MAX_STATES: usize = 16;

pub(super) fn fits(branches: &[Option<Branch>], count: usize) -> bool {
    count + 2 * (tones(branches).count() + ramps(branches).count()) + held_inputs(branches).count()
        <= MAX_STATES
}

pub(super) fn has_held_inputs(branches: &[Option<Branch>]) -> bool {
    held_inputs(branches).next().is_some()
}

fn tones(branches: &[Option<Branch>]) -> impl Iterator<Item = (&Branch, Harmonic)> {
    branches
        .iter()
        .flatten()
        .filter(|branch| branch.value != 0.0)
        .flat_map(|branch| harmonics(branch).map(move |tone| (branch, tone)))
}

fn ramps(branches: &[Option<Branch>]) -> impl Iterator<Item = (&Branch, Piecewise)> {
    branches.iter().flatten().filter_map(|branch| {
        if branch.value == 0.0 {
            return None;
        }
        Some((branch, branch.piecewise_waveform()?))
    })
}

fn held_inputs(branches: &[Option<Branch>]) -> impl Iterator<Item = HeldInput> + '_ {
    branches.iter().enumerate().flat_map(|(index, branch)| {
        match branch.as_ref() {
            Some(branch) if held_voltage(branch) => [Some(HeldInput::Voltage(index)), None],
            Some(branch) if branch.kind == Part::TransmissionLine => [
                Some(HeldInput::Wave {
                    line: index,
                    end: 0,
                }),
                Some(HeldInput::Wave {
                    line: index,
                    end: 1,
                }),
            ],
            _ => [None; 2],
        }
        .into_iter()
        .flatten()
    })
}

#[derive(Clone, Copy)]
enum HeldInput {
    Voltage(usize),
    Wave { line: usize, end: usize },
}

pub(super) struct Network {
    ports: Vec<Storage>,
    members: Vec<Member>,
    fixed: Vec<FixedCapacitor>,
    oscillators: Vec<Oscillator>,
    held: Vec<HeldInput>,
    sampled_clock: bool,
    ramps: Vec<forcing::Periodic>,
    transition: Vec<Transition>,
    projection: Vec<Projection>,
    input: Vec<f64>,
    next: Vec<f64>,
    compensation: Vec<f64>,
    rates: Vec<f64>,
    forcing: Vec<f64>,
    origin: Option<f64>,
    steps: u64,
}

struct Storage {
    port: Port,
    scale: f64,
}

struct Oscillator {
    frequency: f64,
    cycles_per_step: f64,
    phase: f64,
    start_phase: f64,
}

struct Transition {
    coefficients: Vec<f64>,
    incremental: bool,
}

#[derive(Default)]
struct Projection(Vec<(usize, f64)>);

impl Projection {
    fn store(&mut self, column: usize, value: f64) {
        if value != 0.0 {
            self.0.push((column, value));
        }
    }

    fn evaluate(&self, input: &[f64]) -> f64 {
        self.0.iter().fold(0.0, |sum, &(column, coefficient)| {
            coefficient.mul_add(input[column], sum)
        })
    }
}

impl Network {
    pub(super) fn new(
        mut clamped: Clamped,
        branches: &[Option<Branch>],
        settings: Settings,
    ) -> Option<Self> {
        let ports: Vec<_> = clamped
            .ports
            .iter()
            .map(|port| Storage {
                port: *port,
                scale: port.storage().sqrt(),
            })
            .collect();
        let count = ports.len();
        let mut oscillators = Vec::new();
        let held = held_inputs(branches).collect::<Vec<_>>();
        let held_start = count + 2 * tones(branches).count();
        let dc = held_start + held.len();
        let dimension = dc + 1;
        let mut generator = vec![0.0; dimension * dimension];
        let mut projection: Vec<Projection> = (0..clamped.output_size + count)
            .map(|_| Projection::default())
            .collect();
        let step = settings.step();
        let weights = state_rates(&ports, branches, settings)?;
        let mut drives = vec![0.0; count];
        for column in 0..dimension {
            let (response, clamp_value) = if column < count {
                let amplitude = ports[column].scale.recip();
                (clamped.unit(column, amplitude)?, amplitude)
            } else if column == dc {
                (clamped.bias(branches)?, 0.0)
            } else if column >= held_start {
                let response = match held[column - held_start] {
                    HeldInput::Voltage(index) => clamped.unit_voltage(branches[index].as_ref()?)?,
                    HeldInput::Wave { line, end } => {
                        clamped.line_wave(branches[line].as_ref()?, end)?
                    }
                };
                (response, 0.0)
            } else if (column - count) % 2 == 0 {
                let (source, tone) = tones(branches).nth((column - count) / 2)?;
                let cycles_per_step = tone.frequency * step;
                let angle = TAU * cycles_per_step;
                generator[column * dimension + column + 1] = angle;
                generator[(column + 1) * dimension + column] = -angle;
                oscillators.push(Oscillator {
                    frequency: tone.frequency,
                    cycles_per_step,
                    phase: tone.phase,
                    start_phase: 0.0,
                });
                (clamped.source(source, tone.gain)?, 0.0)
            } else {
                continue;
            };
            record_response(
                &mut projection,
                &mut drives,
                &ports,
                column,
                clamp_value,
                &response,
            );
            for (row, weight) in weights.iter().enumerate() {
                generator[row * dimension + column] = weight.evaluate(&drives);
            }
        }
        let mut dynamics = Vec::with_capacity(count * count);
        for row in generator.chunks_exact(dimension).take(count) {
            dynamics.extend_from_slice(&row[..count]);
        }
        let mut periodic = Vec::new();
        for (source, shape) in ramps(branches) {
            let column = dimension + periodic.len();
            let response = clamped.source(source, 1.0)?;
            record_response(&mut projection, &mut drives, &ports, column, 0.0, &response);
            let drive: Vec<_> = weights
                .iter()
                .map(|weight| weight.evaluate(&drives))
                .collect();
            periodic.push(forcing::Periodic::new(
                shape,
                &dynamics,
                &drive,
                source.frequency,
                source.extra[1] / 360.0,
                step,
            )?);
        }
        let (flow, delta) = exponential(generator, dimension)?;
        let transition = (0..count)
            .map(|row| {
                let range = row * dimension..(row + 1) * dimension;
                let incremental = delta[row * dimension + row].abs() < 0.5;
                let matrix = if incremental { &delta } else { &flow };
                Transition {
                    coefficients: matrix[range].to_vec(),
                    incremental,
                }
            })
            .collect();
        let mut input = vec![0.0; dimension + periodic.len()];
        input[dc] = 1.0;
        let sampled_clock = held
            .iter()
            .any(|input| matches!(input, HeldInput::Voltage(_)));
        Some(Self {
            ports,
            members: clamped.members,
            fixed: clamped.fixed,
            oscillators,
            held,
            sampled_clock,
            ramps: periodic,
            transition,
            projection,
            input,
            next: vec![0.0; count],
            compensation: vec![0.0; count],
            rates: vec![0.0; count],
            forcing: vec![0.0; count],
            origin: None,
            steps: 0,
        })
    }

    pub(super) fn ready(&self, branches: &[Option<Branch>], time: f64) -> bool {
        if self.origin.is_some() {
            return true;
        }
        let equal = |left: f64, right: f64| {
            (left - right).abs() <= 8.0 * f64::EPSILON * left.abs().max(right.abs()).max(1.0)
        };
        self.fixed.iter().all(|fixed| {
            let capacitor = branches[fixed.port.index].as_ref().unwrap();
            let source = branches[fixed.source].as_ref().unwrap();
            equal(
                fixed.port.initial(capacitor),
                fixed.direction * source.source_voltage(time),
            )
        }) && (self.members.len() == self.ports.len()
            || self.members.iter().all(|member| {
                let port = self.ports[member.state].port;
                let original = branches[member.port.index].as_ref().unwrap();
                let representative = branches[port.index].as_ref().unwrap();
                equal(
                    member.port.initial(original),
                    member.direction * port.initial(representative),
                )
            }))
    }

    pub(super) fn restart(&mut self) {
        self.origin = None;
        self.steps = 0;
        self.compensation.fill(0.0);
    }

    pub(super) fn advance(
        &mut self,
        branches: &mut [Option<Branch>],
        lines: &[Option<models::Line>],
        candidate: &mut [f64],
        time: f64,
        step: f64,
    ) -> Option<f64> {
        let count = self.ports.len();
        let held_start = count + 2 * self.oscillators.len();
        let held_end = held_start + self.held.len();
        let phase_start = held_end + 1;
        if self.origin.is_none() {
            self.origin = Some(time);
            for (port, state) in self.ports.iter().zip(&mut self.input) {
                let branch = branches[port.port.index].as_ref()?;
                let initial = port.port.initial(branch);
                if port.port.open && initial != 0.0 {
                    return None;
                }
                *state = port.scale * initial;
            }
            for (oscillator, phase) in self
                .oscillators
                .iter_mut()
                .zip(self.input[count..held_start].chunks_exact_mut(2))
            {
                oscillator.start_phase =
                    (oscillator.frequency * time + oscillator.phase).rem_euclid(1.0);
                let (sine, cosine) = (TAU * oscillator.start_phase).sin_cos();
                phase.copy_from_slice(&[sine, cosine]);
            }
        }
        for (input, slot) in self.held.iter().zip(&mut self.input[held_start..held_end]) {
            *slot = match *input {
                HeldInput::Voltage(index) => branches[index].as_ref()?.source_voltage(time),
                HeldInput::Wave { line, end } => lines[line].as_ref()?.incident()[end],
            };
        }
        self.forcing.fill(0.0);
        for (source, sample) in self.ramps.iter_mut().zip(&mut self.input[phase_start..]) {
            *sample = source.advance(self.origin?, self.steps, &mut self.forcing)?;
        }
        for (index, row) in self.transition.iter().enumerate() {
            let value = dot(&row.coefficients, &self.input) + self.forcing[index];
            if row.incremental {
                // Keep increments below one ulp until they become representable.
                let current = self.input[index];
                let increment = value - self.compensation[index];
                let next = current + increment;
                self.compensation[index] = (next - current) - increment;
                self.next[index] = next;
            } else {
                self.next[index] = value;
            }
        }
        self.steps += 1;
        let elapsed = self.steps as f64;
        self.input[..count].copy_from_slice(&self.next);
        for (oscillator, phase) in self
            .oscillators
            .iter()
            .zip(self.input[count..held_start].chunks_exact_mut(2))
        {
            let cycles = elapsed * oscillator.cycles_per_step;
            let angle = TAU * (cycles - cycles.round() + oscillator.start_phase);
            let (sine, cosine) = angle.sin_cos();
            phase.copy_from_slice(&[sine, cosine]);
        }
        // Make the same physical state available to algebraic output recovery
        // and to the storage branch reports before committing either.
        let width = candidate.len();
        for (output, row) in candidate
            .iter_mut()
            .chain(&mut self.rates)
            .zip(&self.projection)
        {
            *output = row.evaluate(&self.input);
            if !output.is_finite() {
                return None;
            }
        }
        for (index, port) in self.ports.iter().enumerate() {
            self.next[index] /= port.scale;
            if !self.next[index].is_finite() {
                return None;
            }
        }
        let previous_time = time;
        let time = elapsed.mul_add(step, self.origin?);
        let mut source = usize::MAX;
        let mut rate = 0.0;
        for fixed in &mut self.fixed {
            let branch = branches[fixed.source].as_ref()?;
            let current_index = branch.source?;
            if current_index != source {
                source = current_index;
                rate = FixedCapacitor::source_rate(time, branch);
            }
            if !fixed.sample(rate, source, candidate) {
                return None;
            }
        }
        debug_assert_eq!(width + count, self.projection.len());
        for member in &self.members {
            let state = self.next[member.state] * member.direction;
            let rate = self.rates[member.state] * member.current_share;
            let branch = branches[member.port.index].as_mut().unwrap();
            member.port.save(branch, state, rate);
        }
        for fixed in &self.fixed {
            let branch = branches[fixed.port.index].as_mut().unwrap();
            fixed.port.save(branch, fixed.voltage, fixed.current);
        }
        // Keep sampled source clocks identical to numerical stepping.
        Some(if self.sampled_clock {
            previous_time + step
        } else {
            time
        })
    }
}

fn record_response(
    projection: &mut [Projection],
    drives: &mut [f64],
    ports: &[Storage],
    column: usize,
    clamp_value: f64,
    response: &[f64],
) {
    let output_size = projection.len() - ports.len();
    let (outputs, rates) = projection.split_at_mut(output_size);
    for (output, &value) in outputs.iter_mut().zip(response) {
        output.store(column, value);
    }
    for (index, ((rate, drive), storage)) in rates.iter_mut().zip(drives).zip(ports).enumerate() {
        let clamp = if index == column { clamp_value } else { 0.0 };
        *drive = storage.port.drive(response, clamp);
        rate.store(column, *drive);
    }
}

fn state_rates(
    ports: &[Storage],
    branches: &[Option<Branch>],
    settings: Settings,
) -> Option<Vec<Projection>> {
    ports
        .iter()
        .enumerate()
        .map(|(row, storage)| {
            let port = storage.port;
            let branch = branches[port.index].as_ref()?;
            let start = row - port.winding;
            let mut weights = Projection::default();
            if !port.open {
                if let Some(inverse) = winding_rates(branch, settings) {
                    for (column, value) in inverse[port.winding].into_iter().enumerate() {
                        weights.store(start + column, storage.scale * value);
                    }
                } else {
                    weights.store(row, settings.step() / storage.scale);
                }
            }
            Some(weights)
        })
        .collect()
}

fn dot(left: &[f64], right: &[f64]) -> f64 {
    left.iter()
        .zip(right)
        .fold(0.0, |sum, (&a, &b)| a.mul_add(b, sum))
}

fn product(left: &[f64], right: &[f64], output: &mut [f64], width: usize) {
    output.fill(0.0);
    for (out, row) in output.chunks_exact_mut(width).zip(left.chunks_exact(width)) {
        for (&a, rhs) in row.iter().zip(right.chunks_exact(width)) {
            for (value, &b) in out.iter_mut().zip(rhs) {
                *value = a.mul_add(b, *value);
            }
        }
    }
}

fn exponential(mut generator: Vec<f64>, width: usize) -> Option<(Vec<f64>, Vec<f64>)> {
    // The final column is a constant forcing term. It scales the affine
    // response but contributes no eigenvalue or feedback into the dynamics.
    let norm = generator
        .chunks_exact(width)
        .map(|row| row[..width - 1].iter().map(|x| x.abs()).sum::<f64>())
        .fold(0.0_f64, f64::max);
    if norm > 32768.0 || generator.iter().any(|x| !x.is_finite()) {
        return None;
    }
    let lossless = (0..width).all(|row| {
        (row..width)
            .all(|column| generator[row * width + column] == -generator[column * width + row])
    });
    let squares = (2.0 * norm).log2().ceil().max(0.0) as i32;
    let scale = 2.0_f64.powi(-squares);
    for coefficient in &mut generator {
        *coefficient *= scale;
    }
    // At norm <= 1/2 the omitted Taylor terms start below 7e-19.
    let mut term = generator.clone();
    let mut delta = term.clone();
    let mut scratch = vec![0.0; term.len()];
    for degree in 2..=17 {
        product(&term, &generator, &mut scratch, width);
        let inv_degree = f64::from(degree).recip();
        for ((term, delta), &value) in term.iter_mut().zip(&mut delta).zip(&scratch) {
            *term = value * inv_degree;
            *delta += *term;
        }
    }
    let mut flow = delta.clone();
    for index in 0..width {
        flow[index * width + index] += 1.0;
    }
    for _ in 0..squares {
        // Track exp(A) and exp(A)-I independently through squaring. This
        // retains both small deltas and the tiny remnants of strongly damped modes.
        product(&flow, &delta, &mut scratch, width);
        for (delta, &increment) in delta.iter_mut().zip(&scratch) {
            *delta += increment;
        }
        product(&flow, &flow, &mut scratch, width);
        std::mem::swap(&mut flow, &mut scratch);
    }
    if lossless {
        // For a skew-symmetric generator in energy coordinates the exact
        // transition is orthogonal. One polar refinement removes rounding
        // drift in Fᵀ F while retaining the small increments in delta.
        for row in 0..width {
            for column in row..width {
                let mut error = -f64::from(row == column);
                for values in flow.chunks_exact(width) {
                    error = values[row].mul_add(values[column], error);
                }
                scratch[row * width + column] = -0.5 * error;
                scratch[column * width + row] = -0.5 * error;
            }
        }
        product(&flow, &scratch, &mut term, width);
        for ((flow, delta), correction) in flow.iter_mut().zip(&mut delta).zip(term) {
            *flow += correction;
            *delta += correction;
        }
    }
    flow.iter()
        .chain(&delta)
        .all(|x| x.is_finite())
        .then_some((flow, delta))
}
