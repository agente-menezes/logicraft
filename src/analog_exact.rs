use super::{Branch, Matrix, Part, Settings, Stamp, models};
use std::{collections::VecDeque, f64::consts::TAU};

#[path = "analog_exact_network.rs"]
mod network;
#[path = "analog_exact_periodic.rs"]
mod periodic;
#[path = "analog_exact_ports.rs"]
mod ports;
#[path = "analog_exact_variable.rs"]
mod variable;
use variable::VariablePlan;

// These devices contribute a fixed algebraic stamp at a given switch position.
pub(super) fn linear_algebraic(branch: &Branch) -> bool {
    match branch.kind {
        Part::Resistor
        | Part::Potentiometer
        | Part::Thermistor
        | Part::Photoresistor
        | Part::DcVoltage
        | Part::DcRail
        | Part::VariableRail
        | Part::Current
        | Part::Ohmmeter
        | Part::Ground
        | Part::Ammeter
        | Part::Probe
        | Part::DifferentialProbe
        | Part::AnalogOutput
        | Part::Vcvs
        | Part::Vccs
        | Part::Ccvs
        | Part::Cccs
        | Part::CciiPlus
        | Part::CciiMinus
        | Part::Gyrator => !branch.nonlinear(),
        Part::ConfigurableOpAmp => branch.op_amp_drive.is_none() && !branch.nonlinear(),
        part => part.mechanical(),
    }
}

pub(super) fn held_voltage(branch: &Branch) -> bool {
    matches!(
        branch.kind,
        Part::Noise | Part::Sweep | Part::Fm | Part::Antenna
    ) || sampled_output(branch.kind)
        || (branch.kind == Part::Battery && branch.value > 0.0)
}

fn sampled_output(kind: Part) -> bool {
    matches!(
        kind,
        Part::Schmitt | Part::InvertingSchmitt | Part::DelayBuffer
    )
}

fn held_sample(branch: &Branch, time: f64, step: f64) -> f64 {
    match branch.kind {
        Part::Schmitt | Part::InvertingSchmitt => {
            branch.schmitt_output_for(sampled_control(branch) != 0, step)
        }
        Part::DelayBuffer => {
            let (level, ..) = branch.delayed_level_for(sampled_control(branch) != 0, step);
            if level { branch.extra[1] } else { 0.0 }
        }
        _ => branch.source_voltage(time),
    }
}

pub(super) fn sampled_control(branch: &Branch) -> u8 {
    branch.state[3] as u8
}

pub(super) fn storage_branches(branches: &[Option<Branch>]) -> Option<Vec<usize>> {
    let mut storage = Vec::new();
    for (index, branch) in branches.iter().enumerate() {
        let Some(branch) = branch else { continue };
        if storage_count(branch) != 0 {
            if branch.terminals[0] == branch.terminals[1] {
                return None;
            }
            storage.push(index);
        } else if !linear_algebraic(branch)
            && !held_voltage(branch)
            && !held_switch(branch.kind)
            && !controlled_switch(branch.kind)
            && !held_resistance(branch.kind)
            && !matches!(
                branch.kind,
                Part::AcVoltage | Part::AcRail | Part::Am | Part::TransmissionLine
            )
            && branch.piecewise_waveform().is_none()
        {
            return None;
        }
    }
    (!storage.is_empty()).then_some(storage)
}

pub(super) fn held_switch(kind: Part) -> bool {
    matches!(kind, Part::Fuse | Part::SparkGap | Part::Relay)
}

pub(super) fn controlled_switch(kind: Part) -> bool {
    matches!(
        kind,
        Part::AnalogSwitch | Part::AnalogSwitchSpdt | Part::Comparator | Part::TriStateBuffer
    ) || sampled_output(kind)
}

pub(super) fn held_resistance(kind: Part) -> bool {
    matches!(kind, Part::Lamp | Part::Memristor)
}

pub(super) fn storage_count(branch: &Branch) -> usize {
    match branch.kind {
        Part::Capacitor | Part::PolarCapacitor | Part::Inductor | Part::Battery | Part::Relay => 1,
        Part::Transformer => 2,
        Part::TappedTransformer | Part::Crystal => 3,
        _ => 0,
    }
}

pub(super) enum StoragePlan {
    Linear(Box<Plan>),
    Switched(Box<SwitchedPlan>),
    Variable(Box<VariablePlan>),
}

impl StoragePlan {
    pub(super) fn new(
        matrix: &Matrix,
        branches: &[Option<Branch>],
        indices: &[usize],
        settings: Settings,
    ) -> Option<Self> {
        let mut switches = Vec::new();
        let mut resistance = None;
        for (index, branch) in branches.iter().enumerate() {
            let Some(branch) = branch else { continue };
            let kind = branch.kind;
            if held_switch(kind) || controlled_switch(kind) {
                switches.push(index);
            } else if held_resistance(kind) && resistance.replace(index).is_some() {
                return None;
            }
        }
        match (switches.is_empty(), resistance) {
            (true, None) => Plan::new(matrix, branches, indices, settings)
                .map(|plan| Self::Linear(Box::new(plan))),
            (false, None) => SwitchedPlan::new(matrix, indices, branches, switches)
                .map(|plan| Self::Switched(Box::new(plan))),
            (true, Some(device)) => VariablePlan::new(matrix, branches, indices, device, settings)
                .map(|plan| Self::Variable(Box::new(plan))),
            (false, Some(_)) => None,
        }
    }
}

pub(super) struct Plan(Engine);

enum Engine {
    One(OnePole),
    Network(network::Network),
}

impl Plan {
    pub(super) fn new(
        base: &Matrix,
        branches: &[Option<Branch>],
        indices: &[usize],
        settings: Settings,
    ) -> Option<Self> {
        let clamped = ports::Clamped::new(base, branches, indices, settings)?;
        if clamped.ports.len() == 1
            && indices.len() == 1
            && storage_count(branches[indices[0]].as_ref()?) == 1
            && !network::has_held_inputs(branches)
        {
            OnePole::new(clamped, branches, settings).map(|pole| Self(Engine::One(pole)))
        } else {
            network::Network::new(clamped, branches, settings)
                .map(|network| Self(Engine::Network(network)))
        }
    }

    fn restart(&mut self) {
        match &mut self.0 {
            Engine::One(pole) => {
                pole.trajectory = None;
                for source in &mut pole.sources {
                    match &mut source.signal {
                        Signal::Sine(tone) => tone.start = None,
                        Signal::Piecewise { periodic, .. } => periodic.restart(),
                    }
                }
            }
            Engine::Network(network) => network.restart(),
        }
    }

    pub(super) fn ready(&self, branches: &[Option<Branch>], time: f64) -> bool {
        match &self.0 {
            Engine::One(_) => true,
            Engine::Network(network) => network.ready(branches, time),
        }
    }

    pub(super) fn advance(
        &mut self,
        branches: &mut [Option<Branch>],
        lines: &[Option<models::Line>],
        candidate: &mut [f64],
        time: f64,
        step: f64,
    ) -> Option<f64> {
        match &mut self.0 {
            Engine::One(pole) => {
                let storage = pole.advance(branches, candidate, time, step)?;
                let branch = branches[pole.port.index].as_mut()?;
                pole.port.save(branch, storage.state, storage.rate);
                Some(storage.time)
            }
            Engine::Network(network) => network.advance(branches, lines, candidate, time, step),
        }
    }
}

pub(super) struct SwitchedPlan {
    matrix: Matrix,
    storage: Vec<usize>,
    devices: Vec<RegionDevice>,
    sampled_controls: bool,
    regions: VecDeque<RegionPlan>,
}

struct RegionPlan {
    pattern: u128,
    plan: Option<Plan>,
}

struct RegionDevice {
    index: usize,
    control: Option<RegionControl>,
}

enum RegionControl {
    Single(ControlInput),
    Differential([ControlInput; 2]),
    Schmitt(ControlInput),
    Delay(ControlInput),
    TriState {
        enable: ControlInput,
        data: ControlInput,
    },
}

struct ControlReading {
    voltage: f64,
    error: f64,
}

impl ControlReading {
    fn above(&self, threshold: f64) -> Option<bool> {
        (self.voltage.is_finite()
            && (self.error == 0.0 || (self.voltage - threshold).abs() > self.error))
            .then_some(self.voltage >= threshold)
    }
}

enum ControlInput {
    Ground,
    Source(ControlSource),
    Divider(Divider),
}

#[derive(Clone, Copy)]
struct ControlSource {
    index: usize,
    sign: f64,
}

impl ControlSource {
    fn new(pin: usize, branches: &[Option<Branch>]) -> Option<Self> {
        branches.iter().enumerate().find_map(|(index, source)| {
            let (node, source) = Self::boundary(index, source.as_ref()?)?;
            (node == pin).then_some(source)
        })
    }

    fn boundary(index: usize, source: &Branch) -> Option<(usize, Self)> {
        if (!source.kind.is_voltage_source() && !sampled_output(source.kind))
            || source.kind == Part::Battery
        {
            return None;
        }
        source.source?;
        let (node, sign) = match source.terminals {
            [Some(node), None] => (node, 1.0),
            [None, Some(node)] => (node, -1.0),
            _ => return None,
        };
        Some((node, Self { index, sign }))
    }

    fn voltage(self, branches: &[Option<Branch>], time: f64, step: f64) -> f64 {
        self.sign * held_sample(branches[self.index].as_ref().unwrap(), time, step)
    }
}

struct Divider {
    inputs: Vec<(ControlSource, f64)>,
    error_gain: f64,
}

impl Divider {
    fn new(matrix: &Matrix, branches: &[Option<Branch>], pin: usize) -> Option<Self> {
        let size = matrix.size;
        let mut sources = vec![None; size];
        let mut blocked = vec![false; size];
        for (index, branch) in branches.iter().enumerate() {
            let Some(branch) = branch else { continue };
            if let Some((node, source)) = ControlSource::boundary(index, branch) {
                sources[node].get_or_insert(source);
            }
            match branch.kind {
                Part::Resistor
                | Part::Potentiometer
                | Part::Photoresistor
                | Part::Thermistor
                | Part::Probe
                | Part::DifferentialProbe
                | Part::AnalogOutput
                | Part::Ground => continue,
                _ => {}
            }
            let controls = match branch.kind {
                Part::AnalogSwitch
                | Part::Comparator
                | Part::Schmitt
                | Part::InvertingSchmitt
                | Part::TriStateBuffer
                | Part::DelayBuffer => [None, None],
                Part::AnalogSwitchSpdt => [branch.controls[0], None],
                _ => branch.controls,
            };
            for node in branch
                .terminals
                .into_iter()
                .chain(controls)
                .chain([branch.source, branch.op_amp_drive, branch.sense_source])
                .chain(
                    [branch.secondary, branch.internal]
                        .into_iter()
                        .flatten()
                        .flat_map(|(pins, _)| pins),
                )
                .flatten()
            {
                blocked[node] = true;
            }
        }
        // Walk the passive divider, stopping at independently imposed voltages.
        // Only the unclamped nodes must be isolated from storage and switch stamps.
        let mut included = vec![false; size];
        let mut nodes = vec![pin];
        included[pin] = true;
        let mut row = 0;
        while row < nodes.len() {
            let node = nodes[row];
            if blocked[node] {
                return None;
            }
            for (other, &value) in matrix.cells[node * size..(node + 1) * size]
                .iter()
                .enumerate()
            {
                if value == 0.0 || other == node {
                    continue;
                }
                if value > 0.0 || value != matrix.cells[other * size + node] {
                    return None;
                }
                if !included[other] && sources[other].is_none() {
                    included[other] = true;
                    nodes.push(other);
                }
            }
            row += 1;
        }
        let mut internal = Matrix::zero(nodes.len());
        for (row, &node) in nodes.iter().enumerate() {
            for (column, &other) in nodes.iter().enumerate() {
                internal.add(Some(row), Some(column), matrix.cells[node * size + other]);
            }
        }
        // The passive nodal matrix is symmetric. One checked solve gives
        // the transfer from every boundary voltage by reciprocity.
        let mut rhs = vec![0.0; nodes.len()];
        let mut response = rhs.clone();
        let mut residual = rhs.clone();
        rhs[0] = 1.0;
        let mut factor = internal.factor()?;
        if !factor.solve_checked(&internal, &rhs, &mut response, &mut residual)
            || response.iter().any(|&value| value < 0.0)
        {
            return None;
        }
        let mut weights = vec![0.0; size];
        let mut amplification = 0.0;
        for (&node, &resistance) in nodes.iter().zip(&response) {
            amplification = matrix.cells[node * size + node].mul_add(resistance, amplification);
            for (column, weight) in weights.iter_mut().enumerate() {
                if sources[column].is_some() {
                    *weight = (-matrix.cells[node * size + column]).mul_add(resistance, *weight);
                }
            }
        }
        let total = weights.iter().sum::<f64>();
        let error_gain = 128.0 * f64::EPSILON * amplification;
        if !(0.0..=1e-7).contains(&error_gain) || !(0.0..=1.0 + error_gain).contains(&total) {
            return None;
        }
        let inputs = sources
            .into_iter()
            .zip(weights)
            .filter_map(|(source, weight)| source.zip((weight != 0.0).then_some(weight)))
            .collect();
        Some(Self { inputs, error_gain })
    }

    fn sample(&self, branches: &[Option<Branch>], time: f64, step: f64) -> ControlReading {
        let mut voltage = 0.0;
        let mut scale = 1.0_f64;
        for &(source, weight) in &self.inputs {
            let value = source.voltage(branches, time, step);
            scale = scale.max(value.abs());
            voltage = weight.mul_add(value, voltage);
        }
        ControlReading {
            voltage,
            error: self.error_gain * scale,
        }
    }
}

impl ControlInput {
    fn new(pin: Option<usize>, branches: &[Option<Branch>], matrix: &Matrix) -> Option<Self> {
        let Some(pin) = pin else {
            return Some(Self::Ground);
        };
        if let Some(source) = ControlSource::new(pin, branches) {
            Some(Self::Source(source))
        } else {
            Divider::new(matrix, branches, pin).map(Self::Divider)
        }
    }

    fn sources_ready(&self, ready: &[bool]) -> bool {
        match self {
            Self::Ground => true,
            Self::Source(source) => ready[source.index],
            Self::Divider(divider) => divider.inputs.iter().all(|(source, _)| ready[source.index]),
        }
    }

    fn sample(&self, branches: &[Option<Branch>], time: f64, step: f64) -> ControlReading {
        let voltage = match self {
            Self::Ground => 0.0,
            Self::Source(source) => source.voltage(branches, time, step),
            Self::Divider(divider) => return divider.sample(branches, time, step),
        };
        ControlReading {
            voltage,
            error: 0.0,
        }
    }
}

impl RegionControl {
    fn sources_ready(&self, ready: &[bool]) -> bool {
        match self {
            Self::Single(input) | Self::Schmitt(input) | Self::Delay(input) => {
                input.sources_ready(ready)
            }
            Self::Differential(inputs) => inputs.iter().all(|input| input.sources_ready(ready)),
            Self::TriState { enable, data } => {
                enable.sources_ready(ready) && data.sources_ready(ready)
            }
        }
    }

    fn selected(
        &self,
        branch: &Branch,
        branches: &[Option<Branch>],
        time: f64,
        step: f64,
    ) -> Option<u8> {
        let selected = match self {
            Self::Single(input) => input
                .sample(branches, time, step)
                .above(branch.extra[1])
                .map(|high| high ^ (branch.extra[2] != 0.0)),
            Self::Differential([positive, negative]) => {
                let positive = positive.sample(branches, time, step);
                let negative = negative.sample(branches, time, step);
                ControlReading {
                    voltage: positive.voltage - negative.voltage,
                    error: positive.error + negative.error,
                }
                .above(Branch::COMPARATOR_THRESHOLD)
            }
            Self::Schmitt(input) => {
                let reading = input.sample(branches, time, step);
                reading.above(branch.schmitt_threshold())?;
                Some(branch.schmitt_high_for(reading.voltage))
            }
            Self::Delay(input) => {
                let reading = input.sample(branches, time, step);
                reading.above(branch.extra[0])?;
                Some(reading.voltage > branch.extra[0])
            }
            Self::TriState { enable, data } => {
                let threshold = branch.extra[2] * 0.5;
                let enabled = enable.sample(branches, time, step).above(threshold)?;
                let data = data.sample(branches, time, step);
                data.above(threshold)?;
                return Some(u8::from(enabled) | (u8::from(data.voltage > threshold) << 1));
            }
        };
        selected.map(u8::from)
    }
}

impl SwitchedPlan {
    pub(super) fn new(
        matrix: &Matrix,
        storage: &[usize],
        branches: &[Option<Branch>],
        devices: Vec<usize>,
    ) -> Option<Self> {
        if devices.len() > u128::BITS as usize / 2 {
            return None;
        }
        let mut waiting: Vec<_> = devices
            .into_iter()
            .map(|index| {
                let branch = branches[index].as_ref()?;
                let input = |pin| ControlInput::new(pin, branches, matrix);
                let control = match branch.kind {
                    Part::AnalogSwitch => Some(RegionControl::Single(input(branch.controls[0])?)),
                    Part::AnalogSwitchSpdt => {
                        Some(RegionControl::Single(input(branch.controls[1])?))
                    }
                    Part::Comparator => Some(RegionControl::Differential([
                        input(branch.controls[0])?,
                        input(branch.controls[1])?,
                    ])),
                    Part::Schmitt | Part::InvertingSchmitt => {
                        Some(RegionControl::Schmitt(input(branch.controls[0])?))
                    }
                    Part::DelayBuffer => Some(RegionControl::Delay(input(branch.controls[0])?)),
                    Part::TriStateBuffer => Some(RegionControl::TriState {
                        enable: input(branch.controls[1])?,
                        data: input(branch.controls[0])?,
                    }),
                    _ => None,
                };
                Some(RegionDevice { index, control })
            })
            .collect::<Option<_>>()?;
        // Sample each device only after the ideal outputs that feed it have
        // been determined. A feedback cycle has no such order.
        let mut ready: Vec<_> = branches
            .iter()
            .map(|branch| {
                branch
                    .as_ref()
                    .is_none_or(|branch| !sampled_output(branch.kind))
            })
            .collect();
        let mut devices = Vec::with_capacity(waiting.len());
        while !waiting.is_empty() {
            let next = waiting.iter().position(|device| {
                device
                    .control
                    .as_ref()
                    .is_none_or(|control| control.sources_ready(&ready))
            })?;
            let device = waiting.remove(next);
            ready[device.index] = true;
            devices.push(device);
        }
        let sampled_controls = devices.iter().any(|device| device.control.is_some());
        Some(Self {
            matrix: matrix.clone(),
            storage: storage.to_vec(),
            devices,
            sampled_controls,
            regions: VecDeque::with_capacity(4),
        })
    }

    pub(super) fn advance(
        &mut self,
        branches: &mut [Option<Branch>],
        lines: &[Option<models::Line>],
        candidate: &mut [f64],
        time: f64,
        settings: Settings,
    ) -> Option<f64> {
        let mut pattern = 0;
        let mut resolved = true;
        for (slot, device) in self.devices.iter().enumerate() {
            let region = if let Some(control) = &device.control {
                let branch = branches[device.index].as_ref().unwrap();
                if resolved
                    && let Some(selected) =
                        control.selected(branch, branches, time, settings.step())
                {
                    let changes_matrix = !sampled_output(branch.kind);
                    // Keep the sampled control separate from accepted device
                    // history, since these steps can still fall back to Newton.
                    branches[device.index].as_mut().unwrap().state[3] = f64::from(selected);
                    // Bit zero selects the conductance. Tri-state data only changes the RHS.
                    u64::from(changes_matrix && selected & 1 != 0)
                } else {
                    resolved = false;
                    0
                }
            } else {
                let branch = branches[device.index].as_mut().unwrap();
                branch.prepare_model(settings);
                if branch.kind == Part::Relay {
                    branch.position.unwrap_or(0)
                } else {
                    u64::from(branch.closed)
                }
            };
            pattern |= u128::from(region) << (2 * slot);
        }
        if !resolved {
            if let Some(plan) = self
                .regions
                .front_mut()
                .and_then(|region| region.plan.as_mut())
            {
                plan.restart();
            }
            return None;
        }
        if self
            .regions
            .front()
            .is_none_or(|region| region.pattern != pattern)
        {
            let region = if let Some(index) = self
                .regions
                .iter()
                .position(|region| region.pattern == pattern)
            {
                let mut region = self.regions.remove(index).unwrap();
                if let Some(plan) = &mut region.plan {
                    plan.restart();
                }
                region
            } else {
                if self.regions.len() == 4 {
                    self.regions.pop_back();
                }
                let mut matrix = self.matrix.clone();
                for (slot, device) in self.devices.iter().enumerate() {
                    let branch = branches[device.index].as_ref().unwrap();
                    let selected = (pattern >> (2 * slot)) & 1 != 0;
                    match branch.kind {
                        Part::Relay => branch.stamp_relay_contacts(&mut matrix),
                        Part::AnalogSwitch => matrix
                            .conductance(branch.terminals, branch.switch_conductance_for(selected)),
                        Part::AnalogSwitchSpdt => {
                            branch.stamp_spdt(&mut matrix, branch.spdt_conductances_for(selected));
                        }
                        Part::Comparator => matrix.conductance(
                            branch.terminals,
                            branch.comparator_conductance_for(selected),
                        ),
                        Part::TriStateBuffer => {
                            let (g, _) = branch.tristate_drive_for(u8::from(selected));
                            matrix.conductance(branch.terminals, g);
                        }
                        Part::Schmitt | Part::InvertingSchmitt | Part::DelayBuffer => {}
                        _ => matrix.conductance(branch.terminals, branch.conductance),
                    }
                }
                RegionPlan {
                    pattern,
                    plan: Plan::new(&matrix, branches, &self.storage, settings),
                }
            };
            self.regions.push_front(region);
        }
        let region = self.regions.front_mut().unwrap();
        let plan = region.plan.as_mut()?;
        if !plan.ready(branches, time) {
            return None;
        }
        let step = plan.advance(branches, lines, candidate, time, settings.step());
        if step.is_none() {
            region.plan = None;
        }
        let end = step?;
        if self.sampled_controls {
            Some(time + settings.step())
        } else {
            Some(end)
        }
    }
}

struct OnePole {
    port: ports::Port,
    bias: Vec<f64>,
    response: Vec<f64>,
    sources: Vec<Source>,
    drive: f64,
    slope: f64,
    state_scale: f64,
    decay_per_step: f64,
    equilibrium: f64,
    trajectory: Option<Trajectory>,
}

struct Trajectory {
    initial: f64,
    time: f64,
    steps: u64,
}

struct Source {
    response: Vec<f64>,
    waveform: f64,
    signal: Signal,
}

#[derive(Clone, Copy)]
struct Harmonic {
    frequency: f64,
    phase: f64,
    gain: f64,
}

fn harmonics(branch: &Branch) -> impl Iterator<Item = Harmonic> {
    let tone = |frequency, phase, gain| {
        Some(Harmonic {
            frequency,
            phase,
            gain,
        })
    };
    let carrier = branch.frequency;
    let modulation = branch.extra[0];
    let terms = match branch.kind {
        Part::AcVoltage | Part::AcRail => [tone(carrier, branch.extra[1] / 360.0, 1.0), None, None],
        Part::Am => [
            tone(carrier, 0.0, 0.5),
            tone((carrier - modulation).abs(), 0.25, 0.25),
            tone(carrier + modulation, 0.25, -0.25),
        ],
        _ => [None; 3],
    };
    terms
        .into_iter()
        .flatten()
        .filter(|tone| tone.frequency > 0.0)
}

enum Signal {
    Sine(Tone),
    Piecewise {
        periodic: periodic::Periodic,
        frequency: f64,
        cycles_per_step: f64,
        phase: f64,
        drive: f64,
        state_per_cycle: f64,
    },
}

struct Tone {
    frequency: f64,
    cycles_per_step: f64,
    phase: f64,
    state_sine: f64,
    state_cosine: f64,
    rate_scale: f64,
    start: Option<ToneStart>,
}

struct ToneStart {
    sine: f64,
    cosine: f64,
    state: f64,
    quadrature: f64,
}

impl Tone {
    fn advance(
        &mut self,
        trajectory: &Trajectory,
        decay_lost: f64,
        decay: f64,
        slope: f64,
    ) -> (f64, f64, f64) {
        let start = self.start.get_or_insert_with(|| {
            let angle = TAU * (self.frequency * trajectory.time + self.phase).rem_euclid(1.0);
            let (sine, cosine) = angle.sin_cos();
            ToneStart {
                sine,
                cosine,
                state: self.state_sine.mul_add(sine, self.state_cosine * cosine),
                quadrature: self.state_sine.mul_add(cosine, -self.state_cosine * sine),
            }
        });
        let elapsed = trajectory.steps as f64 * self.cycles_per_step;
        let (sine, cosine) = (TAU * (elapsed - elapsed.round())).sin_cos();
        let waveform = start.sine.mul_add(cosine, start.cosine * sine);
        // Use cos(angle) - 1 without subtracting nearly equal numbers.
        let cosine_delta = if cosine > 0.0 {
            -(sine * sine) / (1.0 + cosine)
        } else {
            cosine - 1.0
        };
        let state = start
            .state
            .mul_add(cosine_delta + decay_lost, start.quadrature * sine);
        let quadrature = start.quadrature.mul_add(cosine, -start.state * sine);
        let rate = self
            .rate_scale
            .mul_add(quadrature, -slope * decay * start.state);
        (waveform, state, rate)
    }
}

struct StorageStep {
    state: f64,
    rate: f64,
    time: f64,
}

impl OnePole {
    fn new(
        mut clamped: ports::Clamped,
        branches: &[Option<Branch>],
        settings: Settings,
    ) -> Option<Self> {
        let (mut bias, mut response) = (clamped.bias(branches)?, clamped.unit(0, 1.0)?);
        let port = clamped.ports[0];
        let drive = port.drive(&bias, 0.0);
        let slope = port.drive(&response, 1.0);
        // The state derivative is (drive + slope * state) / storage_value.
        let state_scale = settings.step() / port.storage();
        let decay_per_step = -slope * state_scale;
        let equilibrium = if slope == 0.0 { 0.0 } else { -drive / slope };
        if slope > 0.0 || !decay_per_step.is_finite() || !equilibrium.is_finite() {
            return None;
        }
        let mut sources = Vec::new();
        for branch in branches
            .iter()
            .flatten()
            .filter(|branch| branch.kind.periodic() && branch.value != 0.0)
        {
            let piecewise = branch.piecewise_waveform().map(|shape| {
                (
                    Harmonic {
                        frequency: branch.frequency,
                        phase: branch.extra[1] / 360.0,
                        gain: 1.0,
                    },
                    Some(shape),
                )
            });
            for (tone, shape) in harmonics(branch).map(|tone| (tone, None)).chain(piecewise) {
                let mut source_response = clamped.source(branch, tone.gain)?;
                let cycles_per_step = tone.frequency * settings.step();
                if cycles_per_step <= 0.0 || !cycles_per_step.is_finite() {
                    return None;
                }
                let phase = tone.phase;
                let drive = port.drive(&source_response, 0.0);
                let signal = if let Some(shape) = shape {
                    Signal::Piecewise {
                        periodic: periodic::Periodic::new(
                            shape,
                            decay_per_step / cycles_per_step,
                            cycles_per_step.fract() == 0.0,
                        )?,
                        frequency: tone.frequency,
                        cycles_per_step,
                        phase,
                        drive,
                        state_per_cycle: (state_scale / cycles_per_step) * drive,
                    }
                } else {
                    let angle_per_step = TAU * cycles_per_step;
                    let norm = decay_per_step.hypot(angle_per_step);
                    // Solve the forced first-order equation in the sine/cosine basis.
                    let amplitude = (state_scale * drive) / norm;
                    let state_sine = amplitude * (decay_per_step / norm);
                    let state_cosine = -amplitude * (angle_per_step / norm);
                    let rate_scale = angle_per_step / state_scale;
                    if !state_sine.is_finite()
                        || !state_cosine.is_finite()
                        || !rate_scale.is_finite()
                    {
                        return None;
                    }
                    Signal::Sine(Tone {
                        frequency: tone.frequency,
                        cycles_per_step,
                        phase,
                        state_sine,
                        state_cosine,
                        rate_scale,
                        start: None,
                    })
                };
                source_response.truncate(clamped.output_size);
                sources.push(Source {
                    response: source_response,
                    waveform: 0.0,
                    signal,
                });
            }
        }
        bias.truncate(clamped.output_size);
        response.truncate(clamped.output_size);
        Some(Self {
            port,
            bias,
            response,
            sources,
            drive,
            slope,
            state_scale,
            decay_per_step,
            equilibrium,
            trajectory: None,
        })
    }

    fn advance(
        &mut self,
        branches: &[Option<Branch>],
        candidate: &mut [f64],
        time: f64,
        time_step: f64,
    ) -> Option<StorageStep> {
        let branch = branches[self.port.index].as_ref()?;
        let trajectory = self.trajectory.get_or_insert_with(|| Trajectory {
            initial: self.port.initial(branch),
            time,
            steps: 0,
        });
        trajectory.steps += 1;
        let elapsed_steps = trajectory.steps as f64;
        let exponent = self.decay_per_step * elapsed_steps;
        let initial_rate = self.slope.mul_add(trajectory.initial, self.drive);
        // Evaluate from the segment start to avoid accumulating rounding or
        // stalling when the increment per step is smaller than one ulp.
        let (mut state, mut rate, decay, decay_lost) = if exponent >= std::f64::consts::LN_2 {
            let decay = (-exponent).exp();
            (
                decay.mul_add(trajectory.initial - self.equilibrium, self.equilibrium),
                decay * initial_rate,
                decay,
                1.0 - decay,
            )
        } else {
            let decay_minus_one = (-exponent).exp_m1();
            let gain = if exponent == 0.0 {
                1.0
            } else {
                -decay_minus_one / exponent
            };
            let elapsed_scale = self.state_scale * elapsed_steps;
            (
                (gain * elapsed_scale).mul_add(initial_rate, trajectory.initial),
                (1.0 + decay_minus_one) * initial_rate,
                1.0 + decay_minus_one,
                -decay_minus_one,
            )
        };
        for source in &mut self.sources {
            let (waveform, state_change, rate_change) = match &mut source.signal {
                Signal::Sine(tone) => tone.advance(trajectory, decay_lost, decay, self.slope),
                Signal::Piecewise {
                    periodic,
                    frequency,
                    cycles_per_step,
                    phase,
                    drive,
                    state_per_cycle,
                } => {
                    let (waveform, integral) = periodic.sample(
                        || (*frequency * trajectory.time + *phase).rem_euclid(1.0),
                        elapsed_steps * *cycles_per_step,
                        decay_lost,
                    );
                    let state = integral * *state_per_cycle;
                    (
                        waveform,
                        state,
                        self.slope.mul_add(state, waveform * *drive),
                    )
                }
            };
            source.waveform = waveform;
            state += state_change;
            rate += rate_change;
        }
        if !state.is_finite() || !rate.is_finite() {
            return None;
        }
        for ((output, &bias), &response) in candidate.iter_mut().zip(&self.bias).zip(&self.response)
        {
            *output = response.mul_add(state, bias);
        }
        for source in &self.sources {
            for (output, response) in candidate.iter_mut().zip(&source.response) {
                *output = response.mul_add(source.waveform, *output);
            }
        }
        if candidate.iter().any(|output| !output.is_finite()) {
            return None;
        }
        Some(StorageStep {
            state,
            rate,
            time: elapsed_steps.mul_add(time_step, trajectory.time),
        })
    }
}
