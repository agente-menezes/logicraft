use super::super::waveform::Piecewise;
use super::super::{Branch, Part, Settings, difference, models};
use super::ports::{Clamped, FixedCapacitor, Member, Port, winding_rates};
use super::variable::conductance_update;
use super::{Harmonic, harmonics, held_sample, held_voltage, sampled_control};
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
            Some(branch) if branch.kind == Part::TriStateBuffer => {
                [Some(HeldInput::Current(index)), None]
            }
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
    Current(usize),
    Wave { line: usize, end: usize },
}

pub(super) struct Network {
    ports: Vec<Storage>,
    members: Vec<Member>,
    fixed: Vec<FixedCapacitor>,
    oscillators: Vec<Oscillator>,
    held: Vec<HeldInput>,
    sampled_clock: bool,
    ramps: Vec<PeriodicDrive>,
    transition: Vec<Transition>,
    adaptive: Option<Adaptive>,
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

enum Adaptive {
    Windings(AdaptiveWindings),
    Conductance(VariableConductance),
}

enum PeriodicDrive {
    Fixed(forcing::Periodic),
    Adaptive(forcing::AdaptivePeriodic),
}

struct VariableConductance {
    device: usize,
    windings: WindingUpdates,
    terminals: [Option<usize>; 2],
    reference: f64,
    resistance: f64,
    state_drive: Vec<f64>,
    voltage: Vec<f64>,
    gain: f64,
    denominator: f64,
    generator: Vec<f64>,
    updated: Vec<f64>,
    update_valid: bool,
    ramp_drives: Vec<Vec<f64>>,
    exponential: Exponential,
}

impl VariableConductance {
    fn update(&mut self, conductance: f64, transition: &mut [Transition]) -> Option<()> {
        let (gain, denominator) =
            conductance_update(conductance - self.reference, self.resistance)?;
        if gain != self.gain || !self.update_valid {
            self.update_valid = false;
            let width = self.voltage.len() - self.ramp_drives.len();
            for (row, &drive) in self.state_drive.iter().enumerate() {
                let start = row * width;
                let shift = -gain * drive;
                for (column, &voltage) in self.voltage[..width].iter().enumerate() {
                    let index = start + column;
                    self.updated[index] = shift.mul_add(voltage, self.generator[index]);
                }
            }
            self.exponential.compute(&self.updated, width)?;
            self.exponential.update(transition, width);
            self.gain = gain;
            self.update_valid = true;
        }
        self.denominator = denominator;
        Some(())
    }
}

struct AdaptiveWindings {
    generator: Vec<f64>,
    ramp_drives: Vec<Vec<f64>>,
    windings: WindingUpdates,
    exponential: Exponential,
}

struct WindingUpdates {
    settings: Settings,
    blocks: Vec<WindingBlock>,
}

struct WindingColumns<'a> {
    width: usize,
    generator: &'a mut [f64],
    ramp_drives: &'a mut [Vec<f64>],
    injection: &'a mut [f64],
}

struct WindingBlock {
    start: usize,
    inverse: [[f64; 3]; 3],
}

impl WindingUpdates {
    fn update(
        &mut self,
        ports: &[Storage],
        branches: &[Option<Branch>],
        rates: &[Projection],
        columns: WindingColumns<'_>,
    ) -> Option<bool> {
        let WindingColumns {
            width,
            generator,
            ramp_drives,
            injection,
        } = columns;
        let mut changed = false;
        for block in &mut self.blocks {
            let start = block.start;
            let branch = branches[ports[start].port.index].as_ref()?;
            let inverse = winding_rates(branch, self.settings)?;
            if block.inverse == inverse {
                continue;
            }
            block.inverse = inverse;
            changed = true;
            // Saturating transformers use the first two rows of the shared winding matrix.
            for (local, coefficients) in inverse[..2].iter().copied().enumerate() {
                let index = start + local;
                let row = &mut generator[index * width..(index + 1) * width];
                row.fill(0.0);
                for drive in &mut *ramp_drives {
                    drive[index] = 0.0;
                }
                if let Some(value) = injection.get_mut(index) {
                    *value = 0.0;
                }
                for (projection, coefficient) in rates[start..start + 2].iter().zip(coefficients) {
                    let weight = ports[index].scale * coefficient;
                    for &(column, drive) in &projection.0 {
                        let entry = if column < width {
                            &mut row[column]
                        } else if let Some(ramp) = ramp_drives.get_mut(column - width) {
                            &mut ramp[index]
                        } else {
                            injection.get_mut(index)?
                        };
                        *entry = weight.mul_add(drive, *entry);
                    }
                }
            }
        }
        Some(changed)
    }
}

impl Transition {
    fn update(&mut self, row: usize, width: usize, flow: &[f64], delta: &[f64]) {
        self.incremental = delta[row * width + row].abs() < 0.5;
        let matrix = if self.incremental { delta } else { flow };
        self.coefficients
            .copy_from_slice(&matrix[row * width..(row + 1) * width]);
    }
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
        clamped: Clamped,
        branches: &[Option<Branch>],
        settings: Settings,
    ) -> Option<Self> {
        Self::build(clamped, branches, settings, None)
    }

    pub(super) fn with_variable(
        clamped: Clamped,
        branches: &[Option<Branch>],
        settings: Settings,
        device: usize,
        reference: f64,
    ) -> Option<Self> {
        Self::build(clamped, branches, settings, Some((device, reference)))
    }

    fn build(
        mut clamped: Clamped,
        branches: &[Option<Branch>],
        settings: Settings,
        variable: Option<(usize, f64)>,
    ) -> Option<Self> {
        let ports: Vec<_> = clamped
            .ports
            .iter()
            .map(|port| Storage {
                port: *port,
                scale: port.storage().sqrt(),
            })
            .collect();
        let mut blocks = Vec::new();
        for (start, storage) in ports.iter().enumerate() {
            let branch = branches[storage.port.index].as_ref()?;
            if branch.kind != Part::Transformer || branch.extra[3] == 0.0 {
                continue;
            }
            // An open winding's algebraic constraint depends on inductance.
            if storage.port.open {
                return None;
            }
            if storage.port.winding == 0 {
                blocks.push(WindingBlock {
                    start,
                    inverse: winding_rates(branch, settings)?,
                });
            }
        }
        let count = ports.len();
        if variable.is_some() && ports.iter().any(|storage| storage.port.open)
            || !fits(branches, count)
        {
            return None;
        }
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
        let terminals = match variable {
            Some((device, _)) => Some(branches[device].as_ref()?.terminals),
            None => None,
        };
        let mut voltage = vec![0.0; if terminals.is_some() { dimension } else { 0 }];
        for column in 0..dimension {
            let (response, clamp_value) = if column < count {
                let amplitude = ports[column].scale.recip();
                (clamped.unit(column, amplitude)?, amplitude)
            } else if column == dc {
                (clamped.bias(branches)?, 0.0)
            } else if column >= held_start {
                let response = match held[column - held_start] {
                    HeldInput::Voltage(index) => clamped.unit_voltage(branches[index].as_ref()?)?,
                    HeldInput::Current(index) => {
                        clamped.injection(branches[index].as_ref()?.terminals)?
                    }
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
            if let Some(terminals) = terminals {
                voltage[column] = difference(terminals, &response);
            }
            for (row, weight) in weights.iter().enumerate() {
                generator[row * dimension + column] = weight.evaluate(&drives);
            }
        }
        let mut dynamics = Vec::with_capacity(count * count);
        for row in generator.chunks_exact(dimension).take(count) {
            dynamics.extend_from_slice(&row[..count]);
        }
        let mut periodic = Vec::new();
        let mut ramp_drives = Vec::new();
        for (source, shape) in ramps(branches) {
            let column = dimension + periodic.len();
            let response = clamped.source(source, 1.0)?;
            record_response(&mut projection, &mut drives, &ports, column, 0.0, &response);
            if let Some(terminals) = terminals {
                voltage.push(difference(terminals, &response));
            }
            let drive: Vec<_> = weights
                .iter()
                .map(|weight| weight.evaluate(&drives))
                .collect();
            let offset = source.extra[1] / 360.0;
            if blocks.is_empty() && variable.is_none() {
                periodic.push(PeriodicDrive::Fixed(forcing::Periodic::new(
                    shape,
                    &dynamics,
                    &drive,
                    source.frequency,
                    offset,
                    step,
                )?));
            } else {
                periodic.push(PeriodicDrive::Adaptive(forcing::AdaptivePeriodic::new(
                    shape,
                    count,
                    source.frequency,
                    offset,
                    step,
                )?));
                ramp_drives.push(drive);
            }
        }
        let mut exponential = Exponential::new(dimension);
        exponential.compute(&generator, dimension)?;
        let transition = (0..count)
            .map(|row| {
                let mut transition = Transition {
                    coefficients: vec![0.0; dimension],
                    incremental: false,
                };
                transition.update(row, dimension, &exponential.flow, &exponential.delta);
                transition
            })
            .collect();
        let adaptive = if let (Some((device, reference)), Some(terminals)) = (variable, terminals) {
            let injection = clamped.injection(terminals)?;
            let resistance = difference(terminals, &injection);
            for (drive, storage) in drives.iter_mut().zip(&ports) {
                *drive = storage.port.drive(&injection, 0.0);
            }
            let state_drive = weights
                .iter()
                .map(|weight| weight.evaluate(&drives))
                .collect();
            // The final projection column represents a current injection at
            // the changed resistor. The transition only sees physical inputs.
            for (row, response) in projection.iter_mut().zip(
                injection[..clamped.output_size]
                    .iter()
                    .copied()
                    .chain(drives),
            ) {
                row.store(dimension + periodic.len(), response);
            }
            Some(Adaptive::Conductance(VariableConductance {
                device,
                windings: WindingUpdates { settings, blocks },
                terminals,
                reference,
                resistance,
                state_drive,
                voltage,
                gain: 0.0,
                denominator: 1.0,
                updated: generator.clone(),
                update_valid: true,
                generator,
                ramp_drives,
                exponential,
            }))
        } else if !blocks.is_empty() {
            Some(Adaptive::Windings(AdaptiveWindings {
                generator,
                ramp_drives,
                windings: WindingUpdates { settings, blocks },
                exponential,
            }))
        } else {
            None
        };
        let mut input = vec![0.0; dimension + periodic.len() + usize::from(variable.is_some())];
        input[dc] = 1.0;
        let sampled_clock = held
            .iter()
            .any(|input| matches!(input, HeldInput::Voltage(_) | HeldInput::Current(_)));
        Some(Self {
            ports,
            members: clamped.members,
            fixed: clamped.fixed,
            oscillators,
            held,
            sampled_clock,
            ramps: periodic,
            transition,
            adaptive,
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
        let rates = &self.projection[candidate.len()..];
        let (variable, windings) = match &mut self.adaptive {
            Some(Adaptive::Windings(adaptive)) => {
                if adaptive.windings.update(
                    &self.ports,
                    branches,
                    rates,
                    WindingColumns {
                        width: phase_start,
                        generator: &mut adaptive.generator,
                        ramp_drives: &mut adaptive.ramp_drives,
                        injection: &mut [],
                    },
                )? {
                    adaptive
                        .exponential
                        .compute(&adaptive.generator, phase_start)?;
                    adaptive
                        .exponential
                        .update(&mut self.transition, phase_start);
                }
                (None, Some(adaptive))
            }
            Some(Adaptive::Conductance(adaptive)) => {
                if !adaptive.windings.blocks.is_empty() {
                    let was_valid = adaptive.update_valid;
                    adaptive.update_valid = false;
                    let changed = adaptive.windings.update(
                        &self.ports,
                        branches,
                        rates,
                        WindingColumns {
                            width: phase_start,
                            generator: &mut adaptive.generator,
                            ramp_drives: &mut adaptive.ramp_drives,
                            injection: &mut adaptive.state_drive,
                        },
                    )?;
                    adaptive.update_valid = was_valid && !changed;
                }
                adaptive.update(
                    branches[adaptive.device].as_ref()?.conductance,
                    &mut self.transition,
                )?;
                (Some(adaptive), None)
            }
            None => (None, None),
        };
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
                .zip(self.input[count..held_start].as_chunks_mut::<2>().0)
            {
                oscillator.start_phase =
                    (oscillator.frequency * time + oscillator.phase).rem_euclid(1.0);
                let (sine, cosine) = (TAU * oscillator.start_phase).sin_cos();
                *phase = [sine, cosine];
            }
        }
        for (input, slot) in self.held.iter().zip(&mut self.input[held_start..held_end]) {
            *slot = match *input {
                HeldInput::Voltage(index) => held_sample(branches[index].as_ref()?, time, step),
                HeldInput::Current(index) => {
                    let branch = branches[index].as_ref()?;
                    let (g, drive) = branch.tristate_drive_for(sampled_control(branch));
                    g * drive
                }
                HeldInput::Wave { line, end } => lines[line].as_ref()?.incident()[end],
            };
        }
        self.forcing.fill(0.0);
        for (index, (source, sample)) in self
            .ramps
            .iter_mut()
            .zip(&mut self.input[phase_start..])
            .enumerate()
        {
            *sample = match source {
                PeriodicDrive::Fixed(source) => {
                    source.advance(self.origin?, self.steps, &mut self.forcing)?
                }
                PeriodicDrive::Adaptive(source) => {
                    let mut adjusted = [0.0; MAX_STATES];
                    let (generator, drive) = if let Some(variable) = variable.as_deref() {
                        let voltage = variable.voltage[phase_start + index];
                        for ((output, &base), &response) in adjusted
                            .iter_mut()
                            .zip(&variable.ramp_drives[index])
                            .zip(&variable.state_drive)
                        {
                            *output = (-variable.gain * response).mul_add(voltage, base);
                        }
                        (&variable.updated, &adjusted[..count])
                    } else {
                        let windings = windings.as_deref()?;
                        (&windings.generator, windings.ramp_drives[index].as_slice())
                    };
                    source.advance(
                        self.origin?,
                        self.steps,
                        generator,
                        phase_start,
                        drive,
                        &mut self.forcing,
                    )?
                }
            };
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
                self.compensation[index] = 0.0;
                self.next[index] = value;
            }
        }
        self.steps += 1;
        let elapsed = self.steps as f64;
        self.input[..count].copy_from_slice(&self.next);
        for (oscillator, phase) in self
            .oscillators
            .iter()
            .zip(self.input[count..held_start].as_chunks_mut::<2>().0)
        {
            let cycles = elapsed * oscillator.cycles_per_step;
            let angle = TAU * (cycles - cycles.round() + oscillator.start_phase);
            let (sine, cosine) = angle.sin_cos();
            *phase = [sine, cosine];
        }
        // Make the same physical state available to algebraic output recovery
        // and to the storage branch reports before committing either.
        let width = candidate.len();
        let expected = variable.map(|adaptive| {
            let voltage = dot(&adaptive.voltage, &self.input);
            self.input[phase_start + self.ramps.len()] = -adaptive.gain * voltage;
            (adaptive.terminals, voltage / adaptive.denominator)
        });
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
        if let Some((terminals, expected)) = expected {
            let actual = difference(terminals, candidate);
            if !expected.is_finite() || (actual - expected).abs() > 1e-10 * (1.0 + expected.abs()) {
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
            if a == 0.0 {
                continue;
            }
            for (value, &b) in out.iter_mut().zip(rhs) {
                *value = a.mul_add(b, *value);
            }
        }
    }
}

struct Exponential {
    scaled: Vec<f64>,
    term: Vec<f64>,
    delta: Vec<f64>,
    scratch: Vec<f64>,
    flow: Vec<f64>,
}

fn exponential(generator: Vec<f64>, width: usize) -> Option<(Vec<f64>, Vec<f64>)> {
    let mut exponential = Exponential::new(width);
    exponential.compute(&generator, width)?;
    Some((exponential.flow, exponential.delta))
}

impl Exponential {
    fn new(width: usize) -> Self {
        let matrix = || vec![0.0; width * width];
        Self {
            scaled: matrix(),
            term: matrix(),
            delta: matrix(),
            scratch: matrix(),
            flow: matrix(),
        }
    }

    fn update(&self, transition: &mut [Transition], width: usize) {
        for (index, row) in transition.iter_mut().enumerate() {
            row.update(index, width, &self.flow, &self.delta);
        }
    }

    fn compute(&mut self, generator: &[f64], width: usize) -> Option<()> {
        let Self {
            scaled,
            term,
            delta,
            scratch,
            flow,
        } = self;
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
        for (coefficient, source) in scaled.iter_mut().zip(generator) {
            *coefficient = source * scale;
        }
        // At norm <= 1/2 the omitted Taylor terms start below 7e-19.
        term.copy_from_slice(scaled);
        delta.copy_from_slice(scaled);
        for degree in 2..=17 {
            product(term, scaled, scratch, width);
            let inv_degree = f64::from(degree).recip();
            for ((term, delta), &value) in term.iter_mut().zip(&mut *delta).zip(&*scratch) {
                *term = value * inv_degree;
                *delta += *term;
            }
        }
        flow.copy_from_slice(delta);
        for index in 0..width {
            flow[index * width + index] += 1.0;
        }
        for _ in 0..squares {
            // Track exp(A) and exp(A)-I independently through squaring. This
            // retains both small deltas and the tiny remnants of strongly damped modes.
            product(flow, delta, scratch, width);
            for (delta, &increment) in delta.iter_mut().zip(&*scratch) {
                *delta += increment;
            }
            product(flow, flow, scratch, width);
            std::mem::swap(flow, scratch);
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
            product(flow, scratch, term, width);
            for ((flow, delta), correction) in flow.iter_mut().zip(&mut *delta).zip(&*term) {
                *flow += *correction;
                *delta += *correction;
            }
        }
        flow.iter()
            .chain(&*delta)
            .all(|x| x.is_finite())
            .then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejected_conductance_exponential_rebuilds_the_previous_dynamics() {
        let mut variable = VariableConductance {
            device: 0,
            windings: WindingUpdates {
                settings: Settings::default(),
                blocks: Vec::new(),
            },
            terminals: [Some(0), None],
            reference: 0.0,
            resistance: 1.0,
            state_drive: vec![-1e5],
            voltage: vec![1.0, 0.0],
            gain: 0.0,
            denominator: 1.0,
            generator: vec![0.0; 4],
            updated: vec![0.0; 4],
            update_valid: true,
            ramp_drives: Vec::new(),
            exponential: Exponential::new(2),
        };
        let mut transition = [Transition {
            coefficients: vec![0.0; 2],
            incremental: true,
        }];
        assert!(variable.update(1.0, &mut transition).is_none());
        assert!(variable.update(0.0, &mut transition).is_some());
        assert_eq!(variable.updated, variable.generator);
    }
}
