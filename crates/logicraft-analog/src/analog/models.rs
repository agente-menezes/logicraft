//! Additional CircuitJS component models built on the shared MNA stamps.
use super::{Branch, Part, Settings, Stamp, Stamping, current_agrees, difference, stamp_current};
use std::f64::consts::TAU;

struct DelayState {
    level: bool,
    input: bool,
    elapsed: f64,
}

impl DelayState {
    fn next(self, input: bool, step: f64, delay: f64) -> Self {
        let elapsed = if input != self.level && input == self.input {
            self.elapsed + step
        } else {
            0.0
        };
        let level = if elapsed + 1e-15 >= delay {
            input
        } else {
            self.level
        };
        Self {
            level,
            input,
            elapsed: if level == input { 0.0 } else { elapsed },
        }
    }

    fn history(self) -> [f64; 4] {
        [
            f64::from(self.level),
            f64::from(self.input),
            self.elapsed,
            0.0,
        ]
    }
}

pub(super) struct Line {
    waves: Vec<[f64; 2]>,
    cursor: usize,
    fraction: f64,
    gain: f64,
}

impl Line {
    pub(super) fn new(
        delay_us: f64,
        loss_db: f64,
        settings: Settings,
        remaining: &mut usize,
    ) -> Result<Self, &'static str> {
        let steps = delay_us * 1e-6 / settings.step();
        let nearest = steps.round();
        let steps = if (steps - nearest).abs() < 1e-9 {
            nearest
        } else {
            steps
        };
        let samples = steps.ceil() as usize;
        if samples == 0 || steps < 1.0 {
            return Err("Set the analog time step at or below the transmission line delay.");
        }
        if samples > 100_000 || samples > *remaining {
            return Err("Transmission line delay is outside the solver's range at this time step.");
        }
        *remaining -= samples;
        Ok(Self {
            waves: vec![[0.0; 2]; samples],
            cursor: 0,
            fraction: steps.fract(),
            gain: 10.0_f64.powf(-loss_db / 20.0),
        })
    }

    pub(super) fn stamp(&self, branch: &Branch, rhs: &mut [f64]) {
        Self::stamp_incident(branch, rhs, self.incident());
    }

    pub(super) fn scope_stride(&self) -> u32 {
        // Keep roughly 64 scope samples per transit when the step permits.
        (self.waves.len() as u32 / 64).max(1)
    }

    pub(super) fn incident(&self) -> [f64; 2] {
        let oldest = self.waves[self.cursor];
        // The cursor holds the sample at ceil(delay) steps ago. An off-grid
        // arrival is bracketed by that sample and its newer neighbour.
        let [from_left, from_right] = if self.fraction == 0.0 {
            oldest
        } else {
            let newer = self.waves[(self.cursor + 1) % self.waves.len()];
            std::array::from_fn(|port| {
                oldest[port] * self.fraction + newer[port] * (1.0 - self.fraction)
            })
        };
        [from_right * self.gain, from_left * self.gain]
    }

    pub(super) fn stamp_incident(branch: &Branch, rhs: &mut [f64], [left, right]: [f64; 2]) {
        stamp_current(rhs, branch.terminals, -left / branch.value);
        stamp_current(rhs, branch.controls, -right / branch.value);
    }

    pub(super) fn finish(&mut self, branch: &mut Branch, left: f64, solution: &[f64]) -> f64 {
        let right = difference(branch.controls, solution);
        let [incident_left, incident_right] = self.incident();
        branch.state[0] = (right - incident_right) / branch.value;
        self.waves[self.cursor] = [2.0 * left - incident_left, 2.0 * right - incident_right];
        self.cursor = (self.cursor + 1) % self.waves.len();
        (left - incident_left) / branch.value
    }

    pub(super) fn preserve(&mut self, previous: &Self) {
        if self.waves.len() == previous.waves.len()
            && self.fraction == previous.fraction
            && self.gain == previous.gain
        {
            self.waves.copy_from_slice(&previous.waves);
            self.cursor = previous.cursor;
        }
    }
}

const TUNNEL_PEAK_VOLTAGE: f64 = 0.1;
const TUNNEL_PEAK_CURRENT: f64 = 4.7e-3;

// The tunnel term's derivative reaches its minimum at twice the peak
// voltage. The other current terms have nonnegative derivatives.
pub(super) const TUNNEL_NEGATIVE_SLOPE: f64 =
    TUNNEL_PEAK_CURRENT / TUNNEL_PEAK_VOLTAGE / std::f64::consts::E;

pub(super) fn tunnel_diode(v: f64) -> (f64, f64) {
    let peak_v = TUNNEL_PEAK_VOLTAGE;
    let peak_i = TUNNEL_PEAK_CURRENT;
    let thermal = 0.026;
    let saturation = peak_i * (-0.525_f64 / thermal).exp();
    let valley_leakage = 370e-6 * (-0.37_f64).exp();
    let a = (v / thermal).min(80.0);
    let b = peak_i / peak_v * (1.0 - v / peak_v).min(80.0).exp();
    let c = v.min(80.0);
    (
        saturation * a.exp_m1() + b * v + valley_leakage * c.exp_m1(),
        saturation / thermal * a.exp() + b * (1.0 - v / peak_v) + valley_leakage * c.exp(),
    )
}

struct Crystal {
    resistor: f64,
    capacitor: f64,
    inductor: f64,
    shunt: f64,
    trapezoidal: bool,
}

pub(super) struct CrystalStorage {
    pub parallel: f64,
    pub series: f64,
    pub inductance: f64,
}

pub(super) fn crystal_storage(
    [parallel, series, inductance, ..]: [f64; super::parts::EXTRA_FIELDS],
) -> CrystalStorage {
    CrystalStorage {
        parallel: parallel * 1e-12,
        series: series * 1e-12,
        inductance: inductance * 1e-3,
    }
}

impl Crystal {
    fn new(
        resistor: f64,
        extra: [f64; super::parts::EXTRA_FIELDS],
        dt: f64,
        trapezoidal: bool,
    ) -> Self {
        let step = dt / if trapezoidal { 2.0 } else { 1.0 };
        let storage = crystal_storage(extra);
        Self {
            resistor,
            capacitor: step / storage.series,
            inductor: storage.inductance / step,
            shunt: storage.parallel / step,
            trapezoidal,
        }
    }

    fn series_conductance(&self) -> f64 {
        (self.resistor + self.capacitor + self.inductor).recip()
    }

    fn history(&self, [vc, vl, series, parallel]: [f64; 4], voltage: f64) -> (f64, f64, f64) {
        let cap = vc
            + if self.trapezoidal {
                self.capacitor * series
            } else {
                0.0
            };
        let ind = -self.inductor * series - if self.trapezoidal { vl } else { 0.0 };
        let shunt = -self.shunt * voltage - if self.trapezoidal { parallel } else { 0.0 };
        (cap, ind, shunt)
    }
}

pub(super) fn crystal_conductance(
    value: f64,
    extra: [f64; super::parts::EXTRA_FIELDS],
    dt: f64,
    trapezoidal: bool,
) -> f64 {
    let model = Crystal::new(value, extra, dt, trapezoidal);
    model.series_conductance() + model.shunt
}

fn lithium_voltage(soc: f64) -> f64 {
    const CURVE: &[(f64, f64)] = &[
        (0.0, 3.0),
        (0.05, 3.30),
        (0.10, 3.45),
        (0.20, 3.55),
        (0.30, 3.62),
        (0.40, 3.68),
        (0.50, 3.73),
        (0.60, 3.79),
        (0.70, 3.87),
        (0.80, 3.97),
        (0.90, 4.08),
        (0.95, 4.15),
        (1.0, 4.20),
    ];
    let index = CURVE
        .partition_point(|&(charge, _)| charge < soc)
        .clamp(1, CURVE.len() - 1);
    let (a, low) = CURVE[index - 1];
    let (b, high) = CURVE[index];
    low + (high - low) * (soc - a) / (b - a)
}

fn noise(time: f64, seed: f64) -> f64 {
    // A different reproducible sample per source and simulation step.
    let mut bits = time.to_bits() ^ (seed as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    bits = (bits ^ (bits >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    bits = (bits ^ (bits >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    let bits = bits ^ (bits >> 31);
    (bits >> 11) as f64 / (1_u64 << 52) as f64 - 1.0
}

impl Branch {
    pub(super) fn extended_source(&self, time: f64) -> Option<f64> {
        let t = TAU * time;
        Some(match self.kind {
            Part::Am => {
                let envelope = 0.5 * (1.0 + (t * self.extra[0]).sin());
                self.value * envelope * (t * self.frequency).sin()
            }
            Part::Fm => self.value * self.state[0].sin(),
            Part::Noise => self.value * noise(time, self.state[0]) + self.extra[0],
            Part::Antenna => {
                let am = [(3000., 12.), (2710., 13.), (2433., 14.)]
                    .into_iter()
                    .map(|(carrier, modulation)| {
                        (t * carrier).sin() * (1.3 + (t * modulation).sin())
                    })
                    .sum::<f64>();
                3.0 * (am + self.state[0].sin())
            }
            Part::Battery => lithium_voltage(self.state[0]),
            _ => return None,
        })
    }

    pub(super) fn time_dependent_model(&self) -> bool {
        matches!(
            self.kind,
            Part::Noise
                | Part::Antenna
                | Part::Battery
                | Part::Transformer
                | Part::TappedTransformer
                | Part::Relay
                | Part::TransmissionLine
                | Part::Crystal
                | Part::Varactor
                | Part::Lamp
                | Part::Fuse
                | Part::SparkGap
                | Part::Memristor
                | Part::Schmitt
                | Part::InvertingSchmitt
                | Part::DelayBuffer
        ) || self.kind.is_gate()
    }

    pub(super) fn changing_model(&self) -> bool {
        matches!(
            self.kind,
            Part::Lamp
                | Part::Fuse
                | Part::SparkGap
                | Part::Memristor
                | Part::AnalogSwitchSpdt
                | Part::Schmitt
                | Part::InvertingSchmitt
                | Part::Comparator
                | Part::Varactor
                | Part::Relay
                | Part::DelayBuffer
                | Part::TriStateBuffer
        ) || self.kind == Part::Transformer && self.extra[3] > 0.0
            || self.optical_transfer
    }

    pub(super) fn stamp_model(&self, stamp: &mut Stamping<'_>, settings: Settings, clamp: bool) {
        match self.kind {
            Part::Cccs | Part::Ccvs => {
                if let Some(sense) = self.sense_source {
                    stamp.voltage_source(self.controls, sense);
                }
                if self.kind == Part::Ccvs {
                    stamp.add(self.source, self.sense_source, -self.value);
                } else if !self.optical_transfer {
                    stamp.cccs(self.terminals, self.sense_source, -self.value);
                }
            }
            Part::CciiPlus | Part::CciiMinus => {
                stamp.add(self.source, self.controls[0], -1.0);
                stamp.cccs([self.controls[1], None], self.source, self.conveyor_gain());
            }
            Part::Gyrator => {
                let g = self.value.recip();
                stamp.vccs(self.terminals, self.controls, g);
                stamp.vccs(self.controls, self.terminals, -g);
                stamp.join(self.terminals);
                stamp.join(self.controls);
            }
            Part::Transformer => {
                if !clamp && self.extra[3] == 0.0 {
                    self.stamp_transformer(stamp, settings);
                } else {
                    stamp.join(self.terminals);
                    stamp.join(self.controls);
                }
            }
            Part::TappedTransformer => {
                let windings = self.tapped_windings();
                for (port, row) in windings.into_iter().zip(self.tapped_admittance(settings)) {
                    stamp.join(port);
                    if !clamp {
                        for (control, g) in windings.into_iter().zip(row) {
                            stamp.vccs(port, control, g);
                        }
                    }
                }
            }
            Part::Relay => {
                for [common, throw] in self.relay_pairs() {
                    stamp.conductance([throw, None], 1e-6);
                    stamp.join([common, throw]);
                }
            }
            Part::TransmissionLine => {
                stamp.conductance(self.controls, self.value.recip());
            }
            Part::TriStateBuffer => {
                if self.extra[1] > 0.0 {
                    stamp.conductance(self.terminals, self.extra[1].recip());
                } else {
                    stamp.join(self.terminals);
                }
            }
            Part::Battery if !clamp => {
                let (resistance, _, _) = self.battery_companion(settings);
                stamp.add(self.source, self.source, -resistance);
            }
            Part::Lamp | Part::Fuse | Part::SparkGap | Part::Memristor | Part::Comparator => {
                stamp.join(self.terminals);
            }
            Part::AnalogSwitchSpdt => {
                if self.extra[3] != 0.0 {
                    for throw in [self.terminals[1], self.controls[0]] {
                        stamp.conductance([throw, None], self.extra[0].recip());
                    }
                }
                stamp.join(self.terminals);
                stamp.join([self.terminals[0], self.controls[0]]);
            }
            _ => {}
        }
    }

    pub(super) fn prepare_model(&mut self, settings: Settings) {
        let dt = settings.step();
        match self.kind {
            Part::Lamp => {
                let [voltage, warm, cool, ..] = self.extra;
                let temperature = self.state[0].clamp(300.0, 5390.0);
                let nominal = voltage * voltage / self.value;
                let resistance = nominal
                    * (1.26104
                        - 4.90662 * (17.1839 / temperature - 0.00318794).max(0.0).sqrt()
                        - 7.8569 / (temperature - 187.56));
                let capacity = 1.57e-4 * self.value;
                let power = self.last_voltage * self.last_current;
                let cooling = cool * capacity / 0.4 * (2600.0 / self.value);
                self.state[0] = (self.state[0]
                    + dt * (power / (capacity * warm / 0.4) - (self.state[0] - 300.0) / cooling))
                    .max(300.0);
                self.conductance = resistance.recip();
            }
            Part::Fuse => {
                let limit = self.extra[0];
                self.state[0] = (self.state[0]
                    + dt * (self.last_current * self.last_current - limit / 3.0))
                    .max(0.0);
                self.closed |= self.state[0] > limit;
                self.position = Some(u64::from(self.closed));
                self.conductance = if self.closed {
                    1e-9
                } else {
                    self.value.recip()
                };
            }
            Part::SparkGap => {
                self.closed = self.last_voltage.abs() > self.value
                    || self.closed && self.last_current.abs() >= self.extra[2];
                self.position = Some(u64::from(self.closed));
                self.conductance = self.extra[usize::from(!self.closed)].recip();
            }
            Part::Memristor => {
                let [off, width_nm, mobility, ..] = self.extra;
                let fraction = self.state[0];
                self.conductance = (self.value * fraction + off * (1.0 - fraction)).recip();
                self.state[0] = (fraction
                    + dt * mobility * 1e-12 * self.value * self.last_current
                        / (width_nm * 1e-9).powi(2))
                .clamp(0.0, 1.0);
            }
            Part::Varactor => {
                let capacitance =
                    self.value * 1e-12 / (1.0 - self.last_voltage.min(0.0) / self.extra[2]).sqrt();
                self.conductance = 2.0 * capacitance / dt;
            }
            Part::Relay => {
                let [_, pull_in, drop_out, delay, _] = self.extra;
                let current = self.last_current.abs();
                if self.mode != 0 {
                    // The timed and latching relays move their contacts
                    // towards a target and take the switching time only in
                    // the delayed direction.
                    let energised = if self.closed {
                        current >= drop_out
                    } else {
                        current > pull_in
                    };
                    if self.mode == 3 && energised && !self.closed {
                        self.state[1] = 1.0 - self.state[1];
                    }
                    self.closed = energised;
                    let target = if self.mode == 3 {
                        self.state[1] != 0.0
                    } else {
                        energised
                    };
                    let time = match (self.mode, target) {
                        (1, false) | (2, true) => 0.0,
                        _ => delay * 1e-3,
                    };
                    let goal = f64::from(target);
                    let travel = &mut self.state[0];
                    if *travel != goal {
                        *travel = if time > 0.0 {
                            (*travel + (goal - 0.5).signum() * dt / time).clamp(0.0, 1.0)
                        } else {
                            goal
                        };
                    }
                    self.position = Some(if *travel == 0.0 || *travel == 1.0 {
                        *travel as u64
                    } else {
                        2
                    });
                    return;
                }
                let travel = &mut self.state[0];
                if delay == 0.0 {
                    *travel = (2.3 * (current / pull_in.max(1e-15)).powi(2) - 1.3).clamp(0.0, 1.0);
                    self.position = Some(if *travel < 0.1 {
                        0
                    } else if *travel > 0.9 {
                        1
                    } else {
                        2
                    });
                } else {
                    let target = if self.closed {
                        current >= drop_out
                    } else {
                        current > pull_in
                    };
                    if target != self.closed {
                        self.closed = target;
                        self.position = Some(2);
                    } else {
                        let sign = if target { 1.0 } else { -1.0 };
                        *travel = (*travel + sign * dt / (delay * 1e-3)).clamp(0.0, 1.0);
                        if *travel == 0.0 || *travel == 1.0 {
                            self.position = Some(*travel as u64);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn stamp_model_history(&self, rhs: &mut [f64], settings: Settings) {
        match self.kind {
            Part::Battery => {
                let (_, history, _) = self.battery_companion(settings);
                rhs[self.source.unwrap()] += history;
            }
            Part::Transformer => {
                let [a, b, d] = self.transformer_admittance(settings);
                let [i, v] = [self.state[0], self.state[1]];
                let voltages = if settings.trapezoidal() {
                    [self.last_voltage, v]
                } else {
                    [0.0; 2]
                };
                stamp_current(
                    rhs,
                    self.terminals,
                    self.last_current + a * voltages[0] + b * voltages[1],
                );
                stamp_current(rhs, self.controls, i + b * voltages[0] + d * voltages[1]);
            }
            Part::TappedTransformer => {
                let history = self.tapped_history(settings);
                for (pins, current) in self.tapped_windings().into_iter().zip(history) {
                    stamp_current(rhs, pins, current);
                }
            }
            Part::Relay => stamp_current(rhs, self.terminals, self.coil_history(settings)),
            Part::Crystal => {
                let model = self.crystal_model(settings);
                let (cap, ind, shunt) = model.history(self.state, self.last_voltage);
                stamp_current(
                    rhs,
                    self.terminals,
                    shunt - model.series_conductance() * (cap + ind),
                );
            }
            Part::Varactor => {
                stamp_current(
                    rhs,
                    self.terminals,
                    -self.conductance * self.last_voltage - self.state[0],
                );
            }
            _ => {}
        }
    }

    pub(super) fn stamp_changing_model(
        &self,
        matrix: &mut impl Stamp,
        rhs: &mut [f64],
        solution: &[f64],
        settings: Settings,
    ) {
        match self.kind {
            Part::Cccs if self.optical_transfer => {
                let sense = self.sense_source.map_or(0.0, |index| solution[index]);
                let (current, slope) = self.cccs_current(sense);
                matrix.cccs(self.terminals, self.sense_source, slope);
                stamp_current(rhs, self.terminals, current - slope * sense);
            }
            Part::Lamp | Part::Fuse | Part::SparkGap | Part::Memristor | Part::Varactor => {
                matrix.conductance(self.terminals, self.conductance);
            }
            Part::Transformer if self.extra[3] > 0.0 => self.stamp_transformer(matrix, settings),
            Part::Relay => self.stamp_relay_contacts(matrix),
            Part::Comparator => {
                matrix.conductance(self.terminals, self.comparator_conductance(solution))
            }
            Part::TriStateBuffer => {
                let (g, drive) = self.tristate_drive(solution);
                matrix.conductance(self.terminals, g);
                stamp_current(rhs, self.terminals, -g * drive);
            }
            Part::DelayBuffer => {
                let input = self.delay_high_for(difference(self.controls, solution));
                rhs[self.source.unwrap()] = self.delay_output_for(input, settings.step());
            }
            Part::Schmitt | Part::InvertingSchmitt => {
                rhs[self.source.unwrap()] = self.schmitt_output(solution, settings)
            }
            Part::AnalogSwitchSpdt => {
                self.stamp_spdt(matrix, self.spdt_conductances(solution));
            }
            _ => {}
        }
    }

    pub(super) fn model_converged(
        &self,
        before: &[f64],
        after: &[f64],
        settings: Settings,
    ) -> bool {
        match self.kind {
            Part::Cccs if self.optical_transfer => {
                let read =
                    |solution: &[f64]| self.sense_source.map_or(0.0, |index| solution[index]);
                let old = read(before);
                let new = read(after);
                let (current, slope) = self.cccs_current(old);
                current_agrees(self.cccs_current(new).0, slope.mul_add(new - old, current))
            }
            Part::Comparator => {
                self.comparator_conductance(before) == self.comparator_conductance(after)
            }
            Part::TriStateBuffer => self.tristate_drive(before) == self.tristate_drive(after),
            Part::DelayBuffer => {
                let level = |solution| self.delay_state(solution, settings).level;
                level(before) == level(after)
            }
            Part::Schmitt | Part::InvertingSchmitt => {
                self.schmitt_output(before, settings) == self.schmitt_output(after, settings)
            }
            Part::AnalogSwitchSpdt => {
                self.spdt_conductances(before) == self.spdt_conductances(after)
            }
            _ => true,
        }
    }

    pub(super) fn finish_model(
        &mut self,
        voltage: f64,
        solution: &[f64],
        settings: Settings,
        time: f64,
        sampled_region: Option<u8>,
    ) -> Option<f64> {
        let dt = settings.step();
        Some(match self.kind {
            Part::Fm | Part::Antenna => {
                let hz = if self.kind == Part::Fm {
                    self.frequency + self.extra[1] * (TAU * (time + dt) * self.extra[0]).sin()
                } else {
                    2200.0 + 100.0 * (TAU * time * 13.0).sin()
                };
                self.state[0] = (self.state[0] + TAU * hz * dt).rem_euclid(TAU);
                solution[self.source.unwrap()]
            }
            Part::Battery => {
                let current = solution[self.source.unwrap()];
                let (resistance, memory, capacitor_g) = self.battery_companion(settings);
                let polar = resistance.mul_add(current, memory);
                self.state[2] = capacitor_g * (polar - self.state[1])
                    - if settings.trapezoidal() {
                        self.state[2]
                    } else {
                        0.0
                    };
                self.state[1] = polar;
                self.advance_battery_charge(current, dt);
                current
            }
            Part::Transformer => {
                let [a, b, d] = self.transformer_admittance(settings);
                let secondary = difference(self.controls, solution);
                let dv = if settings.trapezoidal() {
                    voltage + self.last_voltage
                } else {
                    voltage
                };
                let dw = if settings.trapezoidal() {
                    secondary + self.state[1]
                } else {
                    secondary
                };
                self.state[0] += b * dv + d * dw;
                self.state[1] = secondary;
                self.last_current + a * dv + b * dw
            }
            Part::TappedTransformer => {
                let voltages = self
                    .tapped_windings()
                    .map(|pins| difference(pins, solution));
                let history = self.tapped_history(settings);
                let a = self.tapped_admittance(settings);
                let currents: [f64; 3] = std::array::from_fn(|i| {
                    a[i].into_iter()
                        .zip(voltages)
                        .fold(history[i], |sum, (g, v)| g.mul_add(v, sum))
                });
                self.state = [currents[1], voltages[1], currents[2], voltages[2]];
                currents[0]
            }
            Part::Relay => self
                .conductance
                .mul_add(voltage, self.coil_history(settings)),
            Part::Crystal => {
                let model = self.crystal_model(settings);
                let (cap, ind, shunt) = model.history(self.state, self.last_voltage);
                let series = (voltage - cap - ind) * model.series_conductance();
                let parallel = model.shunt.mul_add(voltage, shunt);
                self.state = [
                    model.capacitor.mul_add(series, cap),
                    model.inductor.mul_add(series, ind),
                    series,
                    parallel,
                ];
                series + parallel
            }
            Part::Varactor => {
                self.state[0] = self
                    .conductance
                    .mul_add(voltage - self.last_voltage, -self.state[0]);
                self.state[0] + self.diode(voltage).0
            }
            Part::Gyrator => difference(self.controls, solution) / self.value,
            Part::Cccs => {
                self.cccs_current(self.sense_source.map_or(0.0, |sense| solution[sense]))
                    .0
            }
            Part::Comparator => {
                sampled_region.map_or_else(
                    || self.comparator_conductance(solution),
                    |on| self.comparator_conductance_for(on != 0),
                ) * voltage
            }
            Part::TriStateBuffer => {
                let (g, drive) = sampled_region.map_or_else(
                    || self.tristate_drive(solution),
                    |controls| self.tristate_drive_for(controls),
                );
                let pull = if self.extra[1] > 0.0 {
                    voltage / self.extra[1]
                } else {
                    0.0
                };
                g.mul_add(voltage - drive, pull)
            }
            Part::DelayBuffer => {
                let state = sampled_region.map_or_else(
                    || self.delay_state(solution, settings),
                    |input| self.delay_state_for(input != 0, settings.step()),
                );
                self.state = state.history();
                solution[self.source.unwrap()]
            }
            Part::Schmitt | Part::InvertingSchmitt => {
                self.state[0] = f64::from(
                    sampled_region.map_or_else(|| self.schmitt_high(solution), |high| high != 0),
                );
                solution[self.source.unwrap()]
            }
            part if part.is_gate() => solution[self.source.unwrap()],
            Part::AnalogSwitchSpdt => {
                let conductances = sampled_region.map_or_else(
                    || self.spdt_conductances(solution),
                    |first| self.spdt_conductances_for(first != 0),
                );
                self.finish_spdt(voltage, solution, conductances)
            }
            _ => return None,
        })
    }

    pub(super) fn conveyor_gain(&self) -> f64 {
        if self.kind == Part::CciiPlus {
            1.0
        } else {
            -1.0
        }
    }

    fn cccs_current(&self, input: f64) -> (f64, f64) {
        if !self.optical_transfer {
            return (-self.value * input, -self.value);
        }
        // CircuitJS uses two LED-current fits for photocurrent, then bounds the result.
        let (coefficients, scale): ([f64; 6], f64) = if input <= 0.003 {
            ([-8e10, 8e8, -3e6, 5177.2, 0.2453, -0.00005], 1.04 / 700.0)
        } else {
            (
                [9e6, -998113.0, 42174.0, -861.32, 9.0836, -0.0078],
                0.945 / 700.0,
            )
        };
        let (polynomial, derivative) = coefficients
            .into_iter()
            .fold((0.0_f64, 0.0_f64), |(p, d), c| {
                (p.mul_add(input, c), d.mul_add(input, p))
            });
        let photo = polynomial * scale;
        let slope = if (0.0..=0.0001).contains(&photo) {
            derivative * scale
        } else {
            0.0
        };
        (-self.value * photo.clamp(0.0, 0.0001), -self.value * slope)
    }

    fn crystal_model(&self, settings: Settings) -> Crystal {
        Crystal::new(
            self.value,
            self.extra,
            settings.step(),
            settings.trapezoidal(),
        )
    }

    pub(super) fn advance_battery_charge(&mut self, current: f64, dt: f64) {
        if self.value > 0.0 {
            self.state[0] = (self.state[0] + current * dt / (3600.0 * self.value)).min(1.0);
        }
    }

    fn battery_companion(&self, settings: Settings) -> (f64, f64, f64) {
        let capacitor_g =
            (if settings.trapezoidal() { 2.0 } else { 1.0 }) * self.extra[2] / settings.step();
        let resistance = (self.extra[1].recip() + capacitor_g).recip();
        let history = capacitor_g.mul_add(
            self.state[1],
            if settings.trapezoidal() {
                self.state[2]
            } else {
                0.0
            },
        ) * resistance;
        (resistance, history, capacitor_g)
    }

    pub(super) fn transformer_admittance(&self, settings: Settings) -> [f64; 3] {
        let [ratio, coupling, reversed, saturation, ..] = self.extra;
        let mut primary = self.value;
        let mut secondary = primary * ratio * ratio;
        if saturation > 0.0 {
            primary /= 1.0 + (self.last_current / saturation).powi(2);
            secondary /= 1.0 + (self.state[0] / (saturation * ratio)).powi(2);
        }
        let factor = settings.step()
            / (if settings.trapezoidal() { 2.0 } else { 1.0 })
            / (1.0 - coupling * coupling);
        let sign = if reversed != 0.0 { -1.0 } else { 1.0 };
        [
            factor / primary,
            -sign * coupling * factor / (primary * secondary).sqrt(),
            factor / secondary,
        ]
    }

    fn stamp_transformer(&self, matrix: &mut impl Stamp, settings: Settings) {
        let [a, b, d] = self.transformer_admittance(settings);
        matrix.conductance(self.terminals, a);
        matrix.vccs(self.terminals, self.controls, b);
        matrix.vccs(self.controls, self.terminals, b);
        matrix.conductance(self.controls, d);
    }

    pub(super) fn tapped_windings(&self) -> [[Option<usize>; 2]; 3] {
        [self.terminals, self.controls, self.secondary.unwrap().0]
    }

    pub(super) fn tapped_admittance(&self, settings: Settings) -> [[f64; 3]; 3] {
        let primary = self.value;
        let secondary = primary * (self.extra[0] / 2.0).powi(2);
        let k = self.extra[1];
        let determinant = primary * secondary * (1.0 - k) * (1.0 + 2.0 * k);
        let scale = settings.step() / if settings.trapezoidal() { 2.0 } else { 1.0 } / determinant;
        let a = secondary * (1.0 + k) * scale;
        let b = -k * (primary * secondary).sqrt() * scale;
        let d = primary * (1.0 + k) * scale;
        let e = -primary * k * scale;
        [[a, b, b], [b, d, e], [b, e, d]]
    }

    fn tapped_history(&self, settings: Settings) -> [f64; 3] {
        let voltages = if settings.trapezoidal() {
            [self.last_voltage, self.state[1], self.state[3]]
        } else {
            [0.0; 3]
        };
        let currents = [self.last_current, self.state[0], self.state[2]];
        let a = self.tapped_admittance(settings);
        std::array::from_fn(|i| {
            a[i].into_iter()
                .zip(voltages)
                .fold(currents[i], |sum, (g, v)| g.mul_add(v, sum))
        })
    }

    fn coil_history(&self, settings: Settings) -> f64 {
        self.value / settings.step() * self.conductance * self.last_current
    }

    pub(super) fn relay_pairs(&self) -> [[Option<usize>; 2]; 2] {
        [
            self.controls,
            [self.controls[0], self.secondary.unwrap().0[1]],
        ]
    }

    pub(super) fn relay_conductance(&self) -> [f64; 2] {
        let on = self.extra[4].recip();
        match self.position.unwrap_or(0) {
            0 => [on, 0.0],
            1 => [0.0, on],
            _ => [1e-6; 2],
        }
    }

    pub(super) fn stamp_relay_contacts(&self, matrix: &mut impl Stamp) {
        for (port, conductance) in self.relay_pairs().into_iter().zip(self.relay_conductance()) {
            matrix.conductance(port, conductance);
        }
    }

    pub(super) fn spdt_conductances(&self, solution: &[f64]) -> [f64; 2] {
        let voltage = difference([self.controls[1], None], solution);
        self.spdt_conductances_for(self.switch_selected(voltage))
    }

    pub(super) fn spdt_conductances_for(&self, first: bool) -> [f64; 2] {
        let off = if self.extra[3] != 0.0 {
            0.0
        } else {
            self.extra[0].recip()
        };
        let on = self.value.recip();
        if first { [on, off] } else { [off, on] }
    }

    pub(super) fn stamp_spdt(&self, matrix: &mut impl Stamp, [a, b]: [f64; 2]) {
        matrix.conductance(self.terminals, a);
        matrix.conductance([self.terminals[0], self.controls[0]], b);
    }

    fn finish_spdt(&mut self, voltage: f64, solution: &[f64], [a, b]: [f64; 2]) -> f64 {
        self.position = Some(u64::from(b > a));
        let first = a * voltage;
        let second = b * difference([self.terminals[0], self.controls[0]], solution);
        self.state[1] = first;
        self.state[2] = second;
        first + second
    }

    fn tristate_drive(&self, solution: &[f64]) -> (f64, f64) {
        let threshold = self.extra[2] * 0.5;
        let enabled = difference([self.controls[1], None], solution) >= threshold;
        let high = difference([self.controls[0], None], solution) > threshold;
        self.tristate_drive_for(u8::from(enabled) | (u8::from(high) << 1))
    }

    pub(super) fn tristate_drive_for(&self, controls: u8) -> (f64, f64) {
        (
            if controls & 1 != 0 {
                self.value.recip()
            } else {
                self.extra[0].recip()
            },
            if controls & 2 != 0 {
                self.extra[2]
            } else {
                0.0
            },
        )
    }

    pub(super) fn delay_threshold(&self) -> f64 {
        self.extra[0]
    }

    pub(super) fn delay_high_for(&self, input: f64) -> bool {
        input > self.delay_threshold()
    }

    pub(super) fn delay_output_for(&self, input: bool, step: f64) -> f64 {
        if self.delay_state_for(input, step).level {
            self.extra[1]
        } else {
            0.0
        }
    }

    fn delay_state(&self, solution: &[f64], settings: Settings) -> DelayState {
        self.delay_state_for(
            self.delay_high_for(difference(self.controls, solution)),
            settings.step(),
        )
    }

    fn delay_state_for(&self, input: bool, step: f64) -> DelayState {
        DelayState {
            level: self.state[0] != 0.0,
            input: self.state[1] != 0.0,
            elapsed: self.state[2],
        }
        .next(input, step, self.value * 1e-6)
    }

    // The upstream comparator drives its 2.5 V switch from a gain-100,000 op-amp.
    pub(super) const COMPARATOR_THRESHOLD: f64 = 2.5 / 100_000.0;

    fn comparator_conductance(&self, solution: &[f64]) -> f64 {
        self.comparator_conductance_for(
            difference(self.controls, solution) >= Self::COMPARATOR_THRESHOLD,
        )
    }

    pub(super) fn comparator_conductance_for(&self, on: bool) -> f64 {
        if on {
            self.value.recip()
        } else {
            self.extra[0].recip()
        }
    }

    /// The output voltage a gate holds during the current step.
    pub(super) fn gate_voltage(&self) -> f64 {
        self.state[3]
    }

    /// Sets the next step's output voltage directly.
    pub(super) fn hold_gate_voltage(&mut self, voltage: f64) {
        self.state[3] = voltage;
    }

    /// Sets the next step's output from the level the gate's inputs select.
    /// `extra` holds the family profile: high, low, delay, slew.
    pub(super) fn drive_gate(&mut self, level: bool, dt: f64) {
        let [high, low, delay, slew, _] = self.extra;
        let state = DelayState {
            level: self.state[0] != 0.0,
            input: self.state[1] != 0.0,
            elapsed: self.state[2],
        }
        // Holding the output for one step already delays it by `dt`.
        .next(level, dt, (delay - dt).max(0.0));
        let target = if state.level { high } else { low };
        let step = slew * dt;
        let voltage = target.clamp(self.state[3] - step, self.state[3] + step);
        self.state = [
            f64::from(state.level),
            f64::from(state.input),
            state.elapsed,
            voltage,
        ];
    }

    fn schmitt_high(&self, solution: &[f64]) -> bool {
        self.schmitt_high_for(difference(self.controls, solution))
    }

    pub(super) fn schmitt_threshold(&self) -> f64 {
        if self.state[0] != 0.0 {
            self.extra[0].max(self.extra[1])
        } else {
            self.extra[0].min(self.extra[1])
        }
    }

    pub(super) fn schmitt_high_for(&self, input: f64) -> bool {
        let threshold = self.schmitt_threshold();
        if self.state[0] != 0.0 {
            input <= threshold
        } else {
            input < threshold
        }
    }

    fn schmitt_output(&self, solution: &[f64], settings: Settings) -> f64 {
        self.schmitt_output_for(self.schmitt_high(solution), settings.step())
    }

    pub(super) fn schmitt_output_for(&self, high: bool, timestep: f64) -> f64 {
        let high = high ^ (self.kind == Part::Schmitt);
        let target = if high { self.extra[2] } else { self.extra[3] };
        let step = self.value * timestep * 1e9;
        target.clamp(self.last_voltage - step, self.last_voltage + step)
    }
}
