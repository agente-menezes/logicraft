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
pub(super) use variable::VariablePlan;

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
    ) || (branch.kind == Part::Battery && branch.value > 0.0)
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
    matches!(kind, Part::AnalogSwitch | Part::AnalogSwitchSpdt)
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
    control: Option<SwitchControl>,
}

enum SwitchControl {
    Ground,
    Source { index: usize, sign: f64 },
}

impl SwitchControl {
    fn new(pin: Option<usize>, branches: &[Option<Branch>]) -> Option<Self> {
        let Some(pin) = pin else {
            return Some(Self::Ground);
        };
        let node = Some(pin);
        branches.iter().enumerate().find_map(|(index, source)| {
            let source = source.as_ref()?;
            if !source.kind.is_voltage_source() || source.kind == Part::Battery {
                return None;
            }
            source.source?;
            let sign = if source.terminals == [node, None] {
                1.0
            } else if source.terminals == [None, node] {
                -1.0
            } else {
                return None;
            };
            Some(Self::Source { index, sign })
        })
    }

    fn sample(&self, branches: &[Option<Branch>], time: f64) -> f64 {
        match *self {
            Self::Ground => 0.0,
            Self::Source { index, sign } => {
                sign * branches[index].as_ref().unwrap().source_voltage(time)
            }
        }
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
        let devices: Vec<_> = devices
            .into_iter()
            .map(|index| {
                let branch = branches[index].as_ref()?;
                let control = match branch.kind {
                    Part::AnalogSwitch => Some(SwitchControl::new(branch.controls[0], branches)?),
                    Part::AnalogSwitchSpdt => {
                        Some(SwitchControl::new(branch.controls[1], branches)?)
                    }
                    _ => None,
                };
                Some(RegionDevice { index, control })
            })
            .collect::<Option<_>>()?;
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
        for (slot, device) in self.devices.iter().enumerate() {
            let region = if let Some(control) = &device.control {
                let voltage = control.sample(branches, time);
                let branch = branches[device.index].as_ref().unwrap();
                u64::from(branch.switch_selected(voltage))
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
            for (slot, device) in self.devices.iter().enumerate() {
                if device.control.is_some() {
                    branches[device.index].as_mut().unwrap().state[0] =
                        ((pattern >> (2 * slot)) & 1) as f64;
                }
            }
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
