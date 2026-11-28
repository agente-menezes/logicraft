use super::{Branch, Lu, Matrix, Part, THERMAL_VOLTAGE, difference, stamp_current};

pub(super) struct Reduction {
    diode: usize,
    factor: Lu,
    response: Vec<f64>,
    resistance: f64,
    loaded_rhs: Vec<f64>,
}

impl Reduction {
    pub(super) fn new(
        matrix: &Matrix,
        branches: &[Option<Branch>],
        correction: &mut [f64],
    ) -> Option<Self> {
        let mut nonlinear = branches
            .iter()
            .enumerate()
            .filter_map(|(index, branch)| Some((index, branch.as_ref()?)))
            .filter(|(_, branch)| branch.nonlinear());
        let (diode, branch) = nonlinear.next()?;
        if !matches!(branch.kind, Part::Diode | Part::Led | Part::Varactor)
            || nonlinear.next().is_some()
            || branch.terminals[0] == branch.terminals[1]
        {
            return None;
        }

        let mut factor = matrix.factor_cached()?;
        let mut response = vec![0.0; matrix.size];
        let mut loaded_rhs = vec![0.0; matrix.size];
        stamp_current(&mut loaded_rhs, branch.terminals, -1.0);
        if !factor.solve_checked(matrix, &loaded_rhs, &mut response, correction) {
            return None;
        }
        let resistance = difference(branch.terminals, &response);
        if !resistance.is_finite() || resistance < 0.0 {
            return None;
        }
        Some(Self {
            diode,
            factor,
            response,
            resistance,
            loaded_rhs,
        })
    }

    pub(super) fn solve(
        &mut self,
        matrix: &Matrix,
        branches: &[Option<Branch>],
        rhs: &[f64],
        candidate: &mut [f64],
        correction: &mut [f64],
    ) -> bool {
        candidate.copy_from_slice(rhs);
        if !self.factor.kernel.solve(candidate) {
            return false;
        }
        let branch = branches[self.diode].as_ref().unwrap();
        let open_voltage = difference(branch.terminals, candidate);
        let conductance = if branch.kind == Part::Varactor {
            branch.conductance
        } else {
            0.0
        };
        // The capacitor companion changes at each step. Eliminate it in
        // the scalar port equation before solving the junction current.
        let denominator = self.resistance.mul_add(conductance, 1.0);
        if !(1.0..=1e8).contains(&denominator) {
            return false;
        }
        let loaded_voltage = open_voltage / denominator;
        let loaded_resistance = self.resistance / denominator;
        let Some(junction_current) = port_current(branch, loaded_voltage, loaded_resistance) else {
            return false;
        };
        let expected_voltage = (-loaded_resistance).mul_add(junction_current, loaded_voltage);
        let current = conductance.mul_add(expected_voltage, junction_current);
        for (value, &response) in candidate.iter_mut().zip(&self.response) {
            *value = (-current).mul_add(response, *value);
        }

        for attempt in 0..=2 {
            let voltage = difference(branch.terminals, candidate);
            let (current, slope) = diode_at(branch, voltage);
            let current = conductance.mul_add(voltage, current);
            let slope = conductance + slope;
            self.loaded_rhs.copy_from_slice(rhs);
            stamp_current(&mut self.loaded_rhs, branch.terminals, current);
            if self
                .factor
                .check_residual(matrix, &self.loaded_rhs, candidate, correction)
            {
                // Large rank-one subtractions can hide an inaccurate port
                // voltage behind small full-system residuals.
                return conductance == 0.0
                    || (voltage - expected_voltage).abs()
                        <= 1e-12 * (1.0 + expected_voltage.abs());
            }
            if attempt == 2 || !self.factor.kernel.solve(correction) {
                return false;
            }
            // Newton's Jacobian differs from the base matrix by one conductance.
            // Apply its rank-one correction using the same unit-current response.
            let delta_voltage = difference(branch.terminals, correction);
            let delta_current = slope / self.resistance.mul_add(slope, 1.0) * delta_voltage;
            for ((value, &delta), &response) in candidate
                .iter_mut()
                .zip(correction.iter())
                .zip(&self.response)
            {
                *value += (-delta_current).mul_add(response, delta);
            }
        }
        false
    }
}

fn diode_at(branch: &Branch, voltage: f64) -> (f64, f64) {
    let (current, slope) = branch.diode(voltage);
    // The implemented current law becomes constant past its exponent cap.
    let limit = 80.0 * (branch.extra[1] * THERMAL_VOLTAGE);
    (current, if voltage >= limit { 0.0 } else { slope })
}

fn port_current(branch: &Branch, open_voltage: f64, resistance: f64) -> Option<f64> {
    if !open_voltage.is_finite() {
        return None;
    }
    if open_voltage == 0.0 || resistance == 0.0 {
        return Some(branch.diode(open_voltage).0);
    }
    // For a monotone junction, the loaded voltage lies between zero and the
    // open-circuit voltage. Use Newton inside that bracket and bisect otherwise.
    let mut low = open_voltage.min(0.0);
    let mut high = open_voltage.max(0.0);
    let mut voltage = branch.last_voltage.clamp(low, high);
    for _ in 0..128 {
        let (current, slope) = diode_at(branch, voltage);
        let drop = resistance * current;
        let residual = resistance.mul_add(current, voltage - open_voltage);
        let scale = open_voltage.abs().max(voltage.abs()).max(drop.abs());
        if residual.is_finite() && scale.is_finite() && residual.abs() <= 4.0 * f64::EPSILON * scale
        {
            return Some(current);
        }
        if residual > 0.0 {
            high = voltage;
        } else {
            low = voltage;
        }
        let derivative = resistance.mul_add(slope, 1.0);
        let next = voltage - residual / derivative;
        voltage = if (low < next) && (next < high) {
            next
        } else {
            low.midpoint(high)
        };
        if voltage == low || voltage == high {
            return None;
        }
    }
    None
}
