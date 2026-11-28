//! Integration with a conductance held at each accepted step.
use super::super::{Branch, Matrix, Settings, Stamp, difference};
use super::{held_resistance, linear_algebraic, network, ports, storage_count};

pub(in super::super) struct VariablePlan {
    device: usize,
    engine: Engine,
}

#[expect(
    clippy::large_enum_variant,
    reason = "The variable plan is already boxed and keeps its selected engine in that allocation"
)]
enum Engine {
    One(OnePole),
    Network(network::Network),
}

struct OnePole {
    storage: ports::Port,
    reference: f64,
    bias: Projection,
    state: Projection,
    injection: Projection,
    compensation: f64,
}

struct Projection {
    solution: Vec<f64>,
    drive: f64,
    device_voltage: f64,
}

impl Projection {
    fn new(
        mut solution: Vec<f64>,
        clamped: &ports::Clamped,
        terminals: [Option<usize>; 2],
        state: f64,
    ) -> Self {
        let drive = clamped.ports[0].drive(&solution, state);
        let device_voltage = difference(terminals, &solution);
        solution.truncate(clamped.output_size);
        Self {
            solution,
            drive,
            device_voltage,
        }
    }
}

impl VariablePlan {
    pub(in super::super) fn new(
        matrix: &Matrix,
        branches: &[Option<Branch>],
        indices: &[usize],
        device: usize,
        settings: Settings,
    ) -> Option<Self> {
        let one_pole = if let &[storage] = indices {
            let stored = branches[storage].as_ref()?;
            storage_count(stored) == 1
                && !super::held_voltage(stored)
                && branches.iter().enumerate().all(|(index, branch)| {
                    branch.as_ref().is_none_or(|branch| {
                        index == device || index == storage || linear_algebraic(branch)
                    })
                })
        } else {
            false
        };
        let mut branch = *branches[device].as_ref()?;
        debug_assert!(held_resistance(branch.kind));
        let terminals = branch.terminals;
        // Prefer an open reference port. If opening it leaves a floating
        // net or opens a winding, use the device's initial resistance.
        let (clamped, reference) = match ports::Clamped::new(matrix, branches, indices, settings) {
            Some(clamped) if clamped.ports.iter().all(|port| !port.open) => (clamped, 0.0),
            _ => {
                branch.prepare_model(settings);
                let mut reference_matrix = matrix.clone();
                reference_matrix.conductance(terminals, branch.conductance);
                (
                    ports::Clamped::new(&reference_matrix, branches, indices, settings)?,
                    branch.conductance,
                )
            }
        };
        let engine = if one_pole && clamped.ports.len() == 1 {
            Engine::One(OnePole::new(clamped, terminals, reference, branches)?)
        } else {
            Engine::Network(network::Network::with_variable(
                clamped, branches, settings, device, reference,
            )?)
        };
        Some(Self { device, engine })
    }

    pub(in super::super) fn advance(
        &mut self,
        branches: &mut [Option<Branch>],
        lines: &[Option<super::models::Line>],
        candidate: &mut [f64],
        time: f64,
        settings: Settings,
    ) -> Option<f64> {
        branches[self.device].as_mut()?.prepare_model(settings);
        match &mut self.engine {
            Engine::One(pole) => {
                let result = pole.step(branches, self.device, candidate, settings.step());
                if result.is_none() {
                    pole.compensation = 0.0;
                }
                result.map(|()| time + settings.step())
            }
            Engine::Network(network) => {
                if !network.ready(branches, time) {
                    return None;
                }
                let result = network.advance(branches, lines, candidate, time, settings.step());
                if result.is_none() {
                    network.restart();
                }
                result
            }
        }
    }
}

// The checked reference solves lose precision near a singular update or
// when the updated system depends on cancellation between large responses.
pub(super) fn conductance_update(delta: f64, resistance: f64) -> Option<(f64, f64)> {
    let product = delta * resistance;
    let denominator = delta.mul_add(resistance, 1.0);
    ((1e-8..=1e8).contains(&denominator) && denominator > 1e-8 * product.abs())
        .then(|| (delta / denominator, denominator))
}

impl OnePole {
    fn new(
        mut clamped: ports::Clamped,
        terminals: [Option<usize>; 2],
        reference: f64,
        branches: &[Option<Branch>],
    ) -> Option<Self> {
        let [port] = clamped.ports.as_slice() else {
            return None;
        };
        let storage = *port;
        let bias = Projection::new(clamped.bias(branches)?, &clamped, terminals, 0.0);
        let state = Projection::new(clamped.unit(0, 1.0)?, &clamped, terminals, 1.0);
        let injection = Projection::new(clamped.injection(terminals)?, &clamped, terminals, 0.0);
        Some(Self {
            storage,
            reference,
            bias,
            state,
            injection,
            compensation: 0.0,
        })
    }

    fn step(
        &mut self,
        branches: &mut [Option<Branch>],
        device: usize,
        candidate: &mut [f64],
        dt: f64,
    ) -> Option<()> {
        let device = branches[device].as_ref()?;
        let terminals = device.terminals;
        let delta = device.conductance - self.reference;
        let (response, denominator) = conductance_update(delta, self.injection.device_voltage)?;
        let drive_shift = -self.injection.drive * response;
        let bias = drive_shift.mul_add(self.bias.device_voltage, self.bias.drive);
        let slope = drive_shift.mul_add(self.state.device_voltage, self.state.drive);
        let scale = dt / self.storage.storage();
        let exponent = -slope * scale;
        if !exponent.is_finite() || exponent < 0.0 {
            return None;
        }

        let branch = branches[self.storage.index].as_mut()?;
        let previous = self.storage.initial(branch);
        let initial_drive = slope.mul_add(previous, bias);
        let decay = (-exponent).exp();
        let (state, compensation) = if exponent >= std::f64::consts::LN_2 {
            let target = -bias / slope;
            (decay.mul_add(previous - target, target), 0.0)
        } else {
            let gain = if exponent == 0.0 {
                1.0
            } else {
                -(-exponent).exp_m1() / exponent
            };
            let increment = (gain * scale).mul_add(initial_drive, -self.compensation);
            let next = previous + increment;
            (next, (next - previous) - increment)
        };
        let drive = decay * initial_drive;
        if !state.is_finite() || !drive.is_finite() {
            return None;
        }
        let injected = -response
            * self
                .state
                .device_voltage
                .mul_add(state, self.bias.device_voltage);
        for (index, output) in candidate.iter_mut().enumerate() {
            let voltage = self.state.solution[index].mul_add(state, self.bias.solution[index]);
            *output = self.injection.solution[index].mul_add(injected, voltage);
            if !output.is_finite() {
                return None;
            }
        }
        // Check the equation at the changed port before committing storage.
        let expected = self
            .state
            .device_voltage
            .mul_add(state, self.bias.device_voltage)
            / denominator;
        let actual = difference(terminals, candidate);
        if (actual - expected).abs() > 1e-10 * (1.0 + expected.abs()) {
            return None;
        }
        self.storage.save(branch, state, drive);
        self.compensation = compensation;
        Some(())
    }
}
