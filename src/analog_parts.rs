use crate::circuit::{GRID, Point};

macro_rules! catalog {
    ($( $part:ident => ($name:literal, $symbol:literal) ),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum Part { $($part),+ }

        impl Part {
            pub const ALL: &[Self] = &[$(Self::$part),+];
            pub fn name(self) -> &'static str { match self { $(Self::$part => $name),+ } }
            pub fn id(self) -> &'static str { match self { $(Self::$part => concat!("Analog", stringify!($part))),+ } }
            pub fn symbol(self) -> &'static str { match self { $(Self::$part => $symbol),+ } }
        }
    };
}

catalog! {
    Resistor => ("Resistor", "R"),
    Capacitor => ("Capacitor", "C"),
    Inductor => ("Inductor", "L"),
    DcVoltage => ("DC voltage source", "DC"),
    AcVoltage => ("AC voltage source", "SIN"),
    Current => ("Current source", "I"),
    Diode => ("Diode", "D"),
    Switch => ("Switch", "SW"),
    Ground => ("Ground", "GND"),
    Probe => ("Voltage probe", "V"),
    DcRail => ("DC rail", "DC"),
    AcRail => ("AC rail", "SIN"),
    SquareVoltage => ("Square-wave source", "SQ"),
    SquareRail => ("Square-wave rail", "SQ"),
    TriangleVoltage => ("Triangle-wave source", "TRI"),
    SawVoltage => ("Sawtooth source", "SAW"),
    PulseVoltage => ("Pulse source", "PULSE"),
    VariableRail => ("Adjustable DC rail", "VAR"),
    Sweep => ("Frequency sweep", "SWEEP"),
    Potentiometer => ("Potentiometer", "POT"),
    Spdt => ("SPDT switch", "SPDT"),
    PushSwitch => ("Momentary switch", "PUSH"),
    Photoresistor => ("Photoresistor", "LDR"),
    Thermistor => ("NTC thermistor", "NTC"),
    Led => ("LED", "LED"),
    Zener => ("Zener diode", "ZD"),
    Ammeter => ("Ammeter", "A"),
    DifferentialProbe => ("Differential voltmeter", "ΔV"),
    Vcvs => ("Voltage-controlled voltage source", "VCVS"),
    Vccs => ("Voltage-controlled current source", "VCCS"),
    OpAmp => ("Operational amplifier", "OP"),
    Npn => ("NPN transistor", "NPN"),
    Pnp => ("PNP transistor", "PNP"),
    Nmos => ("N-channel MOSFET", "NMOS"),
    Pmos => ("P-channel MOSFET", "PMOS"),
    AnalogSwitch => ("Voltage-controlled switch", "ASW"),
}

#[derive(Clone, Copy)]
pub struct Field {
    pub label: &'static str,
    pub default: f64,
    pub min: f64,
    pub max: f64,
}

const fn field(label: &'static str, default: f64, min: f64, max: f64) -> Field {
    Field {
        label,
        default,
        min,
        max,
    }
}

const BIAS: Field = field("DC offset (V)", 0.0, -1e4, 1e4);
const PHASE: Field = field("Phase (°)", 0.0, -360.0, 360.0);
const DUTY: Field = field("Duty (%)", 50.0, 0.0, 100.0);
const EDGE: Field = field("Rise/fall time (µs)", 0.0, 0.0, 1e7);
const DIODE_LEAKAGE: Field = field(
    "Saturation current (A)",
    1.7143528192808883e-7,
    1e-24,
    0.001,
);
const DIODE_IDEALITY: Field = field("Ideality factor", 2.0, 0.5, 12.0);

pub const PORTS: usize = 4;
pub const EXTRA_FIELDS: usize = 5;

impl Part {
    pub const GROUPS: &[(&str, &[Self])] = &[
        (
            "PASSIVES & SENSORS",
            &[
                Self::Resistor,
                Self::Capacitor,
                Self::Inductor,
                Self::Potentiometer,
                Self::Photoresistor,
                Self::Thermistor,
            ],
        ),
        (
            "SOURCES",
            &[
                Self::DcVoltage,
                Self::AcVoltage,
                Self::DcRail,
                Self::AcRail,
                Self::SquareVoltage,
                Self::SquareRail,
                Self::TriangleVoltage,
                Self::SawVoltage,
                Self::PulseVoltage,
                Self::VariableRail,
                Self::Sweep,
                Self::Current,
                Self::Ground,
            ],
        ),
        (
            "SEMICONDUCTORS & SWITCHES",
            &[
                Self::Diode,
                Self::Led,
                Self::Zener,
                Self::Switch,
                Self::Spdt,
                Self::PushSwitch,
                Self::AnalogSwitch,
            ],
        ),
        (
            "AMPLIFIERS & CONTROLLED SOURCES",
            &[Self::OpAmp, Self::Vcvs, Self::Vccs],
        ),
        (
            "TRANSISTORS",
            &[Self::Npn, Self::Pnp, Self::Nmos, Self::Pmos],
        ),
        (
            "MEASUREMENT",
            &[Self::Probe, Self::DifferentialProbe, Self::Ammeter],
        ),
    ];

    pub fn pins(self) -> &'static [(Point, &'static str)] {
        const END: Point = Point(4 * GRID, 0);
        const START: Point = Point(0, 0);
        match self {
            Self::Ground | Self::Probe => &[(START, "A")],
            Self::DcRail | Self::AcRail | Self::SquareRail | Self::VariableRail | Self::Sweep => {
                &[(START, "Out")]
            }
            Self::Npn | Self::Pnp => &[
                (START, "B"),
                (Point(3 * GRID, -GRID), "C"),
                (Point(3 * GRID, GRID), "E"),
            ],
            Self::Nmos | Self::Pmos => &[
                (START, "G"),
                (Point(3 * GRID, -GRID), "D"),
                (Point(3 * GRID, GRID), "S"),
            ],
            Self::OpAmp => &[(Point(0, -GRID), "−"), (Point(0, GRID), "+"), (END, "Out")],
            Self::Potentiometer => &[
                (START, "A"),
                (END, "B"),
                (Point(2 * GRID, 2 * GRID), "Wiper"),
            ],
            Self::Spdt => &[
                (START, "Common"),
                (Point(4 * GRID, -GRID), "1"),
                (Point(4 * GRID, GRID), "2"),
            ],
            Self::AnalogSwitch => &[
                (START, "A"),
                (END, "B"),
                (Point(2 * GRID, 2 * GRID), "Control"),
            ],
            Self::Vcvs | Self::Vccs => &[
                (Point(0, -GRID), "Control +"),
                (Point(0, GRID), "Control −"),
                (Point(4 * GRID, -GRID), "Out +"),
                (Point(4 * GRID, GRID), "Out −"),
            ],
            _ if self.is_standalone_source() && self != Self::Current => {
                &[(START, "+"), (END, "−")]
            }
            _ => &[(START, "A"), (END, "B")],
        }
    }

    pub fn terminals(self) -> usize {
        self.pins().len()
    }

    pub fn parameter(self) -> Option<(&'static str, f64, std::ops::RangeInclusive<f64>)> {
        Some(match self {
            Self::Resistor | Self::Potentiometer => ("Resistance (Ω)", 1e3, 1e-6..=1e12),
            Self::Capacitor => ("Capacitance (µF)", 10.0, 1e-6..=1e9),
            Self::Inductor => ("Inductance (H)", 1.0, 1e-9..=1e6),
            Self::DcVoltage | Self::DcRail | Self::VariableRail => ("Voltage (V)", 5.0, -1e4..=1e4),
            Self::AcVoltage
            | Self::AcRail
            | Self::SquareVoltage
            | Self::SquareRail
            | Self::TriangleVoltage
            | Self::SawVoltage
            | Self::PulseVoltage
            | Self::Sweep => ("Amplitude (V)", 5.0, 0.0..=1e4),
            Self::Current => ("Current (mA)", 10.0, -1e6..=1e6),
            Self::Photoresistor => ("Illuminance (lux)", 3400.1, 0.1..=10000.1),
            Self::Thermistor => ("Temperature (°C)", 25.0, -40.0..=150.0),
            Self::Zener => ("Breakdown voltage (V)", 5.6, 0.1..=200.0),
            Self::Vcvs => ("Voltage gain", 1.0, -1e6..=1e6),
            Self::Vccs => ("Transconductance (A/V)", 0.02, -1e6..=1e6),
            Self::Npn | Self::Pnp => ("Forward current gain (β)", 100.0, 1.0..=10000.0),
            Self::Nmos | Self::Pmos => ("Channel coefficient (A/V²)", 0.02, 1e-9..=100.0),
            Self::OpAmp => ("Open-loop gain", 100000.0, 10.0..=1e8),
            Self::DifferentialProbe => ("Input resistance (Ω, 0 for ideal)", 0.0, 0.0..=1e12),
            Self::Switch | Self::Spdt | Self::PushSwitch => ("On resistance (Ω)", 0.0, 0.0..=1e9),
            Self::AnalogSwitch => ("On resistance (Ω)", 20.0, 1e-6..=1e9),
            _ => return None,
        })
    }

    pub fn extras(self) -> &'static [Field] {
        match self {
            Self::AcVoltage | Self::AcRail | Self::TriangleVoltage | Self::SawVoltage => {
                &[BIAS, PHASE]
            }
            Self::SquareVoltage | Self::SquareRail => const { &[BIAS, PHASE, DUTY, EDGE] },
            Self::PulseVoltage => {
                const {
                    &[
                        BIAS,
                        PHASE,
                        field("Duty (%)", 100.0 / std::f64::consts::TAU, 0.0, 100.0),
                        EDGE,
                    ]
                }
            }
            Self::Sweep => {
                const {
                    &[
                        field("Start frequency (Hz)", 20.0, 0.01, 1e6),
                        field("End frequency (Hz)", 4000.0, 0.01, 1e6),
                        field("Sweep duration (s)", 0.1, 1e-5, 1000.0),
                        field("Logarithmic", 0.0, 0.0, 1.0),
                        field("Bidirectional", 1.0, 0.0, 1.0),
                    ]
                }
            }
            Self::Potentiometer => const { &[field("Wiper position (%)", 50.0, 0.001, 99.999)] },
            Self::Thermistor => {
                const {
                    &[
                        field("Resistance at 25 °C (Ω)", 10000.0, 1.0, 1e8),
                        field("Resistance at 50 °C (Ω)", 3605.0, 1.0, 1e8),
                    ]
                }
            }
            Self::Diode | Self::Zener => const { &[DIODE_LEAKAGE, DIODE_IDEALITY] },
            Self::Led => {
                const {
                    &[
                        field("Saturation current (A)", 93.2e-12, 1e-24, 0.001),
                        field("Ideality factor", 3.73, 0.5, 12.0),
                    ]
                }
            }
            Self::Npn | Self::Pnp => {
                const {
                    &[
                        field("Saturation current (A)", 1e-13, 1e-24, 1e-4),
                        field("Reverse current gain", 1.0, 0.1, 10000.0),
                    ]
                }
            }
            Self::Nmos | Self::Pmos => {
                const {
                    &[
                        field("Threshold magnitude (V)", 1.5, 0.05, 100.0),
                        field("Channel-length modulation (1/V)", 0.0, 0.0, 10.0),
                        field("Intrinsic body diode", 1.0, 0.0, 1.0),
                    ]
                }
            }
            Self::OpAmp => {
                const {
                    &[
                        field("Upper output limit (V)", 15.0, -1e4, 1e4),
                        field("Lower output limit (V)", -15.0, -1e4, 1e4),
                    ]
                }
            }
            Self::AnalogSwitch => {
                const {
                    &[
                        field("Off resistance (Ω)", 1e10, 1e-6, 1e12),
                        field("Threshold (V)", 2.5, -1e4, 1e4),
                        field("Normally closed", 0.0, 0.0, 1.0),
                        field("Pull outputs down when open", 1.0, 0.0, 1.0),
                    ]
                }
            }
            Self::Capacitor => const { &[field("Initial voltage (V)", 0.0, -1e4, 1e4)] },
            Self::Inductor => const { &[field("Initial current (A)", 0.0, -1e4, 1e4)] },
            _ => const { &[] },
        }
    }

    pub fn periodic(self) -> bool {
        matches!(
            self,
            Self::AcVoltage
                | Self::AcRail
                | Self::SquareVoltage
                | Self::SquareRail
                | Self::TriangleVoltage
                | Self::SawVoltage
                | Self::PulseVoltage
        )
    }

    pub fn is_standalone_source(self) -> bool {
        self.periodic()
            || matches!(
                self,
                Self::DcVoltage | Self::DcRail | Self::VariableRail | Self::Current | Self::Sweep
            )
    }

    pub fn is_voltage_source(self) -> bool {
        self.is_standalone_source() && self != Self::Current
    }

    pub fn mechanical(self) -> bool {
        matches!(self, Self::Switch | Self::Spdt | Self::PushSwitch)
    }
    pub fn junction(self) -> bool {
        matches!(self, Self::Diode | Self::Led | Self::Zener)
    }

    pub fn bipolar(self) -> bool {
        matches!(self, Self::Npn | Self::Pnp)
    }

    pub fn transistor(self) -> bool {
        self.bipolar() || matches!(self, Self::Nmos | Self::Pmos)
    }

    pub fn current_direction(self) -> Option<&'static str> {
        match self {
            Self::Ground | Self::Probe => None,
            Self::OpAmp => Some("Out to ground"),
            Self::Npn | Self::Pnp => Some("into collector"),
            Self::Nmos | Self::Pmos => Some("into drain"),
            Self::Vcvs | Self::Vccs => Some("Out + to Out −"),
            Self::Potentiometer => Some("A to wiper"),
            Self::Spdt => Some("Common to selected throw"),
            _ if self.is_voltage_source() => Some(if self.terminals() == 1 {
                "Out to ground"
            } else {
                "+ to −"
            }),
            _ => Some("A to B"),
        }
    }
}

impl Field {
    pub fn is_boolean(self) -> bool {
        matches!(
            self.label,
            "Logarithmic"
                | "Bidirectional"
                | "Normally closed"
                | "Pull outputs down when open"
                | "Intrinsic body diode"
        )
    }
}
