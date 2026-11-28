//! Configurable semiconductor settings and terminal equations.
use std::ops::RangeInclusive;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Family {
    Diode,
    Bjt,
    Mosfet,
}

impl Family {
    pub fn presets(self) -> &'static [Preset] {
        use Preset::*;
        match self {
            Self::Diode => &[Generic, N4148, Zener5V6],
            Self::Bjt => &[Generic, N3904],
            Self::Mosfet => &[Generic, Irlz44n],
        }
    }

    pub fn base_parameters(self) -> &'static [Parameter] {
        use Parameter::*;
        match self {
            Self::Diode => &[SaturationCurrent, Ideality],
            Self::Bjt => &[SaturationCurrent, ForwardGain, ReverseGain],
            Self::Mosfet => &[ChannelCoefficient, Threshold, ChannelLengthModulation],
        }
    }

    pub fn effects(self) -> &'static [Effect] {
        use Effect::*;
        match self {
            Self::Diode => &[
                SeriesResistance,
                Breakdown,
                Capacitance,
                Storage,
                Temperature,
                ReverseLeakage,
            ],
            Self::Bjt => &[GainRollOff, Capacitance, Storage, Temperature],
            Self::Mosfet => &[
                FittedChannel,
                Capacitance,
                BodyDiode,
                BodyRecovery,
                Temperature,
            ],
        }
    }

    pub(crate) fn all_parameters(self) -> impl Iterator<Item = Parameter> {
        // Encode the two later MOSFET parameters at the end of the payload,
        // even though the Inspector groups them with their original effects.
        self.base_parameters()
            .iter()
            .copied()
            .chain(
                self.effects()
                    .iter()
                    .flat_map(move |effect| effect.parameters(self).iter().copied())
                    .filter(|parameter| {
                        !matches!(
                            parameter,
                            Parameter::GateSourceOffCapacitance | Parameter::BodyResistance
                        )
                    }),
            )
            .chain(
                if self == Self::Mosfet {
                    &[
                        Parameter::GateSourceOffCapacitance,
                        Parameter::BodyResistance,
                    ][..]
                } else {
                    &[]
                }
                .iter()
                .copied(),
            )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Preset {
    Generic = 0,
    N4148 = 1,
    Zener5V6 = 2,
    N3904 = 3,
    Irlz44n = 4,
}

#[cfg(any(test, feature = "internals"))]
impl Preset {
    pub fn label(self) -> &'static str {
        match self {
            Self::Generic => "Generic",
            Self::N4148 => "1N4148",
            Self::Zener5V6 => "5.6 V Zener",
            Self::N3904 => "2N3904",
            Self::Irlz44n => "IRLZ44N",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Effect {
    SeriesResistance = 0,
    Breakdown = 1,
    GainRollOff = 2,
    FittedChannel = 3,
    Capacitance = 4,
    Storage = 5,
    BodyDiode = 6,
    BodyRecovery = 7,
    Temperature = 8,
    ReverseLeakage = 9,
}

impl Effect {
    pub(crate) fn library_key(self) -> &'static str {
        match self {
            Self::SeriesResistance => "SeriesResistance",
            Self::Breakdown => "Breakdown",
            Self::GainRollOff => "GainRollOff",
            Self::FittedChannel => "FittedChannel",
            Self::Capacitance => "Capacitance",
            Self::Storage => "Storage",
            Self::BodyDiode => "BodyDiode",
            Self::BodyRecovery => "BodyRecovery",
            Self::Temperature => "Temperature",
            Self::ReverseLeakage => "ReverseLeakage",
        }
    }

    pub(crate) fn mask(self) -> u16 {
        1 << self as u8
    }

    pub fn label(self, family: Family) -> &'static str {
        match self {
            Self::SeriesResistance => "Series resistance",
            Self::Breakdown => "Reverse breakdown",
            Self::GainRollOff => "Current-dependent gain",
            Self::FittedChannel => "Fitted channel response",
            Self::Capacitance => match family {
                Family::Diode => "Junction capacitance",
                Family::Bjt => "Terminal capacitances",
                Family::Mosfet => "Voltage-dependent charge",
            },
            Self::Storage => "Stored charge",
            Self::BodyDiode => "Body diode",
            Self::BodyRecovery => "Body-diode recovery",
            Self::Temperature => "Temperature dependence",
            Self::ReverseLeakage => "Voltage-dependent leakage",
        }
    }

    pub fn parameters(self, family: Family) -> &'static [Parameter] {
        use Parameter::*;
        match (self, family) {
            (Self::SeriesResistance, Family::Diode) => &[Resistance],
            (Self::Breakdown, Family::Diode) => &[BreakdownVoltage, BreakdownCurrent],
            (Self::GainRollOff, Family::Bjt) => &[LowGainKnee, HighGainKnee],
            (Self::FittedChannel, Family::Mosfet) => &[VelocityFactor, DrainResistance],
            (Self::Capacitance, Family::Diode) => {
                &[JunctionCapacitance, JunctionPotential, Grading]
            }
            (Self::Capacitance, Family::Bjt) => &[BaseEmitterCapacitance, BaseCollectorCapacitance],
            (Self::Capacitance, Family::Mosfet) => &[
                GateSourceCapacitance,
                GateSourceOffCapacitance,
                GateDrainCapacitance,
                DrainSourceCapacitance,
                MillerVoltage,
            ],
            (Self::Storage, Family::Diode) | (Self::BodyRecovery, Family::Mosfet) => &[TransitTime],
            (Self::Storage, Family::Bjt) => &[TransitTime, ReverseTransitTime],
            (Self::BodyDiode, Family::Mosfet) => &[SaturationCurrent, Ideality, BodyResistance],
            (Self::Temperature, Family::Mosfet) => {
                &[JunctionTemperature, ThresholdTempco, ResistanceTempco]
            }
            (Self::Temperature, Family::Diode) => &[JunctionTemperature, TemperatureActivation],
            (Self::Temperature, Family::Bjt) => &[JunctionTemperature, GainTempco],
            (Self::ReverseLeakage, Family::Diode) => &[ReverseLeakageAt20, LeakagePower],
            _ => &[],
        }
    }
}

macro_rules! parameters {
    ($( $name:ident => ($key:literal, $label:literal, $unit:literal, $default:expr, $min:expr, $max:expr) ),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum Parameter { $( $name ),+ }
        impl Parameter {
            pub(crate) fn library_key(self) -> &'static str { match self { $( Self::$name => $key ),+ } }
            pub fn label(self) -> &'static str { match self { $( Self::$name => $label ),+ } }
            pub fn unit(self) -> &'static str { match self { $( Self::$name => $unit ),+ } }
            pub fn range(self) -> RangeInclusive<f64> { match self { $( Self::$name => $min..=$max ),+ } }
            fn default_value(self) -> f64 { match self { $( Self::$name => $default ),+ } }
        }
    };
}

parameters! {
    SaturationCurrent => ("SaturationCurrent", "Saturation current", "A", 1.7143528192808883e-7, 1e-24, 1e-2),
    Ideality => ("Ideality", "Ideality factor", "", 2.0, 0.5, 12.0),
    Resistance => ("Resistance", "Series resistance", "Ω", 0.0, 0.0, 1e6),
    BreakdownVoltage => ("BreakdownVoltage", "Breakdown voltage", "V", 5.6, 0.1, 1e4),
    BreakdownCurrent => ("BreakdownCurrent", "Breakdown test current", "A", 0.005, 1e-12, 100.0),
    JunctionCapacitance => ("JunctionCapacitance", "Zero-bias capacitance", "F", 4e-12, 0.0, 1e-2),
    JunctionPotential => ("JunctionPotential", "Junction potential", "V", 0.7, 0.05, 10.0),
    Grading => ("Grading", "Junction grading", "", 0.5, 0.0, 0.95),
    TransitTime => ("TransitTime", "Forward transit time", "s", 4e-9, 0.0, 1.0),
    ReverseTransitTime => ("ReverseTransitTime", "Reverse transit time", "s", 100e-9, 0.0, 1.0),
    JunctionTemperature => ("JunctionTemperature", "Junction temperature", "°C", 25.0, -100.0, 250.0),
    TemperatureActivation => ("TemperatureActivation", "Saturation activation energy", "eV", 1.11, 0.0, 3.0),
    GainTempco => ("GainTempco", "Gain temperature coefficient", "1/°C", 0.0, -0.03, 0.03),
    ReverseLeakageAt20 => ("ReverseLeakageAt20", "Additional leakage at 20 V", "A", 0.0, 0.0, 0.1),
    LeakagePower => ("LeakagePower", "Leakage voltage exponent", "", 0.5, 0.05, 2.0),
    ForwardGain => ("ForwardGain", "Forward current gain", "", 100.0, 1.0, 1e4),
    ReverseGain => ("ReverseGain", "Reverse current gain", "", 1.0, 0.1, 1e4),
    LowGainKnee => ("LowGainKnee", "Low-current gain knee", "A", 50e-6, 0.0, 100.0),
    HighGainKnee => ("HighGainKnee", "High-current gain knee", "A", 0.08, 1e-9, 1e4),
    BaseEmitterCapacitance => ("BaseEmitterCapacitance", "Base-emitter capacitance", "F", 8e-12, 0.0, 1e-2),
    BaseCollectorCapacitance => ("BaseCollectorCapacitance", "Base-collector capacitance", "F", 4e-12, 0.0, 1e-2),
    ChannelCoefficient => ("ChannelCoefficient", "Channel coefficient", "A/V²", 0.02, 1e-9, 1e4),
    Threshold => ("Threshold", "Threshold magnitude", "V", 1.5, 0.05, 100.0),
    ChannelLengthModulation => ("ChannelLengthModulation", "Channel-length modulation", "1/V", 0.0, 0.0, 10.0),
    VelocityFactor => ("VelocityFactor", "Channel compression", "1/V", 0.0, 0.0, 100.0),
    DrainResistance => ("DrainResistance", "Drain resistance", "Ω", 0.0, 0.0, 1e6),
    GateSourceCapacitance => ("GateSourceCapacitance", "On-state gate-source capacitance", "F", 1.2e-9, 0.0, 1e-2),
    GateSourceOffCapacitance => ("GateSourceOffCapacitance", "Off-state gate-source capacitance", "F", 1.2e-9, 0.0, 1e-2),
    GateDrainCapacitance => ("GateDrainCapacitance", "Miller capacitance scale", "F", 1.0e-9, 0.0, 1e-2),
    DrainSourceCapacitance => ("DrainSourceCapacitance", "Drain-source capacitance", "F", 450e-12, 0.0, 1e-2),
    MillerVoltage => ("MillerVoltage", "Capacitance voltage scale", "V", 1.0, 0.01, 1000.0),
    BodyResistance => ("BodyResistance", "Body-diode series resistance", "Ω", 0.0, 0.0, 1e6),
    ThresholdTempco => ("ThresholdTempco", "Threshold coefficient", "V/°C", -0.002, -0.1, 0.1),
    ResistanceTempco => ("ResistanceTempco", "Resistance coefficient", "1/°C", 0.007, 0.0, 0.1),
}

const PARAMETER_CAPACITY: usize = 18;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Settings {
    family: Family,
    values: [u64; PARAMETER_CAPACITY],
    effects: u16,
    source: u32,
    revision: u16,
    custom: bool,
    negative: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Encoding {
    pub source: u32,
    pub revision: u16,
    pub effects: u16,
    pub custom: bool,
    pub negative: bool,
    pub values: Vec<f64>,
}

impl Settings {
    pub fn new(family: Family) -> Self {
        Self::from_preset(family, Preset::Generic).unwrap()
    }

    pub fn from_preset(family: Family, preset: Preset) -> Option<Self> {
        if !family.presets().contains(&preset) {
            return None;
        }
        let crate::model_library::Model::Semiconductor(model) =
            crate::model_library::builtin(family.into(), preset as u32)
        else {
            unreachable!()
        };
        Some(model)
    }

    fn blank(family: Family) -> Self {
        let mut settings = Self {
            family,
            values: [0; PARAMETER_CAPACITY],
            effects: 0,
            source: 0,
            revision: 1,
            custom: false,
            negative: false,
        };
        for (slot, parameter) in settings.values.iter_mut().zip(family.all_parameters()) {
            *slot = parameter.default_value().to_bits();
        }
        settings
    }

    pub(crate) fn library_id(self) -> u32 {
        self.source
    }

    pub(crate) fn library_revision(self) -> u16 {
        self.revision
    }

    pub(crate) fn with_library_preset(mut self, id: u32, revision: u16) -> Self {
        self.source = id;
        self.revision = revision;
        self.custom = false;
        self
    }

    pub fn family(self) -> Family {
        self.family
    }

    pub fn source_preset(self) -> Option<Preset> {
        self.family
            .presets()
            .iter()
            .copied()
            .find(|preset| *preset as u32 == self.source)
    }

    #[cfg(any(test, feature = "internals"))]
    pub fn preset(self) -> Option<Preset> {
        self.source_preset()
            .filter(|&preset| !self.custom && Self::from_preset(self.family, preset) == Some(self))
    }

    #[cfg(any(test, feature = "internals"))]
    pub fn reset_preset(&mut self) -> bool {
        if let Some(settings) = self
            .source_preset()
            .and_then(|preset| Self::from_preset(self.family, preset))
        {
            *self = settings;
            true
        } else {
            false
        }
    }

    pub fn negative(self) -> bool {
        self.negative
    }

    pub fn set_negative(&mut self, negative: bool) {
        if self.family != Family::Diode && self.negative != negative {
            self.negative = negative;
            self.custom = true;
        }
    }

    pub fn enabled(self, effect: Effect) -> bool {
        self.effects & effect.mask() != 0
    }

    pub fn set_enabled(&mut self, effect: Effect, enabled: bool) {
        if !self.family.effects().contains(&effect) || self.enabled(effect) == enabled {
            return;
        }
        self.effects ^= effect.mask();
        if effect == Effect::BodyDiode && !enabled {
            self.effects &= !Effect::BodyRecovery.mask();
        }
        if effect == Effect::BodyRecovery && enabled {
            self.effects |= Effect::BodyDiode.mask();
        }
        self.custom = true;
    }

    pub fn disable_all(&mut self) {
        if self.effects != 0 {
            self.effects = 0;
            self.custom = true;
        }
    }

    pub fn value(self, parameter: Parameter) -> f64 {
        self.family
            .all_parameters()
            .position(|field| field == parameter)
            .map_or_else(
                || parameter.default_value(),
                |index| f64::from_bits(self.values[index]),
            )
    }

    pub fn set_value(&mut self, parameter: Parameter, value: f64) -> Result<(), &'static str> {
        let Some(index) = self
            .family
            .all_parameters()
            .position(|field| field == parameter)
        else {
            return Err("The parameter does not apply to this device.");
        };
        if !parameter.range().contains(&value) {
            return Err("The value is outside the model parameter range.");
        }
        let value = value.to_bits();
        if self.values[index] != value {
            self.values[index] = value;
            self.custom = true;
        }
        Ok(())
    }

    pub fn encoding(self) -> Encoding {
        Encoding {
            source: self.source,
            revision: self.revision,
            effects: self.effects,
            custom: self.custom,
            negative: self.negative,
            values: self
                .family
                .all_parameters()
                .enumerate()
                .map(|(index, _)| f64::from_bits(self.values[index]))
                .collect(),
        }
    }

    pub fn from_encoding(family: Family, encoding: Encoding) -> Option<Self> {
        let mask = family
            .effects()
            .iter()
            .fold(0, |mask, effect| mask | effect.mask());
        let count = family.all_parameters().count();
        let legacy_count = match family {
            Family::Diode => count - 3,
            Family::Bjt => count - 1,
            Family::Mosfet => count - 2,
        };
        if encoding.revision == 0
            || encoding.effects & !mask != 0
            || (family == Family::Diode && encoding.negative)
            || (encoding.effects & Effect::BodyRecovery.mask() != 0
                && encoding.effects & Effect::BodyDiode.mask() == 0)
            || ![count, legacy_count].contains(&encoding.values.len())
            || (encoding.values.len() != count
                && encoding.effects & Effect::ReverseLeakage.mask() != 0)
        {
            return None;
        }
        let mut settings = Self::blank(family);
        let previous_mosfet = family == Family::Mosfet && encoding.values.len() == legacy_count;
        for (parameter, value) in family.all_parameters().zip(encoding.values) {
            settings.set_value(parameter, value).ok()?;
        }
        if previous_mosfet {
            settings
                .set_value(
                    Parameter::GateSourceOffCapacitance,
                    settings.value(Parameter::GateSourceCapacitance),
                )
                .ok()?;
        }
        settings.effects = encoding.effects;
        settings.source = encoding.source;
        settings.revision = encoding.revision;
        settings.custom = encoding.custom;
        settings.negative = encoding.negative;
        Some(settings)
    }
}

use super::{THERMAL_VOLTAGE, exponential};

const JUNCTION_LEAKAGE: f64 = 1e-12;
const CHANNEL_LEAKAGE: f64 = 1e-8;
const MOSFET_GATE_CHARGE_SMOOTHING: f64 = 0.25;

/// Signed current or charge into each terminal and its derivatives with respect to terminal voltage.
#[derive(Clone, Copy, Debug, Default)]
pub struct Evaluation {
    pub values: [f64; 3],
    pub jacobian: [[f64; 3]; 3],
}

impl Evaluation {
    fn two_terminal(port: (f64, f64)) -> Self {
        let mut eval = Self::default();
        eval.junction(0, 1, port);
        eval
    }

    fn transfer(&mut self, from: usize, to: usize, amount: f64, derivatives: [f64; 3]) {
        self.values[from] += amount;
        self.values[to] -= amount;
        for (index, derivative) in derivatives.into_iter().enumerate() {
            self.jacobian[from][index] += derivative;
            self.jacobian[to][index] -= derivative;
        }
    }

    fn junction(&mut self, from: usize, to: usize, (amount, derivative): (f64, f64)) {
        let mut derivatives = [0.0; 3];
        derivatives[from] = derivative;
        derivatives[to] = -derivative;
        self.transfer(from, to, amount, derivatives);
    }
}

#[derive(Clone, Debug)]
pub struct Model {
    inner: Device,
}

#[derive(Clone, Debug)]
enum Device {
    Diode(Diode),
    Bjt(Bjt),
    Mosfet(Mosfet),
}

#[derive(Clone, Copy, Debug)]
struct Junction {
    saturation: f64,
    scale: f64,
}

impl Junction {
    fn current(self, voltage: f64) -> (f64, f64) {
        exponential(voltage, self.saturation, self.scale)
    }
}

fn diffusion_charge(
    voltage: f64,
    transit_time: f64,
    junction: impl FnOnce() -> (f64, f64),
) -> (f64, f64) {
    if voltage <= 0.0 || transit_time == 0.0 {
        return (0.0, 0.0);
    }
    let (current, slope) = junction();
    (current * transit_time, slope * transit_time)
}

#[derive(Clone, Debug)]
struct Diode {
    junction: Junction,
    thermal: f64,
    resistance: f64,
    breakdown: Option<Avalanche>,
    reverse_leakage: Option<(f64, f64)>,
    depletion: Option<(f64, f64, f64)>,
    transit_time: f64,
}

#[derive(Clone, Copy, Debug)]
struct Avalanche {
    knee: f64,
    amplitude: f64,
    idle: f64,
}

impl Avalanche {
    fn new(knee: f64, at_knee: f64, thermal: f64, junction: Junction) -> Self {
        Self {
            knee,
            amplitude: (at_knee + junction.current(-knee).0).max(0.0),
            idle: (-knee / thermal).exp(),
        }
    }

    fn reverse(self, magnitude: f64, thermal: f64) -> (f64, f64) {
        let avalanche = ((magnitude - self.knee) / thermal).min(80.0).exp();
        let excess = if magnitude <= thermal && avalanche > 0.0 {
            avalanche * -(-magnitude / thermal).exp_m1()
        } else {
            avalanche - self.idle
        };
        (
            self.amplitude * excess,
            self.amplitude * avalanche / thermal,
        )
    }
}

fn reverse_leakage(magnitude: f64, amplitude: f64, power: f64) -> (f64, f64) {
    let base = 1.0 + magnitude;
    if power == 0.5 {
        let root = base.sqrt();
        // Rationalize sqrt(1 + magnitude) - 1, even if the base rounds to 1.
        return (
            amplitude * (magnitude / (1.0 + root)),
            0.5 * amplitude / root,
        );
    }
    let logarithm = magnitude.ln_1p();
    let growth = (power * logarithm).exp_m1();
    let derivative = if growth.is_finite() {
        (1.0 + growth) / base
    } else {
        ((power - 1.0) * logarithm).exp()
    };
    (amplitude * growth, amplitude * power * derivative)
}

struct JunctionBias {
    voltage: f64,
    current: f64,
    slope: f64,
    divisor: f64,
}

impl JunctionBias {
    fn resolve(terminal_voltage: f64, resistance: f64, law: impl Fn(f64) -> (f64, f64)) -> Self {
        let SeriesPoint {
            voltage,
            current,
            slope,
            ..
        } = solve_series(terminal_voltage, resistance, terminal_voltage, |voltage| {
            let (current, slope) = law(voltage);
            (current, slope, ())
        });
        Self {
            voltage,
            current,
            slope,
            divisor: resistance.mul_add(slope, 1.0),
        }
    }

    fn conduction(&self) -> (f64, f64) {
        (self.current, self.slope / self.divisor)
    }

    fn diffusion_charge(&self, transit_time: f64) -> (f64, f64) {
        diffusion_charge(self.voltage, transit_time, || (self.current, self.slope))
    }
}

pub(super) struct DiodePort {
    pub conduction: (f64, f64),
    pub charge: Option<(f64, f64)>,
}

#[derive(Clone, Debug)]
struct Bjt {
    polarity: f64,
    junction: Junction,
    forward_gain: f64,
    reverse_gain: f64,
    gain_knees: Option<(f64, f64)>,
    capacitances: [f64; 2],
    transit_times: [f64; 2],
}

#[derive(Clone, Copy)]
struct BjtBias {
    voltage: f64,
    exponential: Option<(f64, f64)>,
}

#[derive(Clone, Debug)]
struct Mosfet {
    polarity: f64,
    coefficient: f64,
    threshold: f64,
    modulation: f64,
    compression: f64,
    drain_resistance: f64,
    capacitances: [f64; 3],
    gate_source_off: f64,
    gate_source_ramp_zero: f64,
    gate_source_norm_zero: f64,
    miller_voltage: f64,
    body: Option<Junction>,
    body_resistance: f64,
    transit_time: f64,
}

impl Model {
    pub fn new(settings: &Settings) -> Self {
        use Effect::*;
        use Parameter::*;
        let value = |field| settings.value(field);
        let enabled = |effect| settings.enabled(effect);
        let active = |effect, field| if enabled(effect) { value(field) } else { 0.0 };
        let delta = if enabled(Temperature) {
            value(JunctionTemperature) - 25.0
        } else {
            0.0
        };
        let ratio = (298.15 + delta) / 298.15;
        let thermal = THERMAL_VOLTAGE * ratio;
        let activation = value(TemperatureActivation);
        let junction = |ideality: f64| Junction {
            saturation: value(SaturationCurrent)
                * ratio.powi(3)
                * (activation * (THERMAL_VOLTAGE.recip() - thermal.recip()) / ideality).exp(),
            scale: thermal * ideality,
        };
        let polarity = if settings.negative() { -1.0 } else { 1.0 };
        let inner = match settings.family() {
            Family::Diode => {
                let junction = junction(value(Ideality));
                Device::Diode(Diode {
                    junction,
                    thermal,
                    resistance: active(SeriesResistance, Resistance),
                    breakdown: enabled(Breakdown).then(|| {
                        Avalanche::new(
                            value(BreakdownVoltage),
                            value(BreakdownCurrent),
                            thermal,
                            junction,
                        )
                    }),
                    reverse_leakage: (enabled(ReverseLeakage) && value(ReverseLeakageAt20) > 0.0)
                        .then(|| {
                            let power = value(LeakagePower);
                            let temperature_scale =
                                (0.60 * (THERMAL_VOLTAGE.recip() - thermal.recip())).exp();
                            (
                                temperature_scale * value(ReverseLeakageAt20)
                                    / (21.0_f64.powf(power) - 1.0),
                                power,
                            )
                        }),
                    depletion: enabled(Capacitance).then(|| {
                        (
                            value(JunctionCapacitance),
                            value(JunctionPotential),
                            value(Grading),
                        )
                    }),
                    transit_time: active(Storage, TransitTime),
                })
            }
            Family::Bjt => Device::Bjt(Bjt {
                polarity,
                junction: junction(1.0),
                forward_gain: value(ForwardGain) * delta.mul_add(value(GainTempco), 1.0).max(0.05),
                reverse_gain: value(ReverseGain),
                gain_knees: enabled(GainRollOff).then(|| (value(LowGainKnee), value(HighGainKnee))),
                capacitances: [BaseEmitterCapacitance, BaseCollectorCapacitance]
                    .map(|field| active(Capacitance, field)),
                transit_times: [TransitTime, ReverseTransitTime]
                    .map(|field| active(Storage, field)),
            }),
            Family::Mosfet => {
                let resistance_scale = delta.mul_add(value(ResistanceTempco), 1.0).max(0.05);
                let threshold = delta
                    .mul_add(value(ThresholdTempco), value(Threshold))
                    .max(0.01);
                let capacitances = [
                    GateSourceCapacitance,
                    GateDrainCapacitance,
                    DrainSourceCapacitance,
                ]
                .map(|field| active(Capacitance, field));
                let gate_source_off = active(Capacitance, GateSourceOffCapacitance);
                let (gate_source_ramp_zero, gate_source_norm_zero) =
                    if capacitances[0] == gate_source_off {
                        (0.0, 0.0)
                    } else {
                        let knee = threshold + 1.0;
                        let offset = if capacitances[0] < gate_source_off {
                            knee
                        } else {
                            -knee
                        };
                        let norm = knee.hypot(MOSFET_GATE_CHARGE_SMOOTHING);
                        (gate_charge_ramp(offset, norm), norm)
                    };
                Device::Mosfet(Mosfet {
                    polarity,
                    coefficient: value(ChannelCoefficient) / resistance_scale,
                    threshold,
                    modulation: value(ChannelLengthModulation),
                    compression: active(FittedChannel, VelocityFactor),
                    drain_resistance: active(FittedChannel, DrainResistance) * resistance_scale,
                    capacitances,
                    gate_source_off,
                    gate_source_ramp_zero,
                    gate_source_norm_zero,
                    miller_voltage: value(MillerVoltage),
                    body: enabled(BodyDiode).then(|| junction(value(Ideality))),
                    body_resistance: value(BodyResistance),
                    transit_time: active(BodyRecovery, TransitTime),
                })
            }
        };
        Self { inner }
    }

    pub fn dc(&self, voltages: [f64; 3]) -> Evaluation {
        match &self.inner {
            Device::Diode(diode) => {
                Evaluation::two_terminal(diode.bias(voltages[0] - voltages[1]).conduction())
            }
            Device::Bjt(bjt) => bjt.dc(voltages),
            Device::Mosfet(mosfet) => mosfet.dc(voltages),
        }
    }

    pub fn charge(&self, voltages: [f64; 3]) -> Evaluation {
        match &self.inner {
            Device::Diode(diode) => diode.charge(voltages[0] - voltages[1]),
            Device::Bjt(bjt) => bjt.charge(voltages),
            Device::Mosfet(mosfet) => mosfet.charge(voltages),
        }
    }

    pub(super) fn transient(&self, voltages: [f64; 3]) -> (Evaluation, Evaluation) {
        match &self.inner {
            Device::Diode(diode) => {
                let bias = diode.bias(voltages[0] - voltages[1]);
                (
                    Evaluation::two_terminal(bias.conduction()),
                    Evaluation::two_terminal(diode.charge_at(&bias)),
                )
            }
            Device::Bjt(bjt) => bjt.transient(voltages),
            Device::Mosfet(mosfet) => mosfet.transient(voltages),
        }
    }

    pub fn has_charge(&self) -> bool {
        match &self.inner {
            Device::Diode(diode) => {
                diode.depletion.is_some_and(|(c, _, _)| c > 0.0) || diode.transit_time > 0.0
            }
            Device::Bjt(bjt) => bjt.capacitances != [0.0; 2] || bjt.transit_times != [0.0; 2],
            Device::Mosfet(mosfet) => {
                mosfet.capacitances != [0.0; 3]
                    || mosfet.gate_source_off > 0.0
                    || mosfet.transit_time > 0.0
            }
        }
    }

    pub(super) fn diode_port(
        &self,
        terminal_voltage: f64,
        include_charge: bool,
    ) -> Option<DiodePort> {
        let Device::Diode(diode) = &self.inner else {
            return None;
        };
        let bias = diode.bias(terminal_voltage);
        Some(DiodePort {
            conduction: bias.conduction(),
            charge: include_charge.then(|| diode.charge_at(&bias)),
        })
    }
}

struct SeriesPoint<T> {
    voltage: f64,
    current: f64,
    slope: f64,
    detail: T,
}

// The operating point of a monotone current law in series with a resistance.
// Bracketing preserves a valid iterate across a junction or channel knee.
fn solve_series<T>(
    voltage: f64,
    resistance: f64,
    bound: f64,
    law: impl Fn(f64) -> (f64, f64, T),
) -> SeriesPoint<T> {
    let evaluate = |voltage| {
        let (current, slope, detail) = law(voltage);
        SeriesPoint {
            voltage,
            current,
            slope,
            detail,
        }
    };
    if resistance == 0.0 || voltage == 0.0 {
        return evaluate(voltage);
    }
    let mut low = bound.min(0.0);
    let mut high = bound.max(0.0);
    let mut point = evaluate(bound.clamp(-1.0, 1.0));
    // The residual is a voltage drop. A one-volt floor can hide the entire
    // drop in a low-bias circuit with appreciable series resistance.
    let tolerance = 8.0 * f64::EPSILON * voltage.abs();
    for iteration in 0..80 {
        let inner = point.voltage;
        let residual = resistance.mul_add(point.current, inner - voltage);
        if residual.abs() <= tolerance {
            break;
        }
        if residual > 0.0 {
            high = inner;
        } else {
            low = inner;
        }
        let divisor = resistance.mul_add(point.slope, 1.0);
        let step = residual / divisor;
        let short_step = step.abs() < 0.75 * (high - low);
        let next = if iteration == 0 && !short_step {
            // The tangent can cross almost the whole bracket for a stiff,
            // nearly linear junction. Solve for its intercept directly so a
            // small result does not come from subtracting two large voltages.
            let intercept = inner.mul_add(point.slope, -point.current);
            resistance.mul_add(intercept, voltage) / divisor
        } else {
            inner - step
        };
        let next = if (short_step || iteration == 0) && next > low && next < high {
            next
        } else {
            low.midpoint(high)
        };
        if next == inner {
            break;
        }
        point = evaluate(next);
    }
    point
}

impl Diode {
    fn law(&self, voltage: f64) -> (f64, f64) {
        let (mut current, mut slope) = self.junction.current(voltage);
        if let Some((amplitude, power)) = self.reverse_leakage.filter(|_| voltage < 0.0) {
            let (leakage, derivative) = reverse_leakage(-voltage, amplitude, power);
            current -= leakage;
            slope += derivative;
        }
        if let Some(breakdown) = self.breakdown.filter(|_| voltage < 0.0) {
            let (avalanche, derivative) = breakdown.reverse(-voltage, self.thermal);
            current -= avalanche;
            slope += derivative;
        }
        (current, slope)
    }

    fn bias(&self, terminal_voltage: f64) -> JunctionBias {
        JunctionBias::resolve(terminal_voltage, self.resistance, |v| self.law(v))
    }

    fn charge(&self, terminal_voltage: f64) -> Evaluation {
        if self.depletion.is_none() && self.transit_time == 0.0 {
            return Evaluation::default();
        }
        Evaluation::two_terminal(self.charge_at(&self.bias(terminal_voltage)))
    }

    fn charge_at(&self, bias: &JunctionBias) -> (f64, f64) {
        // Breakdown and reverse leakage are absent in forward bias, so the
        // resolved junction current and slope also give the diffusion charge.
        let (diffusion, diffusion_slope) = bias.diffusion_charge(self.transit_time);
        let (depletion, depletion_slope) =
            self.depletion.map_or((0.0, 0.0), |(c, potential, m)| {
                depletion_charge(bias.voltage, c, potential, m)
            });
        (
            diffusion + depletion,
            (diffusion_slope + depletion_slope) / bias.divisor,
        )
    }
}

fn depletion_charge(voltage: f64, capacitance: f64, potential: f64, grading: f64) -> (f64, f64) {
    if capacitance == 0.0 {
        return (0.0, 0.0);
    }
    let junction_voltage = voltage.min(0.5 * potential);
    let exponent = (-junction_voltage / potential).ln_1p();
    let slope = capacitance * (-grading * exponent).exp();
    let charge = -capacitance * potential * ((1.0 - grading) * exponent).exp_m1() / (1.0 - grading);
    (slope.mul_add(voltage - junction_voltage, charge), slope)
}

impl Bjt {
    const JUNCTION_TERMINALS: [usize; 2] = [2, 1];

    fn junction_voltages(&self, voltages: [f64; 3]) -> [f64; 2] {
        Self::JUNCTION_TERMINALS.map(|terminal| self.polarity * (voltages[0] - voltages[terminal]))
    }

    fn biases(&self, voltages: [f64; 3]) -> [BjtBias; 2] {
        self.junction_voltages(voltages).map(|voltage| BjtBias {
            voltage,
            exponential: (voltage > -5.0 * self.junction.scale)
                .then(|| self.junction.current(voltage)),
        })
    }

    fn transient(&self, voltages: [f64; 3]) -> (Evaluation, Evaluation) {
        let biases = self.biases(voltages);
        (self.dc_at(biases), self.charge_at(biases))
    }

    fn dc(&self, voltages: [f64; 3]) -> Evaluation {
        self.dc_at(self.biases(voltages))
    }

    fn dc_at(&self, biases: [BjtBias; 2]) -> Evaluation {
        let p = self.polarity;
        let [(forward, gf), (reverse, gr)] = biases.map(|bias| {
            let (current, slope) = bias.exponential.unwrap_or_else(|| {
                let saturation = self.junction.saturation;
                (-saturation, -saturation / bias.voltage)
            });
            (
                bias.voltage.mul_add(JUNCTION_LEAKAGE, current),
                slope + JUNCTION_LEAKAGE,
            )
        });
        let (base_forward, base_slope) =
            if let Some((low, high)) = self.gain_knees.filter(|_| forward > 0.0) {
                let soft_floor = (0.1 * low).max(1e-24);
                let ratio = low / (forward + soft_floor);
                (
                    forward * (1.0 + forward / high + ratio) / self.forward_gain,
                    gf * (1.0 + 2.0 * forward / high + ratio * soft_floor / (forward + soft_floor))
                        / self.forward_gain,
                )
            } else {
                (forward / self.forward_gain, gf / self.forward_gain)
            };
        let mut eval = Evaluation::default();
        eval.junction(0, 2, (p * base_forward, base_slope));
        eval.junction(
            0,
            1,
            (p * reverse / self.reverse_gain, gr / self.reverse_gain),
        );
        eval.transfer(1, 2, p * (forward - reverse), [gf - gr, gr, -gf]);
        eval
    }

    fn charge(&self, voltages: [f64; 3]) -> Evaluation {
        let biases = self.junction_voltages(voltages).map(|voltage| BjtBias {
            voltage,
            exponential: None,
        });
        self.charge_at(biases)
    }

    fn charge_at(&self, biases: [BjtBias; 2]) -> Evaluation {
        let mut eval = Evaluation::default();
        for (index, (terminal, bias)) in
            Self::JUNCTION_TERMINALS.into_iter().zip(biases).enumerate()
        {
            let (depletion, c) =
                depletion_charge(bias.voltage, self.capacitances[index], 0.75, 0.4);
            let (diffusion, cd) = diffusion_charge(bias.voltage, self.transit_times[index], || {
                bias.exponential
                    .unwrap_or_else(|| self.junction.current(bias.voltage))
            });
            eval.junction(
                0,
                terminal,
                (self.polarity * (depletion + diffusion), c + cd),
            );
        }
        eval
    }
}

impl Mosfet {
    fn triode(&self, gate: f64, drain: f64, denominator: f64) -> (f64, f64, f64) {
        let modulation = self.modulation.mul_add(drain, 1.0);
        let coefficient = self.coefficient;
        let intrinsic = coefficient * drain * (gate - 0.5 * drain * denominator);
        let gate_slope = coefficient * drain * (1.0 - 0.5 * drain * self.compression);
        let drain_slope = coefficient * (gate - drain * denominator);
        (
            intrinsic * modulation,
            gate_slope * modulation,
            drain_slope * modulation + intrinsic * self.modulation,
        )
    }

    fn saturation(&self, gate: f64, drain: f64, denominator: f64, knee: f64) -> (f64, f64, f64) {
        let modulation = self.modulation.mul_add(drain, 1.0);
        let coefficient = self.coefficient;
        let intrinsic = 0.5 * coefficient * gate * knee;
        let saturation_slope = denominator.recip().powi(2);
        let gate_slope = 0.5 * coefficient * (knee + gate * saturation_slope);
        let channel = intrinsic * self.modulation;
        let floor = (CHANNEL_LEAKAGE - channel).max(0.0);
        let floor_derivative = if floor > 0.0 {
            -gate_slope * self.modulation
        } else {
            0.0
        };
        (
            intrinsic * modulation + (drain - knee) * floor,
            gate_slope * modulation + (drain - knee) * floor_derivative - saturation_slope * floor,
            channel + floor,
        )
    }

    fn quadratic_triode(
        &self,
        gate: f64,
        drain: f64,
        denominator: f64,
        bound: f64,
    ) -> Option<(f64, f64, f64)> {
        let gain = self.drain_resistance * self.coefficient;
        let linear = gain.mul_add(gate, 1.0);
        let reduced = drain / linear;
        let curvature = (2.0 * gain / linear) * denominator;
        let discriminant = (-curvature).mul_add(reduced, 1.0);
        // Near a small discriminant, the series equation is more sensitive to
        // rounding in the quadratic coefficients. Keep the bracketed solve there.
        if discriminant < 0.25 || !discriminant.is_finite() {
            return None;
        }
        let voltage = reduced * (2.0 / (1.0 + discriminant.sqrt()));
        if !(0.0..=bound).contains(&voltage) {
            return None;
        }
        let (current, gm, gd) = self.triode(gate, voltage, denominator);
        let residual = self.drain_resistance.mul_add(current, voltage - drain);
        if residual.abs() <= 8.0 * f64::EPSILON * drain {
            let divisor = self.drain_resistance.mul_add(gd, 1.0);
            Some((current, gm / divisor, gd / divisor))
        } else {
            None
        }
    }

    fn channel(&self, gate: f64, drain: f64) -> (f64, f64, f64) {
        let resistance = self.drain_resistance;
        if gate <= 0.0 {
            let conductance = CHANNEL_LEAKAGE / resistance.mul_add(CHANNEL_LEAKAGE, 1.0);
            return (conductance * drain, 0.0, conductance);
        }
        let denominator = self.compression.mul_add(gate, 1.0);
        let knee = gate / denominator;
        if drain >= knee {
            // The terminal voltage must supply the resistive drop at the knee.
            let (knee_current, _, slope) = self.saturation(gate, knee, denominator, knee);
            let headroom = (-resistance).mul_add(knee_current, drain - knee);
            if headroom >= 0.0 {
                let divisor = resistance.mul_add(slope, 1.0);
                let voltage = if resistance == 0.0 {
                    drain
                } else {
                    knee + headroom / divisor
                };
                let (current, gm, gd) = self.saturation(gate, voltage, denominator, knee);
                return (current, gm / divisor, gd / divisor);
            }
        }
        // Monotonicity bounds the remaining root by both the knee and the drain voltage.
        if resistance == 0.0 {
            return self.triode(gate, drain, denominator);
        }
        let bound = drain.min(knee);
        if self.modulation == 0.0
            && let Some(result) = self.quadratic_triode(gate, drain, denominator, bound)
        {
            return result;
        }
        let point = solve_series(drain, resistance, bound, |voltage| {
            let (current, gm, gd) = self.triode(gate, voltage, denominator);
            (current, gd, gm)
        });
        let divisor = resistance.mul_add(point.slope, 1.0);
        (point.current, point.detail / divisor, point.slope / divisor)
    }

    fn body_pins(&self) -> [usize; 2] {
        if self.polarity > 0.0 { [2, 1] } else { [1, 2] }
    }

    fn body_bias(&self, voltages: [f64; 3]) -> Option<([usize; 2], JunctionBias)> {
        let body = self.body?;
        let [anode, cathode] = self.body_pins();
        let bias = JunctionBias::resolve(
            voltages[anode] - voltages[cathode],
            self.body_resistance,
            |voltage| body.current(voltage),
        );
        Some(([anode, cathode], bias))
    }

    fn transient(&self, voltages: [f64; 3]) -> (Evaluation, Evaluation) {
        let body = self.body_bias(voltages);
        (
            self.dc_at(voltages, body.as_ref()),
            self.charge_at(voltages, body.as_ref()),
        )
    }

    fn dc(&self, voltages: [f64; 3]) -> Evaluation {
        self.dc_at(voltages, self.body_bias(voltages).as_ref())
    }

    fn dc_at(&self, voltages: [f64; 3], body: Option<&([usize; 2], JunctionBias)>) -> Evaluation {
        let p = self.polarity;
        let (source, drain) = if p * (voltages[2] - voltages[1]) > 0.0 {
            (1, 2)
        } else {
            (2, 1)
        };
        let gate = p * (voltages[0] - voltages[source]) - self.threshold;
        let drain_voltage = p * (voltages[drain] - voltages[source]);
        let (current, gm, gd) = self.channel(gate, drain_voltage);
        let mut jacobian = [gm, 0.0, 0.0];
        jacobian[drain] = gd;
        jacobian[source] = -jacobian[0] - jacobian[drain];
        let mut eval = Evaluation::default();
        eval.transfer(drain, source, p * current, jacobian);
        if let Some(([anode, cathode], bias)) = body {
            eval.junction(*anode, *cathode, bias.conduction());
        }
        eval
    }

    fn charge(&self, voltages: [f64; 3]) -> Evaluation {
        let body = if self.transit_time > 0.0 {
            self.body_bias(voltages)
        } else {
            None
        };
        self.charge_at(voltages, body.as_ref())
    }

    fn charge_at(
        &self,
        voltages: [f64; 3],
        body: Option<&([usize; 2], JunctionBias)>,
    ) -> Evaluation {
        let [cgs, cgd, cds] = self.capacitances;
        let mut eval = Evaluation::default();
        if cgs != 0.0 || self.gate_source_off != 0.0 {
            eval.junction(
                0,
                2,
                self.gate_source_charge(voltages[0] - voltages[2], cgs),
            );
        }
        for ([from, to], capacitance) in [([0, 1], cgd), ([1, 2], cds)] {
            if capacitance == 0.0 {
                continue;
            }
            let voltage = voltages[from] - voltages[to];
            let scale = (1.0 + voltage.abs() / self.miller_voltage).sqrt();
            eval.junction(
                from,
                to,
                (
                    2.0 * capacitance * voltage / (1.0 + scale),
                    capacitance / scale,
                ),
            );
        }
        if self.transit_time > 0.0
            && let Some(([anode, cathode], bias)) = body
        {
            let (charge, derivative) = bias.diffusion_charge(self.transit_time);
            eval.junction(*anode, *cathode, (charge, derivative / bias.divisor));
        }
        eval
    }

    fn gate_source_charge(&self, gate: f64, on_capacitance: f64) -> (f64, f64) {
        let off = self.gate_source_off;
        if on_capacitance == off {
            return (off * gate, off);
        }
        let gate_voltage = gate.abs();
        let offset = gate_voltage - (self.threshold + 1.0);
        let (offset, minimum, span) = if on_capacitance < off {
            (-offset, on_capacitance, off - on_capacitance)
        } else {
            (offset, off, on_capacitance - off)
        };
        let norm = offset.hypot(MOSFET_GATE_CHARGE_SMOOTHING);
        let ramp = gate_charge_ramp(offset, norm);
        // Rationalize the difference of the two norms. The mean ramp
        // fraction stays non-negative for both rising and falling capacitance.
        let mean = (ramp + self.gate_source_ramp_zero) / (norm + self.gate_source_norm_zero);
        let charge = span.mul_add(mean, minimum) * gate_voltage;
        let slope = span.mul_add(ramp / norm, minimum);
        (charge.copysign(gate), slope)
    }
}

fn gate_charge_ramp(offset: f64, norm: f64) -> f64 {
    if offset < 0.0 {
        let smoothing = MOSFET_GATE_CHARGE_SMOOTHING;
        (0.25 * smoothing * smoothing) / (0.5 * norm - 0.5 * offset)
    } else {
        0.5 * norm + 0.5 * offset
    }
}

#[path = "analog_semiconductor_preview.rs"]
pub(crate) mod preview;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_settings_round_trip_and_disabled_controls_keep_values() {
        for family in [Family::Diode, Family::Bjt, Family::Mosfet] {
            for &preset in family.presets() {
                let original = Settings::from_preset(family, preset).unwrap();
                let mut settings = original;
                assert_eq!(settings.preset(), Some(preset));
                assert_eq!(
                    Settings::from_encoding(family, settings.encoding()),
                    Some(settings)
                );
                settings.disable_all();
                assert!(
                    family
                        .effects()
                        .iter()
                        .all(|&effect| !settings.enabled(effect))
                );
                assert_eq!(original.encoding().values, settings.encoding().values);
                assert_eq!(settings.source_preset(), Some(preset));
                assert!(settings.reset_preset());
                assert_eq!(settings, original);
            }
        }
        let mut mosfet = Settings::new(Family::Mosfet);
        mosfet.set_enabled(Effect::BodyRecovery, true);
        assert!(mosfet.enabled(Effect::BodyDiode));
        mosfet.set_enabled(Effect::BodyDiode, false);
        assert!(!mosfet.enabled(Effect::BodyRecovery));
    }

    #[test]
    fn terminal_models_conserve_charge_and_match_their_local_derivatives() {
        for (family, preset, bias) in [
            (Family::Diode, Preset::N4148, [0.64, 0.0, 0.0]),
            (Family::Diode, Preset::Zener5V6, [-5.61, 0.0, 0.0]),
            (Family::Bjt, Preset::N3904, [0.65, 2.0, 0.0]),
            (Family::Bjt, Preset::N3904, [0.78, 0.08, 0.0]),
            (Family::Mosfet, Preset::Irlz44n, [4.3, 0.5, 0.0]),
            (Family::Mosfet, Preset::Irlz44n, [4.3, 8.0, 0.0]),
            (Family::Mosfet, Preset::Irlz44n, [0.2, -0.5, 0.0]),
        ] {
            for negative in [false, true] {
                let mut settings = Settings::from_preset(family, preset).unwrap();
                settings.set_negative(negative);
                let model = Model::new(&settings);
                let bias = bias.map(|voltage| {
                    if settings.negative() {
                        -voltage
                    } else {
                        voltage
                    }
                });
                if model.has_charge() {
                    let (conduction, charge) = model.transient(bias);
                    assert_eq!(conduction.values, model.dc(bias).values);
                    assert_eq!(conduction.jacobian, model.dc(bias).jacobian);
                    assert_eq!(charge.values, model.charge(bias).values);
                    assert_eq!(charge.jacobian, model.charge(bias).jacobian);
                }
                for (evaluate, tolerance) in [
                    (Model::dc as fn(&Model, [f64; 3]) -> Evaluation, 1e-9),
                    (Model::charge, 1e-18),
                ] {
                    let eval = evaluate(&model, bias);
                    let total_magnitude = eval.values.iter().map(|value| value.abs()).sum::<f64>();
                    assert!(eval.values.iter().sum::<f64>().abs() <= total_magnitude * 1e-14);
                    let shifted = evaluate(&model, bias.map(|v| v + 3.0));
                    for terminal in 0..3 {
                        assert!(
                            (eval.values[terminal] - shifted.values[terminal]).abs()
                                <= tolerance + eval.values[terminal].abs() * 1e-12
                        );
                        for column in 0..3 {
                            let step = 1e-5;
                            let eval_at = |delta: f64| {
                                let mut volts = bias;
                                volts[column] += delta;
                                evaluate(&model, volts).values[terminal]
                            };
                            let numeric = (eval_at(step) - eval_at(-step)) / (2.0 * step);
                            let analytic = eval.jacobian[terminal][column];
                            assert!(
                                (analytic - numeric).abs()
                                    <= tolerance + analytic.abs().max(numeric.abs()) * 1e-5,
                                "{family:?} {bias:?} {terminal}/{column}: {analytic} vs {numeric}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn unmodulated_mosfet_triode_retains_the_resistive_derivatives() {
        use Parameter::*;
        let mut settings = Settings::new(Family::Mosfet);
        settings.set_enabled(Effect::FittedChannel, true);
        settings.set_value(ChannelCoefficient, 2.0).unwrap();
        settings.set_value(ChannelLengthModulation, 0.0).unwrap();
        settings.set_value(DrainResistance, 1.0).unwrap();
        settings.set_value(VelocityFactor, 0.5).unwrap();
        let Device::Mosfet(mosfet) = Model::new(&settings).inner else {
            unreachable!();
        };
        // A 1.125 V terminal bias gives 0.25 V across the intrinsic channel.
        let (current, gm, gd) = mosfet.quadratic_triode(2.0, 1.125, 2.0, 1.0).unwrap();
        assert!((current - 0.875).abs() < 4e-15);
        assert!((gm - 0.1171875).abs() < 4e-15);
        assert!((gd - 0.75).abs() < 4e-15);
        assert_eq!(mosfet.channel(2.0, 0.0), (0.0, 0.0, 0.8));

        settings.set_value(DrainResistance, 1e6).unwrap();
        let Device::Mosfet(stiff) = Model::new(&settings).inner else {
            unreachable!();
        };
        // Close to the knee at large resistance, the discriminant guard selects iteration.
        assert!(stiff.quadratic_triode(2.0, 1_999_999.0, 2.0, 1.0).is_none());
    }

    #[test]
    fn mosfet_channel_load_line_matches_bisection_across_the_resistive_knee() {
        use Parameter::*;
        for resistance in [0.0173, 100.0, 1e6] {
            let mut settings = Settings::from_preset(Family::Mosfet, Preset::Irlz44n).unwrap();
            settings.set_value(DrainResistance, resistance).unwrap();
            let Device::Mosfet(mosfet) = Model::new(&settings).inner else {
                unreachable!();
            };
            let resistance = mosfet.drain_resistance;
            let leakage = CHANNEL_LEAKAGE / (1.0 + resistance * CHANNEL_LEAKAGE);
            assert_eq!(mosfet.channel(0.0, 5.0), (5.0 * leakage, 0.0, leakage));

            let gate = 2.0;
            let denominator = mosfet.compression.mul_add(gate, 1.0);
            let knee = gate / denominator;
            let intrinsic = |drain| {
                if drain < knee {
                    mosfet.triode(gate, drain, denominator)
                } else {
                    mosfet.saturation(gate, drain, denominator, knee)
                }
            };
            let terminal_knee = resistance.mul_add(intrinsic(knee).0, knee);
            for drain in [
                knee,
                terminal_knee * 0.999,
                terminal_knee * 1.001,
                terminal_knee * 2.0,
            ] {
                let (mut low, mut high) = (0.0_f64, drain);
                for _ in 0..100 {
                    let trial = low.midpoint(high);
                    if resistance.mul_add(intrinsic(trial).0, trial) < drain {
                        low = trial;
                    } else {
                        high = trial;
                    }
                }
                let (expected, gm, gd) = intrinsic(low.midpoint(high));
                let divisor = resistance.mul_add(gd, 1.0);
                let (actual, actual_gm, actual_gd) = mosfet.channel(gate, drain);
                for (actual, expected) in [
                    (actual, expected),
                    (actual_gm, gm / divisor),
                    (actual_gd, gd / divisor),
                ] {
                    assert!((actual - expected).abs() <= 2e-12 * expected.abs().max(1e-12));
                }
            }
        }
    }

    #[test]
    fn series_resistance_resolves_voltage_drops_at_tiny_bias() {
        for voltage in [-1e-300_f64, 1e-300] {
            let evaluations = std::cell::Cell::new(0);
            let point = solve_series(voltage, 1e6, voltage, |inner| {
                evaluations.set(evaluations.get() + 1);
                (0.01 * inner, 0.01, ())
            });
            let expected = voltage / 10_001.0;
            assert!((point.voltage / expected - 1.0).abs() < 4e-15);
            assert_eq!(point.current, 0.01 * point.voltage);
            assert!(evaluations.get() <= 3);
        }

        use Parameter::*;
        let mut settings = Settings::new(Family::Diode);
        settings.disable_all();
        settings.set_enabled(Effect::SeriesResistance, true);
        settings.set_enabled(Effect::ReverseLeakage, true);
        settings.set_value(Resistance, 1e6).unwrap();
        settings.set_value(SaturationCurrent, 1e-24).unwrap();
        settings.set_value(Ideality, 1.0).unwrap();
        settings.set_value(ReverseLeakageAt20, 0.001).unwrap();
        settings.set_value(LeakagePower, 0.5).unwrap();
        let model = Model::new(&settings);
        let evaluation = model.dc([-1e-20, 0.0, 0.0]);
        // Independent bisection of V = Vj + R * I(Vj) in 110-digit decimal arithmetic.
        let expected_current = -9.928858227669775e-27;
        let expected_slope = 9.928858227669776e-7;
        assert!((evaluation.values[0] / expected_current - 1.0).abs() < 4e-15);
        assert!((evaluation.jacobian[0][0] / expected_slope - 1.0).abs() < 4e-15);
    }

    #[test]
    fn reverse_diode_effects_keep_the_current_near_zero_bias() {
        use Parameter::*;
        let mut settings = Settings::new(Family::Diode);
        settings.disable_all();
        settings.set_value(SaturationCurrent, 1e-24).unwrap();
        settings.set_value(Ideality, 1.0).unwrap();
        settings.set_value(ReverseLeakageAt20, 0.001).unwrap();
        settings.set_value(BreakdownVoltage, 0.1).unwrap();
        settings.set_value(BreakdownCurrent, 0.005).unwrap();

        // The original reverse current and its slope evaluated in 92-digit decimal arithmetic.
        for (power, effect, expected_current, expected_slope) in [
            (
                0.5,
                Effect::ReverseLeakage,
                -1.39564392373896e-24,
                0.000139564392373896,
            ),
            (
                1.25,
                Effect::ReverseLeakage,
                -2.8438435495591166e-25,
                2.8438435495591165e-05,
            ),
            (
                0.5,
                Effect::Breakdown,
                -4.047397143351494e-23,
                0.004047397143351493,
            ),
        ] {
            settings.disable_all();
            settings.set_enabled(effect, true);
            settings.set_value(LeakagePower, power).unwrap();
            let model = Model::new(&settings);
            let evaluation = model.dc([-1e-20, 0.0, 0.0]);
            assert!((evaluation.values[0] / expected_current - 1.0).abs() < 4e-15);
            assert!((evaluation.jacobian[0][0] / expected_slope - 1.0).abs() < 4e-15);
        }
    }

    #[test]
    fn mosfet_gate_charge_retains_small_and_saturating_signals() {
        use Parameter::*;
        let mut settings = Settings::new(Family::Mosfet);
        settings.set_enabled(Effect::Capacitance, true);
        settings.set_value(Threshold, 1.5).unwrap();
        settings.set_value(GateDrainCapacitance, 0.0).unwrap();
        settings.set_value(DrainSourceCapacitance, 0.0).unwrap();

        // The original charge integral and its slope evaluated in 100-digit decimal arithmetic.
        for (on, off, gate, expected_charge, expected_slope) in [
            (
                1e-9,
                0.0,
                1e-20,
                2.481404895005432e-32,
                2.481404895005432e-12,
            ),
            (1e-9, 0.0, 2.5, 1.1876554735988872e-10, 5e-10),
            (0.0, 1e-9, 2.5, 2.3812344526401114e-9, 5e-10),
            (
                0.0,
                1e-9,
                1e16,
                2.5062344526401112e-9,
                1.5625000000000008e-43,
            ),
        ] {
            settings.set_value(GateSourceCapacitance, on).unwrap();
            settings.set_value(GateSourceOffCapacitance, off).unwrap();
            let model = Model::new(&settings);
            for sign in [-1.0, 1.0] {
                let charge = model.charge([sign * gate, 0.0, 0.0]);
                assert!((charge.values[0] / expected_charge - sign).abs() < 2e-15);
                assert!((charge.jacobian[0][0] / expected_slope - 1.0).abs() < 2e-15);
            }
        }
    }

    #[test]
    fn zero_capacitance_leaves_only_stored_charge() {
        use Parameter::*;
        for (family, preset, bias, capacitances) in [
            (
                Family::Diode,
                Preset::N4148,
                [0.65, 0.0, 0.0],
                &[JunctionCapacitance][..],
            ),
            (
                Family::Bjt,
                Preset::N3904,
                [0.8, 0.1, 0.0],
                &[BaseEmitterCapacitance, BaseCollectorCapacitance],
            ),
            (
                Family::Mosfet,
                Preset::Irlz44n,
                [0.0, -0.7, 0.0],
                &[
                    GateSourceCapacitance,
                    GateSourceOffCapacitance,
                    GateDrainCapacitance,
                    DrainSourceCapacitance,
                ],
            ),
        ] {
            let mut disabled = Settings::from_preset(family, preset).unwrap();
            let mut zero = disabled;
            disabled.set_enabled(Effect::Capacitance, false);
            for &parameter in capacitances {
                zero.set_value(parameter, 0.0).unwrap();
            }
            let disabled = Model::new(&disabled);
            let zero = Model::new(&zero);
            assert!(disabled.has_charge() && zero.has_charge(), "{family:?}");
            let expected = disabled.charge(bias);
            let actual = zero.transient(bias).1;
            assert!(expected.values.iter().any(|&value| value != 0.0));
            assert_eq!(actual.values, expected.values, "{family:?}");
            assert_eq!(actual.jacobian, expected.jacobian, "{family:?}");
        }
    }

    #[test]
    fn named_fixtures_produce_finite_data_for_every_plot() {
        for (family, preset) in [
            (Family::Diode, Preset::N4148),
            (Family::Bjt, Preset::N3904),
            (Family::Mosfet, Preset::Irlz44n),
        ] {
            let settings = Settings::from_preset(family, preset).unwrap();
            for &plot in preview::Plot::for_family(family) {
                let curve = plot.evaluate(settings, plot.defaults());
                assert_eq!(curve.status, None, "{preset:?} {plot:?}");
                assert!(!curve.series.is_empty());
                for series in curve.series {
                    assert!(series.points.len() > 20, "{preset:?} {plot:?}");
                    assert!(
                        series
                            .points
                            .iter()
                            .flatten()
                            .all(|value| value.is_finite()),
                        "{preset:?} {plot:?}"
                    );
                }
            }
        }
    }
}
