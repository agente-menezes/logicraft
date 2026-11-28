//! Modified nodal analysis for the shared configurable semiconductor models.
use super::semiconductor::{Effect, Family, Model, Parameter, Settings};
use super::transistors::{Linearization, limit_bipolar_bias, limit_polarized_junction};
use super::{PORTS, Stamp, THERMAL_VOLTAGE, limit_forward};

pub(super) struct Device {
    pub index: usize,
    settings: Settings,
    model: Model,
    pins: [Option<usize>; 3],
    history: Option<ChargeHistory>,
    currents: [f64; 3],
}

#[derive(Clone, Copy)]
struct ChargeHistory {
    charge: [f64; 3],
    current: [f64; 3],
}

struct ChargeStep<'a> {
    history: &'a ChargeHistory,
    scale: f64,
    trapezoidal: bool,
}

impl ChargeHistory {
    fn step(&self, settings: super::Settings) -> ChargeStep<'_> {
        let trapezoidal = settings.trapezoidal();
        ChargeStep {
            history: self,
            scale: if trapezoidal { 2.0 } else { 1.0 } / settings.step(),
            trapezoidal,
        }
    }
}

impl ChargeStep<'_> {
    fn current(&self, pin: usize, charge: f64) -> f64 {
        (charge - self.history.charge[pin]) * self.scale
            - if self.trapezoidal {
                self.history.current[pin]
            } else {
                0.0
            }
    }

    fn currents(&self, charge: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|pin| self.current(pin, charge[pin]))
    }
}

pub(super) struct Trial {
    bias: [f64; 3],
    linearization: Linearization,
}

#[derive(Clone, Copy)]
pub(super) struct DiodeSample {
    conduction: f64,
    charge: Option<f64>,
}

fn diode_terminals(value: f64) -> [f64; 3] {
    [0.0 + value, 0.0 - value, 0.0]
}

impl Device {
    pub(super) fn new(index: usize, settings: Settings, pins: [Option<usize>; 3]) -> Self {
        let model = Model::new(&settings);
        let history = model.has_charge().then(|| ChargeHistory {
            charge: model.charge([0.0; 3]).values,
            current: [0.0; 3],
        });
        Self {
            index,
            settings,
            model,
            pins,
            history,
            currents: [0.0; 3],
        }
    }

    pub(super) fn active(&self) -> bool {
        self.history.is_some()
    }

    pub(super) fn voltages(&self, solution: &[f64]) -> [f64; 3] {
        self.pins.map(|pin| pin.map_or(0.0, |i| solution[i]))
    }

    pub(super) fn trial(&self, solution: &[f64]) -> Trial {
        Trial {
            bias: self.voltages(solution),
            linearization: Linearization::default(),
        }
    }

    pub(super) fn preserve(&mut self, previous: &Self, solution: &[f64]) {
        if self.settings == previous.settings {
            self.history = previous.history;
            self.currents = previous.currents;
        } else if self.settings.family() == previous.settings.family()
            && let Some(history) = &mut self.history
        {
            history.charge = self.model.charge(previous.voltages(solution)).values;
        }
    }

    fn limit(&self, mut target: [f64; 3], old: [f64; 3]) -> [f64; 3] {
        let polarity = || if self.settings.negative() { -1.0 } else { 1.0 };
        let saturation = || self.settings.value(Parameter::SaturationCurrent);
        match self.settings.family() {
            Family::Diode => {
                let scale = THERMAL_VOLTAGE * self.settings.value(Parameter::Ideality);
                let forward =
                    limit_forward(target[0] - target[1], old[0] - old[1], saturation(), scale);
                target[0] = target[1] + forward;
            }
            Family::Bjt => {
                return limit_bipolar_bias(target, old, polarity(), saturation());
            }
            Family::Mosfet if self.settings.enabled(Effect::BodyDiode) => {
                let diode = limit_polarized_junction(
                    target[2] - target[1],
                    old[2] - old[1],
                    polarity(),
                    saturation(),
                    self.settings.value(Parameter::Ideality) * THERMAL_VOLTAGE,
                );
                target[1] = target[2] - diode;
            }
            Family::Mosfet => {}
        }
        target
    }

    pub(super) fn diode_evaluator(
        &self,
        settings: super::Settings,
    ) -> impl Fn(f64) -> (f64, f64, DiodeSample) + '_ {
        let step = self.history.as_ref().map(|history| history.step(settings));
        move |voltage| {
            let port = self.model.diode_port(voltage, step.is_some()).unwrap();
            let (current, slope) = port.conduction;
            let (current, slope) =
                if let Some((step, (charge, capacitance))) = step.as_ref().zip(port.charge) {
                    (
                        current + step.current(0, charge),
                        slope + step.scale * capacitance,
                    )
                } else {
                    (current, slope)
                };
            (
                current,
                slope,
                DiodeSample {
                    conduction: port.conduction.0,
                    charge: port.charge.map(|(charge, _)| charge),
                },
            )
        }
    }

    fn linearization(&self, voltages: [f64; 3], settings: super::Settings) -> Linearization {
        let dc = if let Some(history) = &self.history {
            let (mut dc, charge) = self.model.transient(voltages);
            let step = history.step(settings);
            let displacement = step.currents(charge.values);
            for (i, (current, displacement)) in dc.values.iter_mut().zip(displacement).enumerate() {
                *current += displacement;
                for (j, derivative) in dc.jacobian[i].iter_mut().enumerate() {
                    *derivative += step.scale * charge.jacobian[i][j];
                }
            }
            dc
        } else {
            self.model.dc(voltages)
        };
        Linearization::new(dc.values, dc.jacobian)
    }

    pub(super) fn stamp(
        &self,
        trial: &mut Trial,
        solution: &[f64],
        settings: super::Settings,
        matrix: &mut impl Stamp,
        rhs: &mut [f64],
    ) {
        trial.bias = self.limit(self.voltages(solution), trial.bias);
        trial.linearization = self.linearization(trial.bias, settings);
        trial
            .linearization
            .stamp(self.pins, trial.bias, matrix, rhs);
    }

    pub(super) fn converged(
        &self,
        trial: &Trial,
        solution: &[f64],
        settings: super::Settings,
    ) -> bool {
        let target = self.voltages(solution);
        trial.linearization.predicts(
            &self.linearization(target, settings),
            std::array::from_fn(|i| target[i] - trial.bias[i]),
        )
    }

    pub(super) fn accept(
        &mut self,
        solution: &[f64],
        settings: super::Settings,
        diode: Option<DiodeSample>,
    ) -> Option<f64> {
        let (mut currents, charge) = if let Some(diode) = diode {
            (
                diode_terminals(diode.conduction),
                diode.charge.map(diode_terminals),
            )
        } else if self.history.is_some() {
            let (dc, charge) = self.model.transient(self.voltages(solution));
            (dc.values, Some(charge.values))
        } else {
            (self.model.dc(self.voltages(solution)).values, None)
        };
        let history = self.history.as_ref().zip(charge).map(|(history, charge)| {
            let displacement = history.step(settings).currents(charge);
            for (current, displacement) in currents.iter_mut().zip(displacement) {
                *current += displacement;
            }
            ChargeHistory {
                charge,
                current: displacement,
            }
        });
        if !currents.iter().all(|value| value.is_finite())
            || history.is_some_and(|history| !history.charge.iter().all(|value| value.is_finite()))
        {
            return None;
        }
        self.history = history;
        self.currents = currents;
        Some(currents[usize::from(self.settings.family() != Family::Diode)])
    }

    pub(super) fn pin_currents(&self) -> [f64; PORTS] {
        let mut currents = [0.0; PORTS];
        currents[..3].copy_from_slice(&self.currents);
        currents
    }
}
