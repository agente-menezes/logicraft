use crate::circuit::{GRID, Point};

/// Connectivity to use when a nonlinear device has no base-matrix stamp.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum JunctionLayout {
    TwoTerminal,
    ControlToFirst,
    ControlToSecond,
    IsolatedControl,
}

impl JunctionLayout {
    fn has_control(self) -> bool {
        self != Self::TwoTerminal
    }

    /// Index into the branch terminals, which exclude the separate control pin.
    pub fn control_connection(self) -> Option<usize> {
        match self {
            Self::ControlToFirst => Some(0),
            Self::ControlToSecond => Some(1),
            Self::TwoTerminal | Self::IsolatedControl => None,
        }
    }
}

macro_rules! catalog {
    ($( $part:ident => ($id:literal, $name:literal, $symbol:literal) ),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
        pub enum Part { $($part),+ }

        impl Part {
            pub const ALL: &[Self] = &[$(Self::$part),+];
            pub fn name(self) -> &'static str { match self { $(Self::$part => $name),+ } }
            pub fn id(self) -> &'static str { match self { $(Self::$part => concat!("Analog", stringify!($part))),+ } }
            pub fn native_id(self) -> &'static str { match self { $(Self::$part => concat!("analog.", $id)),+ } }
            pub fn symbol(self) -> &'static str { match self { $(Self::$part => $symbol),+ } }
        }
    };
}

catalog! {
    Resistor => ("resistor", "Resistor", "R"),
    Capacitor => ("capacitor", "Capacitor", "C"),
    Inductor => ("inductor", "Inductor", "L"),
    DcVoltage => ("dcVoltage", "DC voltage source", "DC"),
    AcVoltage => ("acVoltage", "AC voltage source", "SIN"),
    Current => ("current", "DC current source", "I"),
    Diode => ("diode", "Diode", "D"),
    ConfigurableDiode => ("configurableDiode", "Configurable diode", "D"),
    Switch => ("switch", "Switch", "SW"),
    Ground => ("ground", "Ground", "GND"),
    Probe => ("probe", "Voltage probe", "V"),
    DcRail => ("dcRail", "DC rail", "DC"),
    AcRail => ("acRail", "AC rail", "SIN"),
    SquareVoltage => ("squareVoltage", "Square-wave source", "SQ"),
    SquareRail => ("squareRail", "Square-wave rail", "SQ"),
    TriangleVoltage => ("triangleVoltage", "Triangle-wave source", "TRI"),
    SawVoltage => ("sawVoltage", "Sawtooth source", "SAW"),
    PulseVoltage => ("pulseVoltage", "Pulse source", "PULSE"),
    VariableRail => ("variableRail", "Adjustable DC rail", "VAR"),
    Sweep => ("sweep", "Frequency sweep", "SWEEP"),
    Potentiometer => ("potentiometer", "Potentiometer", "POT"),
    Spdt => ("spdt", "Multi-throw switch", "SPDT"),
    PushSwitch => ("pushSwitch", "Momentary switch", "PUSH"),
    Photoresistor => ("photoresistor", "Photoresistor", "LDR"),
    Thermistor => ("thermistor", "NTC thermistor", "NTC"),
    Led => ("led", "LED", "LED"),
    Zener => ("zener", "Zener diode", "ZD"),
    Ammeter => ("ammeter", "Ammeter", "A"),
    DifferentialProbe => ("differentialProbe", "Differential voltmeter", "ΔV"),
    Vcvs => ("vcvs", "Voltage-controlled voltage source", "VCVS"),
    Vccs => ("vccs", "Voltage-controlled current source", "VCCS"),
    OpAmp => ("opAmp", "Operational amplifier", "OP"),
    ConfigurableOpAmp => ("configurableOpAmp", "Configurable op-amp", "OP"),
    Npn => ("npn", "NPN transistor", "NPN"),
    Pnp => ("pnp", "PNP transistor", "PNP"),
    ConfigurableBjt => ("configurableBjt", "Configurable BJT", "BJT"),
    Nmos => ("nmos", "N-channel MOSFET", "NMOS"),
    Pmos => ("pmos", "P-channel MOSFET", "PMOS"),
    ConfigurableMosfet => ("configurableMosfet", "Configurable MOSFET", "MOS"),
    AnalogSwitch => ("analogSwitch", "Voltage-controlled switch", "ASW"),
    PolarCapacitor => ("polarCapacitor", "Polarized capacitor", "C+"),
    Lamp => ("lamp", "Incandescent lamp", "LAMP"),
    Fuse => ("fuse", "Fuse", "FUSE"),
    Memristor => ("memristor", "Memristor", "MEM"),
    SparkGap => ("sparkGap", "Spark gap", "GAP"),
    TunnelDiode => ("tunnelDiode", "Tunnel diode", "TD"),
    Varactor => ("varactor", "Varactor", "VAR D"),
    Transformer => ("transformer", "Transformer", "XFMR"),
    Gyrator => ("gyrator", "Gyrator", "GYR"),
    Clock => ("clock", "Analog clock", "CLK"),
    Am => ("am", "AM source", "AM"),
    Fm => ("fm", "FM source", "FM"),
    Noise => ("noise", "Noise generator", "NOISE"),
    Antenna => ("antenna", "Simulated antenna", "ANT"),
    Battery => ("battery", "Battery", "BAT"),
    Njfet => ("njfet", "N-channel JFET", "NJFET"),
    Pjfet => ("pjfet", "P-channel JFET", "PJFET"),
    Ccvs => ("ccvs", "Current-controlled voltage source", "CCVS"),
    Cccs => ("cccs", "Current-controlled current source", "CCCS"),
    CciiPlus => ("cciiPlus", "Positive current conveyor", "CCII+"),
    CciiMinus => ("cciiMinus", "Negative current conveyor", "CCII−"),
    AnalogSwitchSpdt => ("analogSwitchSpdt", "Voltage-controlled SPDT switch", "SPDT"),
    Schmitt => ("schmitt", "Schmitt trigger", "SCH"),
    InvertingSchmitt => ("invertingSchmitt", "Inverting Schmitt trigger", "SCH−"),
    Comparator => ("comparator", "Open-collector comparator", "CMP"),
    Ohmmeter => ("ohmmeter", "Ohmmeter", "Ω"),
    AnalogOutput => ("analogOutput", "Analog output", "OUT"),
    Crystal => ("crystal", "Quartz crystal", "XTAL"),
    Triode => ("triode", "Vacuum triode", "TRIODE"),
    Ndarlington => ("ndarlington", "NPN Darlington pair", "N-DARL"),
    Pdarlington => ("pdarlington", "PNP Darlington pair", "P-DARL"),
    Optocoupler => ("optocoupler", "Optocoupler", "OPTO"),
    Ota => ("ota", "Operational transconductance amplifier", "OTA"),
    Norton => ("norton", "Norton amplifier", "NORTON"),
    OpAmp741 => ("opAmp741", "741 transistor-level op-amp", "741"),
    Dpdt => ("dpdt", "Double-pole double-throw switch", "DPDT"),
    CrossSwitch => ("crossSwitch", "Crossover switch", "CROSS"),
    MakeBeforeBreak => ("makeBeforeBreak", "Make-before-break switch", "MBB"),
    TransmissionLine => ("transmissionLine", "Transmission line", "LINE"),
    PhysicalWire => ("physicalWire", "Physical wire", "WIRE"),
    Cable => ("cable", "Lumped cable", "CABLE"),
    DistributedCable => ("distributedCable", "Distributed cable", "LINE"),
    TappedTransformer => ("tappedTransformer", "Center-tapped transformer", "TAP XFMR"),
    Relay => ("relay", "SPDT relay", "RELAY"),
    DelayBuffer => ("delayBuffer", "Analog delay buffer", "DELAY"),
    TriStateBuffer => ("triStateBuffer", "Analog tri-state buffer", "3-STATE"),
    LogicInput => ("logicInput", "Logic input", "IN"),
    NotGate => ("notGate", "Inverter", "NOT"),
    AndGate => ("andGate", "AND gate", "AND"),
    NandGate => ("nandGate", "NAND gate", "NAND"),
    OrGate => ("orGate", "OR gate", "OR"),
    NorGate => ("norGate", "NOR gate", "NOR"),
    XorGate => ("xorGate", "XOR gate", "XOR"),
    DFlipFlop => ("dFlipFlop", "D flip-flop", "D FF"),
    JkFlipFlop => ("jkFlipFlop", "JK flip-flop", "JK FF"),
    Timer555 => ("timer555", "555 timer", "555"),
    Speaker => ("speaker", "Speaker", "SPK"),
    CrtDisplay => ("crtDisplay", "CRT display", "CRT"),
    Counter => ("counter", "Counter", "CTR"),
    Adc => ("adc", "Analog-to-digital converter", "ADC"),
    Dac => ("dac", "Digital-to-analog converter", "DAC"),
    Scr => ("scr", "Thyristor", "SCR"),
    Multiplexer => ("multiplexer", "Multiplexer", "MUX"),
    Register => ("register", "Register", "REG"),
    Ujt => ("ujt", "Unijunction transistor", "UJT"),
    Vco => ("vco", "Voltage-controlled oscillator", "VCO"),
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

pub const MAX_SWITCH_THROWS: u8 = 10;
/// The most pins of any part: an eight-bit register with reset and set.
pub const PORTS: usize = 19;
pub const SPDT_PINS: [(Point, &str); MAX_SWITCH_THROWS as usize + 1] = [
    (Point(0, 0), "Common"),
    (Point(4 * GRID, -GRID), "1"),
    (Point(4 * GRID, GRID), "2"),
    (Point(4 * GRID, 2 * GRID), "3"),
    (Point(4 * GRID, 3 * GRID), "4"),
    (Point(4 * GRID, 4 * GRID), "5"),
    (Point(4 * GRID, 5 * GRID), "6"),
    (Point(4 * GRID, 6 * GRID), "7"),
    (Point(4 * GRID, 7 * GRID), "8"),
    (Point(4 * GRID, 8 * GRID), "9"),
    (Point(4 * GRID, 9 * GRID), "10"),
];
pub const EXTRA_FIELDS: usize = 5;

pub const MAX_GATE_INPUTS: u8 = 8;

/// Input rows straddle the output. An even count leaves the centre row free.
const fn gate_pin_table<const N: usize>() -> [(Point, &'static str); N] {
    const NAMES: [&str; MAX_GATE_INPUTS as usize] = ["A", "B", "C", "D", "E", "F", "G", "H"];
    let inputs = N - 1;
    let mut pins = [(Point(4 * GRID, 0), "Out"); N];
    let mut index = 0;
    while index < inputs {
        let mut row = index as i32 - (inputs / 2) as i32;
        if inputs.is_multiple_of(2) && row >= 0 {
            row += 1;
        }
        pins[index] = (Point(0, row * GRID), NAMES[index]);
        index += 1;
    }
    pins
}

static GATE_PINS_2: [(Point, &str); 3] = gate_pin_table();
static GATE_PINS_3: [(Point, &str); 4] = gate_pin_table();
static GATE_PINS_4: [(Point, &str); 5] = gate_pin_table();
static GATE_PINS_5: [(Point, &str); 6] = gate_pin_table();
static GATE_PINS_6: [(Point, &str); 7] = gate_pin_table();
static GATE_PINS_7: [(Point, &str); 8] = gate_pin_table();
static GATE_PINS_8: [(Point, &str); 9] = gate_pin_table();

/// Flip-flop and timer pins follow the CircuitJS1 chip layout at one grid
/// interval per row. Optional control pins come last.
pub static D_FLIP_FLOP_PINS: [(Point, &str); 6] = [
    (Point(0, 0), "D"),
    (Point(3 * GRID, 0), "Q"),
    (Point(3 * GRID, 2 * GRID), "Not Q"),
    (Point(0, GRID), "Clock"),
    (Point(0, 2 * GRID), "Reset"),
    (Point(GRID, -GRID), "Set"),
];
pub static JK_FLIP_FLOP_PINS: [(Point, &str); 6] = [
    (Point(0, 0), "J"),
    (Point(0, GRID), "Clock"),
    (Point(0, 2 * GRID), "K"),
    (Point(3 * GRID, 0), "Q"),
    (Point(3 * GRID, 2 * GRID), "Not Q"),
    (Point(3 * GRID, GRID), "Reset"),
];
static TIMER_PINS: [(Point, &str); 8] = [
    (Point(0, GRID), "Discharge"),
    (Point(0, 3 * GRID), "Trigger"),
    (Point(0, 4 * GRID), "Threshold"),
    (Point(2 * GRID, -GRID), "Vcc"),
    (Point(2 * GRID, 5 * GRID), "Control"),
    (Point(4 * GRID, 2 * GRID), "Out"),
    (Point(4 * GRID, GRID), "Reset"),
    (Point(3 * GRID, 5 * GRID), "Ground"),
];

pub const MAX_COUNTER_BITS: u8 = 10;

type PinTable = &'static [(Point, &'static str)];

/// Builds the pin table of one part configuration once and keeps it for the
/// life of the program.
fn pin_table(
    part: Part,
    variant: u8,
    build: impl FnOnce() -> Vec<(Point, &'static str)>,
) -> PinTable {
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex};
    static TABLES: LazyLock<Mutex<HashMap<(Part, u8), PinTable>>> = LazyLock::new(Mutex::default);
    let mut tables = TABLES.lock().unwrap();
    tables
        .entry((part, variant))
        .or_insert_with(|| build().leak())
}

pub const MAX_RELAY_POLES: u8 = 4;
pub const RELAY_MODES: &[&str] = &["Standard", "On-delay", "Off-delay", "Latching"];

/// The coil, then a common, a normally closed and a normally open contact
/// for each pole.
pub fn relay_pins(poles: u8) -> PinTable {
    const NAMES: [[&str; 3]; MAX_RELAY_POLES as usize] = [
        ["Common", "NC", "NO"],
        ["Common 2", "NC 2", "NO 2"],
        ["Common 3", "NC 3", "NO 3"],
        ["Common 4", "NC 4", "NO 4"],
    ];
    let poles = poles.clamp(1, MAX_RELAY_POLES);
    pin_table(Part::Relay, poles, || {
        let mut pins = vec![(Point(0, -GRID), "Coil +"), (Point(0, GRID), "Coil −")];
        for (pole, names) in NAMES.iter().enumerate().take(usize::from(poles)) {
            let down = 3 * GRID * pole as i32;
            pins.extend([
                (Point(2 * GRID, 2 * GRID + down), names[0]),
                (Point(4 * GRID, -GRID + down), names[1]),
                (Point(4 * GRID, GRID + down), names[2]),
            ]);
        }
        pins
    })
}

const OUTPUT_NAMES: [&str; 10] = ["Q0", "Q1", "Q2", "Q3", "Q4", "Q5", "Q6", "Q7", "Q8", "Q9"];

/// Clock, reset, the outputs from the highest down, then the optional
/// direction and inhibit pins.
pub fn counter_pins(bits: u8, direction: bool, inhibit: bool) -> PinTable {
    let bits = bits.clamp(2, MAX_COUNTER_BITS);
    let variant = bits | u8::from(direction) << 4 | u8::from(inhibit) << 5;
    pin_table(Part::Counter, variant, || {
        let rows = i32::from(bits);
        let mut pins = vec![
            (Point(0, 0), "Clock"),
            (Point(0, (rows - 1) * GRID), "Reset"),
        ];
        pins.extend((0..rows).map(|row| {
            (
                Point(3 * GRID, row * GRID),
                OUTPUT_NAMES[(rows - 1 - row) as usize],
            )
        }));
        if direction {
            pins.push((Point(GRID, -GRID), "Up/down"));
        }
        if inhibit {
            pins.push((Point(2 * GRID, -GRID), "Inhibit"));
        }
        pins
    })
}

const INPUT_NAMES: [&str; 8] = ["I0", "I1", "I2", "I3", "I4", "I5", "I6", "I7"];
const SELECT_NAMES: [&str; 3] = ["S0", "S1", "S2"];
const DATA_NAMES: [&str; 8] = ["D0", "D1", "D2", "D3", "D4", "D5", "D6", "D7"];

/// Pins of a part with structural options, for the given option values.
/// Rows and columns are one grid interval apart and start at the first west
/// pin, as in the CircuitJS1 chip layouts.
fn structured_pins(part: Part, values: &[u8]) -> PinTable {
    let variant = part
        .structure()
        .iter()
        .zip(values)
        .fold(0, |packed, (field, value)| packed | value << field.shift);
    let at = |column: usize, row: usize| Point(column as i32 * GRID, row as i32 * GRID);
    let size = usize::from(values.first().copied().unwrap_or(0));
    let flag = |index: usize| values.get(index).is_some_and(|value| *value != 0);
    match part {
        Part::Relay => relay_pins(values[0]),
        Part::Counter => counter_pins(values[0], flag(1), flag(2)),
        _ => pin_table(part, variant, || match part {
            Part::Multiplexer if !flag(1) => {
                // Inputs, select lines, then the output.
                let inputs = 1 << size;
                let mut pins: Vec<_> = (0..inputs)
                    .map(|row| (at(0, row), INPUT_NAMES[row]))
                    .collect();
                pins.extend((0..size).map(|bit| (at(bit + 2, inputs + 1), SELECT_NAMES[bit])));
                pins.push((at(size + 2, 0), "Out"));
                pins
            }
            Part::Multiplexer => {
                // Outputs, select lines, then the input.
                let outputs = 1 << size;
                let mut pins: Vec<_> = (0..outputs)
                    .map(|row| (at(size + 2, row), OUTPUT_NAMES[row]))
                    .collect();
                pins.extend((0..size).map(|bit| (at(bit + 1, outputs + 1), SELECT_NAMES[bit])));
                pins.push((at(0, 0), "In"));
                pins
            }
            Part::Register => {
                // Inputs, outputs, the clock, then the optional reset and set.
                let mut pins: Vec<_> = (0..size)
                    .map(|bit| (at(0, size - 1 - bit), DATA_NAMES[bit]))
                    .collect();
                pins.extend((0..size).map(|bit| (at(3, size - 1 - bit), OUTPUT_NAMES[bit])));
                pins.push((at(0, size), "Clock"));
                let optional = [(1, "Reset"), (2, "Set")];
                pins.extend(
                    optional
                        .into_iter()
                        .filter(|(index, _)| flag(*index))
                        .enumerate()
                        .map(|(row, (_, name))| (at(0, size + 1 + row), name)),
                );
                pins
            }
            Part::Adc | Part::Dac => {
                // The data bits, the analog pin, then the reference.
                let (data, analog) = if part == Part::Adc { (3, 0) } else { (0, 3) };
                let mut pins: Vec<_> = (0..size)
                    .map(|bit| (at(data, size - 1 - bit), DATA_NAMES[bit]))
                    .collect();
                pins.push((at(analog, 0), if part == Part::Adc { "In" } else { "Out" }));
                pins.push((at(analog, size.max(2) - 1), "Reference"));
                pins
            }
            // A triac's anode and cathode are its MT2 and MT1 terminals.
            Part::Scr => vec![
                (Point(0, 0), "Anode"),
                (Point(4 * GRID, 0), "Cathode"),
                (Point(2 * GRID, 2 * GRID), "Gate"),
            ],
            Part::Nmos | Part::Pmos => {
                let mut pins = vec![
                    (Point(0, 0), "G"),
                    (Point(3 * GRID, -GRID), "D"),
                    (Point(3 * GRID, GRID), "S"),
                ];
                if flag(0) {
                    pins.push((Point(3 * GRID, 0), "Body"));
                }
                pins
            }
            _ => unreachable!("{part:?} has no structural options"),
        }),
    }
}

/// How a structural option is edited and stored.
#[derive(Clone, Copy)]
pub enum Choice {
    Count {
        min: u8,
        max: u8,
        default: u8,
    },
    Flag,
    /// Display names and file keys of the alternatives.
    Named(&'static [&'static str], &'static [&'static str]),
}

/// An option that changes a part's pins or behaviour and is not a number.
/// Its value occupies `width` bits of the part's structure byte.
#[derive(Clone, Copy)]
pub struct Structure {
    pub label: &'static str,
    pub key: &'static str,
    pub shift: u8,
    pub width: u8,
    pub choice: Choice,
    /// Changing the option changes the pins.
    pub pins: bool,
}

const fn count(
    label: &'static str,
    key: &'static str,
    shift: u8,
    width: u8,
    range: (u8, u8, u8),
) -> Structure {
    Structure {
        label,
        key,
        shift,
        width,
        choice: Choice::Count {
            min: range.0,
            max: range.1,
            default: range.2,
        },
        pins: true,
    }
}

const fn flag(label: &'static str, key: &'static str, shift: u8) -> Structure {
    Structure {
        label,
        key,
        shift,
        width: 1,
        choice: Choice::Flag,
        pins: true,
    }
}

impl Structure {
    pub fn default(self) -> u8 {
        match self.choice {
            Choice::Count { default, .. } => default,
            Choice::Flag | Choice::Named(..) => 0,
        }
    }

    pub fn clamp(self, value: u8) -> u8 {
        match self.choice {
            Choice::Count { min, max, .. } => value.clamp(min, max),
            Choice::Flag => value.min(1),
            Choice::Named(names, _) => value.min(names.len() as u8 - 1),
        }
    }
}

/// Pins of a gate with the given number of inputs. The output comes last.
pub fn gate_pins(inputs: u8) -> &'static [(Point, &'static str)] {
    match inputs {
        3 => &GATE_PINS_3,
        4 => &GATE_PINS_4,
        5 => &GATE_PINS_5,
        6 => &GATE_PINS_6,
        7 => &GATE_PINS_7,
        8 => &GATE_PINS_8,
        _ => &GATE_PINS_2,
    }
}

impl Part {
    pub fn search_aliases(self) -> &'static str {
        match self {
            Self::Current => "constant current source dc current sources",
            Self::Spdt => {
                "spdt switch single pole double throw rotary switch multi throw switches multi-throw switches"
            }
            Self::Dpdt => "dpdt switch double pole double throw",
            Self::LogicInput => "digital input logic level high low toggle",
            part if part.is_gate() => "digital logic gate 74 hc hct ls ac act cmos ttl",
            Self::DFlipFlop | Self::JkFlipFlop => "digital logic latch register edge triggered 74",
            Self::Counter => "digital logic binary divider modulus up down ring decade 4017 74",
            Self::Adc | Self::Dac => "converter quantizer data",
            Self::Ujt => "2n2646 relaxation oscillator",
            Self::Vco => "oscillator 4046 pll frequency",
            Self::Multiplexer => "digital logic mux demux demultiplexer selector decoder 74",
            Self::Register => "digital logic latch transparent d flip-flop parallel 74",
            Self::SparkGap => "diac breakover",
            Self::Scr => "scr triac silicon controlled rectifier latch gate dimmer",
            Self::Timer555 => "ne555 lm555 astable monostable oscillator",
            Self::Speaker => "audio output sound loudspeaker",
            Self::CrtDisplay => "VGA RGB video monitor raster display CRT",
            _ => "",
        }
    }

    pub const GROUPS: &[(&str, &[Self])] = &[
        (
            "Passives",
            &[
                Self::Resistor,
                Self::Capacitor,
                Self::PolarCapacitor,
                Self::Inductor,
                Self::Potentiometer,
                Self::Memristor,
                Self::Crystal,
            ],
        ),
        (
            "Supplies & ground",
            &[
                Self::Ground,
                Self::DcVoltage,
                Self::DcRail,
                Self::VariableRail,
                Self::Battery,
                Self::Current,
            ],
        ),
        (
            "Waveforms & modulation",
            &[
                Self::AcVoltage,
                Self::AcRail,
                Self::SquareVoltage,
                Self::SquareRail,
                Self::Clock,
                Self::TriangleVoltage,
                Self::SawVoltage,
                Self::PulseVoltage,
                Self::Sweep,
                Self::Am,
                Self::Fm,
                Self::Noise,
                Self::Antenna,
            ],
        ),
        (
            "Sensors & protection",
            &[
                Self::Photoresistor,
                Self::Thermistor,
                Self::Fuse,
                Self::SparkGap,
            ],
        ),
        (
            "Transformers & lines",
            &[
                Self::Transformer,
                Self::TappedTransformer,
                Self::Gyrator,
                Self::TransmissionLine,
                Self::PhysicalWire,
                Self::Cable,
                Self::DistributedCable,
            ],
        ),
        (
            "Switches & relays",
            &[
                Self::Switch,
                Self::PushSwitch,
                Self::Spdt,
                Self::Dpdt,
                Self::MakeBeforeBreak,
                Self::CrossSwitch,
                Self::AnalogSwitch,
                Self::AnalogSwitchSpdt,
                Self::Relay,
            ],
        ),
        (
            "Diodes & light",
            &[
                Self::Diode,
                Self::ConfigurableDiode,
                Self::Zener,
                Self::TunnelDiode,
                Self::Varactor,
                Self::Scr,
                Self::Led,
                Self::Lamp,
                Self::Optocoupler,
            ],
        ),
        (
            "Transistors & tubes",
            &[
                Self::Npn,
                Self::Pnp,
                Self::ConfigurableBjt,
                Self::Nmos,
                Self::Pmos,
                Self::ConfigurableMosfet,
                Self::Njfet,
                Self::Pjfet,
                Self::Ndarlington,
                Self::Pdarlington,
                Self::Ujt,
                Self::Triode,
            ],
        ),
        (
            "Amplifiers & timing",
            &[
                Self::OpAmp,
                Self::ConfigurableOpAmp,
                Self::OpAmp741,
                Self::Norton,
                Self::Ota,
                Self::Comparator,
                Self::Schmitt,
                Self::InvertingSchmitt,
                Self::DelayBuffer,
                Self::TriStateBuffer,
                Self::Vco,
            ],
        ),
        (
            "Logic",
            &[
                Self::LogicInput,
                Self::NotGate,
                Self::AndGate,
                Self::NandGate,
                Self::OrGate,
                Self::NorGate,
                Self::XorGate,
                Self::DFlipFlop,
                Self::JkFlipFlop,
                Self::Counter,
                Self::Register,
                Self::Multiplexer,
                Self::Adc,
                Self::Dac,
                Self::Timer555,
            ],
        ),
        (
            "Controlled sources",
            &[
                Self::Vcvs,
                Self::Vccs,
                Self::Ccvs,
                Self::Cccs,
                Self::CciiPlus,
                Self::CciiMinus,
            ],
        ),
        (
            "Meters & probes",
            &[
                Self::Probe,
                Self::DifferentialProbe,
                Self::Ammeter,
                Self::Ohmmeter,
                Self::AnalogOutput,
                Self::Speaker,
                Self::CrtDisplay,
            ],
        ),
    ];

    pub fn pins(self) -> &'static [(Point, &'static str)] {
        const END: Point = Point(4 * GRID, 0);
        const START: Point = Point(0, 0);
        if !self.structure().is_empty() {
            let defaults: Vec<u8> = self
                .structure()
                .iter()
                .map(|field| field.default())
                .collect();
            return structured_pins(self, &defaults);
        }
        match self {
            Self::Ground | Self::Probe => &[(START, "A")],
            Self::AnalogOutput | Self::Speaker => &[(START, "In")],
            Self::CrtDisplay => &[
                (Point(0, 20), "Red"),
                (Point(0, 60), "Green"),
                (Point(0, 100), "Blue"),
                (Point(0, 140), "HSync"),
                (Point(0, 180), "VSync"),
                (Point(180, 240), "Return"),
            ],
            Self::DcRail
            | Self::AcRail
            | Self::SquareRail
            | Self::VariableRail
            | Self::Sweep
            | Self::Clock
            | Self::Am
            | Self::Fm
            | Self::Noise
            | Self::Antenna
            | Self::LogicInput => &[(START, "Out")],
            Self::Npn
            | Self::Pnp
            | Self::Ndarlington
            | Self::Pdarlington
            | Self::ConfigurableBjt => &[
                (START, "B"),
                (Point(3 * GRID, -GRID), "C"),
                (Point(3 * GRID, GRID), "E"),
            ],
            Self::Njfet | Self::Pjfet | Self::ConfigurableMosfet => &[
                (START, "G"),
                (Point(3 * GRID, -GRID), "D"),
                (Point(3 * GRID, GRID), "S"),
            ],
            Self::ConfigurableDiode => &[(START, "Anode"), (END, "Cathode")],
            Self::Ujt => &[
                (START, "Emitter"),
                (Point(3 * GRID, GRID), "Base 1"),
                (Point(3 * GRID, -GRID), "Base 2"),
            ],
            Self::Vco => &[
                (START, "In"),
                (Point(0, 3 * GRID), "Out"),
                (Point(3 * GRID, 0), "C1"),
                (Point(3 * GRID, GRID), "C2"),
                (Point(3 * GRID, 2 * GRID), "R1"),
                (Point(3 * GRID, 3 * GRID), "R2"),
            ],
            Self::Triode => &[
                (START, "Grid"),
                (Point(3 * GRID, -GRID), "Plate"),
                (Point(3 * GRID, GRID), "Cathode"),
            ],
            Self::Optocoupler => &[
                (Point(0, -GRID), "Anode"),
                (Point(0, GRID), "Cathode"),
                (Point(4 * GRID, -GRID), "Collector"),
                (Point(4 * GRID, GRID), "Emitter"),
            ],
            Self::Norton => &[(Point(0, -GRID), "+"), (Point(0, GRID), "−"), (END, "Out")],
            Self::Ota => &[
                (Point(0, -GRID), "−"),
                (Point(0, GRID), "+"),
                (START, "Bias ref."),
                (Point(3 * GRID, 2 * GRID), "Bias current"),
                (END, "Out"),
            ],
            Self::OpAmp741 | Self::ConfigurableOpAmp => &[
                (Point(0, -GRID), "−"),
                (Point(0, GRID), "+"),
                (END, "Out"),
                (Point(2 * GRID, -2 * GRID), "V+"),
                (Point(2 * GRID, 2 * GRID), "V−"),
            ],
            Self::OpAmp | Self::Comparator => {
                &[(Point(0, -GRID), "−"), (Point(0, GRID), "+"), (END, "Out")]
            }
            Self::Schmitt | Self::InvertingSchmitt | Self::DelayBuffer | Self::NotGate => {
                &[(START, "In"), (END, "Out")]
            }
            Self::AndGate | Self::NandGate | Self::OrGate | Self::NorGate | Self::XorGate => {
                gate_pins(2)
            }
            Self::DFlipFlop => &D_FLIP_FLOP_PINS[..4],
            Self::JkFlipFlop => &JK_FLIP_FLOP_PINS[..5],
            Self::Timer555 => &TIMER_PINS,
            Self::TriStateBuffer => &[
                (START, "In"),
                (END, "Out"),
                (Point(2 * GRID, 2 * GRID), "Enable"),
            ],
            Self::CciiPlus | Self::CciiMinus => {
                &[(Point(0, -GRID), "X"), (Point(0, GRID), "Y"), (END, "Z")]
            }
            Self::Potentiometer => &[
                (START, "A"),
                (END, "B"),
                (Point(2 * GRID, 2 * GRID), "Wiper"),
            ],
            Self::Spdt => &SPDT_PINS[..3],
            Self::MakeBeforeBreak => &[
                (START, "Common"),
                (Point(4 * GRID, -GRID), "1"),
                (Point(4 * GRID, GRID), "2"),
            ],
            Self::Dpdt => &[
                (Point(0, -2 * GRID), "A"),
                (Point(4 * GRID, -3 * GRID), "A1"),
                (Point(4 * GRID, -GRID), "A2"),
                (Point(0, 2 * GRID), "B"),
                (Point(4 * GRID, GRID), "B1"),
                (Point(4 * GRID, 3 * GRID), "B2"),
            ],
            Self::CrossSwitch => &[
                (Point(0, -GRID), "A"),
                (Point(4 * GRID, -GRID), "X"),
                (Point(0, GRID), "B"),
                (Point(4 * GRID, GRID), "Y"),
            ],
            Self::AnalogSwitch => &[
                (START, "A"),
                (END, "B"),
                (Point(2 * GRID, 2 * GRID), "Control"),
            ],
            Self::AnalogSwitchSpdt => &[
                (START, "Common"),
                (Point(4 * GRID, -GRID), "1"),
                (Point(4 * GRID, GRID), "2"),
                (Point(2 * GRID, 2 * GRID), "Control"),
            ],
            Self::Transformer | Self::Gyrator => &[
                (Point(0, -GRID), "P+"),
                (Point(0, GRID), "P−"),
                (Point(4 * GRID, -GRID), "S+"),
                (Point(4 * GRID, GRID), "S−"),
            ],
            Self::TappedTransformer => &[
                (Point(0, -GRID), "P+"),
                (Point(0, GRID), "P−"),
                (Point(4 * GRID, -GRID), "S+"),
                (END, "Tap"),
                (Point(4 * GRID, GRID), "S−"),
            ],
            Self::TransmissionLine | Self::Cable | Self::DistributedCable => &[
                (Point(0, -GRID), "Left +"),
                (Point(0, GRID), "Left return"),
                (Point(4 * GRID, -GRID), "Right +"),
                (Point(4 * GRID, GRID), "Right return"),
            ],
            Self::Cccs | Self::Ccvs => &[
                (Point(0, -GRID), "Sense +"),
                (Point(0, GRID), "Sense −"),
                (Point(4 * GRID, -GRID), "Out +"),
                (Point(4 * GRID, GRID), "Out −"),
            ],
            Self::PolarCapacitor | Self::Varactor => &[(START, "+"), (END, "−")],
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

    pub fn semiconductor_family(self) -> Option<super::semiconductor::Family> {
        use super::semiconductor::Family;
        match self {
            Self::ConfigurableDiode => Some(Family::Diode),
            Self::ConfigurableBjt => Some(Family::Bjt),
            Self::ConfigurableMosfet => Some(Family::Mosfet),
            _ => None,
        }
    }

    pub fn parameter(self) -> Option<(&'static str, f64, std::ops::RangeInclusive<f64>)> {
        Some(match self {
            Self::Resistor | Self::Potentiometer => ("Resistance (Ω)", 1e3, 1e-6..=1e12),
            Self::Capacitor | Self::PolarCapacitor => ("Capacitance (µF)", 10.0, 1e-6..=1e9),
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
            Self::Ohmmeter => ("Test current (mA)", 10.0, 1e-9..=1e6),
            Self::Clock => ("Amplitude (V)", 2.5, 0.0..=1e4),
            Self::Am | Self::Fm | Self::Noise => ("Amplitude (V)", 5.0, 0.0..=1e4),
            Self::Lamp => ("Rated power (W)", 100.0, 1e-6..=1e6),
            Self::Fuse => ("Cold resistance (Ω)", 0.0613, 1e-9..=1e9),
            Self::SparkGap => ("Breakdown voltage (V)", 1000.0, 1e-6..=1e4),
            Self::Memristor => ("On resistance (Ω)", 100.0, 1e-6..=1e12),
            Self::Gyrator => ("Gyration resistance (Ω)", 1000.0, 1e-6..=1e12),
            Self::Transformer | Self::TappedTransformer => {
                ("Primary inductance (H)", 4.0, 1e-9..=1e6)
            }
            Self::Relay => ("Coil inductance (H)", 0.2, 1e-9..=1e6),
            Self::DelayBuffer => ("Propagation delay (µs)", 0.0, 0.0..=1e9),
            Self::TriStateBuffer => ("On resistance (Ω)", 0.1, 1e-6..=1e9),
            Self::Crystal => ("Series resistance (Ω)", 6.4, 1e-6..=1e12),
            Self::Battery => ("Capacity (Ah, 0 for unlimited)", 2.0, 0.0..=1e6),
            Self::Varactor => ("Zero-bias capacitance (pF)", 4.0, 1e-6..=1e12),
            Self::Photoresistor => ("Illuminance (lux)", 3400.1, 0.1..=10000.1),
            Self::Thermistor => ("Temperature (°C)", 25.0, -40.0..=150.0),
            Self::Zener => ("Breakdown voltage (V)", 5.6, 0.1..=200.0),
            Self::Vcvs => ("Voltage gain", 1.0, -1e6..=1e6),
            Self::Vccs => ("Transconductance (A/V)", 0.02, -1e6..=1e6),
            Self::Npn | Self::Pnp => ("Forward current gain (β)", 100.0, 1.0..=10000.0),
            Self::Nmos | Self::Pmos => ("Channel coefficient (A/V²)", 0.02, 1e-9..=100.0),
            Self::Njfet | Self::Pjfet => ("Channel coefficient (A/V²)", 0.00125, 1e-9..=100.0),
            Self::Triode => ("Amplification factor (µ)", 93.0, 1.0..=10000.0),
            Self::Ndarlington | Self::Pdarlington => {
                ("Gain per transistor (β)", 100.0, 1.0..=10000.0)
            }
            Self::Optocoupler => ("Current transfer ratio (%)", 100.0, 0.0..=10000.0),
            Self::OpAmp741 => ("Slew rate (V/µs)", 0.6, 1e-4..=1000.0),
            Self::OpAmp => ("Open-loop gain", 100000.0, 10.0..=1e8),
            Self::DifferentialProbe => ("Input resistance (Ω, 0 for ideal)", 0.0, 0.0..=1e12),
            Self::Switch
            | Self::Spdt
            | Self::PushSwitch
            | Self::Dpdt
            | Self::CrossSwitch
            | Self::MakeBeforeBreak => ("On resistance (Ω)", 0.0, 0.0..=1e9),
            Self::TransmissionLine => ("Characteristic impedance (Ω)", 75.0, 1e-6..=1e12),
            Self::PhysicalWire | Self::Cable | Self::DistributedCable => {
                ("Length (m)", 1.0, 1e-5..=1e6)
            }
            Self::AnalogSwitch | Self::AnalogSwitchSpdt | Self::Comparator => {
                ("On resistance (Ω)", 20.0, 1e-6..=1e9)
            }
            Self::Cccs => ("Current gain", 2.0, -1e6..=1e6),
            Self::Ccvs => ("Transresistance (Ω)", 2.0, -1e9..=1e9),
            Self::Schmitt | Self::InvertingSchmitt => ("Slew rate (V/ns)", 0.5, 1e-9..=1e6),
            Self::LogicInput => ("High voltage (V)", 5.0, -1e4..=1e4),
            Self::Scr => ("Gate trigger current (mA)", 10.0, 1e-6..=1e6),
            Self::Speaker => ("Full-scale voltage (V)", 5.0, 1e-3..=1e4),
            Self::CrtDisplay => ("RGB termination (Ω, 0 for open)", 75.0, 0.0..=1e9),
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
            Self::AnalogSwitch | Self::AnalogSwitchSpdt => {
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
            Self::PolarCapacitor => {
                const {
                    &[
                        field("Initial voltage (V)", 0.0, -1e4, 1e4),
                        field("Maximum reverse voltage (V)", 1.0, 0.0, 1e4),
                    ]
                }
            }
            Self::Clock => const { &[field("DC offset (V)", 2.5, -1e4, 1e4), PHASE, DUTY, EDGE] },
            Self::Am => const { &[field("Modulation frequency (Hz)", 40.0, 0.01, 1e6)] },
            Self::Fm => {
                const {
                    &[
                        field("Modulation frequency (Hz)", 40.0, 0.01, 1e6),
                        field("Deviation (Hz)", 200.0, 0.0, 1e6),
                    ]
                }
            }
            Self::Noise => &[BIAS],
            Self::Lamp => {
                const {
                    &[
                        field("Rated voltage (V)", 120.0, 1e-6, 1e4),
                        field("Warm-up time (s)", 0.4, 0.001, 1e4),
                        field("Cool-down time (s)", 0.4, 0.001, 1e4),
                    ]
                }
            }
            Self::Fuse => const { &[field("Fusing integral (A²s)", 6.73, 1e-9, 1e9)] },
            Self::SparkGap => {
                const {
                    &[
                        field("On resistance (Ω)", 1000.0, 1e-6, 1e12),
                        field("Off resistance (Ω)", 1e9, 1e-6, 1e12),
                        field("Holding current (A)", 0.001, 0.0, 1e4),
                    ]
                }
            }
            Self::Memristor => {
                const {
                    &[
                        field("Off resistance (Ω)", 16000.0, 1e-6, 1e12),
                        field("Film thickness (nm)", 10.0, 0.001, 10000.0),
                        field("Ion mobility (10⁻¹² m²/Vs)", 100.0, 1e-9, 1e9),
                    ]
                }
            }
            Self::TappedTransformer => {
                const {
                    &[
                        field("Secondary to primary turns", 1.0, 0.001, 1000.0),
                        field("Coupling coefficient", 0.99, 0.0, 0.999999),
                    ]
                }
            }
            Self::DelayBuffer => {
                const {
                    &[
                        field("Threshold (V)", 2.5, -1e4, 1e4),
                        field("High output (V)", 5.0, 0.01, 1e4),
                    ]
                }
            }
            Self::TriStateBuffer => {
                const {
                    &[
                        field("Off resistance (Ω)", 1e10, 1e-6, 1e12),
                        field("Output pulldown (Ω, 0 for disabled)", 1e8, 0.0, 1e12),
                        field("High output (V)", 5.0, 0.01, 1e4),
                    ]
                }
            }
            Self::Relay => {
                const {
                    &[
                        field("Coil resistance (Ω)", 20.0, 1e-6, 1e9),
                        field("Pull-in current (A)", 0.020, 0.0, 1e4),
                        field("Drop-out current (A)", 0.015, 0.0, 1e4),
                        field("Switching time (ms)", 5.0, 0.0, 1e6),
                        field("Closed contact resistance (Ω)", 0.05, 1e-6, 1e9),
                    ]
                }
            }
            Self::Transformer => {
                const {
                    &[
                        field("Secondary to primary turns", 1.0, 0.001, 1000.0),
                        field("Coupling coefficient", 0.999, 0.0, 0.999999),
                        field("Reversed winding", 0.0, 0.0, 1.0),
                        field(
                            "Primary saturation current (A, 0 for linear)",
                            0.0,
                            0.0,
                            1e6,
                        ),
                    ]
                }
            }
            Self::Crystal => {
                const {
                    &[
                        field("Parallel capacitance (pF)", 28.7, 1e-6, 1e12),
                        field("Series capacitance (pF)", 0.1, 1e-6, 1e12),
                        field("Inductance (mH)", 2.5, 1e-6, 1e9),
                    ]
                }
            }
            Self::Battery => {
                const {
                    &[
                        field("Series resistance (Ω)", 0.01, 0.0, 1e9),
                        field("Polarization resistance (Ω)", 0.020, 1e-9, 1e9),
                        field("Polarization capacitance (F)", 2000.0, 1e-9, 1e9),
                        field("Initial charge (%)", 100.0, 0.0, 100.0),
                    ]
                }
            }
            Self::Varactor => {
                const {
                    &[
                        DIODE_LEAKAGE,
                        DIODE_IDEALITY,
                        field("Junction potential (V)", 0.8058, 0.01, 10.0),
                    ]
                }
            }
            Self::Njfet | Self::Pjfet => const { &[field("Threshold (V)", -4.0, -100.0, 100.0)] },
            Self::Triode => const { &[field("Perveance divisor (Kg1)", 680.0, 1.0, 1e9)] },
            Self::Ota => {
                const {
                    &[
                        field("Negative supply (V)", -9.0, -1e4, 1e4),
                        field("Positive supply (V)", 9.0, -1e4, 1e4),
                    ]
                }
            }
            Self::OpAmp741 => const { &[field("Output current limit (mA)", 23.1, 1.0, 1000.0)] },
            Self::Schmitt | Self::InvertingSchmitt => {
                const {
                    &[
                        field("Lower threshold (V)", 1.66, -1e4, 1e4),
                        field("Upper threshold (V)", 3.33, -1e4, 1e4),
                        field("High output (V)", 5.0, -1e4, 1e4),
                        field("Low output (V)", 0.0, -1e4, 1e4),
                    ]
                }
            }
            Self::LogicInput => {
                const {
                    &[
                        field("Low voltage (V)", 0.0, -1e4, 1e4),
                        field("Three levels", 0.0, 0.0, 1.0),
                    ]
                }
            }
            part if part.is_gate() => {
                const {
                    &[
                        field(
                            LOGIC_FAMILY,
                            1.0,
                            0.0,
                            (super::logic::Family::ALL.len() - 1) as f64,
                        ),
                        field("Supply voltage (V)", 5.0, 0.5, 100.0),
                        field("Start high", 0.0, 0.0, 1.0),
                        field("Schmitt inputs", 0.0, 0.0, 1.0),
                    ]
                }
            }
            Self::DFlipFlop => {
                const {
                    &[
                        field(
                            LOGIC_FAMILY,
                            1.0,
                            0.0,
                            (super::logic::Family::ALL.len() - 1) as f64,
                        ),
                        field("Supply voltage (V)", 5.0, 0.5, 100.0),
                        field("Start high", 0.0, 0.0, 1.0),
                        field("Active-low set and reset", 0.0, 0.0, 1.0),
                        field("Toggle when D is high", 0.0, 0.0, 1.0),
                    ]
                }
            }
            Self::JkFlipFlop => {
                const {
                    &[
                        field(
                            LOGIC_FAMILY,
                            1.0,
                            0.0,
                            (super::logic::Family::ALL.len() - 1) as f64,
                        ),
                        field("Supply voltage (V)", 5.0, 0.5, 100.0),
                        field("Start high", 0.0, 0.0, 1.0),
                        field("Active-low reset", 0.0, 0.0, 1.0),
                        field("Falling-edge clock", 0.0, 0.0, 1.0),
                    ]
                }
            }
            Self::Timer555 => const { &[field("Start high", 0.0, 0.0, 1.0)] },
            Self::Register => {
                const {
                    &[
                        field(
                            LOGIC_FAMILY,
                            1.0,
                            0.0,
                            (super::logic::Family::ALL.len() - 1) as f64,
                        ),
                        field("Supply voltage (V)", 5.0, 0.5, 100.0),
                        field("Transparent while the clock is high", 0.0, 0.0, 1.0),
                        field("Active-low reset and set", 0.0, 0.0, 1.0),
                    ]
                }
            }
            Self::Multiplexer | Self::Adc | Self::Dac => {
                const {
                    &[
                        field(
                            LOGIC_FAMILY,
                            1.0,
                            0.0,
                            (super::logic::Family::ALL.len() - 1) as f64,
                        ),
                        field("Supply voltage (V)", 5.0, 0.5, 100.0),
                    ]
                }
            }
            Self::Scr => {
                const {
                    &[
                        field("Holding current (mA)", 8.2, 0.0, 1e6),
                        field("Gate resistance (Ω)", 50.0, 1e-3, 1e9),
                    ]
                }
            }
            Self::Counter => {
                const {
                    &[
                        field(
                            LOGIC_FAMILY,
                            1.0,
                            0.0,
                            (super::logic::Family::ALL.len() - 1) as f64,
                        ),
                        field("Supply voltage (V)", 5.0, 0.5, 100.0),
                        field("Modulus (0 for the full range)", 0.0, 0.0, 1024.0),
                        field("Active-low reset", 0.0, 0.0, 1.0),
                        field("Falling-edge clock", 0.0, 0.0, 1.0),
                    ]
                }
            }
            Self::Speaker => {
                const {
                    &[
                        field("Volume (%)", 50.0, 0.0, 100.0),
                        field(
                            "Audio buffer (ms)",
                            crate::circuit::DEFAULT_SPEAKER_BUFFER_MS as f64,
                            *crate::circuit::SPEAKER_BUFFER_MS.start() as f64,
                            *crate::circuit::SPEAKER_BUFFER_MS.end() as f64,
                        ),
                    ]
                }
            }
            Self::CrtDisplay => {
                const {
                    &[
                        field("Width (px)", 640.0, 1.0, 1024.0),
                        field("Height (lines)", 480.0, 1.0, 768.0),
                        field("Pixel clock (MHz)", 25.175, 0.001, 250.0),
                        field("Horizontal back porch (px)", 48.0, 0.0, 2048.0),
                        field("HSync edges to skip after VSync", 32.0, 0.0, 2048.0),
                    ]
                }
            }
            Self::Comparator => const { &[field("Off resistance (Ω)", 1e10, 1e-6, 1e12)] },
            Self::TransmissionLine => {
                const { &[field("Propagation delay (µs)", 5000.0, 0.001, 1e9)] }
            }
            Self::PhysicalWire => const { &[field("DC resistance (Ω/m)", 0.05296, 1e-6, 1e3)] },
            Self::Cable => {
                const {
                    &[
                        field("Conductor resistance (Ω/m)", 0.03281, 1e-6, 1e3),
                        field("Return resistance (Ω/m)", 0.0124678, 1e-6, 1e3),
                        field("Loop inductance (µH/m)", 0.351067, 0.0, 1e3),
                        field("Capacitance to return (pF/m)", 53.4803, 0.0, 1e9),
                    ]
                }
            }
            Self::DistributedCable => {
                const {
                    &[
                        field("Characteristic impedance (Ω)", 75.0, 1e-6, 1e9),
                        field("Propagation delay (ns/m)", 4.068, 0.001, 1e6),
                        field("One-way loss (dB/m)", 0.0, 0.0, 300.0),
                    ]
                }
            }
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
                | Self::Clock
                | Self::Am
                | Self::Fm
        )
    }

    pub fn is_standalone_source(self) -> bool {
        self.periodic()
            || matches!(
                self,
                Self::DcVoltage
                    | Self::DcRail
                    | Self::VariableRail
                    | Self::Current
                    | Self::Sweep
                    | Self::Noise
                    | Self::Antenna
                    | Self::Battery
                    | Self::LogicInput
            )
    }

    /// A threshold-input logic gate with one driven output.
    pub fn is_gate(self) -> bool {
        matches!(
            self,
            Self::NotGate
                | Self::AndGate
                | Self::NandGate
                | Self::OrGate
                | Self::NorGate
                | Self::XorGate
        )
    }

    /// Options kept in the structure byte, in inspector order.
    pub fn structure(self) -> &'static [Structure] {
        match self {
            Self::Relay => {
                const {
                    &[
                        count("Poles", "poles", 0, 3, (1, MAX_RELAY_POLES, 1)),
                        Structure {
                            label: "Operation",
                            key: "operation",
                            shift: 3,
                            width: 2,
                            choice: Choice::Named(
                                RELAY_MODES,
                                &["standard", "onDelay", "offDelay", "latching"],
                            ),
                            pins: false,
                        },
                    ]
                }
            }
            Self::Counter => {
                const {
                    &[
                        count("Bits", "bits", 0, 4, (2, MAX_COUNTER_BITS, 4)),
                        flag("Up/down pin", "directionPin", 4),
                        flag("Inhibit pin", "inhibitPin", 5),
                        Structure {
                            label: "One output per count",
                            key: "decoded",
                            shift: 6,
                            width: 1,
                            choice: Choice::Flag,
                            pins: false,
                        },
                    ]
                }
            }
            Self::Adc | Self::Dac => const { &[count("Bits", "bits", 0, 4, (2, 8, 4))] },
            Self::Multiplexer => {
                const {
                    &[
                        count("Select lines", "selectBits", 0, 2, (1, 3, 2)),
                        flag("Demultiplexer", "demultiplexer", 2),
                    ]
                }
            }
            Self::Register => {
                const {
                    &[
                        count("Bits", "bits", 0, 4, (2, 8, 4)),
                        flag("Reset pin", "resetPin", 4),
                        flag("Set pin", "setPin", 5),
                    ]
                }
            }
            Self::Scr => {
                const {
                    &[Structure {
                        label: "Bidirectional (triac)",
                        key: "bidirectional",
                        shift: 0,
                        width: 1,
                        choice: Choice::Flag,
                        pins: false,
                    }]
                }
            }
            Self::Nmos | Self::Pmos => const { &[flag("Body pin", "bodyPin", 0)] },
            _ => &[],
        }
    }

    /// Pins for the given structural option values.
    pub fn structured_pins(self, values: &[u8]) -> &'static [(Point, &'static str)] {
        structured_pins(self, values)
    }

    /// The pins that the part drives as logic outputs, for the given
    /// structural option values. Each has one output stage.
    pub fn logic_outputs(self, values: &[u8]) -> Option<std::ops::Range<usize>> {
        let size = usize::from(values.first().copied().unwrap_or(0));
        Some(match self {
            Self::Counter => 2..2 + size,
            Self::Adc => 0..size,
            Self::Multiplexer if values[1] == 0 => (1 << size) + size..(1 << size) + size + 1,
            Self::Multiplexer => 0..1 << size,
            Self::Register => size..2 * size,
            Self::Dac => size..size + 1,
            _ => return None,
        })
    }

    /// Short pin names drawn inside a chip body. `>` marks a clock.
    pub fn chip_pin_label(self, index: usize) -> Option<&'static str> {
        let labels: &[&str] = match self {
            Self::DFlipFlop => &["D", "Q", "/Q", ">", "R", "S"],
            Self::JkFlipFlop => &["J", ">", "K", "Q", "/Q", "R"],
            Self::Timer555 => &["dis", "tr", "th", "Vcc", "ctl", "out", "rst", "gnd"],
            _ => &[],
        };
        labels.get(index).copied()
    }

    /// A part drawn as a rectangular body with named pins.
    pub fn is_chip(self) -> bool {
        matches!(
            self,
            Self::DFlipFlop
                | Self::JkFlipFlop
                | Self::Timer555
                | Self::Counter
                | Self::Adc
                | Self::Dac
                | Self::Multiplexer
                | Self::Register
                | Self::Vco
        )
    }

    /// A flip-flop with optional asynchronous control pins.
    pub fn is_flip_flop(self) -> bool {
        matches!(self, Self::DFlipFlop | Self::JkFlipFlop)
    }

    /// The most asynchronous control pins the flip-flop can show.
    pub fn max_control_pins(self) -> u8 {
        match self {
            Self::DFlipFlop => 2,
            Self::JkFlipFlop => 1,
            _ => 0,
        }
    }

    pub fn is_voltage_source(self) -> bool {
        self.is_standalone_source() && self != Self::Current
    }

    pub fn mechanical(self) -> bool {
        self == Self::PushSwitch || self.toggle_positions() > 0
    }

    pub fn toggle_positions(self) -> u64 {
        match self {
            Self::Switch | Self::Spdt | Self::Dpdt | Self::CrossSwitch | Self::LogicInput => 2,
            Self::MakeBeforeBreak => 4,
            _ => 0,
        }
    }
    pub fn junction(self) -> bool {
        self.legacy_junction_layout() == Some(JunctionLayout::TwoTerminal)
    }

    pub fn bipolar(self) -> bool {
        self.legacy_junction_layout() == Some(JunctionLayout::ControlToFirst)
    }

    pub fn transistor(self) -> bool {
        self.legacy_junction_layout()
            .is_some_and(JunctionLayout::has_control)
    }

    fn legacy_junction_layout(self) -> Option<JunctionLayout> {
        Some(match self {
            Self::Diode | Self::Led | Self::Zener | Self::TunnelDiode | Self::Varactor => {
                JunctionLayout::TwoTerminal
            }
            Self::Npn | Self::Pnp => JunctionLayout::ControlToFirst,
            Self::Njfet | Self::Pjfet | Self::Triode => JunctionLayout::ControlToSecond,
            Self::Nmos | Self::Pmos => JunctionLayout::IsolatedControl,
            _ => return None,
        })
    }

    pub fn junction_layout(self) -> Option<JunctionLayout> {
        use super::semiconductor::Family;
        match self.semiconductor_family() {
            Some(Family::Diode) => Some(JunctionLayout::TwoTerminal),
            Some(Family::Bjt) => Some(JunctionLayout::ControlToFirst),
            Some(Family::Mosfet) => Some(JunctionLayout::IsolatedControl),
            None => self.legacy_junction_layout(),
        }
    }

    pub fn has_transistor_layout(self) -> bool {
        self.junction_layout()
            .is_some_and(JunctionLayout::has_control)
    }

    pub fn compound_current_pin(self) -> Option<usize> {
        match self {
            Self::Cable | Self::CrtDisplay => Some(0),
            Self::Ndarlington | Self::Pdarlington => Some(1),
            Self::Scr | Self::Ujt => Some(0),
            Self::Vco => Some(1),
            Self::Optocoupler | Self::Norton | Self::OpAmp741 => Some(2),
            Self::Ota => Some(4),
            Self::Dpdt | Self::CrossSwitch | Self::MakeBeforeBreak => Some(0),
            Self::DFlipFlop => Some(1),
            Self::JkFlipFlop => Some(3),
            Self::Timer555 => Some(5),
            Self::Counter => Some(2),
            _ => None,
        }
    }

    pub fn capacitive(self) -> bool {
        matches!(self, Self::Capacitor | Self::PolarCapacitor)
    }

    pub fn has_series_resistance(self) -> bool {
        self.capacitive() || self == Self::Inductor || self.junction() && self != Self::Varactor
    }

    pub fn has_step_model(self) -> bool {
        matches!(
            self,
            Self::Am
                | Self::Fm
                | Self::Noise
                | Self::Antenna
                | Self::Battery
                | Self::Lamp
                | Self::Fuse
                | Self::SparkGap
                | Self::Memristor
                | Self::Varactor
                | Self::Transformer
                | Self::TappedTransformer
                | Self::Crystal
                | Self::Gyrator
                | Self::Cccs
                | Self::Comparator
                | Self::Schmitt
                | Self::InvertingSchmitt
                | Self::AnalogSwitchSpdt
                | Self::Relay
                | Self::DelayBuffer
                | Self::TriStateBuffer
        ) || self.is_gate()
    }

    pub fn current_direction(self) -> Option<&'static str> {
        match self {
            Self::ConfigurableOpAmp => Some("Out to load"),
            Self::ConfigurableDiode => Some("into anode"),
            Self::ConfigurableBjt => Some("into collector"),
            Self::ConfigurableMosfet => Some("into drain"),
            Self::Ground | Self::Probe | Self::AnalogOutput | Self::Speaker => None,
            Self::OpAmp
            | Self::Schmitt
            | Self::InvertingSchmitt
            | Self::Comparator
            | Self::Norton
            | Self::OpAmp741
            | Self::Ota => Some("Out to ground"),
            Self::DelayBuffer | Self::TriStateBuffer => Some("Out to ground"),
            part if part.is_gate() => Some("Out to ground"),
            Self::DFlipFlop | Self::JkFlipFlop => Some("Q to ground"),
            Self::Counter | Self::Adc | Self::Register | Self::Multiplexer => {
                Some("First output to ground")
            }
            Self::Dac => Some("Out to ground"),
            Self::Timer555 => Some("Out to load"),
            Self::Npn | Self::Pnp | Self::Ndarlington | Self::Pdarlington | Self::Optocoupler => {
                Some("into collector")
            }
            Self::Triode => Some("into plate"),
            Self::Scr => Some("into anode"),
            Self::Ujt => Some("into emitter"),
            Self::Vco => Some("Out to ground"),
            Self::Nmos | Self::Pmos | Self::Njfet | Self::Pjfet => Some("into drain"),
            Self::Vcvs | Self::Vccs | Self::Ccvs | Self::Cccs => Some("Out + to Out −"),
            Self::CciiPlus | Self::CciiMinus => Some("X to ground"),
            Self::Transformer | Self::TappedTransformer | Self::Gyrator => {
                Some("Primary + to primary −")
            }
            Self::Relay => Some("Coil + to coil −"),
            Self::AnalogSwitchSpdt => Some("into common"),
            Self::Dpdt | Self::CrossSwitch => Some("into A"),
            Self::MakeBeforeBreak => Some("into common"),
            Self::TransmissionLine | Self::DistributedCable => Some("Left + to left return"),
            Self::Cable => Some("Into left signal pin"),
            Self::CrtDisplay => Some("Into red input"),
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

pub const LOGIC_FAMILY: &str = "Logic family";

impl Field {
    /// Names of the options when the field selects one of a fixed set.
    pub fn choices(self) -> Option<&'static [&'static str]> {
        (self.label == LOGIC_FAMILY).then_some(super::logic::Family::NAMES)
    }

    pub fn is_boolean(self) -> bool {
        matches!(
            self.label,
            "Start high"
                | "Active-low set and reset"
                | "Active-low reset"
                | "Falling-edge clock"
                | "Toggle when D is high"
                | "Transparent while the clock is high"
                | "Active-low reset and set"
                | "Schmitt inputs"
                | "Three levels"
                | "Logarithmic"
                | "Bidirectional"
                | "Normally closed"
                | "Pull outputs down when open"
                | "Intrinsic body diode"
                | "Reversed winding"
        )
    }
}
