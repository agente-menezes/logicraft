//! One-pole integration with a conductance held at each accepted step.
use super::super::{Branch, Matrix, Settings, Stamp, difference};
use super::{held_resistance, linear_algebraic, ports, storage_count};

pub(in super::super) struct VariablePlan {
    storage: ports::Port,
    device: usize,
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
        let [storage] = *indices else { return None };
        if storage_count(branches[storage].as_ref()?) != 1
            || !branches.iter().enumerate().all(|(index, branch)| {
                branch.as_ref().is_none_or(|branch| {
                    index == device || index == storage || linear_algebraic(branch)
                })
            })
            || super::held_voltage(branches[storage].as_ref()?)
        {
            return None;
        }
        let mut branch = *branches[device].as_ref()?;
        debug_assert!(held_resistance(branch.kind));
        let terminals = branch.terminals;
        // Prefer an open reference port. If opening it leaves a floating
        // net in the clamped system, use the device's initial resistance.
        let (mut clamped, reference) =
            match ports::Clamped::new(matrix, branches, indices, settings) {
                Some(clamped) => (clamped, 0.0),
                None => {
                    branch.prepare_model(settings);
                    let mut reference_matrix = matrix.clone();
                    reference_matrix.conductance(terminals, branch.conductance);
                    (
                        ports::Clamped::new(&reference_matrix, branches, indices, settings)?,
                        branch.conductance,
                    )
                }
            };
        let [port] = clamped.ports.as_slice() else {
            return None;
        };
        let storage = *port;
        let bias = Projection::new(clamped.bias(branches)?, &clamped, terminals, 0.0);
        let state = Projection::new(clamped.unit(0, 1.0)?, &clamped, terminals, 1.0);
        let injection = Projection::new(clamped.injection(terminals)?, &clamped, terminals, 0.0);
        Some(Self {
            storage,
            device,
            reference,
            bias,
            state,
            injection,
            compensation: 0.0,
        })
    }

    pub(in super::super) fn advance(
        &mut self,
        branches: &mut [Option<Branch>],
        candidate: &mut [f64],
        time: f64,
        settings: Settings,
    ) -> Option<f64> {
        let device = branches[self.device].as_mut()?;
        device.prepare_model(settings);
        let result = self.step(branches, candidate, settings.step());
        if result.is_none() {
            self.compensation = 0.0;
        }
        result.map(|()| time + settings.step())
    }

    fn step(
        &mut self,
        branches: &mut [Option<Branch>],
        candidate: &mut [f64],
        dt: f64,
    ) -> Option<()> {
        let device = branches[self.device].as_ref()?;
        let terminals = device.terminals;
        let delta = device.conductance - self.reference;
        let product = delta * self.injection.device_voltage;
        let denominator = delta.mul_add(self.injection.device_voltage, 1.0);
        // A nearly singular or highly amplified rank-one update can erase
        // the precision of the checked reference solves.
        if !denominator.is_finite()
            || !(1e-8..=1e8).contains(&denominator)
            || denominator <= 1e-8 * product.abs()
        {
            return None;
        }
        let response = delta / denominator;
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
