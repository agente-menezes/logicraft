//! Modified nodal analysis for the shared configurable semiconductor models.
use super::semiconductor::{Effect, Family, Model, Parameter, Settings};
use super::transistors::Linearization;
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
        let limit = |a: usize, b: usize, reverse: bool, saturation: f64, scale: f64| {
            let sign = if reverse { -1.0 } else { 1.0 };
            let next = sign * (target[a] - target[b]);
            let previous = sign * (old[a] - old[b]);
            sign * limit_forward(next, previous, saturation, scale)
        };
        match self.settings.family() {
            Family::Diode => {
                let scale = THERMAL_VOLTAGE * self.settings.value(Parameter::Ideality);
                let forward = limit(
                    0,
                    1,
                    false,
                    self.settings.value(Parameter::SaturationCurrent),
                    scale,
                );
                target[0] = target[1] + forward;
            }
            Family::Bjt => {
                let reverse = self.settings.negative();
                let saturation = self.settings.value(Parameter::SaturationCurrent);
                let collector = limit(0, 1, reverse, saturation, THERMAL_VOLTAGE);
                let emitter = limit(0, 2, reverse, saturation, THERMAL_VOLTAGE);
                target[1] = target[0] - collector;
                target[2] = target[0] - emitter;
            }
            Family::Mosfet if self.settings.enabled(Effect::BodyDiode) => {
                let reverse = self.settings.negative();
                let diode = limit(
                    2,
                    1,
                    reverse,
                    self.settings.value(Parameter::SaturationCurrent),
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
    ) -> impl Fn(f64) -> (f64, f64) + '_ {
        let step = self.history.as_ref().map(|history| history.step(settings));
        move |voltage| {
            let ((current, slope), (charge, capacitance)) = self.model.diode_port(voltage).unwrap();
            if let Some(step) = &step {
                (
                    current + step.current(0, charge),
                    slope + step.scale * capacitance,
                )
            } else {
                (current, slope)
            }
        }
    }

    fn linearization(&self, voltages: [f64; 3], settings: super::Settings) -> Linearization {
        let mut dc = self.model.dc(voltages);
        if let Some(history) = &self.history {
            let charge = self.model.charge(voltages);
            let step = history.step(settings);
            let displacement = step.currents(charge.values);
            for (i, (current, displacement)) in dc.values.iter_mut().zip(displacement).enumerate() {
                *current += displacement;
                for (j, derivative) in dc.jacobian[i].iter_mut().enumerate() {
                    *derivative += step.scale * charge.jacobian[i][j];
                }
            }
        }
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

    pub(super) fn accept(&mut self, solution: &[f64], settings: super::Settings) -> Option<f64> {
        let voltages = self.voltages(solution);
        let mut currents = self.model.dc(voltages).values;
        let history = self.history.as_ref().map(|history| {
            let charge = self.model.charge(voltages).values;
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
