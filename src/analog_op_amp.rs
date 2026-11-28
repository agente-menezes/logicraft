//! DC equations and preview fixtures for the configurable op-amp.
use super::{Branch, Matrix, Part, Stamp, difference, stamp_current};
use std::{f64::consts::TAU, ops::RangeInclusive};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Preset {
    Ideal,
    #[cfg(any(test, feature = "internals"))]
    Generic,
}

impl Preset {
    #[cfg(any(test, feature = "internals"))]
    pub const ALL: [Self; 2] = [Self::Ideal, Self::Generic];

    #[cfg(any(test, feature = "internals"))]
    pub fn label(self) -> &'static str {
        match self {
            Self::Ideal => "Ideal",
            Self::Generic => "Generic",
        }
    }

    fn id(self) -> u32 {
        match self {
            Self::Ideal => 1,
            #[cfg(any(test, feature = "internals"))]
            Self::Generic => 2,
        }
    }

    #[cfg(any(test, feature = "internals"))]
    fn from_id(id: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|preset| preset.id() == id)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Effect {
    FiniteGain = 0,
    OutputSwing = 1,
    CurrentLimit = 2,
    CommonMode = 3,
    Bandwidth = 4,
    SlewRate = 5,
}

impl Effect {
    pub(crate) fn library_key(self) -> &'static str {
        match self {
            Self::FiniteGain => "FiniteGain",
            Self::OutputSwing => "OutputSwing",
            Self::CurrentLimit => "CurrentLimit",
            Self::CommonMode => "CommonMode",
            Self::Bandwidth => "Bandwidth",
            Self::SlewRate => "SlewRate",
        }
    }

    pub const ALL: [Self; 6] = [
        Self::FiniteGain,
        Self::OutputSwing,
        Self::CurrentLimit,
        Self::CommonMode,
        Self::Bandwidth,
        Self::SlewRate,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::FiniteGain => "Finite open-loop gain",
            Self::OutputSwing => "Output swing",
            Self::CurrentLimit => "Output current limiting",
            Self::CommonMode => "Input common-mode range",
            Self::Bandwidth => "Small-signal bandwidth",
            Self::SlewRate => "Slew-rate limiting",
        }
    }

    pub fn parameters(self) -> &'static [Parameter] {
        use Parameter::*;
        match self {
            Self::FiniteGain => &[Gain],
            Self::OutputSwing => &[HighHeadroom, LowHeadroom],
            Self::CurrentLimit => &[SourceLimit, SinkLimit],
            Self::CommonMode => &[HighCommonModeHeadroom, LowCommonModeHeadroom],
            Self::Bandwidth => &[UnityGainBandwidth],
            Self::SlewRate => &[PositiveSlewRate, NegativeSlewRate],
        }
    }

    pub(crate) fn mask(self) -> u8 {
        1 << self as u8
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Parameter {
    Gain,
    HighHeadroom,
    LowHeadroom,
    SourceLimit,
    SinkLimit,
    HighCommonModeHeadroom,
    LowCommonModeHeadroom,
    UnityGainBandwidth,
    PositiveSlewRate,
    NegativeSlewRate,
}

impl Parameter {
    pub(crate) fn library_key(self) -> &'static str {
        match self {
            Self::Gain => "Gain",
            Self::HighHeadroom => "HighHeadroom",
            Self::LowHeadroom => "LowHeadroom",
            Self::SourceLimit => "SourceLimit",
            Self::SinkLimit => "SinkLimit",
            Self::HighCommonModeHeadroom => "HighCommonModeHeadroom",
            Self::LowCommonModeHeadroom => "LowCommonModeHeadroom",
            Self::UnityGainBandwidth => "UnityGainBandwidth",
            Self::PositiveSlewRate => "PositiveSlewRate",
            Self::NegativeSlewRate => "NegativeSlewRate",
        }
    }

    pub const ALL: [Self; 10] = [
        Self::Gain,
        Self::HighHeadroom,
        Self::LowHeadroom,
        Self::SourceLimit,
        Self::SinkLimit,
        Self::HighCommonModeHeadroom,
        Self::LowCommonModeHeadroom,
        Self::UnityGainBandwidth,
        Self::PositiveSlewRate,
        Self::NegativeSlewRate,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Gain => "Open-loop gain",
            Self::HighHeadroom | Self::HighCommonModeHeadroom => "High headroom",
            Self::LowHeadroom | Self::LowCommonModeHeadroom => "Low headroom",
            Self::SourceLimit => "Source limit",
            Self::SinkLimit => "Sink limit",
            Self::UnityGainBandwidth => "Unity-gain BW",
            Self::PositiveSlewRate => "Positive rate",
            Self::NegativeSlewRate => "Negative rate",
        }
    }

    pub fn unit(self) -> &'static str {
        match self {
            Self::Gain => "V/V",
            Self::HighHeadroom
            | Self::LowHeadroom
            | Self::HighCommonModeHeadroom
            | Self::LowCommonModeHeadroom => "V",
            Self::SourceLimit | Self::SinkLimit => "A",
            Self::UnityGainBandwidth => "Hz",
            Self::PositiveSlewRate | Self::NegativeSlewRate => "V/µs",
        }
    }

    pub fn range(self) -> RangeInclusive<f64> {
        match self {
            Self::Gain => 1.0..=1e8,
            Self::HighHeadroom
            | Self::LowHeadroom
            | Self::HighCommonModeHeadroom
            | Self::LowCommonModeHeadroom => 0.0..=1e4,
            Self::SourceLimit | Self::SinkLimit => 1e-9..=1e3,
            Self::UnityGainBandwidth => 1e-3..=1e10,
            Self::PositiveSlewRate | Self::NegativeSlewRate => 1e-6..=1e4,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OpAmpSettings {
    values: [u64; Parameter::ALL.len()],
    source_id: u32,
    revision: u16,
    effects: u8,
    custom: bool,
}

pub(crate) struct Encoding {
    pub source: u32,
    pub revision: u16,
    pub effects: u8,
    pub custom: bool,
    pub values: [f64; 5],
    pub common_mode_headroom: Option<[f64; 2]>,
    pub dynamics: Option<[f64; 3]>,
}

const DEFAULT_DYNAMICS: [f64; 3] = [1e6, 0.5, 0.5];
const DEFAULT_COMMON_MODE_HEADROOM: [f64; 2] = [2.0; 2];

impl Default for OpAmpSettings {
    fn default() -> Self {
        Self::from_preset(Preset::Ideal)
    }
}

impl OpAmpSettings {
    pub fn from_preset(preset: Preset) -> Self {
        let crate::model_library::Model::OpAmp(model) =
            crate::model_library::builtin(crate::model_library::Family::OpAmp, preset.id())
        else {
            unreachable!()
        };
        model
    }

    pub(crate) fn library_id(self) -> u32 {
        self.source_id
    }

    pub(crate) fn library_revision(self) -> u16 {
        self.revision
    }

    pub(crate) fn with_library_preset(mut self, id: u32, revision: u16) -> Self {
        self.source_id = id;
        self.revision = revision;
        self.custom = false;
        self
    }

    #[cfg(any(test, feature = "internals"))]
    pub fn preset(&self) -> Option<Preset> {
        let preset = self.source_preset()?;
        (!self.custom && *self == Self::from_preset(preset)).then_some(preset)
    }

    #[cfg(any(test, feature = "internals"))]
    pub fn source_preset(&self) -> Option<Preset> {
        Preset::from_id(self.source_id)
    }

    pub fn enabled(&self, effect: Effect) -> bool {
        self.effects & effect.mask() != 0
    }

    pub fn set_enabled(&mut self, effect: Effect, enabled: bool) {
        if enabled != self.enabled(effect) {
            self.effects ^= effect.mask();
            self.custom = true;
        }
    }

    pub fn disable_all(&mut self) {
        if self.effects != 0 {
            self.effects = 0;
            self.custom = true;
        }
    }

    #[cfg(any(test, feature = "internals"))]
    pub fn reset_preset(&mut self) -> bool {
        if let Some(preset) = self.source_preset() {
            *self = Self::from_preset(preset);
            true
        } else {
            false
        }
    }

    pub fn value(&self, parameter: Parameter) -> f64 {
        f64::from_bits(self.values[parameter as usize])
    }

    pub fn set_value(&mut self, parameter: Parameter, value: f64) -> Result<(), &'static str> {
        if !parameter.range().contains(&value) {
            return Err("The value is outside the model parameter range.");
        }
        let saved = &mut self.values[parameter as usize];
        if *saved != value.to_bits() {
            *saved = value.to_bits();
            self.custom = true;
        }
        Ok(())
    }

    pub(crate) fn encoding(&self) -> Encoding {
        let [
            gain,
            high,
            low,
            source,
            sink,
            common_high,
            common_low,
            bandwidth,
            positive,
            negative,
        ] = self.values.map(f64::from_bits);
        let common_mode = [common_high, common_low];
        let dynamics = [bandwidth, positive, negative];
        let include_dynamics = self.is_dynamic() || dynamics != DEFAULT_DYNAMICS;
        let include_common_mode = self.enabled(Effect::CommonMode)
            || common_mode.map(f64::to_bits) != DEFAULT_COMMON_MODE_HEADROOM.map(f64::to_bits);
        Encoding {
            source: self.source_id,
            revision: self.revision,
            effects: self.effects,
            custom: self.custom,
            values: [gain, high, low, source, sink],
            common_mode_headroom: include_common_mode.then_some(common_mode),
            dynamics: include_dynamics.then_some(dynamics),
        }
    }

    pub(crate) fn from_encoding(encoding: Encoding) -> Option<Self> {
        let Encoding {
            source,
            revision,
            effects,
            custom,
            values,
            common_mode_headroom,
            dynamics,
        } = encoding;
        let [gain, high, low, source_limit, sink_limit] = values;
        let [common_high, common_low] =
            common_mode_headroom.unwrap_or(DEFAULT_COMMON_MODE_HEADROOM);
        let [bandwidth, positive, negative] = dynamics.unwrap_or(DEFAULT_DYNAMICS);
        let values = [
            gain,
            high,
            low,
            source_limit,
            sink_limit,
            common_high,
            common_low,
            bandwidth,
            positive,
            negative,
        ];
        let dynamic_effects = Effect::Bandwidth.mask() | Effect::SlewRate.mask();
        if (effects & Effect::CommonMode.mask() != 0 && common_mode_headroom.is_none())
            || (effects & dynamic_effects != 0 && dynamics.is_none())
        {
            return None;
        }
        Self::from_values(source, revision, effects, custom, values)
    }

    pub(crate) fn from_values(
        source: u32,
        revision: u16,
        effects: u8,
        custom: bool,
        values: [f64; Parameter::ALL.len()],
    ) -> Option<Self> {
        let supported = Effect::ALL
            .into_iter()
            .fold(0, |mask, effect| mask | effect.mask());
        if effects & !supported != 0
            || !Parameter::ALL
                .iter()
                .zip(values)
                .all(|(&parameter, value)| parameter.range().contains(&value))
        {
            return None;
        }
        Some(Self {
            source_id: source,
            revision,
            effects,
            custom,
            values: values.map(f64::to_bits),
        })
    }

    pub(super) fn gain(&self) -> Option<f64> {
        self.enabled(Effect::FiniteGain)
            .then(|| self.value(Parameter::Gain))
    }

    pub(super) fn is_dynamic(&self) -> bool {
        self.enabled(Effect::Bandwidth) || self.enabled(Effect::SlewRate)
    }

    fn inverse_gain(&self) -> f64 {
        self.gain().map_or(0.0, f64::recip)
    }

    fn angular_bandwidth(&self) -> Option<f64> {
        self.enabled(Effect::Bandwidth)
            .then(|| TAU * self.value(Parameter::UnityGainBandwidth))
    }

    fn slew_bounds(&self) -> Option<[f64; 2]> {
        self.enabled(Effect::SlewRate).then(|| {
            [
                -1e6 * self.value(Parameter::NegativeSlewRate),
                1e6 * self.value(Parameter::PositiveSlewRate),
            ]
        })
    }

    pub(super) fn has_limits(&self) -> bool {
        self.enabled(Effect::OutputSwing) || self.enabled(Effect::CurrentLimit)
    }

    pub(super) fn requires_supplies(&self) -> bool {
        self.enabled(Effect::OutputSwing) || self.enabled(Effect::CommonMode)
    }

    fn common_mode_range(&self, [positive, negative]: [f64; 2]) -> Option<[f64; 2]> {
        self.enabled(Effect::CommonMode).then(|| {
            [
                negative + self.value(Parameter::LowCommonModeHeadroom),
                positive - self.value(Parameter::HighCommonModeHeadroom),
            ]
        })
    }

    pub(super) fn common_mode_fault(
        &self,
        common_mode: f64,
        rails: [f64; 2],
    ) -> Option<&'static str> {
        let [low, high] = self.common_mode_range(rails)?;
        if !valid_interval([low, high]) {
            return Some("Configurable op-amp supplies leave no valid common-mode input range.");
        }
        let tolerance =
            64.0 * f64::EPSILON * common_mode.abs().max(low.abs()).max(high.abs()).max(1.0);
        if common_mode < low - tolerance {
            Some(
                "Configurable op-amp input common-mode voltage is below the lower limit. Check the input bias or negative supply.",
            )
        } else if common_mode > high + tolerance {
            Some(
                "Configurable op-amp input common-mode voltage is above the upper limit. Check the input bias or positive supply.",
            )
        } else {
            None
        }
    }

    fn limits(&self, [positive, negative]: [f64; 2]) -> Limits {
        Limits {
            voltage: self.enabled(Effect::OutputSwing).then(|| {
                [
                    negative + self.value(Parameter::LowHeadroom),
                    positive - self.value(Parameter::HighHeadroom),
                ]
            }),
            current: self.enabled(Effect::CurrentLimit).then(|| {
                [
                    -self.value(Parameter::SinkLimit),
                    self.value(Parameter::SourceLimit),
                ]
            }),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Region {
    Linear,
    LowSwing,
    HighSwing,
    SinkLimit,
    SourceLimit,
    PositiveSlew,
    NegativeSlew,
    HighCommonMode,
    LowCommonMode,
}

impl Region {
    pub fn label(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::LowSwing => "Low-side swing limit",
            Self::HighSwing => "High-side swing limit",
            Self::SinkLimit => "Sink current limit",
            Self::SourceLimit => "Source current limit",
            Self::PositiveSlew => "Positive slew rate",
            Self::NegativeSlew => "Negative slew rate",
            Self::HighCommonMode => "Upper input common-mode limit",
            Self::LowCommonMode => "Lower input common-mode limit",
        }
    }
}

struct Limits {
    voltage: Option<[f64; 2]>,
    current: Option<[f64; 2]>,
}

impl Limits {
    fn valid(&self) -> bool {
        self.voltage.is_none_or(valid_interval)
    }
}

fn valid_interval([low, high]: [f64; 2]) -> bool {
    low.is_finite() && high.is_finite() && low <= high
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Constraint {
    Gain(Option<f64>),
    TrackDrive,
    Swing { high: bool, headroom: f64 },
    Current(f64),
}

impl OpAmpSettings {
    pub(super) fn valid_rails(&self, rails: [f64; 2]) -> bool {
        self.limits(rails).valid()
    }

    fn can_track_drive(&self, drive: f64, current: f64, rails: [f64; 2]) -> bool {
        let limits = self.limits(rails);
        limits
            .voltage
            .is_none_or(|[low, high]| (low..=high).contains(&drive))
            && limits
                .current
                .is_none_or(|[sink, source]| (sink..=source).contains(&current))
    }

    pub(super) fn limiting_constraint(&self, differential: f64) -> Constraint {
        use Parameter::*;
        if differential == 0.0 {
            return Constraint::Gain(Some(0.0));
        }
        let high = differential > 0.0;
        if self.enabled(Effect::OutputSwing) {
            Constraint::Swing {
                high,
                headroom: self.value(if high { HighHeadroom } else { LowHeadroom }),
            }
        } else {
            let current = if high {
                self.value(SourceLimit)
            } else {
                -self.value(SinkLimit)
            };
            Constraint::Current(current)
        }
    }

    pub(super) fn constraint(
        &self,
        differential: f64,
        output: f64,
        current: f64,
        rails: [f64; 2],
        drive: Option<f64>,
    ) -> Constraint {
        let gain = self.gain();
        let limits = self.limits(rails);
        // The output residual has the sign of the requested voltage change,
        // including when infinite gain leaves only a differential constraint.
        let requested =
            drive.unwrap_or_else(|| gain.map_or(output + differential, |gain| gain * differential));
        let (constraint, change) = match limits.voltage {
            Some([low, high]) if low <= high && requested > high => (
                Constraint::Swing {
                    high: true,
                    headroom: self.value(Parameter::HighHeadroom),
                },
                high - output,
            ),
            Some([low, high]) if low <= high && requested < low => (
                Constraint::Swing {
                    high: false,
                    headroom: self.value(Parameter::LowHeadroom),
                },
                low - output,
            ),
            _ if drive.is_some() => (Constraint::TrackDrive, requested - output),
            _ => (
                Constraint::Gain(gain),
                gain.map_or(differential, |_| requested - output),
            ),
        };
        if let Some([sink, source]) = limits.current {
            let source_tolerance = 64.0 * f64::EPSILON * source;
            let sink_tolerance = 64.0 * f64::EPSILON * -sink;
            let voltage_tolerance = 64.0 * f64::EPSILON * output.abs().max(1.0);
            // Resolve the voltage constraint first if its correction would
            // bring an over-limit current back toward the feasible interval.
            if (current > source + source_tolerance && change >= -voltage_tolerance)
                || (current >= source - source_tolerance && change > voltage_tolerance)
            {
                return Constraint::Current(source);
            }
            if (current < sink - sink_tolerance && change <= voltage_tolerance)
                || (current <= sink + sink_tolerance && change < -voltage_tolerance)
            {
                return Constraint::Current(sink);
            }
        }
        constraint
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwingConditions {
    pub positive_rail_v: f64,
    pub negative_rail_v: f64,
    pub temperature_c: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SwingStatus {
    Bounded,
    Unbounded,
    Infeasible,
    Unsupported,
}

impl SwingStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Bounded => "Bounded",
            Self::Unbounded => "Unlimited in this model",
            Self::Infeasible => "Infeasible output current",
            Self::Unsupported => "Unsupported operating condition",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwingSample {
    pub output_current_a: f64,
    pub output_voltage_v: Option<f64>,
    pub region: Region,
    pub status: SwingStatus,
}

pub struct SwingPreview {
    pub source: Vec<SwingSample>,
    pub sink: Vec<SwingSample>,
}

pub fn output_swing(
    settings: &OpAmpSettings,
    conditions: SwingConditions,
    max_current_a: f64,
    samples: usize,
) -> SwingPreview {
    let rails = [conditions.positive_rail_v, conditions.negative_rail_v];
    let limits = settings.limits(rails);
    // The fixture can bias the inputs inside any nonempty common-mode range.
    let supported = limits.valid()
        && conditions.temperature_c.is_finite()
        && settings.common_mode_range(rails).is_none_or(valid_interval);
    let sample_count = samples.clamp(2, 4096);
    let extent = if max_current_a.is_finite() {
        max_current_a.max(0.0)
    } else {
        0.0
    };
    let sweep = |source: bool| {
        let (side, sign, swing, limit) = if source {
            (1, 1.0, Region::HighSwing, Region::SourceLimit)
        } else {
            (0, -1.0, Region::LowSwing, Region::SinkLimit)
        };
        let knee = limits.current.map(|current| current[side].abs());
        let mut currents: Vec<_> = (0..sample_count)
            .map(|index| extent * (index as f64 / (sample_count - 1) as f64))
            .collect();
        if let Some(knee) = knee.filter(|&knee| knee < extent) {
            match currents.binary_search_by(|value| value.total_cmp(&knee)) {
                Ok(_) => {}
                Err(index) => currents.insert(index, knee),
            }
        }
        let mut series: Vec<_> = currents
            .into_iter()
            .map(|magnitude| {
                let (output_voltage_v, region, status) = if !supported {
                    (None, Region::Linear, SwingStatus::Unsupported)
                } else if knee.is_some_and(|knee| magnitude > knee) {
                    (None, limit, SwingStatus::Infeasible)
                } else {
                    let voltage = limits.voltage.map(|voltage| voltage[side]);
                    let (region, status) = if voltage.is_some() {
                        (swing, SwingStatus::Bounded)
                    } else {
                        (Region::Linear, SwingStatus::Unbounded)
                    };
                    (
                        voltage,
                        if knee == Some(magnitude) {
                            limit
                        } else {
                            region
                        },
                        status,
                    )
                };
                SwingSample {
                    output_current_a: sign * magnitude,
                    output_voltage_v,
                    region,
                    status,
                }
            })
            .collect();
        if !source {
            series.reverse();
        }
        series
    };
    SwingPreview {
        source: sweep(true),
        sink: sweep(false),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct DriveConstraint {
    pub drive: f64,
    pub differential: f64,
    pub rhs: f64,
}

impl DriveConstraint {
    fn held(value: f64) -> Self {
        Self {
            drive: 1.0,
            differential: 0.0,
            rhs: value,
        }
    }
}

impl OpAmpSettings {
    pub(super) fn linear_drive(&self, previous: f64, step: f64) -> DriveConstraint {
        let memory = self
            .angular_bandwidth()
            .map_or(0.0, |omega| (omega * step).recip());
        DriveConstraint {
            drive: self.inverse_gain() + memory,
            differential: -1.0,
            rhs: memory * previous,
        }
    }

    pub(super) fn drive_constraint(
        &self,
        differential: f64,
        drive: f64,
        previous: f64,
        step: f64,
        seed: bool,
    ) -> DriveConstraint {
        let linear = self.linear_drive(previous, step);
        let Some([negative, positive]) = self.slew_bounds() else {
            return linear;
        };
        if let Some(omega) = self.angular_bandwidth() {
            let rate = omega * (-self.inverse_gain()).mul_add(drive, differential);
            if rate > positive {
                DriveConstraint::held(positive.mul_add(step, previous))
            } else if rate < negative {
                DriveConstraint::held(negative.mul_add(step, previous))
            } else {
                linear
            }
        } else {
            let low = negative.mul_add(step, previous);
            let high = positive.mul_add(step, previous);
            let requested = self
                .gain()
                .map_or(drive + differential, |gain| gain * differential);
            if requested > high || seed && differential > 0.0 {
                DriveConstraint::held(high)
            } else if requested < low || seed && differential < 0.0 {
                DriveConstraint::held(low)
            } else if seed {
                DriveConstraint::held(previous)
            } else {
                linear
            }
        }
    }

    fn exact_coefficients(&self, bias: f64, feedback: f64) -> Option<DriveFlow> {
        let restoring = self.inverse_gain() - feedback;
        if !restoring.is_finite() || restoring < 0.0 || !bias.is_finite() {
            return None;
        }
        let slew = self
            .slew_bounds()
            .unwrap_or([f64::NEG_INFINITY, f64::INFINITY]);
        if let Some(omega) = self.angular_bandwidth() {
            Some(DriveFlow::Pole {
                bias: omega * bias,
                decay: omega * restoring,
                slew,
            })
        } else if restoring > 0.0 {
            Some(DriveFlow::Slew {
                target: bias / restoring,
                slew,
            })
        } else {
            None
        }
    }
}

enum DriveFlow {
    Pole {
        bias: f64,
        decay: f64,
        slew: [f64; 2],
    },
    Slew {
        target: f64,
        slew: [f64; 2],
    },
}

impl DriveFlow {
    fn advance(&self, previous: f64, step: f64) -> Option<f64> {
        let value = match *self {
            Self::Slew {
                target,
                slew: [negative, positive],
            } => previous + (target - previous).clamp(negative * step, positive * step),
            Self::Pole {
                bias,
                decay,
                slew: [negative, positive],
            } => {
                let rate = (-decay).mul_add(previous, bias);
                if decay == 0.0 {
                    rate.clamp(negative, positive).mul_add(step, previous)
                } else {
                    let bounded = rate.clamp(negative, positive);
                    let ramp = if rate == bounded {
                        0.0
                    } else {
                        ((rate - bounded) / bounded / decay).min(step)
                    };
                    let curved = step - ramp;
                    let delta = (-decay * curved).exp_m1();
                    let rise = if delta == 0.0 {
                        bounded * curved
                    } else {
                        -bounded * (delta / decay)
                    };
                    bounded.mul_add(ramp, previous) + rise
                }
            }
        };
        value.is_finite().then_some(value)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrequencyConditions {
    pub positive_rail_v: f64,
    pub negative_rail_v: f64,
    pub temperature_c: f64,
    pub load_ohms: f64,
    pub closed_loop_gain: f64,
    pub output_bias_v: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrequencySample {
    pub frequency_hz: f64,
    pub output_peak_to_peak_v: Option<f64>,
    pub region: Region,
    pub status: SwingStatus,
}

/// Steady-state sine envelope in a noninverting fixture with ideal feedback
/// attenuation and a ground-referenced resistive load.
pub fn maximum_undistorted_swing(
    settings: &OpAmpSettings,
    conditions: FrequencyConditions,
    frequencies_hz: &[f64],
) -> Vec<FrequencySample> {
    let rails = [conditions.positive_rail_v, conditions.negative_rail_v];
    let bias = conditions.output_bias_v;
    let limits = settings.limits(rails);
    let common_mode = settings.common_mode_range(rails);
    let feedback = conditions.closed_loop_gain.recip();
    let dc_common_gain = feedback + 0.5 * settings.inverse_gain();
    let supported = limits.valid()
        && common_mode.is_none_or(valid_interval)
        && conditions.temperature_c.is_finite()
        && bias.is_finite()
        && conditions.load_ohms.is_finite()
        && conditions.load_ohms > 0.0
        && conditions.closed_loop_gain.is_finite()
        && conditions.closed_loop_gain >= 1.0;
    frequencies_hz
        .iter()
        .map(|&frequency_hz| {
            let omega = TAU * frequency_hz;
            let mut sample = FrequencySample {
                frequency_hz,
                output_peak_to_peak_v: None,
                region: Region::Linear,
                status: SwingStatus::Unsupported,
            };
            if !supported || !omega.is_finite() || omega <= 0.0 {
                return sample;
            }
            let mut peak = f64::INFINITY;
            let mut bound = |available: f64, region: Region| {
                if available < peak {
                    peak = available;
                    sample.region = region;
                }
            };
            if let Some([low, high]) = limits.voltage {
                bound(high - bias, Region::HighSwing);
                bound(bias - low, Region::LowSwing);
            }
            if let Some([sink, source]) = limits.current {
                bound(
                    source.mul_add(conditions.load_ohms, -bias),
                    Region::SourceLimit,
                );
                bound(
                    (-sink).mul_add(conditions.load_ohms, bias),
                    Region::SinkLimit,
                );
            }
            if let Some([negative, positive]) = settings.slew_bounds() {
                bound(positive / omega, Region::PositiveSlew);
                bound(-negative / omega, Region::NegativeSlew);
            }
            if let Some([low, high]) = common_mode {
                let quadrature = settings
                    .angular_bandwidth()
                    .map_or(0.0, |bandwidth| 0.5 * omega / bandwidth);
                let ac_common_gain = dc_common_gain.hypot(quadrature);
                let common_bias = dc_common_gain * bias;
                bound(
                    (high - common_bias) / ac_common_gain,
                    Region::HighCommonMode,
                );
                bound((common_bias - low) / ac_common_gain, Region::LowCommonMode);
            }
            sample.status = if peak < 0.0 {
                SwingStatus::Infeasible
            } else if (2.0 * peak).is_finite() {
                sample.output_peak_to_peak_v = Some(2.0 * peak);
                SwingStatus::Bounded
            } else {
                SwingStatus::Unbounded
            };
            sample
        })
        .collect()
}

pub(super) struct ExactDrive {
    branch: usize,
    flow: DriveFlow,
    bias: Vec<f64>,
    response: Vec<f64>,
    guard: Option<DriveGuard>,
}

struct DriveGuard {
    current: [f64; 2],
    rails: [[f64; 2]; 2],
}

impl DriveGuard {
    fn allows(&self, model: &OpAmpSettings, drive: f64) -> bool {
        let evaluate = |[bias, response]: [f64; 2]| response.mul_add(drive, bias);
        model.can_track_drive(drive, -evaluate(self.current), self.rails.map(evaluate))
    }
}

impl ExactDrive {
    pub(super) fn new(base: &Matrix, branches: &[Option<Branch>]) -> Option<Self> {
        let branch = branches.iter().position(|branch| {
            branch
                .as_ref()
                .is_some_and(|branch| branch.op_amp_drive.is_some())
        })?;
        let amplifier = branches[branch].as_ref()?;
        let model = amplifier.op_amp.as_ref()?;
        if !branches.iter().enumerate().all(|(index, entry)| {
            let Some(entry) = entry else { return true };
            index == branch || super::exact::linear_algebraic(entry)
        }) {
            return None;
        }
        let drive = amplifier.op_amp_drive?;
        let mut clamped = base.clone();
        clamped.add(Some(drive), Some(drive), 1.0);
        if model.has_limits() {
            amplifier.stamp_op_amp(&mut clamped, Constraint::TrackDrive);
        }
        let mut factor = clamped.factor_cached()?;
        let mut rhs = vec![0.0; base.size()];
        let mut bias = vec![0.0; base.size()];
        let mut response = vec![0.0; base.size()];
        let mut correction = vec![0.0; base.size()];
        for branch in branches.iter().flatten() {
            if let Some(source) = branch.source {
                rhs[source] = branch.source_voltage(0.0);
            }
            if matches!(branch.kind, Part::Current | Part::Ohmmeter) {
                stamp_current(&mut rhs, branch.terminals, branch.history(false));
            }
        }
        if !factor.solve_checked(&clamped, &rhs, &mut bias, &mut correction) {
            return None;
        }
        rhs.fill(0.0);
        rhs[drive] = 1.0;
        if !factor.solve_checked(&clamped, &rhs, &mut response, &mut correction) {
            return None;
        }
        let flow = model.exact_coefficients(
            difference(amplifier.controls, &bias),
            difference(amplifier.controls, &response),
        )?;
        let guard = model.has_limits().then(|| {
            let projection = |pin: Option<usize>| pin.map_or([0.0; 2], |i| [bias[i], response[i]]);
            DriveGuard {
                current: projection(amplifier.source),
                rails: amplifier.op_amp_rails.map(projection),
            }
        });
        Some(Self {
            branch,
            flow,
            bias,
            response,
            guard,
        })
    }

    pub(super) fn advance(
        &self,
        branches: &[Option<Branch>],
        candidate: &mut [f64],
        dt: f64,
    ) -> bool {
        let amplifier = branches[self.branch].as_ref().unwrap();
        let previous = amplifier.state[0];
        let Some(drive) = self.flow.advance(previous, dt) else {
            return false;
        };
        if let Some(guard) = &self.guard {
            let model = amplifier.op_amp.as_ref().unwrap();
            // The single-state trajectory is monotone and the bounds and
            // terminal quantities are affine in drive, so both endpoints
            // certify the whole interval.
            if !guard.allows(model, previous) || !guard.allows(model, drive) {
                return false;
            }
        }
        candidate
            .iter_mut()
            .zip(&self.bias)
            .zip(&self.response)
            .all(|((output, bias), response)| {
                *output = response.mul_add(drive, *bias);
                output.is_finite()
            })
    }
}
