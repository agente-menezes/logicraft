use super::{
    Branch, Lu, Matrix, Part, Settings, THERMAL_VOLTAGE, difference, exponential, models,
    semiconductor_solver, stamp_current,
};

pub(super) struct Reduction {
    diode: usize,
    model: Option<usize>,
    factor: Lu,
    response: Response,
    resistance: f64,
    accepted: Option<semiconductor_solver::DiodeSample>,
}

enum Response {
    Dense(Vec<f64>),
    Sparse(Vec<(usize, f64)>),
}

impl Response {
    fn new(values: Vec<f64>) -> Self {
        let nonzero = values.iter().filter(|&&value| value != 0.0).count();
        if nonzero < values.len() / 2 {
            Self::Sparse(
                values
                    .into_iter()
                    .enumerate()
                    .filter(|&(_, value)| value != 0.0)
                    .collect(),
            )
        } else {
            Self::Dense(values)
        }
    }

    fn apply(&self, candidate: &mut [f64], current: f64) {
        match self {
            Self::Dense(response) => {
                for (value, &response) in candidate.iter_mut().zip(response) {
                    *value = (-current).mul_add(response, *value);
                }
            }
            Self::Sparse(response) => {
                for &(index, response) in response {
                    candidate[index] = (-current).mul_add(response, candidate[index]);
                }
            }
        }
    }

    fn refine(&self, candidate: &mut [f64], correction: &mut [f64], current: f64) {
        match self {
            Self::Dense(response) => {
                for ((value, &delta), &response) in
                    candidate.iter_mut().zip(correction.iter()).zip(response)
                {
                    *value += (-current).mul_add(response, delta);
                }
            }
            Self::Sparse(response) => {
                for &(index, response) in response {
                    correction[index] = (-current).mul_add(response, correction[index]);
                }
                for (value, &delta) in candidate.iter_mut().zip(correction.iter()) {
                    *value += delta;
                }
            }
        }
    }
}

#[cfg(test)]
mod response_tests {
    use super::Response;

    #[test]
    fn sparse_refinement_corrects_variables_outside_the_diode_response() {
        let coefficients = vec![0.0, 0.5, 0.0, 0.0, 0.0, -3.0, 0.0, 0.0];
        let dense = Response::Dense(coefficients.clone());
        let sparse = Response::new(coefficients);
        assert!(matches!(sparse, Response::Sparse(_)));
        let mut expected = [2.0; 8];
        let mut actual = expected;
        dense.apply(&mut expected, 4.0);
        sparse.apply(&mut actual, 4.0);
        assert_eq!(actual, expected);

        let mut correction = [0.25; 8];
        dense.refine(&mut expected, &mut correction, -5.0);
        sparse.refine(&mut actual, &mut correction, -5.0);
        assert_eq!(actual, expected);
        assert_eq!(actual[0], 2.25);
    }
}

impl Reduction {
    pub(super) fn new(
        matrix: &Matrix,
        branches: &[Option<Branch>],
        devices: &[semiconductor_solver::Device],
        correction: &mut [f64],
    ) -> Option<Self> {
        let mut nonlinear = branches
            .iter()
            .enumerate()
            .filter_map(|(index, branch)| Some((index, branch.as_ref()?)))
            .filter(|(_, branch)| branch.nonlinear());
        let (diode, branch) = nonlinear.next()?;
        if !matches!(
            branch.kind,
            Part::Diode
                | Part::Led
                | Part::Varactor
                | Part::Zener
                | Part::TunnelDiode
                | Part::ConfigurableDiode
        ) || nonlinear.next().is_some()
            || branch.terminals[0] == branch.terminals[1]
        {
            return None;
        }
        let model = if branch.kind == Part::ConfigurableDiode {
            Some(
                devices
                    .binary_search_by_key(&diode, |device| device.index)
                    .ok()?,
            )
        } else {
            None
        };

        let mut factor = matrix.factor_cached()?;
        let mut response = vec![0.0; matrix.size()];
        let mut loaded_rhs = vec![0.0; matrix.size()];
        stamp_current(&mut loaded_rhs, branch.terminals, -1.0);
        if !factor.solve_checked(matrix, &loaded_rhs, &mut response, correction) {
            return None;
        }
        let resistance = difference(branch.terminals, &response);
        if !resistance.is_finite() || resistance < 0.0 {
            return None;
        }
        if branch.kind == Part::TunnelDiode && resistance * models::TUNNEL_NEGATIVE_SLOPE >= 0.99 {
            return None;
        }
        Some(Self {
            diode,
            model,
            factor,
            response: Response::new(response),
            resistance,
            accepted: None,
        })
    }

    pub(super) fn take_sample(&mut self) -> Option<(usize, semiconductor_solver::DiodeSample)> {
        self.accepted.take().map(|sample| (self.diode, sample))
    }

    fn check_loaded_residual(
        &self,
        matrix: &Matrix,
        rhs: &mut [f64],
        candidate: &[f64],
        correction: &mut [f64],
        terminals: [Option<usize>; 2],
        current: f64,
    ) -> bool {
        let original = terminals.map(|pin| pin.map(|index| (index, rhs[index])));
        stamp_current(rhs, terminals, current);
        let accurate = self
            .factor
            .check_residual(matrix, rhs, candidate, correction);
        for (index, value) in original.into_iter().flatten() {
            rhs[index] = value;
        }
        accurate
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Circuit inputs and caller-owned solver scratch stay explicit and separately borrowed"
    )]
    pub(super) fn solve(
        &mut self,
        matrix: &Matrix,
        branches: &[Option<Branch>],
        devices: &[semiconductor_solver::Device],
        settings: Settings,
        rhs: &mut [f64],
        candidate: &mut [f64],
        correction: &mut [f64],
    ) -> bool {
        self.accepted = None;
        candidate.copy_from_slice(rhs);
        if !self.factor.solve_in_place(candidate) {
            return false;
        }
        let branch = branches[self.diode].as_ref().unwrap();
        let model = self
            .model
            .map(|index| devices[index].diode_evaluator(settings));
        let evaluate = |voltage| {
            let (current, slope, sample) = match &model {
                Some(diode) => {
                    let (current, slope, sample) = diode(voltage);
                    (current, slope, Some(sample))
                }
                None => {
                    let (current, slope) = diode_at(branch, voltage);
                    (current, slope, None)
                }
            };
            PortEvaluation {
                current,
                slope,
                sample,
            }
        };
        let allow_roundoff = matches!(branch.kind, Part::Zener | Part::ConfigurableDiode);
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
        let Some(port) = solve_port(
            branch,
            loaded_voltage,
            loaded_resistance,
            evaluate,
            allow_roundoff,
        ) else {
            return false;
        };
        let junction_current = port.load_current;
        let expected_voltage = (-loaded_resistance).mul_add(junction_current, loaded_voltage);
        let current = conductance.mul_add(expected_voltage, junction_current);
        if !current.is_finite() {
            return false;
        }
        self.response.apply(candidate, current);

        for attempt in 0..=2 {
            let voltage = difference(branch.terminals, candidate);
            // The reconstructed voltage can differ by roundoff from the
            // scalar solution. Reuse the model evaluation only at its own voltage.
            let evaluation = if voltage.to_bits() == port.voltage.to_bits() {
                port.evaluation
            } else {
                evaluate(voltage)
            };
            let current = conductance.mul_add(voltage, evaluation.current);
            let slope = conductance + evaluation.slope;
            if self.check_loaded_residual(
                matrix,
                rhs,
                candidate,
                correction,
                branch.terminals,
                current,
            ) {
                // Large rank-one subtractions can hide an inaccurate port
                // voltage behind small full-system residuals.
                let accepted = conductance == 0.0
                    || (voltage - expected_voltage).abs() <= 1e-12 * (1.0 + expected_voltage.abs());
                if accepted {
                    self.accepted = evaluation.sample;
                }
                return accepted;
            }
            if allow_roundoff && attempt == 0 {
                // A steep current slope can make adjacent representable
                // voltages straddle the required current. Check the linear
                // equations with the load-line current plus a separate
                // roundoff bound on the junction equation.
                let imposed = junction_current;
                let voltage_scale = branch
                    .terminals
                    .into_iter()
                    .flatten()
                    .map(|index| candidate[index].abs())
                    .sum::<f64>();
                let tolerance = 16.0
                    * f64::EPSILON
                    * (current.abs() + imposed.abs() + slope.abs() * voltage_scale);
                let voltage_roundoff =
                    16.0 * f64::EPSILON * (voltage_scale + expected_voltage.abs());
                if tolerance.is_finite()
                    && (current - imposed).abs() <= tolerance
                    && (voltage - expected_voltage).abs() <= voltage_roundoff
                {
                    if self.check_loaded_residual(
                        matrix,
                        rhs,
                        candidate,
                        correction,
                        branch.terminals,
                        imposed,
                    ) {
                        self.accepted = evaluation.sample;
                        return true;
                    }
                    // Refinement below targets the original junction equation.
                    self.check_loaded_residual(
                        matrix,
                        rhs,
                        candidate,
                        correction,
                        branch.terminals,
                        current,
                    );
                }
            }
            if attempt == 2 || !self.factor.solve_in_place(correction) {
                return false;
            }
            // Newton's Jacobian differs from the base matrix by one conductance.
            // Apply its rank-one correction using the same unit-current response.
            let delta_voltage = difference(branch.terminals, correction);
            let delta_current = slope / self.resistance.mul_add(slope, 1.0) * delta_voltage;
            if !delta_current.is_finite() {
                return false;
            }
            self.response.refine(candidate, correction, delta_current);
        }
        false
    }
}

fn diode_at(branch: &Branch, voltage: f64) -> (f64, f64) {
    let scale = branch.extra[1] * THERMAL_VOLTAGE;
    if branch.kind == Part::Zener && voltage < 0.0 {
        let (current, slope) = exponential(voltage, branch.extra[0], scale);
        let (reverse, capped) = branch.zener_reverse_law(voltage);
        return (
            current - reverse,
            if capped {
                slope
            } else {
                slope + reverse / THERMAL_VOLTAGE
            },
        );
    }
    let (current, slope) = branch.diode(voltage);
    let slope = match branch.kind {
        // The tunnel model supplies a tangent for its capped law. A tangent
        // outside the root bracket is rejected by the safeguarded solve.
        Part::TunnelDiode => slope,
        _ if voltage >= 80.0 * scale => 0.0,
        _ => slope,
    };
    (current, slope)
}

#[derive(Clone, Copy)]
struct PortEvaluation {
    current: f64,
    slope: f64,
    sample: Option<semiconductor_solver::DiodeSample>,
}

struct PortPoint {
    voltage: f64,
    evaluation: PortEvaluation,
    load_current: f64,
}

fn solve_port(
    branch: &Branch,
    open_voltage: f64,
    resistance: f64,
    evaluate: impl Fn(f64) -> PortEvaluation,
    allow_roundoff: bool,
) -> Option<PortPoint> {
    if !open_voltage.is_finite() {
        return None;
    }
    let configurable = branch.kind == Part::ConfigurableDiode;
    if resistance == 0.0 || (open_voltage == 0.0 && !configurable) {
        let evaluation = evaluate(open_voltage);
        return Some(PortPoint {
            voltage: open_voltage,
            evaluation,
            load_current: evaluation.current,
        });
    }
    if branch.kind == Part::Zener
        && open_voltage < 0.0
        && open_voltage >= -resistance * branch.zener_reverse_law(0.0).0
    {
        // The reverse branch adds a nonzero current at the zero-voltage
        // limit. This interval has no root of the implemented load line.
        return None;
    }
    // A charge companion can draw current even at zero voltage. The loaded
    // residual has slope at least one, so its value at the previous voltage
    // bounds the distance to the root. The ordinary junctions bracket by sign.
    let (mut low, mut high) = (open_voltage.min(0.0), open_voltage.max(0.0));
    let mut voltage = if configurable {
        if !branch.last_voltage.is_finite() {
            return None;
        }
        branch.last_voltage
    } else {
        branch.last_voltage.clamp(low, high)
    };
    let mut point = evaluate(voltage);
    let mut residual = resistance.mul_add(point.current, voltage - open_voltage);
    if configurable {
        let bound = voltage - residual;
        if !bound.is_finite() {
            return None;
        }
        (low, high) = (voltage.min(bound), voltage.max(bound));
    }
    for _ in 0..128 {
        let PortEvaluation { current, slope, .. } = point;
        let drop = resistance * current;
        let scale = open_voltage.abs().max(voltage.abs()).max(drop.abs());
        let derivative = resistance.mul_add(slope, 1.0);
        if residual.is_finite() && scale.is_finite() && residual.abs() <= 4.0 * f64::EPSILON * scale
        {
            return Some(PortPoint {
                voltage,
                evaluation: point,
                load_current: current,
            });
        }
        if allow_roundoff
            && residual.is_finite()
            && scale.is_finite()
            && derivative.is_finite()
            && residual.abs() <= 4.0 * f64::EPSILON * (scale + derivative.abs() * voltage.abs())
        {
            return Some(PortPoint {
                voltage,
                evaluation: point,
                load_current: (open_voltage - voltage) / resistance,
            });
        }
        if residual > 0.0 {
            high = voltage;
        } else {
            low = voltage;
        }
        let next = voltage - residual / derivative;
        voltage = if (low < next) && (next < high) {
            next
        } else {
            low.midpoint(high)
        };
        if voltage == low || voltage == high {
            return None;
        }
        point = evaluate(voltage);
        residual = resistance.mul_add(point.current, voltage - open_voltage);
    }
    None
}
