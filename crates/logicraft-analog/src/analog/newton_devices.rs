//! Device linearization and convergence for a single Newton attempt.
use super::{
    Branch, Part, Settings, Stamp, current_agrees, difference, semiconductor_solver, stamp_current,
};

pub(super) struct Devices<'a> {
    branches: &'a [Option<Branch>],
    semiconductors: &'a [semiconductor_solver::Device],
    settings: Settings,
    junction_voltage: Vec<f64>,
    transistor_voltages: Vec<[f64; 3]>,
    semiconductor_trials: Vec<semiconductor_solver::Trial>,
}

impl<'a> Devices<'a> {
    pub(super) fn new(
        branches: &'a [Option<Branch>],
        semiconductors: &'a [semiconductor_solver::Device],
        settings: Settings,
        accepted: &[f64],
    ) -> Self {
        Self {
            branches,
            semiconductors,
            settings,
            junction_voltage: branches
                .iter()
                .map(|branch| branch.map_or(0.0, |b| b.last_voltage))
                .collect(),
            transistor_voltages: branches
                .iter()
                .map(|branch| {
                    branch
                        .filter(|b| b.kind.transistor())
                        .map_or([0.0; 3], |b| b.transistor_voltages(accepted))
                })
                .collect(),
            semiconductor_trials: semiconductors
                .iter()
                .map(|device| device.trial(accepted))
                .collect(),
        }
    }

    pub(super) fn stamp(
        &mut self,
        candidate: &[f64],
        matrix: &mut impl Stamp,
        rhs: &mut [f64],
        try_op_amp_limit: bool,
    ) {
        for ((branch, guess), transistor_bias) in self
            .branches
            .iter()
            .zip(&mut self.junction_voltage)
            .zip(&mut self.transistor_voltages)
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
                        self.settings.step(),
                        try_op_amp_limit,
                    );
                    branch.stamp_op_amp_drive(matrix, constraint);
                    rhs[drive] = constraint.rhs;
                }
            }
            if branch.step_model {
                branch.stamp_changing_model(matrix, rhs, candidate, self.settings);
            }
        }
        for (device, trial) in self
            .semiconductors
            .iter()
            .zip(&mut self.semiconductor_trials)
        {
            device.stamp(trial, candidate, self.settings, matrix, rhs);
        }
    }

    // A saturated amplifier's tangent can jump across both rails. Put the
    // next iterate inside its linear region so feedback can settle.
    pub(super) fn damping(&self, candidate: &[f64], next: &[f64]) -> f64 {
        self.branches
            .iter()
            .flatten()
            .fold(1.0_f64, |step, branch| {
                if branch.kind != Part::OpAmp {
                    return step;
                }
                let before = difference(branch.controls, candidate);
                let after = difference(branch.controls, next);
                let half_range = (branch.extra[1] - branch.extra[0]).abs() * 0.5;
                if before.is_sign_positive() != after.is_sign_positive()
                    && before.abs().min(after.abs()) * branch.value > half_range
                {
                    step.min(before / (before - after))
                } else {
                    step
                }
            })
    }

    pub(super) fn converged(&self, candidate: &[f64], next: &[f64]) -> bool {
        let settings = self.settings;
        let branches_converged = self
            .branches
            .iter()
            .zip(&self.junction_voltage)
            .zip(&self.transistor_voltages)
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
                    (actual - guess).abs() <= 0.01 && current_agrees(actual_current, predicted)
                } else if branch.kind.transistor() {
                    branch.transistor_converged(branch.transistor_voltages(next), *transistor_bias)
                } else if branch.kind == Part::AnalogSwitch {
                    branch.switch_conductance(next) == branch.switch_conductance(candidate)
                } else if branch.kind == Part::OpAmp {
                    branch.opamp_tangent(difference(branch.controls, next))
                        == branch.opamp_tangent(difference(branch.controls, candidate))
                } else if let Some(model) = &branch.op_amp {
                    (!model.has_limits()
                        || branch.op_amp_constraint(model, next)
                            == branch.op_amp_constraint(model, candidate))
                        && (branch.op_amp_drive.is_none()
                            || branch.op_amp_drive_constraint(model, next, settings.step(), false)
                                == branch.op_amp_drive_constraint(
                                    model,
                                    candidate,
                                    settings.step(),
                                    false,
                                ))
                } else {
                    !branch.step_model || branch.model_converged(candidate, next, settings)
                }
            });
        let semiconductors_converged = self
            .semiconductors
            .iter()
            .zip(&self.semiconductor_trials)
            .all(|(device, trial)| device.converged(trial, next, settings));
        branches_converged && semiconductors_converged
    }
}
