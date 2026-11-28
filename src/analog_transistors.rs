//! Three-terminal DC device models for the analog kernel.
use super::{Branch, Part, Stamp, THERMAL_VOLTAGE, current_agrees, exponential, limit_forward};

const BODY_SATURATION: f64 = 1.7143528192808883e-7;
const JUNCTION_LEAKAGE: f64 = 1e-12;
const CHANNEL_LEAKAGE: f64 = 1e-8;

pub(super) fn limit_polarized_junction(
    target: f64,
    old: f64,
    polarity: f64,
    saturation: f64,
    scale: f64,
) -> f64 {
    polarity * limit_forward(polarity * target, polarity * old, saturation, scale)
}

pub(super) fn limit_bipolar_bias(
    target: [f64; 3],
    old: [f64; 3],
    polarity: f64,
    saturation: f64,
) -> [f64; 3] {
    let [base, collector, emitter] = target;
    let limit = |terminal, old_terminal| {
        base - limit_polarized_junction(
            base - terminal,
            old[0] - old_terminal,
            polarity,
            saturation,
            THERMAL_VOLTAGE,
        )
    };
    [base, limit(collector, old[1]), limit(emitter, old[2])]
}

#[derive(Default)]
pub(super) struct Linearization {
    current: [f64; 3],
    slopes: [[f64; 3]; 3],
}

impl Linearization {
    pub(super) fn new(current: [f64; 3], slopes: [[f64; 3]; 3]) -> Self {
        Self { current, slopes }
    }
    fn add(&mut self, from: usize, to: usize, current: f64, slopes: [f64; 3]) {
        self.current[from] += current;
        self.current[to] -= current;
        for (i, slope) in slopes.into_iter().enumerate() {
            self.slopes[from][i] += slope;
            self.slopes[to][i] -= slope;
        }
    }

    fn junction(&mut self, [a, b]: [usize; 2], current: f64, slope: f64) {
        let mut slopes = [0.0; 3];
        slopes[a] = slope;
        slopes[b] = -slope;
        self.add(a, b, current, slopes);
    }

    pub(super) fn stamp(
        &self,
        pins: [Option<usize>; 3],
        voltages: [f64; 3],
        matrix: &mut impl Stamp,
        rhs: &mut [f64],
    ) {
        for (i, row) in pins.iter().copied().enumerate() {
            let Some(row) = row else {
                continue;
            };
            let mut offset = self.current[i];
            for (j, column) in pins.iter().copied().enumerate() {
                let slope = self.slopes[i][j];
                matrix.add(Some(row), column, slope);
                offset -= slope * voltages[j];
            }
            rhs[row] -= offset;
        }
    }

    pub(super) fn terminal_currents(&self) -> [f64; 3] {
        self.current
    }

    pub(super) fn main_current(&self) -> f64 {
        self.current[1]
    }

    pub(super) fn predicts(&self, other: &Self, delta: [f64; 3]) -> bool {
        self.current.iter().zip(self.slopes).zip(other.current).all(
            |((&current, slopes), actual)| {
                let predicted = slopes
                    .into_iter()
                    .zip(delta)
                    .fold(current, |sum, (slope, change)| slope.mul_add(change, sum));
                current_agrees(actual, predicted)
            },
        )
    }
}

impl Branch {
    pub(super) fn transistor_pins(&self) -> [Option<usize>; 3] {
        [self.controls[0], self.terminals[0], self.terminals[1]]
    }

    pub(super) fn transistor_voltages(&self, x: &[f64]) -> [f64; 3] {
        self.transistor_pins().map(|pin| pin.map_or(0.0, |i| x[i]))
    }

    fn polarity(&self) -> f64 {
        if matches!(self.kind, Part::Pnp | Part::Pmos | Part::Pjfet) {
            -1.0
        } else {
            1.0
        }
    }

    fn body_diode(&self) -> Option<[usize; 2]> {
        if matches!(self.kind, Part::Nmos | Part::Pmos) && self.extra[2] != 0.0 {
            Some(if self.kind == Part::Nmos {
                [2, 1]
            } else {
                [1, 2]
            })
        } else {
            None
        }
    }

    fn jfet_gate(&self) -> Option<[usize; 2]> {
        match self.kind {
            Part::Njfet => Some([0, 2]),
            Part::Pjfet => Some([2, 0]),
            _ => None,
        }
    }

    pub(super) fn limit_transistor(&self, target: [f64; 3], old: [f64; 3]) -> [f64; 3] {
        if self.kind.bipolar() {
            return limit_bipolar_bias(target, old, self.polarity(), self.extra[0]);
        }
        let mut next = target;
        if self.kind == Part::Triode {
            for terminal in [0, 2] {
                next[terminal] = target[terminal].clamp(old[terminal] - 0.5, old[terminal] + 0.5);
            }
        } else if let Some(([anode, cathode], terminal)) = self
            .jfet_gate()
            .map(|junction| (junction, 0))
            .or_else(|| self.body_diode().map(|junction| (junction, 1)))
        {
            let v = limit_forward(
                target[anode] - target[cathode],
                old[anode] - old[cathode],
                BODY_SATURATION,
                2.0 * THERMAL_VOLTAGE,
            );
            next[terminal] = if anode == terminal {
                target[2] + v
            } else {
                target[2] - v
            };
        }
        next
    }

    pub(super) fn transistor_converged(&self, actual: [f64; 3], tangent: [f64; 3]) -> bool {
        let close = |i: usize, j: usize| {
            ((actual[i] - actual[j]) - (tangent[i] - tangent[j])).abs() <= 1e-3
        };
        close(0, 2)
            && close(1, 2)
            && self.transistor_model(tangent).predicts(
                &self.transistor_model(actual),
                std::array::from_fn(|i| actual[i] - tangent[i]),
            )
    }

    pub(super) fn transistor_model(&self, v: [f64; 3]) -> Linearization {
        let mut model = Linearization::default();
        let p = self.polarity();
        if self.kind == Part::Triode {
            let grid = v[0] - v[2];
            let plate = v[1] - v[2];
            let drive = grid + plate / self.value;
            let gate_g = if grid > 0.01 { 1.0 / 6000.0 } else { 1e-8 };
            model.junction([0, 2], grid * gate_g, gate_g);
            if drive <= 0.0 {
                model.junction([1, 2], plate * 1e-8, 1e-8);
            } else {
                let slope = 1.5 * drive.sqrt() / self.extra[0];
                model.add(
                    1,
                    2,
                    drive.powf(1.5) / self.extra[0],
                    [
                        slope,
                        slope / self.value,
                        -slope * (1.0 + self.value.recip()),
                    ],
                );
            }
        } else if self.kind.bipolar() {
            let saturation = self.extra[0];
            let junction = |end: usize| {
                let vn = p * (v[0] - v[end]);
                let (i, g) = if vn > -5.0 * THERMAL_VOLTAGE {
                    exponential(vn, saturation, THERMAL_VOLTAGE)
                } else {
                    (-saturation, -saturation / vn)
                };
                (i + vn * JUNCTION_LEAKAGE, g + JUNCTION_LEAKAGE)
            };
            let (forward, gf) = junction(2);
            let (reverse, gr) = junction(1);
            let beta_forward = self.value;
            let beta_reverse = self.extra[1];
            model.junction([0, 2], p * forward / beta_forward, gf / beta_forward);
            model.junction([0, 1], p * reverse / beta_reverse, gr / beta_reverse);
            // Forward and reverse transport share the collector–emitter path.
            model.add(1, 2, p * (forward - reverse), [gf - gr, gr, -gf]);
        } else {
            let (source, drain) = if p * (v[2] - v[1]) > 0.0 {
                (1, 2)
            } else {
                (2, 1)
            };
            let overdrive = p * (v[0] - v[source]) - self.extra[0];
            let vds = p * (v[drain] - v[source]);
            let beta = self.value;
            let lambda = self.extra[1];
            let modulation = 1.0 + lambda * vds;
            let (current, gm, gds) = if overdrive <= 0.0 {
                (vds * CHANNEL_LEAKAGE, 0.0, CHANNEL_LEAKAGE)
            } else if vds < overdrive {
                let intrinsic = beta * vds * (overdrive - 0.5 * vds);
                (
                    intrinsic * modulation,
                    beta * vds * modulation,
                    beta * (overdrive - vds) * modulation + intrinsic * lambda,
                )
            } else {
                let intrinsic = 0.5 * beta * overdrive.powi(2);
                let channel = intrinsic * lambda;
                let floor = (CHANNEL_LEAKAGE - channel).max(0.0);
                (
                    intrinsic * modulation + (vds - overdrive) * floor,
                    beta * overdrive * modulation - floor,
                    channel + floor,
                )
            };
            let mut slopes = [gm, 0.0, 0.0];
            slopes[drain] = gds;
            slopes[source] = -gm - gds;
            model.add(drain, source, p * current, slopes);
            if let Some([a, b]) = self.body_diode().or_else(|| self.jfet_gate()) {
                let (i, g) = exponential(v[a] - v[b], BODY_SATURATION, 2.0 * THERMAL_VOLTAGE);
                model.junction([a, b], i, g);
            }
        }
        model
    }
}
