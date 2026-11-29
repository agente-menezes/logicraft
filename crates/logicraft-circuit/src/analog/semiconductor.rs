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

    pub fn all_parameters(self) -> impl Iterator<Item = Parameter> {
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
    pub fn library_key(self) -> &'static str {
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

    pub fn mask(self) -> u16 {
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
            pub fn library_key(self) -> &'static str { match self { $( Self::$name => $key ),+ } }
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

    pub fn library_id(self) -> u32 {
        self.source
    }

    pub fn library_revision(self) -> u16 {
        self.revision
    }

    pub fn with_library_preset(mut self, id: u32, revision: u16) -> Self {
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

    pub fn preset(self) -> Option<Preset> {
        self.source_preset()
            .filter(|&preset| !self.custom && Self::from_preset(self.family, preset) == Some(self))
    }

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
