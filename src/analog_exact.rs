use super::{Branch, Matrix, Part, Settings, difference, stamp_current};

pub(super) fn storage_branch(branches: &[Option<Branch>]) -> Option<usize> {
    let mut storage = None;
    for (index, branch) in branches.iter().enumerate() {
        let Some(branch) = branch else { continue };
        match branch.kind {
            Part::Capacitor | Part::Inductor => {
                if storage.is_some() || branch.terminals[0] == branch.terminals[1] {
                    return None;
                }
                storage = Some(index);
            }
            Part::Resistor
            | Part::Potentiometer
            | Part::Thermistor
            | Part::Photoresistor
            | Part::DcVoltage
            | Part::DcRail
            | Part::VariableRail
            | Part::Current
            | Part::Ground
            | Part::Ammeter
            | Part::Probe
            | Part::DifferentialProbe
            | Part::AnalogOutput => {}
            part if part.mechanical() => {}
            _ => return None,
        }
    }
    storage
}

pub(super) struct OnePole {
    index: usize,
    capacitor: bool,
    bias: Vec<f64>,
    response: Vec<f64>,
    drive: f64,
    slope: f64,
    state_scale: f64,
    decay_per_step: f64,
    equilibrium: f64,
    trajectory: Option<Trajectory>,
}

struct Trajectory {
    initial: f64,
    steps: u64,
}

pub(super) struct StorageStep {
    pub index: usize,
    pub voltage: f64,
    pub current: f64,
}

impl OnePole {
    pub(super) fn new(
        base: &Matrix,
        branches: &[Option<Branch>],
        index: usize,
        settings: Settings,
    ) -> Option<Self> {
        let storage = branches[index].as_ref()?;
        let capacitor = storage.kind == Part::Capacitor;
        let mut matrix = Matrix::zero(base.size + usize::from(capacitor));
        for (row, destination) in base
            .cells
            .chunks_exact(base.size)
            .zip(matrix.cells.chunks_exact_mut(matrix.size))
        {
            destination[..base.size].copy_from_slice(row);
        }
        let mut unit = vec![0.0; matrix.size];
        if capacitor {
            // Clamp the internal capacitor voltage, including its series resistor.
            let source = Some(base.size);
            matrix.voltage_source(storage.terminals, base.size);
            matrix.add(source, source, -storage.series_resistance);
            unit[base.size] = 1.0;
        } else {
            // Clamp the inductor current, with its series drop accounted for below.
            stamp_current(&mut unit, storage.terminals, 1.0);
        }
        let mut rhs = vec![0.0; matrix.size];
        for branch in branches.iter().flatten() {
            if let Some(source) = branch.source {
                rhs[source] = branch.source_voltage(0.0);
            }
            if branch.kind == Part::Current {
                stamp_current(&mut rhs, branch.terminals, branch.history(false));
            }
        }
        let mut factor = matrix.factor()?;
        let mut bias = vec![0.0; matrix.size];
        let mut response = vec![0.0; matrix.size];
        let mut correction = vec![0.0; matrix.size];
        if !factor.solve_checked(&matrix, &rhs, &mut bias, &mut correction)
            || !factor.solve_checked(&matrix, &unit, &mut response, &mut correction)
        {
            return None;
        }
        let (drive, slope, storage_value) = if capacitor {
            (bias.pop()?, response.pop()?, storage.value * 1e-6)
        } else {
            (
                difference(storage.terminals, &bias),
                difference(storage.terminals, &response) - storage.series_resistance,
                storage.value,
            )
        };
        // The state derivative is (drive + slope * state) / storage_value.
        let state_scale = settings.step() / storage_value;
        let decay_per_step = -slope * state_scale;
        let equilibrium = if slope == 0.0 { 0.0 } else { -drive / slope };
        if slope > 0.0 || !decay_per_step.is_finite() || !equilibrium.is_finite() {
            return None;
        }
        Some(Self {
            index,
            capacitor,
            bias,
            response,
            drive,
            slope,
            state_scale,
            decay_per_step,
            equilibrium,
            trajectory: None,
        })
    }

    pub(super) fn advance(
        &mut self,
        branches: &[Option<Branch>],
        candidate: &mut [f64],
    ) -> Option<StorageStep> {
        let branch = branches[self.index].as_ref()?;
        let trajectory = self.trajectory.get_or_insert_with(|| Trajectory {
            initial: if self.capacitor {
                branch.last_voltage
            } else {
                branch.last_current
            },
            steps: 0,
        });
        trajectory.steps += 1;
        let elapsed_steps = trajectory.steps as f64;
        let exponent = self.decay_per_step * elapsed_steps;
        let initial_rate = self.slope.mul_add(trajectory.initial, self.drive);
        // Evaluate from the segment start to avoid accumulating rounding or
        // stalling when the increment per step is smaller than one ulp.
        let (state, rate) = if exponent >= std::f64::consts::LN_2 {
            let decay = (-exponent).exp();
            (
                decay.mul_add(trajectory.initial - self.equilibrium, self.equilibrium),
                decay * initial_rate,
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
            )
        };
        if !state.is_finite() || !rate.is_finite() {
            return None;
        }
        for ((output, &bias), &response) in candidate.iter_mut().zip(&self.bias).zip(&self.response)
        {
            *output = response.mul_add(state, bias);
        }
        if candidate.iter().any(|output| !output.is_finite()) {
            return None;
        }
        let (voltage, current) = if self.capacitor {
            (state, rate)
        } else {
            (rate, state)
        };
        Some(StorageStep {
            index: self.index,
            voltage,
            current,
        })
    }
}
