#[path = "circuit_connections.rs"]
pub(crate) mod connections;

use crate::analog::{
    Parameters as AnalogParameters, Part as AnalogPart, Settings as AnalogSettings,
};
use crate::bus::{BitRange, Splitter};
use crate::displays::DisplaySettings;
use crate::keypad::{KEY_BITS, KeypadMode};
use crate::matrix::{MAX_MATRIX_SIZE, MatrixProtocol, MatrixSettings};
use crate::package::{
    DEFAULT_PIN_SPACING, MAX_PACKAGE_PINS, PIN_SPACING_KEY, Package,
    attribute as circuit_attribute, parse_pin_spacing,
};
use crate::rom::{MAX_ADDRESS_BITS, RomImage};
use crate::sdcard::{MAX_SIZE_MIB, Settings as SdSettings};
use crate::subcircuit::{Loader, Module};
use crate::terminal::{KeyboardMode, TerminalSettings};
use std::{
    collections::{BTreeMap, HashMap},
    fmt::Write as _,
    io::Write as _,
    path::Path,
    sync::Arc,
};

pub const GRID: i32 = 20;
pub const MAX_PACED_CLOCK_HZ: u32 = 500_000;
pub const RECTANGLE_SIZE: std::ops::RangeInclusive<i32> = 2..=50_000;
pub const MAX_RECTANGLE_STROKE: u8 = 16;
pub const MAX_SELECTOR_BITS: u8 = 8;
pub const MAX_BIT_INDEX_BITS: u8 = 6;
pub const MAX_DELAY_CYCLES: u16 = 1024;
pub const BUTTON_CYCLES: std::ops::RangeInclusive<u16> = 1..=10_000;
pub const DEFAULT_SPEAKER_BUFFER_MS: u16 = 60;
pub const SPEAKER_BUFFER_MS: std::ops::RangeInclusive<u16> = 10..=250;
pub const OSCILLATION_LIMIT: usize = 1_000;
pub const OSCILLATION_GRACE: usize = 100;

#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Point(pub i32, pub i32);

impl Point {
    pub fn add(self, other: Self) -> Self {
        Self(self.0 + other.0, self.1 + other.1)
    }
    pub fn sub(self, other: Self) -> Self {
        Self(self.0 - other.0, self.1 - other.1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Analog(AnalogPart),
    Input,
    Button,
    ResetButton,
    DipSwitch,
    Output,
    LedArray,
    MatrixDisplay,
    Terminal,
    DigitKeypad,
    Keyboard,
    Speaker,
    Clock,
    Constant,
    Ground,
    Power,
    PullUp,
    PullDown,
    Led,
    Probe,
    And,
    Or,
    Not,
    Xor,
    Nand,
    Nor,
    Xnor,
    Dff,
    DffAsync,
    JkFlipFlop,
    TFlipFlop,
    DLatch,
    SrLatch,
    ShiftRegister,
    RegisterBank,
    Sram,
    Buffer,
    DelayedBuffer,
    Mux,
    Demux,
    Decoder,
    PriorityEncoder,
    Add,
    Subtract,
    Multiply,
    Divide,
    Compare,
    Negate,
    BitCount,
    BitExtend,
    BitSelect,
    Shift,
    Counter,
    CounterPreset,
    Rom,
    SdCard,
    Mos6502,
    Driver,
    Register,
    Splitter,
    Tunnel,
    SevenSegment,
    HexDisplay,
    SixteenSegment,
    Subcircuit,
    Note,
    Rectangle,
    Test,
    PropagationDelay,
    Prng,
    PolarityLed,
    PinPriorityEncoder,
    DigitalDivide,
    StartupReset,
    DiodeForward,
    DiodeBackward,
    Fuse,
    NoConnect,
    RgbLed,
    LightBulb,
    SrFlipFlop,
    JkAsync,
    RomDual,
    LookupTable,
    RamAsync,
    RamDual,
    RamBlock,
    RamDualAccess,
    RamSingle,
    RamSelected,
    Eeprom,
    BusTransceiver,
    PowerCheck,
    ParallelTerminal,
    Other,
}

impl Kind {
    pub const IO: &[Self] = &[
        Self::Input,
        Self::Button,
        Self::ResetButton,
        Self::DipSwitch,
        Self::Output,
        Self::LedArray,
        Self::MatrixDisplay,
        Self::Terminal,
        Self::DigitKeypad,
        Self::Keyboard,
        Self::Speaker,
        Self::Clock,
        Self::Constant,
        Self::Led,
        Self::Probe,
        Self::SevenSegment,
        Self::HexDisplay,
        Self::SixteenSegment,
        Self::StartupReset,
        Self::RgbLed,
        Self::LightBulb,
        Self::PolarityLed,
        Self::ParallelTerminal,
    ];
    pub const GATES: &[Self] = &[
        Self::And,
        Self::Or,
        Self::Not,
        Self::Xor,
        Self::Nand,
        Self::Nor,
        Self::Xnor,
    ];
    pub const ADVANCED: &[Self] = &[
        Self::Mux,
        Self::Demux,
        Self::Decoder,
        Self::PriorityEncoder,
        Self::Add,
        Self::Subtract,
        Self::Multiply,
        Self::Divide,
        Self::Compare,
        Self::Negate,
        Self::BitCount,
        Self::BitExtend,
        Self::BitSelect,
        Self::Shift,
        Self::Counter,
        Self::CounterPreset,
        Self::Rom,
        Self::SdCard,
        Self::Mos6502,
        Self::Driver,
        Self::Register,
        Self::Splitter,
        Self::Tunnel,
        Self::Dff,
        Self::DffAsync,
        Self::JkFlipFlop,
        Self::TFlipFlop,
        Self::DLatch,
        Self::SrLatch,
        Self::ShiftRegister,
        Self::RegisterBank,
        Self::Sram,
        Self::Buffer,
        Self::DelayedBuffer,
        Self::SrFlipFlop,
        Self::JkAsync,
        Self::RomDual,
        Self::LookupTable,
        Self::RamAsync,
        Self::RamDual,
        Self::RamBlock,
        Self::RamDualAccess,
        Self::RamSingle,
        Self::RamSelected,
        Self::PropagationDelay,
        Self::Prng,
        Self::PinPriorityEncoder,
        Self::DigitalDivide,
        Self::Eeprom,
        Self::BusTransceiver,
    ];
    pub const MORE: &[Self] = &[
        Self::Ground,
        Self::Power,
        Self::PullUp,
        Self::PullDown,
        Self::Note,
        Self::Rectangle,
        Self::DiodeForward,
        Self::DiodeBackward,
        Self::Fuse,
        Self::NoConnect,
        Self::PowerCheck,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::ParallelTerminal => "Parallel terminal",
            Self::PowerCheck => "Power supply check",
            Self::BusTransceiver => "Bidirectional bus splitter",
            Self::Eeprom => "Parallel EEPROM",
            Self::PropagationDelay => "Propagation delay",
            Self::Prng => "Pseudo-random generator",
            Self::PolarityLed => "Polarity-sensitive LED",
            Self::PinPriorityEncoder => "Priority encoder (separate inputs)",
            Self::DigitalDivide => "Divider (signed or unsigned)",
            Self::StartupReset => "Startup reset",
            Self::DiodeForward => "Digital diode (forward)",
            Self::DiodeBackward => "Digital diode (backward)",
            Self::Fuse => "Fuse",
            Self::NoConnect => "No connect",
            Self::RgbLed => "RGB LED",
            Self::LightBulb => "Light bulb",
            Self::SrFlipFlop => "Clocked SR flip-flop",
            Self::JkAsync => "JK flip-flop with set and clear",
            Self::RomDual => "Dual-port ROM",
            Self::LookupTable => "Lookup table",
            Self::RamAsync => "Asynchronous RAM",
            Self::RamDual => "RAM with separate data pins",
            Self::RamBlock => "Block RAM",
            Self::RamDualAccess => "RAM with two read addresses",
            Self::RamSingle => "RAM with shared data bus",
            Self::RamSelected => "RAM with chip select",
            Self::Input => "Input",
            Self::Button => "Button",
            Self::ResetButton => "Reset button",
            Self::PullUp => "Pull-up",
            Self::PullDown => "Pull-down",
            Self::Buffer => "Buffer",
            Self::DelayedBuffer => "Delayed buffer",
            Self::JkFlipFlop => "JK flip-flop",
            Self::TFlipFlop => "T flip-flop",
            Self::DLatch => "D latch",
            Self::SrLatch => "SR latch",
            Self::ShiftRegister => "Shift register",
            Self::RegisterBank => "Register bank",
            Self::Sram => "SRAM",
            Self::DipSwitch => "DIP switch bank",
            Self::LedArray => "LED array",
            Self::MatrixDisplay => "LCD matrix display",
            Self::Terminal => "VT100 terminal",
            Self::DigitKeypad => "Digit keypad",
            Self::Keyboard => "Full keyboard",
            Self::Speaker => "Speaker",
            Self::Output => "Output",
            Self::Clock => "Clock",
            Self::Constant => "Constant",
            Self::Ground => "Ground",
            Self::Power => "Power",
            Self::Led => "LED",
            Self::Probe => "Probe",
            Self::And => "AND",
            Self::Or => "OR",
            Self::Not => "NOT",
            Self::Xor => "XOR",
            Self::Nand => "NAND",
            Self::Nor => "NOR",
            Self::Xnor => "XNOR",
            Self::Dff => "D flip-flop",
            Self::DffAsync => "D flip-flop with set and clear",
            Self::Mux => "Multiplexer",
            Self::Demux => "Demultiplexer",
            Self::PriorityEncoder => "Priority encoder",
            Self::Decoder => "Decoder",
            Self::Add => "Adder",
            Self::Subtract => "Subtractor",
            Self::Divide => "Divider",
            Self::Multiply => "Multiplier",
            Self::Compare => "Comparator",
            Self::Negate => "Negate",
            Self::BitCount => "Bit count",
            Self::BitExtend => "Sign extender",
            Self::BitSelect => "Bit selector",
            Self::Shift => "Barrel shifter",
            Self::Counter => "Counter",
            Self::CounterPreset => "Preset counter",
            Self::Rom => "ROM",
            Self::SdCard => "SD card",
            Self::Mos6502 => "MOS 6502",
            Self::Driver => "Tri-state buffer",
            Self::Register => "Register",
            Self::Splitter => "Bus splitter / joiner",
            Self::Tunnel => "Tunnel",
            Self::SevenSegment => "7-segment display",
            Self::HexDisplay => "Hex display",
            Self::SixteenSegment => "16-segment display",
            Self::Subcircuit => "Subcircuit",
            Self::Note => "Text note",
            Self::Rectangle => "Rectangle",
            Self::Test => "Test case",
            Self::Analog(part) => part.name(),
            Self::Other => "Unsupported part",
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::ParallelTerminal => "Terminal",
            Self::PowerCheck => "PowerSupply",
            Self::BusTransceiver => "BusSplitter",
            Self::Eeprom => "EEPROM",
            Self::PropagationDelay => "Delay",
            Self::Prng => "PRNG",
            Self::PolarityLed => "PolarityAwareLED",
            Self::PinPriorityEncoder => "PriorityEncoder",
            Self::DigitalDivide => "Div",
            Self::StartupReset => "Reset",
            Self::DiodeForward => "DiodeForward",
            Self::DiodeBackward => "DiodeBackward",
            Self::Fuse => "Fuse",
            Self::NoConnect => "NotConnected",
            Self::RgbLed => "RGBLED",
            Self::LightBulb => "LightBulb",
            Self::SrFlipFlop => "RS_FF",
            Self::JkAsync => "JK_FF_AS",
            Self::RomDual => "ROMDualPort",
            Self::LookupTable => "LookUpTable",
            Self::RamAsync => "RAMAsync",
            Self::RamDual => "RAMDualPort",
            Self::RamBlock => "BlockRAMDualPort",
            Self::RamDualAccess => "RAMDualAccess",
            Self::RamSingle => "RAMSinglePort",
            Self::RamSelected => "RAMSinglePortSel",
            Self::Input => "In",
            Self::Button => "Button",
            Self::ResetButton => "LogicraftResetButton",
            Self::PullUp => "PullUp",
            Self::PullDown => "PullDown",
            Self::Buffer => "LogicraftBuffer",
            Self::DelayedBuffer => "LogicraftDelayedBuffer",
            Self::JkFlipFlop => "JK_FF",
            Self::TFlipFlop => "T_FF",
            Self::DLatch => "LogicraftDLatch",
            Self::SrLatch => "RS_FF_AS",
            Self::ShiftRegister => "LogicraftShiftRegister",
            Self::RegisterBank => "RegisterFile",
            Self::Sram => "LogicraftSram",
            Self::DipSwitch => "LogicraftDipBank",
            Self::LedArray => "LogicraftLedArray",
            Self::MatrixDisplay => "LogicraftMatrix",
            Self::Terminal => "LogicraftVt100",
            Self::DigitKeypad => "LogicraftDigitKeypad",
            Self::Keyboard => "LogicraftKeyboard",
            Self::Speaker => "LogicraftSpeaker",
            Self::Output => "Out",
            Self::Clock => "Clock",
            Self::Constant => "Const",
            Self::Ground => "Ground",
            Self::Power => "VDD",
            Self::Led => "LED",
            Self::Probe => "Probe",
            Self::And => "And",
            Self::Or => "Or",
            Self::Not => "Not",
            Self::Xor => "XOr",
            Self::Nand => "NAnd",
            Self::Nor => "NOr",
            Self::Xnor => "XNOr",
            Self::Dff => "D_FF",
            Self::DffAsync => "D_FF_AS",
            Self::Mux => "Multiplexer",
            Self::Demux => "Demultiplexer",
            Self::PriorityEncoder => "LogicraftPriorityEncoder",
            Self::Decoder => "Decoder",
            Self::Add => "Add",
            Self::Subtract => "Sub",
            Self::Divide => "LogicraftDivider",
            Self::Multiply => "Mul",
            Self::Compare => "Comparator",
            Self::Negate => "Neg",
            Self::BitCount => "BitCount",
            Self::BitExtend => "BitExtender",
            Self::BitSelect => "BitSelector",
            Self::Shift => "BarrelShifter",
            Self::Counter => "Counter",
            Self::CounterPreset => "CounterPreset",
            Self::Rom => "ROM",
            Self::SdCard => "LogicraftSdCard",
            Self::Mos6502 => "LogicraftMos6502",
            Self::Driver => "Driver",
            Self::Register => "Register",
            Self::Splitter => "Splitter",
            Self::Tunnel => "Tunnel",
            Self::SevenSegment => "Seven-Seg",
            Self::HexDisplay => "Seven-Seg-Hex",
            Self::SixteenSegment => "SixteenSeg",
            Self::Subcircuit => "",
            Self::Note => "Text",
            Self::Rectangle => "Rectangle",
            Self::Test => "Testcase",
            Self::Analog(part) => part.id(),
            Self::Other => "",
        }
    }
    fn from_id(id: &str) -> Self {
        if let Some(part) = AnalogPart::ALL.iter().copied().find(|part| part.id() == id) {
            return Self::Analog(part);
        }
        if id == "DipSwitch" {
            return Self::DipSwitch;
        }
        if id == "DriverInvSel" {
            return Self::Driver;
        }
        Self::IO
            .iter()
            .chain(Self::GATES)
            .chain(Self::ADVANCED)
            .chain(Self::MORE)
            .copied()
            .chain([Self::Test])
            .find(|k| k.id() == id)
            .unwrap_or_else(|| {
                if id.to_ascii_lowercase().ends_with(".dig") {
                    Self::Subcircuit
                } else {
                    Self::Other
                }
            })
    }
    pub fn source(self) -> bool {
        matches!(
            self,
            Self::Input
                | Self::Button
                | Self::ResetButton
                | Self::DipSwitch
                | Self::Clock
                | Self::Constant
                | Self::Ground
                | Self::Power
                | Self::PullUp
                | Self::PullDown
        )
    }
    pub fn public_port(self) -> bool {
        matches!(self, Self::Input | Self::Output | Self::Clock)
    }
    pub fn sink(self) -> bool {
        matches!(
            self,
            Self::Output
                | Self::Led
                | Self::LedArray
                | Self::MatrixDisplay
                | Self::Speaker
                | Self::Probe
        )
    }
    pub fn live_source(self) -> bool {
        matches!(self, Self::Input | Self::DipSwitch | Self::Clock)
    }
    pub fn button(self) -> bool {
        matches!(self, Self::Button | Self::ResetButton)
    }
    pub fn can_blow(self) -> bool {
        matches!(self, Self::Fuse | Self::DiodeForward | Self::DiodeBackward)
    }

    pub fn pull(self) -> bool {
        matches!(self, Self::PullUp | Self::PullDown)
    }
    pub fn writable_memory(self) -> bool {
        matches!(
            self,
            Self::RegisterBank
                | Self::Sram
                | Self::RamAsync
                | Self::RamDual
                | Self::RamBlock
                | Self::RamDualAccess
                | Self::RamSingle
                | Self::RamSelected
                | Self::Eeprom
        )
    }

    pub fn read_only_memory(self) -> bool {
        matches!(self, Self::Rom | Self::RomDual | Self::LookupTable)
    }

    pub fn shared_ram_bus(self) -> bool {
        matches!(self, Self::RamSingle | Self::RamSelected | Self::Eeprom)
    }

    pub fn imported_ram(self) -> bool {
        self.writable_memory() && !matches!(self, Self::RegisterBank | Self::Sram)
    }

    pub fn register_view(self) -> bool {
        matches!(
            self,
            Self::Register | Self::ShiftRegister | Self::RegisterBank | Self::Sram
        )
    }
    pub fn initial_storage_value(self) -> bool {
        matches!(
            self,
            Self::Dff
                | Self::DffAsync
                | Self::JkAsync
                | Self::SrFlipFlop
                | Self::JkFlipFlop
                | Self::TFlipFlop
                | Self::DLatch
                | Self::SrLatch
                | Self::ShiftRegister
        )
    }
    pub fn inverted_pin_names(self) -> &'static [&'static str] {
        match self {
            Self::Dff | Self::Register | Self::Counter | Self::CounterPreset => &["", "C"],
            Self::DffAsync => &["Set", "D", "C", "Clr"],
            Self::JkAsync => &["Set", "J", "C", "K", "Clr"],
            Self::SrFlipFlop => &["S", "C", "R"],
            Self::JkFlipFlop => &["J", "C", "K"],
            Self::TFlipFlop => &["T", "C"],
            Self::SrLatch => &["S", "R"],
            Self::RamSelected | Self::Eeprom => &["A", "CS", "WE", "OE"],
            _ => &[],
        }
    }
    pub fn number_format(self) -> bool {
        self.register_view()
            || matches!(
                self,
                Self::Input | Self::Output | Self::Probe | Self::DipSwitch | Self::LedArray
            )
    }
    pub fn light_color(self) -> bool {
        self.display()
            || matches!(
                self,
                Self::Led | Self::LedArray | Self::LightBulb | Self::PolarityLed
            )
    }
    pub fn display(self) -> bool {
        matches!(
            self,
            Self::SevenSegment | Self::HexDisplay | Self::SixteenSegment
        )
    }
    pub fn fan_in(self) -> bool {
        Self::GATES.contains(&self) && self != Self::Not
    }
    pub fn inverted(self) -> bool {
        matches!(self, Self::Not | Self::Nand | Self::Nor | Self::Xnor)
    }
    pub fn has_selector(self) -> bool {
        matches!(self, Self::Mux | Self::Demux | Self::Decoder)
    }
    pub fn stores_data(self) -> bool {
        self.writable_memory()
            || matches!(
                self,
                Self::Dff
                    | Self::DffAsync
                    | Self::JkAsync
                    | Self::SrFlipFlop
                    | Self::JkFlipFlop
                    | Self::TFlipFlop
                    | Self::DLatch
                    | Self::SrLatch
                    | Self::ShiftRegister
                    | Self::RegisterBank
                    | Self::Sram
                    | Self::ParallelTerminal
                    | Self::DelayedBuffer
                    | Self::Prng
                    | Self::Register
                    | Self::Counter
                    | Self::CounterPreset
                    | Self::SdCard
                    | Self::Mos6502
            )
    }
    pub fn signed_arithmetic(self) -> bool {
        matches!(self, Self::Multiply | Self::Compare | Self::DigitalDivide)
    }
    pub fn passive(self) -> bool {
        matches!(
            self,
            Self::Note | Self::Rectangle | Self::Test | Self::Other | Self::Analog(_)
        )
    }
    pub fn width_editable(self) -> bool {
        !self.passive()
            && !self.display()
            && !matches!(
                self,
                Self::RgbLed
                    | Self::LightBulb
                    | Self::PolarityLed
                    | Self::PinPriorityEncoder
                    | Self::DiodeForward
                    | Self::DiodeBackward
                    | Self::StartupReset
                    | Self::Led
                    | Self::Speaker
                    | Self::MatrixDisplay
                    | Self::Terminal
                    | Self::ParallelTerminal
                    | Self::PowerCheck
                    | Self::Keyboard
                    | Self::DigitKeypad
                    | Self::Button
                    | Self::ResetButton
                    | Self::JkAsync
                    | Self::SrFlipFlop
                    | Self::JkFlipFlop
                    | Self::TFlipFlop
                    | Self::SrLatch
                    | Self::Decoder
                    | Self::BitSelect
                    | Self::Clock
                    | Self::Probe
                    | Self::Splitter
                    | Self::SdCard
                    | Self::Mos6502
                    | Self::Tunnel
                    | Self::Subcircuit
            )
    }
    pub fn description(self) -> &'static str {
        match self {
            Self::ParallelTerminal => "Show a character on each enabled rising clock edge.",
            Self::PowerCheck => "Check for high on VDD and low on GND.",
            Self::BusTransceiver => "Split the bus when enabled and assemble it when disabled.",
            Self::Eeprom => "Store on the end of a write pulse and read through the shared bus.",
            Self::PropagationDelay => {
                "Delay a signal by a configurable number of propagation steps."
            }
            Self::Prng => "On a rising edge, optionally set the seed and generate the next word.",
            Self::PolarityLed => "Light when the anode is high and the cathode is low.",
            Self::PinPriorityEncoder => {
                "Report the highest numbered active input and indicate when any input is high."
            }
            Self::DigitalDivide => {
                "Return quotient and remainder. For a zero divisor, divide by one."
            }
            Self::StartupReset => "Assert reset while the simulator initializes, then release it.",
            Self::DiodeForward => {
                "Pass logic high and float otherwise. Use a pull-down on the output."
            }
            Self::DiodeBackward => {
                "Pass logic low and float otherwise. Use a pull-up on the output."
            }
            Self::Fuse => "Join the terminals when intact and leave them disconnected when blown.",
            Self::NoConnect => "Mark an intentionally unused terminal without driving it.",
            Self::RgbLed => "Light the red, green and blue channels independently.",
            Self::LightBulb => "Light when its two terminals have opposite logic levels.",
            Self::SrFlipFlop => {
                "Set or reset Q on a rising edge. Both inputs high give an indeterminate state."
            }
            Self::JkAsync => "Update Q on the rising edge. Asynchronous set overrides clear.",
            Self::RomDual => {
                "Read two addresses independently, with a separate output enable for each port."
            }
            Self::LookupTable => {
                "Use individual inputs to select a stored word. Input 0 is the least-significant address bit."
            }
            Self::RamAsync => "Read the addressed word and write while write enable is high.",
            Self::RamDual => "Write on a rising edge. Load enables an asynchronous read.",
            Self::RamBlock => "Read on a rising edge. A simultaneous write returns the old word.",
            Self::RamDualAccess => {
                "Read two addresses and write through the first port on a rising edge."
            }
            Self::RamSingle => {
                "Write on a rising edge using the shared data bus. Load enables a read."
            }
            Self::RamSelected => {
                "Write while chip select and write enable are high. Read when selected with output enable high and write enable low."
            }
            Self::Input => "Supply a value to the circuit.",
            Self::Button => "Click the button to drive a one-bit signal.",
            Self::ResetButton => "Assert a reset signal on demand. Defaults to active low.",
            Self::PullUp => "Weakly drive a floating wire or bus high.",
            Self::PullDown => "Weakly drive a floating wire or bus low.",
            Self::Buffer => "Drive a copy of the input without inverting it.",
            Self::DelayedBuffer => {
                "Sample the input on rising edges and output it after a set number of clock cycles."
            }
            Self::JkFlipFlop => "Set, reset, or toggle Q on the rising edge.",
            Self::TFlipFlop => "Toggle Q on rising edges while T is high. The T pin is optional.",
            Self::DLatch => "Follow D while Enable is high and hold it when Enable goes low.",
            Self::SrLatch => "Set or reset Q without a clock.",
            Self::ShiftRegister => {
                "Shift one bit in on a rising edge while enabled. Clear resets the word on the next edge."
            }
            Self::Sram => {
                "Asynchronous static RAM with active-low chip, output, and write enables."
            }
            Self::RegisterBank => {
                "Write one addressed word on a rising edge. Two read ports update immediately."
            }
            Self::DipSwitch => "Click individual switches to set the bits of an output bus.",
            Self::LedArray => "Show every bit of an input bus as a separate light.",
            Self::MatrixDisplay => {
                "Draw pixels on a configurable LCD using parallel or serial signals."
            }
            Self::Terminal => {
                "Display incoming UART text. Enable TX to send keyboard input and terminal replies."
            }
            Self::DigitKeypad => {
                "Use the twelve keys to drive a key bus or generate telephone tones."
            }
            Self::Keyboard => {
                "Click to capture your keyboard. Press Shift+Esc or click outside to release it."
            }
            Self::Speaker => "Play a one-bit PWM signal through the computer’s audio output.",
            Self::Output => "Read the value at an output pin.",
            Self::Clock => "Drive a signal with timed or manual pulses.",
            Self::Constant => "Drive a fixed value.",
            Self::Ground => "Drive all bits low.",
            Self::Power => "Drive all bits high.",
            Self::Led => "Light up when the input is high.",
            Self::Probe => "Monitor the value on a wire.",
            Self::And => "High only when every input is high.",
            Self::Or => "High when any input is high.",
            Self::Not => "Invert the incoming signal.",
            Self::Xor => "High when an odd number of inputs are high.",
            Self::Nand => "Invert the result of an AND gate.",
            Self::Nor => "Invert the result of an OR gate.",
            Self::Xnor => "Invert the result of an XOR gate.",
            Self::Dff => "Store D on the rising clock edge.",
            Self::DffAsync => "Store D on the rising edge, with immediate set and clear inputs.",
            Self::Mux => "Use the selector to choose which input goes to the output.",
            Self::Demux => {
                "Send the input to the selected output. Other outputs use the default value."
            }
            Self::PriorityEncoder => {
                "Encode the highest asserted input bit and indicate whether any input is set."
            }
            Self::Divide => "Divide unsigned integers into quotient and remainder.",
            Self::Decoder => "Turn on one output for the value on the selector.",
            Self::Add => "Add two values and carry-in. The second output reports carry.",
            Self::Subtract => "Subtract B and borrow-in from A. The second output reports borrow.",
            Self::Multiply => {
                "Multiply signed or unsigned inputs to produce a double-width result."
            }
            Self::Compare => {
                "Compare two values and indicate greater than, equal to, or less than."
            }
            Self::Counter => {
                "Count rising clock edges while enabled. Clear resets the count on the next edge."
            }
            Self::CounterPreset => "Count up or down, load a value, or clear on a rising edge.",
            Self::Rom => "Look up a stored word by address. Select enables the output.",
            Self::SdCard => "Read and write a raw SD card image over SPI mode 0.",
            Self::Mos6502 => {
                "Run a program from a wired ROM or RAM. Connect a clock, address bus, data bus, and read/write control."
            }
            Self::Driver => {
                "Drive a shared bus when selected. Otherwise the output is disconnected."
            }
            Self::Register => "Store D on a rising clock edge while enable is high.",
            Self::Negate => "Negate a signed number in two’s complement.",
            Self::BitCount => "Count the number of high bits in a bus.",
            Self::BitExtend => "Copy the sign bit into the extra high bits of a wider bus.",
            Self::BitSelect => "Use a binary index to select one bit, starting at bit 0.",
            Self::Shift => "Shift or rotate a bus by the amount on the shift input.",
            Self::Splitter => "Split a bus into smaller groups or join groups into one bus.",
            Self::Tunnel => "Connect wires that have the same tunnel name.",
            Self::SevenSegment => {
                "Drive each of the seven segments and the decimal point separately."
            }
            Self::HexDisplay => {
                "Show a hexadecimal digit from four bits, with a separate decimal point."
            }
            Self::SixteenSegment => {
                "Drive sixteen segments with a bit mask and control the decimal point separately."
            }
            Self::Subcircuit => "Use another circuit as a component with its own pins and state.",
            Self::Note => "Place a text label on the canvas.",
            Self::Rectangle => "Outline a group of components.",
            Self::Test => "Test data from the original circuit.",
            Self::Analog(AnalogPart::Current) => "Drive a constant current between two terminals.",
            Self::Analog(AnalogPart::Spdt) => {
                "Connect one common pin to one of 2–10 throws. Click to change position."
            }
            Self::Analog(_) => "Place this part and connect its terminals.",
            Self::Other => "This part is preserved when saving. Its behavior is unavailable here.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Z,
    Unknown,
    Conflict,
    Bits(u64, u8),
    PartialBus { value: u64, driven: u64, width: u8 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NumberFormat {
    #[default]
    Automatic,
    Decimal,
    Binary,
    Hexadecimal,
    Octal,
}

impl NumberFormat {
    pub const ALL: [Self; 5] = [
        Self::Automatic,
        Self::Decimal,
        Self::Binary,
        Self::Hexadecimal,
        Self::Octal,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Automatic => "Automatic",
            Self::Decimal => "Decimal",
            Self::Binary => "Binary",
            Self::Hexadecimal => "Hexadecimal",
            Self::Octal => "Octal",
        }
    }

    pub fn max_digits(self, width: u8) -> usize {
        let width = usize::from(width);
        match self {
            Self::Automatic => 0,
            Self::Decimal => mask(width as u8).ilog10() as usize + 1,
            Self::Binary => 2 + width,
            Self::Hexadecimal => 2 + width.div_ceil(4),
            Self::Octal => 2 + width.div_ceil(3),
        }
    }

    fn xml(self) -> &'static str {
        match self {
            Self::Automatic => "def",
            Self::Decimal => "dec",
            Self::Binary => "bin",
            Self::Hexadecimal => "hex",
            Self::Octal => "oct",
        }
    }
}

impl Signal {
    pub fn display(self) -> String {
        self.display_as(NumberFormat::Automatic)
    }

    pub fn display_as(self, format: NumberFormat) -> String {
        match self {
            Self::Z => "Z".into(),
            Self::Unknown => "X".into(),
            Self::Conflict => "!".into(),
            Self::PartialBus {
                value,
                driven,
                width,
            } => {
                let mut text = String::from("0b");
                for bit in (0..width).rev() {
                    text.push(if driven & (1 << bit) == 0 {
                        'Z'
                    } else if value & (1 << bit) == 0 {
                        '0'
                    } else {
                        '1'
                    });
                }
                text
            }

            Self::Bits(value, width) => match format {
                NumberFormat::Automatic if width == 1 => value.to_string(),
                NumberFormat::Automatic | NumberFormat::Hexadecimal => format!(
                    "0x{:0digits$X}",
                    value,
                    digits = usize::from(width).div_ceil(4)
                ),
                NumberFormat::Decimal => value.to_string(),
                NumberFormat::Binary => {
                    format!("0b{:0digits$b}", value, digits = usize::from(width))
                }
                NumberFormat::Octal => format!(
                    "0o{:0digits$o}",
                    value,
                    digits = usize::from(width).div_ceil(3)
                ),
            },
        }
    }
}

pub fn mask(bits: u8) -> u64 {
    u64::MAX >> (64 - bits)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShiftMode {
    #[default]
    Logical,
    Arithmetic,
    Rotate,
}

impl ShiftMode {
    pub const ALL: [Self; 3] = [Self::Logical, Self::Arithmetic, Self::Rotate];

    pub fn name(self) -> &'static str {
        match self {
            Self::Logical => "Logical",
            Self::Arithmetic => "Arithmetic",
            Self::Rotate => "Rotate",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PinLayout {
    #[default]
    Default,
    Split,
    AllLeft,
    AllRight,
}

impl PinLayout {
    pub const ALL: [Self; 4] = [Self::Default, Self::Split, Self::AllLeft, Self::AllRight];

    pub fn name(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Split => "In left, out right",
            Self::AllLeft => "All left",
            Self::AllRight => "All right",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Split => "split",
            Self::AllLeft => "left",
            Self::AllRight => "right",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub analog: AnalogParameters,
    pub kind: Kind,
    pub original_id: String,
    pub label: String,
    pub pos: Point,
    pub rotation: u8,
    pub bits: u8,
    pub inputs: u8,
    pub bus_spacing: u8,
    pub selector_bits: u8,
    pub splitter: Option<Box<Splitter>>,
    pub display: DisplaySettings,
    pub matrix: MatrixSettings,
    pub terminal: TerminalSettings,
    pub number_format: NumberFormat,
    pub module: Option<Arc<Module>>,
    pub module_error: Option<String>,
    pub module_layout: Option<String>,
    pub chip_view: bool,
    pub chip_pin_spacing: Option<u16>,
    pub pin_number: Option<u16>,
    pub async_invert: u64,
    pub with_enable: bool,
    pub flip_selector: bool,
    pub signed: bool,
    pub remainder_positive: bool,
    pub count_max: u32,
    pub address_bits: u8,
    pub output_bits: u8,
    pub shift_right: bool,
    pub shift_mode: ShiftMode,
    pub rom: Option<Arc<RomImage>>,
    pub ram_image: Option<Arc<RomImage>>,
    pub sd_card: SdSettings,
    pub pin_layout: PinLayout,
    pub invert_output: bool,
    pub initial: u64,
    pub high_z: bool,
    pub three_state: bool,
    pub bidirectional: Option<bool>,
    pub avoid_active_low: bool,
    pub frequency: u32,
    pub duty: u8,
    pub delay_cycles: u16,
    pub volume: u8,
    pub speaker_buffer_ms: u16,
    pub realtime: bool,
    pub wide: bool,
    pub mirrored: bool,
    pub dimensions: Point,
    pub rectangle: RectangleStyle,
    pub button: ButtonSettings,
    pub keypad_mode: KeypadMode,
    pub unsupported_options: bool,
    raw_attributes: BTreeMap<String, String>,
    raw_children: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonMode {
    #[default]
    Hold,
    Toggle,
    Clocked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ButtonSettings {
    pub mode: ButtonMode,
    pub active_low: bool,
    pub cycles: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RectangleStyle {
    pub stroke: Option<[u8; 4]>,
    pub stroke_width: u8,
    pub fill: [u8; 4],
}

impl Default for RectangleStyle {
    fn default() -> Self {
        Self {
            stroke: None,
            stroke_width: 1,
            fill: [0; 4],
        }
    }
}

fn parse_rgba(text: &str) -> Option<[u8; 4]> {
    (text.len() == 8)
        .then(|| u32::from_str_radix(text, 16).ok().map(u32::to_be_bytes))
        .flatten()
}

#[derive(Clone, Copy, Debug)]
pub struct Pin {
    pub offset: Point,
    pub output: bool,
    pub name: &'static str,
    pub channel: Option<u16>,
    pub range: Option<BitRange>,
    pub bits: Option<u8>,
}

impl Node {
    pub fn new(kind: Kind, pos: Point, label: impl Into<String>) -> Self {
        Self {
            kind,
            original_id: kind.id().into(),
            analog: AnalogParameters::new(kind),
            label: label.into(),
            pos,
            rotation: 0,
            bits: match kind {
                Kind::DipSwitch | Kind::BitExtend | Kind::ShiftRegister => 8,
                Kind::LedArray => 10,
                Kind::DigitKeypad => KEY_BITS,
                _ => 1,
            },
            inputs: 2,
            bus_spacing: 1,
            selector_bits: 1,
            display: DisplaySettings::default(),
            matrix: MatrixSettings::default(),
            terminal: TerminalSettings::default(),
            number_format: NumberFormat::Automatic,
            module: None,
            module_error: None,
            module_layout: None,
            chip_view: false,
            chip_pin_spacing: None,
            pin_number: None,
            async_invert: 0,
            with_enable: true,
            splitter: (kind == Kind::Splitter).then(|| Box::new(Splitter::default())),
            flip_selector: false,
            signed: false,
            remainder_positive: true,
            count_max: 0,
            address_bits: 2,
            output_bits: 16,
            shift_right: false,
            shift_mode: ShiftMode::Logical,
            rom: None,
            ram_image: None,
            sd_card: SdSettings::default(),
            pin_layout: PinLayout::Default,
            invert_output: kind == Kind::StartupReset,
            initial: u64::from(kind == Kind::Constant),
            high_z: false,
            three_state: false,
            bidirectional: None,
            avoid_active_low: false,
            frequency: 1,
            duty: 50,
            delay_cycles: 1,
            volume: 50,
            speaker_buffer_ms: DEFAULT_SPEAKER_BUFFER_MS,
            realtime: false,
            wide: false,
            mirrored: false,
            dimensions: Point(3, 3),
            rectangle: RectangleStyle::default(),
            keypad_mode: KeypadMode::Bus,
            button: ButtonSettings {
                mode: ButtonMode::Hold,
                active_low: kind == Kind::ResetButton,
                cycles: 1,
            },
            unsupported_options: false,
            raw_attributes: BTreeMap::new(),
            raw_children: Vec::new(),
        }
    }
    pub fn name(&self) -> &str {
        if self.kind == Kind::Subcircuit {
            Path::new(&self.original_id)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or(&self.original_id)
        } else if self.kind == Kind::Other {
            &self.original_id
        } else {
            self.kind.name()
        }
    }
    pub fn format_signal(&self, signal: Signal) -> String {
        signal.display_as(self.number_format)
    }

    pub fn set_number_format(&mut self, format: NumberFormat) {
        self.number_format = format;
        self.raw_attributes.remove("intFormat");
    }

    pub fn display_label(&self) -> &str {
        if self.label.is_empty() {
            self.name()
        } else {
            &self.label
        }
    }
    pub fn count_width(&self) -> u8 {
        self.bits.ilog2() as u8 + 1
    }

    pub fn shift_width(&self) -> u8 {
        self.count_width() + u8::from(self.signed)
    }

    pub fn library_options_unsupported(&self) -> bool {
        self.unsupported_options
            || self.kind == Kind::Multiply && self.bits > 32
            || self.kind == Kind::BitExtend && self.output_bits <= self.bits
            || self.kind == Kind::BitSelect && self.selector_bits > MAX_BIT_INDEX_BITS
    }

    pub fn can_float(&self) -> bool {
        self.kind == Kind::Input
            && (self.three_state || self.high_z || self.bidirectional == Some(true))
    }

    pub fn next_single_bit_value(&self, signal: Signal) -> Signal {
        debug_assert_eq!(self.bits, 1);
        if self.can_float() {
            return match signal {
                Signal::Z if self.avoid_active_low => Signal::Bits(1, 1),
                Signal::Z => Signal::Bits(0, 1),
                Signal::Bits(0, 1) => Signal::Bits(1, 1),
                _ => Signal::Z,
            };
        }
        Signal::Bits(u64::from(signal != Signal::Bits(1, 1)), 1)
    }

    pub fn clock_unpaced(&self) -> bool {
        self.frequency > MAX_PACED_CLOCK_HZ
    }

    pub fn clock_durations(&self) -> [f64; 2] {
        let frequency = self.frequency.max(1);
        let micros = MAX_PACED_CLOCK_HZ / frequency;
        let half_period = if micros == 0 {
            0.5 / f64::from(frequency)
        } else {
            f64::from(micros) / 1_000_000.0
        };
        let duty = f64::from(self.duty.clamp(1, 99)) / 100.0;
        [2.0 * half_period * (1.0 - duty), 2.0 * half_period * duty]
    }

    pub fn count_limit(&self) -> u64 {
        let width_mask = mask(self.bits);
        match (self.count_max as i32 as i64 as u64) & width_mask {
            0 => width_mask,
            limit => limit,
        }
    }

    pub fn active_low_driver(&self) -> bool {
        self.original_id == "DriverInvSel"
    }

    pub fn transform(&self, offset: Point) -> Point {
        let Point(x, y) = offset;
        let y = if self.mirrored { -y } else { y };
        self.pos.add(match self.rotation {
            1 => Point(y, -x),
            2 => Point(-x, -y),
            3 => Point(-y, x),
            _ => Point(x, y),
        })
    }
    pub fn channel_count(&self) -> i32 {
        1 << self.selector_bits
    }

    pub fn module_simple(&self) -> bool {
        self.module_layout.as_deref() == Some("SIMPLE")
    }

    pub fn module_chip(&self) -> bool {
        self.module
            .as_ref()
            .is_some_and(|module| match self.module_layout.as_deref() {
                Some("DIL") => true,
                None | Some("DEFAULT") => module.chip_default,
                _ => false,
            })
    }

    pub fn supports_chip_view(&self) -> bool {
        Kind::GATES.contains(&self.kind)
            || Kind::ADVANCED.contains(&self.kind) && self.kind != Kind::Tunnel
    }

    pub fn default_chip_spacing(&self) -> u16 {
        self.module
            .as_ref()
            .map_or(DEFAULT_PIN_SPACING, |module| module.package.spacing)
    }

    pub fn package(&self) -> Option<Package> {
        if self.module_chip() {
            let mut package = self.module.as_ref()?.package;
            package.spacing = self.chip_pin_spacing.unwrap_or(package.spacing);
            return Some(package);
        }
        self.primitive_chip()
            .then(|| self.primitive_package(&self.schematic_pins()))
    }

    fn primitive_chip(&self) -> bool {
        self.chip_view && self.supports_chip_view()
    }

    fn primitive_package(&self, pins: &[Pin]) -> Package {
        let inputs = pins.iter().filter(|pin| !pin.output).count();
        let rows = inputs.max(pins.len() - inputs).max(2) as u16;
        Package {
            width: 3,
            count: 2 * rows,
            spacing: self.chip_pin_spacing.unwrap_or(DEFAULT_PIN_SPACING),
        }
    }

    pub fn module_usable(&self) -> bool {
        self.module.as_ref().is_some_and(|module| {
            !module.generic
                && (self.module_simple()
                    || self.module_chip()
                    || matches!(
                        self.module_layout.as_deref(),
                        None | Some("DEFAULT" | "CUSTOM")
                    ) && module.supported_layout)
        })
    }

    pub fn pin_name(&self, pin: &Pin) -> String {
        if let Some(module) = &self.module
            && let Some(index) = pin.channel
        {
            let port = &module.ports[usize::from(index)];
            let label = if self.module_chip() {
                format!("Pin {} · {}", port.number, port.name)
            } else {
                port.name.clone()
            };
            return if port.bidirectional {
                format!("{label} · INOUT")
            } else {
                label
            };
        }
        if self.kind.shared_ram_bus() && pin.output {
            return format!("{} · INOUT", pin.name);
        }
        if pin.name == "Select" && matches!(self.kind, Kind::Mux | Kind::Demux) {
            return if self.kind == Kind::Mux {
                "Select input"
            } else {
                "Select output"
            }
            .to_owned();
        }
        if let Some(range) = pin.range {
            return format!("{} bits {}", pin.name, range.label());
        }
        pin.channel
            .map_or_else(|| pin.name.to_owned(), |i| format!("{} {i}", pin.name))
    }

    pub fn pins(&self) -> Vec<Pin> {
        let mut pins = self.schematic_pins();
        if self.primitive_chip() {
            let package = self.primitive_package(&pins);
            let mut first = 1;
            let mut last = package.count;
            for pin in &mut pins {
                let number = if pin.output {
                    let number = last;
                    last -= 1;
                    number
                } else {
                    let number = first;
                    first += 1;
                    number
                };
                pin.offset = package.offset(number);
            }
        } else if let Some((left, right)) = self.pin_layout_columns() {
            let mut rows = [0, 0];
            for pin in &mut pins {
                let on_right = self.pin_layout == PinLayout::AllRight
                    || self.pin_layout == PinLayout::Split && pin.output;
                let row = &mut rows[usize::from(on_right)];
                pin.offset = Point(if on_right { right } else { left }, *row * GRID);
                *row += 1;
            }
        }
        pins
    }

    pub fn positioned_pins(&self) -> impl Iterator<Item = (Pin, Point)> + '_ {
        self.pins().into_iter().map(|pin| {
            let point = self.transform(pin.offset);
            (pin, point)
        })
    }

    pub fn supports_pin_layout(&self) -> bool {
        if self.kind == Kind::Subcircuit {
            return self
                .module
                .as_ref()
                .is_some_and(|module| !module.ports.is_empty())
                && !self.module_chip();
        }
        let boxed = Kind::ADVANCED.contains(&self.kind)
            && !matches!(
                self.kind,
                Kind::Buffer | Kind::Driver | Kind::Splitter | Kind::Tunnel
            );
        (boxed
            || matches!(
                self.kind,
                Kind::Terminal | Kind::Keyboard | Kind::MatrixDisplay | Kind::DigitKeypad
            ))
            && self.package().is_none()
    }

    pub fn terminal_box_size(&self) -> Point {
        Point(
            (i32::from(self.terminal.columns) * 6 + 48).clamp(186, 440),
            (i32::from(self.terminal.rows) * 11 + 8).clamp(72, 330),
        )
    }

    pub fn priority_width(&self) -> u8 {
        (u8::BITS - self.bits.saturating_sub(1).leading_zeros()).max(1) as u8
    }

    pub fn pin_layout_columns(&self) -> Option<(i32, i32)> {
        if self.pin_layout == PinLayout::Default || !self.supports_pin_layout() {
            return None;
        }
        let (left, right) = match self.kind {
            Kind::Terminal => (-2 * GRID, self.terminal_box_size().0 + 2 * GRID),
            Kind::MatrixDisplay => (-2 * GRID, 100 + self.matrix.screen_size().0),
            Kind::Keyboard | Kind::DigitKeypad => (-2 * GRID, 180),
            Kind::Mos6502 => (0, 160),
            Kind::Subcircuit => (
                0,
                self.schematic_pins()
                    .iter()
                    .map(|pin| pin.offset.0)
                    .max()
                    .unwrap_or(0)
                    .max(100),
            ),
            _ => (0, 100),
        };
        Some((left, (right + GRID - 1) / GRID * GRID))
    }

    pub fn schematic_pins(&self) -> Vec<Pin> {
        let input = |x, y, name, bits| Pin {
            offset: Point(x, y),
            output: false,
            name,
            channel: None,
            range: None,
            bits,
        };
        let output = |x, y, name| Pin {
            offset: Point(x, y),
            output: true,
            name,
            channel: None,
            range: None,
            bits: Some(self.bits),
        };
        if let Some(module) = &self.module {
            let package = self.package();
            let simple = self.module_simple();
            return module
                .ports
                .iter()
                .enumerate()
                .map(|(i, port)| Pin {
                    offset: package.map_or_else(
                        || module.offset(port, simple),
                        |package| package.offset(port.number),
                    ),
                    output: port.output,
                    name: if port.bidirectional {
                        "InOut"
                    } else if port.output {
                        "Out"
                    } else {
                        "In"
                    },
                    channel: Some(i as u16),
                    range: None,
                    bits: Some(port.bits),
                })
                .collect();
        }
        if let Kind::Analog(part) = self.kind {
            let geometry = self.analog.geometry();
            return self
                .analog
                .pins(part)
                .iter()
                .enumerate()
                .map(|(i, &(default, name))| {
                    let Point(x, y) = geometry.map_or(default, |pins| pins[i]);
                    input(x, y, name, None)
                })
                .collect();
        }
        if self.kind == Kind::Tunnel {
            return vec![input(0, 0, "Net", None)];
        }
        if self.kind.display() {
            return self.display.pins(self.kind);
        }
        if self.kind == Kind::MatrixDisplay {
            return self
                .matrix
                .inputs()
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    input(
                        0,
                        index as i32 * GRID,
                        name,
                        Some(self.matrix.pin_width(index)),
                    )
                })
                .collect();
        }
        let one_bit = |x, y, name| Pin {
            bits: Some(1),
            ..output(x, y, name)
        };
        if self.kind.button() {
            let name = if self.kind == Kind::ResetButton {
                "Reset"
            } else {
                "Out"
            };
            let mut pins = vec![one_bit(0, 0, name)];
            if self.button.mode == ButtonMode::Clocked {
                pins.insert(0, input(-3 * GRID, GRID, "Clock", Some(1)));
            }
            return pins;
        }
        match self.kind {
            Kind::ParallelTerminal => {
                return vec![
                    input(0, 0, "Data", None),
                    input(0, GRID, "Clock", Some(1)),
                    input(0, 2 * GRID, "Enable", Some(1)),
                ];
            }
            Kind::PowerCheck => {
                return vec![input(0, 0, "VDD", Some(1)), input(0, GRID, "GND", Some(1))];
            }
            Kind::BusTransceiver => {
                let mut pins = vec![input(0, GRID, "OE", Some(1)), output(0, 0, "Bus")];
                pins.extend((0..self.bits).map(|bit| Pin {
                    channel: Some(u16::from(bit)),
                    ..one_bit(
                        GRID,
                        i32::from(bit) * i32::from(self.bus_spacing) * GRID,
                        "D",
                    )
                }));
                return pins;
            }
            Kind::Terminal => {
                let mut pins = Vec::new();
                if self.terminal.rx {
                    pins.push(input(0, 0, "RX", Some(1)));
                }
                if self.terminal.tx {
                    pins.push(one_bit(0, GRID, "TX"));
                }
                return pins;
            }
            Kind::Keyboard => {
                return match self.terminal.keyboard_mode {
                    KeyboardMode::Uart => vec![one_bit(7 * GRID, 0, "TX")],
                    KeyboardMode::Ps2 => vec![
                        one_bit(7 * GRID, 0, "Data"),
                        one_bit(7 * GRID, GRID, "Clock"),
                    ],
                    KeyboardMode::Matrix => vec![
                        Pin {
                            bits: Some(8),
                            ..output(7 * GRID, 0, "Columns")
                        },
                        Pin {
                            bits: Some(8),
                            ..output(7 * GRID, 2 * GRID, "Rows")
                        },
                    ],
                };
            }
            Kind::DigitKeypad => {
                return match self.keypad_mode {
                    KeypadMode::Bus => vec![Pin {
                        bits: Some(KEY_BITS),
                        ..output(7 * GRID, 0, "Keys")
                    }],
                    KeypadMode::Tone => vec![one_bit(7 * GRID, 0, "PWM")],
                };
            }
            _ => {}
        }
        if let Some(splitter) = &self.splitter {
            let Ok(ports) = &splitter.ports else {
                return Vec::new();
            };
            let side = |ranges: &[BitRange], right: bool| {
                ranges
                    .iter()
                    .enumerate()
                    .map(move |(i, &range)| Pin {
                        offset: Point(
                            i32::from(right) * GRID,
                            i as i32 * i32::from(splitter.spacing) * GRID,
                        ),
                        output: right,
                        name: if right { "Out" } else { "In" },
                        channel: Some(i as u16),
                        range: Some(range),
                        bits: Some(range.width),
                    })
                    .collect::<Vec<_>>()
            };
            let mut pins = side(&ports.inputs, false);
            pins.extend(side(&ports.outputs, true));
            return pins;
        }
        match self.kind {
            Kind::StartupReset => return vec![output(0, 0, "Reset")],
            Kind::DiodeForward | Kind::DiodeBackward => {
                let y = if self.kind == Kind::DiodeForward {
                    GRID
                } else {
                    -GRID
                };
                return vec![input(0, 0, "in", Some(1)), output(0, y, "out")];
            }
            Kind::Fuse => {
                return vec![
                    input(0, 0, "Terminal 1", Some(self.bits)),
                    input(GRID, 0, "Terminal 2", Some(self.bits)),
                ];
            }
            Kind::NoConnect => return vec![input(0, 0, "No connect", Some(self.bits))],
            Kind::RgbLed => {
                return ["R", "G", "B"]
                    .into_iter()
                    .zip([-GRID, 0, GRID])
                    .map(|(name, y)| input(0, y, name, Some(1)))
                    .collect();
            }
            Kind::PolarityLed => {
                return vec![input(0, 0, "A", Some(1)), input(0, 4 * GRID, "C", Some(1))];
            }
            Kind::LightBulb => {
                return vec![input(0, 0, "A", Some(1)), input(0, 2 * GRID, "B", Some(1))];
            }
            _ => {}
        }
        if self.kind.source() {
            return vec![output(0, 0, "Out")];
        }
        if self.kind.sink() {
            return vec![input(
                0,
                0,
                "In",
                (!matches!(self.kind, Kind::Probe | Kind::Led)).then_some(self.bits),
            )];
        }
        let flag = Some(1);
        let data = Some(self.bits);
        let right = 3 * GRID;
        let inverted_x = |bit: u8| {
            if self.async_invert & (1 << bit) != 0 {
                -GRID
            } else {
                0
            }
        };
        match self.kind {
            Kind::PropagationDelay => {
                return vec![input(0, 0, "in", data), output(2 * GRID, 0, "out")];
            }
            Kind::Prng => {
                return vec![
                    input(0, 0, "S", data),
                    input(0, GRID, "se", flag),
                    input(0, 3 * GRID, "ne", flag),
                    input(0, 4 * GRID, "C", flag),
                    output(right, 2 * GRID, "R"),
                ];
            }
            Kind::Buffer => return vec![input(0, 0, "In", data), output(2 * GRID, 0, "Out")],
            Kind::DelayedBuffer => {
                return vec![
                    input(0, 0, "D", data),
                    input(0, GRID, "Clock", flag),
                    output(right, 0, "Q"),
                ];
            }
            Kind::DLatch => {
                return vec![
                    input(0, 0, "D", data),
                    input(0, 2 * GRID, "Enable", flag),
                    output(right, GRID, "Q"),
                ];
            }
            Kind::SrLatch => {
                return vec![
                    input(inverted_x(0), 0, "S", flag),
                    input(inverted_x(1), GRID, "R", flag),
                    output(right, 0, "Q"),
                    output(right, GRID, "¬Q"),
                ];
            }
            Kind::SrFlipFlop | Kind::JkAsync => {
                let mut pins: Vec<_> = self
                    .kind
                    .inverted_pin_names()
                    .iter()
                    .enumerate()
                    .map(|(row, &name)| input(inverted_x(row as u8), row as i32 * GRID, name, flag))
                    .collect();
                pins.extend([output(right, 0, "Q"), output(right, GRID, "¬Q")]);
                return pins;
            }
            Kind::JkFlipFlop => {
                return vec![
                    input(inverted_x(0), 0, "J", flag),
                    input(inverted_x(1), GRID, "Clock", flag),
                    input(inverted_x(2), 2 * GRID, "K", flag),
                    output(right, 0, "Q"),
                    output(right, GRID, "¬Q"),
                ];
            }
            Kind::TFlipFlop => {
                let mut pins = Vec::with_capacity(4);
                if self.with_enable {
                    pins.push(input(inverted_x(0), 0, "T", flag));
                }
                pins.push(input(
                    inverted_x(1),
                    if self.with_enable { GRID } else { 0 },
                    "Clock",
                    flag,
                ));
                pins.extend([output(right, 0, "Q"), output(right, GRID, "¬Q")]);
                return pins;
            }
            Kind::ShiftRegister => {
                return vec![
                    input(0, 0, "Serial in", flag),
                    input(0, GRID, "Clock", flag),
                    input(0, 2 * GRID, "Enable", flag),
                    input(0, 3 * GRID, "Clear", flag),
                    output(right, 0, "Q"),
                ];
            }
            Kind::RegisterBank => {
                let address = Some(self.address_bits);
                return vec![
                    input(0, 0, "Data in", data),
                    input(0, GRID, "Write enable", flag),
                    input(0, 2 * GRID, "Write address", address),
                    input(0, 3 * GRID, "Clock", flag),
                    input(0, 4 * GRID, "Read address A", address),
                    input(0, 5 * GRID, "Read address B", address),
                    output(4 * GRID, 0, "Data A"),
                    output(4 * GRID, GRID, "Data B"),
                ];
            }
            _ => {}
        }
        if self.kind == Kind::Dff {
            return vec![
                input(0, 0, "D", Some(self.bits)),
                input(inverted_x(1), GRID, "Clock", Some(1)),
                output(3 * GRID, 0, "Q"),
                output(3 * GRID, 2 * GRID, "¬Q"),
            ];
        }
        if self.kind == Kind::DffAsync {
            let x = |i: u8| {
                if self.async_invert & (1 << i) == 0 {
                    0
                } else {
                    -GRID
                }
            };
            return vec![
                input(x(0), 0, "Set", Some(1)),
                input(x(1), GRID, "D", Some(self.bits)),
                input(x(2), 2 * GRID, "Clock", Some(1)),
                input(x(3), 3 * GRID, "Clear", Some(1)),
                output(3 * GRID, 0, "Q"),
                output(3 * GRID, GRID, "¬Q"),
            ];
        }
        if self.kind == Kind::Register {
            return vec![
                input(0, 0, "D", data),
                input(inverted_x(1), GRID, "Clock", Some(1)),
                input(0, 2 * GRID, "Enable", Some(1)),
                output(3 * GRID, GRID, "Q"),
            ];
        }
        if matches!(self.kind, Kind::Add | Kind::Subtract) {
            let add = self.kind == Kind::Add;
            return vec![
                input(0, 0, "A", data),
                input(0, GRID, "B", data),
                input(
                    0,
                    2 * GRID,
                    if add { "Carry in" } else { "Borrow in" },
                    Some(1),
                ),
                output(3 * GRID, 0, if add { "Sum" } else { "Difference" }),
                Pin {
                    bits: Some(1),
                    ..output(3 * GRID, GRID, if add { "Carry out" } else { "Borrow out" })
                },
            ];
        }
        match self.kind {
            Kind::Multiply => {
                return vec![
                    input(0, 0, "A", data),
                    input(0, 2 * GRID, "B", data),
                    Pin {
                        bits: Some((self.bits * 2).min(64)),
                        ..output(right, GRID, "Product")
                    },
                ];
            }
            Kind::Compare => {
                let mut pins = vec![input(0, 0, "A", data), input(0, GRID, "B", data)];
                pins.extend(
                    [">", "=", "<"]
                        .into_iter()
                        .enumerate()
                        .map(|(row, name)| Pin {
                            bits: flag,
                            ..output(right, row as i32 * GRID, name)
                        }),
                );
                return pins;
            }
            Kind::Counter | Kind::CounterPreset => {
                let mut pins = vec![
                    input(0, 0, "Enable", flag),
                    input(inverted_x(1), GRID, "Clock", flag),
                ];
                if self.kind == Kind::CounterPreset {
                    pins.extend([
                        input(0, 2 * GRID, "Down", flag),
                        input(0, 3 * GRID, "Data", data),
                        input(0, 4 * GRID, "Load", flag),
                    ]);
                }
                pins.push(input(0, pins.len() as i32 * GRID, "Clear", flag));
                pins.extend([
                    output(right, 0, "Count"),
                    Pin {
                        bits: flag,
                        ..output(right, GRID, "Overflow")
                    },
                ]);
                return pins;
            }
            Kind::Negate | Kind::BitCount | Kind::BitExtend => {
                let width = match self.kind {
                    Kind::BitCount => self.count_width(),
                    Kind::BitExtend => self.output_bits,
                    _ => self.bits,
                };
                return vec![
                    input(0, 0, "In", data),
                    Pin {
                        bits: Some(width),
                        ..output(right, 0, "Out")
                    },
                ];
            }
            Kind::BitSelect => {
                return vec![
                    input(
                        0,
                        0,
                        "Data",
                        Some(1 << self.selector_bits.min(MAX_BIT_INDEX_BITS)),
                    ),
                    input(
                        GRID,
                        if self.flip_selector { -GRID } else { GRID },
                        "Select",
                        Some(self.selector_bits),
                    ),
                    Pin {
                        bits: flag,
                        ..output(2 * GRID, 0, "Bit")
                    },
                ];
            }
            Kind::Shift => {
                return vec![
                    input(0, 0, "Data", data),
                    input(0, 2 * GRID, "Shift", Some(self.shift_width())),
                    output(right, GRID, "Out"),
                ];
            }
            Kind::PinPriorityEncoder => {
                let mut pins: Vec<_> = (0..self.channel_count())
                    .map(|row| Pin {
                        channel: Some(row as u16),
                        ..input(0, row * GRID, "In", flag)
                    })
                    .collect();
                pins.extend([
                    Pin {
                        bits: Some(self.selector_bits),
                        ..output(4 * GRID, 0, "num")
                    },
                    one_bit(4 * GRID, GRID, "any"),
                ]);
                return pins;
            }
            Kind::DigitalDivide => {
                return vec![
                    input(0, 0, "a", data),
                    input(0, GRID, "b", data),
                    output(right, 0, "q"),
                    output(right, GRID, "r"),
                ];
            }
            Kind::PriorityEncoder => {
                return vec![
                    input(0, 0, "Data", data),
                    input(0, 2 * GRID, "Enable", flag),
                    Pin {
                        bits: Some(self.priority_width()),
                        ..output(5 * GRID, 0, "Index")
                    },
                    one_bit(5 * GRID, 2 * GRID, "Valid"),
                ];
            }
            Kind::Divide => {
                return vec![
                    input(0, 0, "Dividend", data),
                    input(0, 2 * GRID, "Divisor", data),
                    output(5 * GRID, 0, "Quotient"),
                    output(5 * GRID, GRID, "Remainder"),
                    one_bit(5 * GRID, 2 * GRID, "Div 0"),
                ];
            }
            Kind::Sram => {
                return vec![
                    input(0, 0, "Address", Some(self.address_bits)),
                    input(0, GRID, "D IN", data),
                    input(0, 2 * GRID, "CS#", flag),
                    input(0, 3 * GRID, "OE#", flag),
                    input(0, 4 * GRID, "WE#", flag),
                    output(5 * GRID, GRID, "D OUT"),
                ];
            }
            Kind::SdCard => {
                return vec![
                    input(0, 0, "SCK", flag),
                    input(0, GRID, "MOSI", flag),
                    input(0, 2 * GRID, "CS#", flag),
                    one_bit(5 * GRID, GRID, "MISO"),
                ];
            }
            Kind::Mos6502 => {
                let right = 8 * GRID;
                return vec![
                    input(0, 0, "PHI2", flag),
                    input(0, GRID, "RESET#", flag),
                    input(0, 2 * GRID, "RDY", flag),
                    input(0, 3 * GRID, "IRQ#", flag),
                    input(0, 4 * GRID, "NMI#", flag),
                    input(0, 5 * GRID, "SO#", flag),
                    input(0, 6 * GRID, "D IN", Some(8)),
                    Pin {
                        bits: Some(16),
                        ..output(right, 0, "A")
                    },
                    one_bit(right, 2 * GRID, "R/W"),
                    one_bit(right, 4 * GRID, "SYNC"),
                    Pin {
                        bits: Some(8),
                        ..output(right, 6 * GRID, "D OUT")
                    },
                ];
            }
            Kind::RomDual => {
                let address = Some(self.address_bits);
                return vec![
                    input(0, 0, "A1", address),
                    input(0, GRID, "s1", flag),
                    input(0, 2 * GRID, "A2", address),
                    input(0, 3 * GRID, "s2", flag),
                    output(right, 0, "D1"),
                    output(right, GRID, "D2"),
                ];
            }
            Kind::LookupTable => {
                let mut pins: Vec<_> = (0..self.address_bits)
                    .map(|row| Pin {
                        channel: Some(u16::from(row)),
                        ..input(
                            0,
                            (i32::from(row)
                                + i32::from(
                                    self.address_bits.is_multiple_of(2)
                                        && row >= self.address_bits / 2,
                                ))
                                * GRID,
                            "In",
                            flag,
                        )
                    })
                    .collect();
                pins.push(output(
                    right,
                    i32::from(self.address_bits / 2) * GRID,
                    "out",
                ));
                return pins;
            }
            kind if kind.imported_ram() => {
                let address = Some(self.address_bits);
                let row = |y, name, width| input(0, y * GRID, name, width);
                let out = |y, name| output(right, y * GRID, name);
                return match kind {
                    Kind::RamAsync => vec![
                        row(0, "A", address),
                        row(1, "D", data),
                        row(2, "we", flag),
                        out(1, "Q"),
                    ],
                    Kind::RamDual => vec![
                        row(0, "A", address),
                        row(1, "Din", data),
                        row(2, "str", flag),
                        row(3, "C", flag),
                        row(4, "ld", flag),
                        out(2, "D"),
                    ],
                    Kind::RamBlock => vec![
                        row(0, "A", address),
                        row(1, "Din", data),
                        row(3, "str", flag),
                        row(4, "C", flag),
                        out(2, "D"),
                    ],
                    Kind::RamDualAccess => vec![
                        row(0, "str", flag),
                        row(1, "C", flag),
                        row(2, "ld", flag),
                        row(3, "1A", address),
                        row(4, "1Din", data),
                        row(5, "2A", address),
                        out(0, "1D"),
                        out(1, "2D"),
                    ],
                    Kind::RamSingle => vec![
                        row(0, "A", address),
                        row(1, "str", flag),
                        row(3, "C", flag),
                        row(4, "ld", flag),
                        out(2, "D"),
                    ],
                    Kind::RamSelected | Kind::Eeprom => vec![
                        input(inverted_x(0), 0, "A", address),
                        input(inverted_x(1), GRID, "CS", flag),
                        input(inverted_x(2), 3 * GRID, "WE", flag),
                        input(inverted_x(3), 4 * GRID, "OE", flag),
                        out(2, "D"),
                    ],
                    _ => unreachable!(),
                };
            }
            Kind::Rom => {
                return vec![
                    input(0, 0, "Address", Some(self.address_bits)),
                    input(0, 2 * GRID, "Select", flag),
                    output(right, GRID, "Data"),
                ];
            }
            Kind::Driver => {
                return vec![
                    input(-GRID, 0, "In", data),
                    input(
                        0,
                        if self.flip_selector { GRID } else { -GRID },
                        "Select",
                        flag,
                    ),
                    output(GRID * (1 + i32::from(self.invert_output)), 0, "Out"),
                ];
            }
            _ => {}
        }
        if self.kind.has_selector() {
            let count = self.channel_count();
            let center = count / 2 * GRID;
            let selector_row = if self.kind == Kind::Decoder && count > 2 {
                count - 1
            } else {
                count
            };
            let selector = input(
                GRID,
                if self.flip_selector {
                    0
                } else {
                    selector_row * GRID
                },
                "Select",
                Some(self.selector_bits),
            );
            let row = |i| if count == 2 { i * 2 * GRID } else { i * GRID };
            let channel = |i| Some(i as u16);
            if self.kind == Kind::Mux {
                return std::iter::once(selector)
                    .chain((0..count).map(|i| Pin {
                        channel: channel(i),
                        ..input(0, row(i), "In", data)
                    }))
                    .chain([output(2 * GRID, center, "Out")])
                    .collect();
            }
            let input_data = (self.kind == Kind::Demux).then(|| input(0, center, "In", data));
            return std::iter::once(selector)
                .chain(input_data)
                .chain((0..count).map(|i| Pin {
                    channel: channel(i),
                    bits: if self.kind == Kind::Decoder {
                        Some(1)
                    } else {
                        data
                    },
                    ..output(2 * GRID, row(i), "Out")
                }))
                .collect();
        }
        if self.kind == Kind::Not {
            return vec![
                input(0, 0, "In", Some(self.bits)),
                output((2 + i32::from(self.wide)) * GRID, 0, "Out"),
            ];
        }
        if self.kind.fan_in() {
            let n = i32::from(self.inputs);
            let pins = (0..n).map(|i| {
                let gap = i32::from(n % 2 == 0 && i >= n / 2);
                input(inverted_x(i as u8), (i + gap) * GRID, "In", Some(self.bits))
            });
            let width = 3 + i32::from(self.wide) + i32::from(self.kind.inverted());
            return pins
                .chain([output(width * GRID, n / 2 * GRID, "Out")])
                .collect();
        }
        Vec::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wire(pub Point, pub Point);

impl Wire {
    pub fn contains(self, p: Point) -> bool {
        let Point(x, y) = self.1.sub(self.0);
        let Point(px, py) = p.sub(self.0);
        i64::from(x) * i64::from(py) == i64::from(y) * i64::from(px)
            && (x.min(0)..=x.max(0)).contains(&px)
            && (y.min(0)..=y.max(0)).contains(&py)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Circuit {
    pub analog: Option<AnalogSettings>,
    pub nodes: Vec<Node>,
    pub wires: Vec<Wire>,
    raw_children: Vec<String>,
}

/// An inverse edit stores only the portions of a design that changed.
pub(crate) struct CircuitEdit {
    nodes: Option<Splice<Node>>,
    wires: Option<Splice<Wire>>,
    raw_children: Option<Splice<String>>,
    analog: Option<Option<AnalogSettings>>,
}

struct Splice<T> {
    start: usize,
    replaced: usize,
    values: Vec<T>,
}

impl<T: PartialEq> Splice<T> {
    fn between(mut previous: Vec<T>, current: &[T]) -> Option<Self> {
        let start = previous
            .iter()
            .zip(current)
            .take_while(|(a, b)| a == b)
            .count();
        if start == previous.len() && start == current.len() {
            return None;
        }
        let suffix = previous[start..]
            .iter()
            .rev()
            .zip(current[start..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let end = previous.len() - suffix;
        let mut values = Vec::with_capacity(end - start);
        values.extend(previous.drain(start..end));
        Some(Self {
            start,
            replaced: current.len() - suffix - start,
            values,
        })
    }

    fn apply(self, current: &mut Vec<T>) -> Self {
        let replaced = self.values.len();
        let values = current
            .splice(self.start..self.start + self.replaced, self.values)
            .collect();
        Self {
            start: self.start,
            replaced,
            values,
        }
    }
}

impl CircuitEdit {
    pub(crate) fn between(previous: Circuit, current: &Circuit) -> Option<Self> {
        let nodes = Splice::between(previous.nodes, &current.nodes);
        let wires = Splice::between(previous.wires, &current.wires);
        let raw_children = Splice::between(previous.raw_children, &current.raw_children);
        let analog = (previous.analog != current.analog).then_some(previous.analog);
        (nodes.is_some() || wires.is_some() || raw_children.is_some() || analog.is_some())
            .then_some(Self {
                nodes,
                wires,
                raw_children,
                analog,
            })
    }

    pub(crate) fn node(index: usize, previous: Node) -> Self {
        Self {
            nodes: Some(Splice {
                start: index,
                replaced: 1,
                values: vec![previous],
            }),
            wires: None,
            raw_children: None,
            analog: None,
        }
    }

    pub(crate) fn apply(self, circuit: &mut Circuit) -> Self {
        Self {
            nodes: self.nodes.map(|change| change.apply(&mut circuit.nodes)),
            wires: self.wires.map(|change| change.apply(&mut circuit.wires)),
            raw_children: self
                .raw_children
                .map(|change| change.apply(&mut circuit.raw_children)),
            analog: self
                .analog
                .map(|previous| std::mem::replace(&mut circuit.analog, previous)),
        }
    }

    pub(crate) fn node_positions(&self, len: usize) -> (usize, usize, usize) {
        match &self.nodes {
            Some(change) if change.replaced != change.values.len() => (
                len - change.replaced + change.values.len(),
                change.start,
                len - change.start - change.replaced,
            ),
            _ => (len, len, 0),
        }
    }

    pub(crate) fn changes_wires(&self) -> bool {
        self.wires.is_some()
    }
}

impl Circuit {
    pub fn half_adder() -> Self {
        let mut nodes = vec![
            Node::new(Kind::Input, Point(0, 0), "A"),
            Node::new(Kind::Input, Point(0, 160), "B"),
            Node::new(Kind::Xor, Point(200, 0), ""),
            Node::new(Kind::And, Point(200, 120), ""),
            Node::new(Kind::Output, Point(380, 20), "SUM"),
            Node::new(Kind::Output, Point(380, 140), "CARRY"),
        ];
        nodes[0].initial = 1;
        let wires = [
            ((0, 0), (60, 0)),
            ((60, 0), (200, 0)),
            ((60, 0), (60, 120)),
            ((60, 120), (200, 120)),
            ((0, 160), (120, 160)),
            ((120, 160), (200, 160)),
            ((120, 160), (120, 40)),
            ((120, 40), (200, 40)),
            ((260, 20), (380, 20)),
            ((260, 140), (380, 140)),
        ]
        .map(|((ax, ay), (bx, by))| Wire(Point(ax, ay), Point(bx, by)))
        .into();
        Self {
            nodes,
            wires,
            analog: None,
            raw_children: Vec::new(),
        }
    }

    pub fn wire_path(&mut self, path: &[Point]) {
        for &point in path {
            let mut additions = Vec::new();
            self.wires.retain(|wire| {
                if point != wire.0 && point != wire.1 && wire.contains(point) {
                    additions.push(Wire(wire.0, point));
                    additions.push(Wire(point, wire.1));
                    false
                } else {
                    true
                }
            });
            self.wires.extend(additions);
        }
        for pair in path.windows(2) {
            let wire = Wire(pair[0], pair[1]);
            if wire.0 != wire.1
                && !self
                    .wires
                    .iter()
                    .any(|w| *w == wire || *w == Wire(wire.1, wire.0))
            {
                self.wires.push(wire);
            }
        }
    }

    pub fn set_node(&mut self, index: usize, replacement: Node) {
        let old = &self.nodes[index];
        let new_pins = replacement.pins();
        let mut remap = HashMap::new();
        for (i, pin) in old.pins().into_iter().enumerate() {
            let old_point = old.transform(pin.offset);
            let same = if old.kind.fan_in() && !pin.output {
                new_pins.get(i).filter(|p| !p.output)
            } else {
                new_pins
                    .iter()
                    .find(|p| (p.name, p.output, p.channel) == (pin.name, pin.output, pin.channel))
            };
            if let Some(next) = same {
                let new_point = replacement.transform(next.offset);
                if old_point != new_point {
                    remap.insert(old_point, new_point);
                }
            } else if (old.kind == Kind::TFlipFlop && pin.name == "T"
                || old.kind == Kind::MatrixDisplay)
                && new_pins
                    .iter()
                    .any(|pin| replacement.transform(pin.offset) == old_point)
            {
                // Leave the old wire short of a different pin that takes its place.
                remap.insert(old_point, old.transform(pin.offset.add(Point(-GRID, 0))));
            }
        }
        if !remap.is_empty() {
            for Wire(a, b) in &mut self.wires {
                *a = remap.get(a).copied().unwrap_or(*a);
                *b = remap.get(b).copied().unwrap_or(*b);
            }
            self.wires.retain(|w| w.0 != w.1);
        }
        self.nodes[index] = replacement;
    }

    pub fn move_node(&mut self, index: usize, pos: Point, rotation: u8) {
        let mut node = self.nodes[index].clone();
        node.pos = pos;
        node.rotation = rotation;
        self.set_node(index, node);
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        Loader::new(path).circuit(path)
    }

    pub fn from_xml(xml: &str) -> Result<Self, String> {
        let tree = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
        let root = tree.root_element();
        if !root.has_tag_name("circuit") {
            return Err("This file is not a Digital circuit.".into());
        }
        let mut circuit = Self::default();
        for item in root.children().filter(roxmltree::Node::is_element) {
            match item.tag_name().name() {
                "visualElements" => {
                    for element in item.children().filter(roxmltree::Node::is_element) {
                        let id = child(element, "elementName")
                            .and_then(|n| n.text())
                            .ok_or("A component is missing its type.")?;
                        let pos = point(child(element, "pos"))?;
                        let mut node = Node::new(Kind::from_id(id), pos, "");
                        node.original_id = id.into();
                        if id == "DipSwitch" {
                            node.bits = 1;
                        }
                        let mut splitter = node.splitter.take();
                        let mut analog_geometry = None;
                        if let Some(attrs) = child(element, "elementAttributes") {
                            for entry in attrs.children().filter(roxmltree::Node::is_element) {
                                let mut fields =
                                    entry.children().filter(roxmltree::Node::is_element);
                                if let (Some(key), Some(value)) =
                                    (fields.next().and_then(|n| n.text()), fields.next())
                                {
                                    let value = resolve_reference(value).ok_or_else(|| {
                                        format!("Could not resolve the {key} property on {id}.")
                                    })?;
                                    let value_text = value.text().unwrap_or_default();
                                    match key {
                                        "Input Splitting" | "Output Splitting"
                                        | "splitterSpreading"
                                            if splitter.is_some() =>
                                        {
                                            let spec = splitter.as_mut().unwrap();
                                            match key {
                                                "Input Splitting" => {
                                                    spec.inputs = value_text.into()
                                                }
                                                "Output Splitting" => {
                                                    spec.outputs = value_text.into()
                                                }
                                                _ => {
                                                    spec.spacing = value_text
                                                        .parse::<i32>()
                                                        .unwrap_or(1)
                                                        .clamp(1, 20)
                                                        as u8
                                                }
                                            }
                                        }
                                        "NetName" if node.kind == Kind::Tunnel => {
                                            node.label = value_text.into()
                                        }
                                        "Size" if node.kind.display() => {
                                            node.display.size =
                                                value_text.parse::<u8>().unwrap_or(1).min(5)
                                        }
                                        "commonCathode" if node.kind == Kind::SevenSegment => {
                                            node.display.common = value_text == "true"
                                        }
                                        "commonConnectionType"
                                            if node.kind == Kind::SevenSegment =>
                                        {
                                            node.display.anode = value_text == "anode"
                                        }
                                        "Color" if node.kind.light_color() => {
                                            node.display.color = DisplaySettings::read_color(value)
                                        }
                                        "intFormat" if node.kind.number_format() => {
                                            if let Some(format) = NumberFormat::ALL
                                                .into_iter()
                                                .find(|format| format.xml() == value_text)
                                            {
                                                node.number_format = format;
                                            } else {
                                                node.raw_attributes
                                                    .insert(key.into(), xml[value.range()].into());
                                            }
                                        }
                                        "dipDefault" if id == "DipSwitch" => {
                                            node.initial = u64::from(value_text == "true");
                                        }
                                        "shapeType" if node.kind == Kind::Subcircuit => {
                                            node.module_layout = Some(value_text.into());
                                        }
                                        "logicraftBuiltinChip"
                                            if node.kind == Kind::Subcircuit
                                                && value_text == "true" =>
                                        {
                                            node.module = crate::chips::find(id)
                                                .map(crate::chips::definition);
                                        }
                                        PIN_SPACING_KEY
                                            if node.kind == Kind::Subcircuit
                                                || node.supports_chip_view() =>
                                        {
                                            node.chip_pin_spacing = parse_pin_spacing(value_text);
                                        }
                                        "logicraftChip" if node.supports_chip_view() => {
                                            node.chip_view = value_text == "true";
                                        }
                                        "pinNumber" if node.kind.public_port() => {
                                            node.pin_number =
                                                value_text.trim().parse::<u16>().ok().filter(
                                                    |&n| (1..=MAX_PACKAGE_PINS).contains(&n),
                                                );
                                            if node.pin_number.is_none() {
                                                node.raw_attributes
                                                    .insert(key.into(), xml[value.range()].into());
                                            }
                                        }
                                        "inverterConfig"
                                            if node.kind.fan_in()
                                                || !node.kind.inverted_pin_names().is_empty() =>
                                        {
                                            for pin in
                                                value.children().filter(roxmltree::Node::is_element)
                                            {
                                                let name = pin.text().unwrap_or_default();
                                                let index = if node.kind.fan_in() {
                                                    name.strip_prefix("In_")
                                                        .and_then(|number| {
                                                            number.parse::<usize>().ok()
                                                        })
                                                        .filter(|number| (1..=62).contains(number))
                                                        .map(|number| number - 1)
                                                } else {
                                                    node.kind.inverted_pin_names().iter().position(
                                                        |&pin| !pin.is_empty() && pin == name,
                                                    )
                                                };
                                                if let Some(index) = index {
                                                    node.async_invert |= 1 << index;
                                                } else {
                                                    node.unsupported_options = true;
                                                    node.raw_attributes.insert(
                                                        key.into(),
                                                        xml[value.range()].into(),
                                                    );
                                                }
                                            }
                                        }
                                        "withEnable" if node.kind == Kind::TFlipFlop => {
                                            node.with_enable = value_text != "false";
                                        }
                                        "Label"
                                            if !matches!(node.kind, Kind::Note | Kind::Tunnel) =>
                                        {
                                            node.label = value_text.into()
                                        }
                                        "Description" if node.kind == Kind::Note => {
                                            node.label = value_text.into()
                                        }
                                        "rotation" => {
                                            node.rotation = value
                                                .attribute("rotation")
                                                .and_then(|v| v.parse::<u8>().ok())
                                                .unwrap_or(0)
                                                % 4
                                        }
                                        "Bits" if node.kind == Kind::DigitKeypad => {}
                                        "Bits" if node.kind.width_editable() => {
                                            node.bits =
                                                value_text.parse::<u8>().unwrap_or(1).clamp(1, 64)
                                        }
                                        "inputBits" if node.kind == Kind::BitExtend => {
                                            node.bits =
                                                value_text.parse::<u8>().unwrap_or(8).clamp(1, 64);
                                        }
                                        "outputBits" if node.kind == Kind::BitExtend => {
                                            node.output_bits =
                                                value_text.parse::<u8>().unwrap_or(16).clamp(1, 64);
                                        }
                                        "direction" if node.kind == Kind::Shift => {
                                            node.shift_right = value_text == "right";
                                        }
                                        "barrelSigned" if node.kind == Kind::Shift => {
                                            node.signed = value_text == "true";
                                        }
                                        "barrelShifterMode" if node.kind == Kind::Shift => {
                                            node.shift_mode = match value_text {
                                                "arithmetic" => ShiftMode::Arithmetic,
                                                "rotate" => ShiftMode::Rotate,
                                                _ => ShiftMode::Logical,
                                            };
                                        }
                                        "remainderPositive" if node.kind == Kind::DigitalDivide => {
                                            node.remainder_positive = value_text == "true";
                                        }
                                        "Signed" if node.kind.signed_arithmetic() => {
                                            node.signed = value_text == "true";
                                        }
                                        "maxValue" if node.kind == Kind::CounterPreset => {
                                            node.count_max =
                                                value_text.parse::<i32>().unwrap_or(0) as u32;
                                        }
                                        "AddrBits"
                                            if node.kind.writable_memory()
                                                || matches!(
                                                    node.kind,
                                                    Kind::Rom | Kind::RomDual
                                                ) =>
                                        {
                                            node.address_bits = value_text
                                                .parse::<u8>()
                                                .unwrap_or(2)
                                                .clamp(1, MAX_ADDRESS_BITS);
                                        }
                                        "logicraftSdImage" if node.kind == Kind::SdCard => {
                                            node.sd_card.image = value_text.into();
                                        }
                                        "logicraftSdSizeMiB" if node.kind == Kind::SdCard => {
                                            node.sd_card.size_mib = value_text
                                                .parse::<u32>()
                                                .unwrap_or(SdSettings::default().size_mib)
                                                .clamp(1, MAX_SIZE_MIB);
                                        }
                                        "logicraftPinLayout" => {
                                            node.pin_layout = PinLayout::ALL
                                                .into_iter()
                                                .find(|layout| layout.id() == value_text)
                                                .unwrap_or_default();
                                        }
                                        "Data" if node.kind.read_only_memory() => {
                                            match RomImage::from_xml(value) {
                                                Ok(image) => node.rom = Some(Arc::new(image)),
                                                Err(_) => {
                                                    node.unsupported_options = true;
                                                    node.raw_attributes.insert(
                                                        key.into(),
                                                        xml[value.range()].into(),
                                                    );
                                                }
                                            }
                                        }
                                        "Data" if node.kind == Kind::Eeprom => {
                                            node.ram_image =
                                                Some(Arc::new(RomImage::from_xml(value)?));
                                        }
                                        "splitterSpreading"
                                            if node.kind == Kind::BusTransceiver =>
                                        {
                                            node.bus_spacing =
                                                value_text.parse::<u8>().unwrap_or(1).clamp(1, 16);
                                        }
                                        "termWidth" if node.kind == Kind::ParallelTerminal => {
                                            node.terminal.columns = value_text
                                                .parse::<u8>()
                                                .unwrap_or(node.terminal.columns)
                                                .clamp(
                                                    *crate::terminal::COLUMNS.start(),
                                                    *crate::terminal::COLUMNS.end(),
                                                );
                                        }
                                        "termHeight" if node.kind == Kind::ParallelTerminal => {
                                            node.terminal.rows = value_text
                                                .parse::<u8>()
                                                .unwrap_or(node.terminal.rows)
                                                .clamp(
                                                    *crate::terminal::ROWS.start(),
                                                    *crate::terminal::ROWS.end(),
                                                );
                                        }
                                        "logicraftRamData" if node.kind.writable_memory() => {
                                            match RomImage::from_xml(value) {
                                                Ok(image) => node.ram_image = Some(Arc::new(image)),
                                                Err(_) => {
                                                    node.unsupported_options = true;
                                                    node.raw_attributes.insert(
                                                        key.into(),
                                                        xml[value.range()].into(),
                                                    );
                                                }
                                            }
                                        }
                                        "autoReload"
                                            if matches!(node.kind, Kind::Rom | Kind::RomDual) =>
                                        {
                                            node.unsupported_options |= value_text == "true";
                                            node.raw_attributes
                                                .insert(key.into(), xml[value.range()].into());
                                        }
                                        "blown" if node.kind.can_blow() => {
                                            node.initial = u64::from(value_text == "true");
                                        }
                                        "invertOutput" if node.kind == Kind::StartupReset => {
                                            node.invert_output = value_text == "true";
                                        }
                                        "Inputs" if node.kind == Kind::LookupTable => {
                                            node.address_bits =
                                                value_text.parse::<u8>().unwrap_or(2).clamp(2, 20);
                                        }
                                        "invertDriverOutput" if node.kind == Kind::Driver => {
                                            node.invert_output = value_text == "true";
                                        }
                                        "Inputs" if node.kind.fan_in() => {
                                            node.inputs =
                                                value_text.parse::<u8>().unwrap_or(2).clamp(2, 62)
                                        }
                                        "Default"
                                            if node.kind.initial_storage_value()
                                                || node.kind == Kind::Demux =>
                                        {
                                            node.initial = number(value_text).unwrap_or(0)
                                        }
                                        "Value" if node.kind == Kind::Constant => {
                                            node.initial = number(value_text).unwrap_or(1)
                                        }
                                        "Selector Bits"
                                            if node.kind.has_selector()
                                                || matches!(
                                                    node.kind,
                                                    Kind::BitSelect | Kind::PinPriorityEncoder
                                                ) =>
                                        {
                                            node.selector_bits = value_text
                                                .parse::<u8>()
                                                .unwrap_or(1)
                                                .clamp(1, MAX_SELECTOR_BITS);
                                        }
                                        "flipSelPos"
                                            if node.kind.has_selector()
                                                || matches!(
                                                    node.kind,
                                                    Kind::Driver | Kind::BitSelect
                                                ) =>
                                        {
                                            node.flip_selector = value_text == "true"
                                        }
                                        "InDefault"
                                            if matches!(
                                                node.kind,
                                                Kind::Input | Kind::DipSwitch
                                            ) =>
                                        {
                                            node.initial =
                                                value.attribute("v").and_then(number).unwrap_or(0);
                                            node.high_z = value.attribute("z") == Some("true");
                                        }
                                        "logicraftInOut" if node.kind == Kind::Input => {
                                            node.bidirectional = match value_text {
                                                "true" => Some(true),
                                                "false" => Some(false),
                                                _ => None,
                                            };
                                        }
                                        "isHighZ" if node.kind == Kind::Input => {
                                            node.three_state = value_text == "true"
                                        }
                                        "avoidActiveLow" if node.kind == Kind::Input => {
                                            node.avoid_active_low = value_text == "true"
                                        }
                                        "Frequency" if node.kind == Kind::Clock => {
                                            node.frequency =
                                                value_text.parse::<i32>().unwrap_or(1).max(1) as u32
                                        }
                                        "logicraftDuty" if node.kind == Kind::Clock => {
                                            node.duty =
                                                value_text.parse::<u8>().unwrap_or(50).clamp(1, 99);
                                        }
                                        "delayTime" if node.kind == Kind::PropagationDelay => {
                                            node.delay_cycles =
                                                value_text.parse::<u16>().unwrap_or(1).clamp(1, 20);
                                        }
                                        "logicraftDelayCycles"
                                            if node.kind == Kind::DelayedBuffer =>
                                        {
                                            node.delay_cycles = value_text
                                                .parse::<i32>()
                                                .unwrap_or(1)
                                                .clamp(1, i32::from(MAX_DELAY_CYCLES))
                                                as u16;
                                        }
                                        "logicraftVolume" if node.kind == Kind::Speaker => {
                                            node.volume =
                                                value_text.parse::<u8>().unwrap_or(50).min(100);
                                        }
                                        "logicraftSpeakerBuffer" if node.kind == Kind::Speaker => {
                                            node.speaker_buffer_ms = value_text
                                                .parse::<u16>()
                                                .unwrap_or(DEFAULT_SPEAKER_BUFFER_MS)
                                                .clamp(
                                                    *SPEAKER_BUFFER_MS.start(),
                                                    *SPEAKER_BUFFER_MS.end(),
                                                );
                                        }
                                        "logicraftMatrixWidth"
                                            if node.kind == Kind::MatrixDisplay =>
                                        {
                                            node.matrix.width = value_text
                                                .parse::<u16>()
                                                .unwrap_or(node.matrix.width)
                                                .clamp(1, MAX_MATRIX_SIZE);
                                        }
                                        "logicraftMatrixHeight"
                                            if node.kind == Kind::MatrixDisplay =>
                                        {
                                            node.matrix.height = value_text
                                                .parse::<u16>()
                                                .unwrap_or(node.matrix.height)
                                                .clamp(1, MAX_MATRIX_SIZE);
                                        }
                                        "logicraftMatrixDepth"
                                            if node.kind == Kind::MatrixDisplay =>
                                        {
                                            if let Ok(depth) = value_text.parse::<u8>()
                                                && MatrixSettings::DEPTHS
                                                    .iter()
                                                    .any(|&(supported, _)| supported == depth)
                                            {
                                                node.matrix.depth = depth;
                                            }
                                        }
                                        "logicraftMatrixProtocol"
                                            if node.kind == Kind::MatrixDisplay =>
                                        {
                                            node.matrix.protocol = match value_text {
                                                "serial" => MatrixProtocol::Serial,
                                                "ili9341" => MatrixProtocol::Ili9341,
                                                _ => MatrixProtocol::Parallel,
                                            };
                                        }
                                        "logicraftTerminal"
                                            if matches!(
                                                node.kind,
                                                Kind::Terminal | Kind::Keyboard
                                            ) =>
                                        {
                                            node.terminal = TerminalSettings::decode(value_text)
                                                .unwrap_or_default();
                                        }
                                        "logicraftKeypadMode" if node.kind == Kind::DigitKeypad => {
                                            node.keypad_mode = match value_text {
                                                "tone" => KeypadMode::Tone,
                                                _ => KeypadMode::Bus,
                                            };
                                        }
                                        "activeLow" if node.kind.button() => {
                                            node.button.active_low = value_text == "true";
                                        }
                                        "logicraftButtonMode" if node.kind.button() => {
                                            node.button.mode = match value_text {
                                                "toggle" => ButtonMode::Toggle,
                                                "clocked" => ButtonMode::Clocked,
                                                _ => ButtonMode::Hold,
                                            };
                                        }
                                        "logicraftButtonCycles" if node.kind.button() => {
                                            node.button.cycles =
                                                value_text.parse::<u16>().unwrap_or(1).clamp(
                                                    *BUTTON_CYCLES.start(),
                                                    *BUTTON_CYCLES.end(),
                                                );
                                        }
                                        "runRealTime" if node.kind == Kind::Clock => {
                                            node.realtime = value_text == "true"
                                        }
                                        "wideShape" if Kind::GATES.contains(&node.kind) => {
                                            node.wide = value_text == "true"
                                        }
                                        "RectWidth" if node.kind == Kind::Rectangle => {
                                            node.dimensions.0 =
                                                value_text.parse::<i32>().unwrap_or(3).clamp(
                                                    *RECTANGLE_SIZE.start(),
                                                    *RECTANGLE_SIZE.end(),
                                                );
                                        }
                                        "RectHeight" if node.kind == Kind::Rectangle => {
                                            node.dimensions.1 =
                                                value_text.parse::<i32>().unwrap_or(3).clamp(
                                                    *RECTANGLE_SIZE.start(),
                                                    *RECTANGLE_SIZE.end(),
                                                );
                                        }
                                        "logicraftRectStroke" if node.kind == Kind::Rectangle => {
                                            node.rectangle.stroke = parse_rgba(value_text);
                                        }
                                        "logicraftRectStrokeWidth"
                                            if node.kind == Kind::Rectangle =>
                                        {
                                            node.rectangle.stroke_width = value_text
                                                .parse::<u8>()
                                                .unwrap_or(1)
                                                .min(MAX_RECTANGLE_STROKE);
                                        }
                                        "logicraftRectFill" if node.kind == Kind::Rectangle => {
                                            node.rectangle.fill =
                                                parse_rgba(value_text).unwrap_or_default();
                                        }
                                        "logicraftAnalogValue"
                                            if matches!(node.kind, Kind::Analog(_)) =>
                                        {
                                            if let (Kind::Analog(part), Ok(value)) =
                                                (node.kind, value_text.parse())
                                            {
                                                node.analog.set_value(part, value);
                                            }
                                        }
                                        "logicraftAnalogFrequency" if matches!(node.kind, Kind::Analog(part) if part.periodic()) => {
                                            if let Ok(value) = value_text.parse() {
                                                node.analog.set_frequency(value);
                                            }
                                        }
                                        "logicraftAnalogSeriesResistance" if matches!(node.kind, Kind::Analog(part) if part.has_series_resistance()) => {
                                            if let Ok(value) = value_text.parse() {
                                                node.analog.set_series_resistance(value);
                                            }
                                        }
                                        "logicraftAnalogPosition" if matches!(node.kind, Kind::Analog(part) if part.mechanical()) => {
                                            if let Ok(position) = value_text.parse() {
                                                node.initial = position;
                                            }
                                        }
                                        "logicraftAnalogThrows"
                                            if node.kind == Kind::Analog(AnalogPart::Spdt) =>
                                        {
                                            if let Ok(count) = value_text.parse() {
                                                node.analog.set_throw_count(count);
                                            }
                                        }
                                        "logicraftAnalogGeometry"
                                            if matches!(node.kind, Kind::Analog(_)) =>
                                        {
                                            analog_geometry = value_text
                                                .split_whitespace()
                                                .map(|pair| {
                                                    let (x, y) = pair.split_once(',')?;
                                                    Some(Point(x.parse().ok()?, y.parse().ok()?))
                                                })
                                                .collect::<Option<Vec<_>>>();
                                        }
                                        key if key.starts_with("logicraftAnalogExtra")
                                            && matches!(node.kind, Kind::Analog(_)) =>
                                        {
                                            if let (Kind::Analog(part), Ok(index), Ok(value)) = (
                                                node.kind,
                                                key["logicraftAnalogExtra".len()..].parse(),
                                                value_text.parse(),
                                            ) {
                                                node.analog.set_extra(part, index, value);
                                            }
                                        }
                                        "logicraftAnalogClosed"
                                            if node.kind == Kind::Analog(AnalogPart::Switch) =>
                                        {
                                            node.initial = u64::from(value_text == "true");
                                        }
                                        "mirror" => node.mirrored = value_text == "true",
                                        _ => {
                                            if key == "inverterConfig"
                                                || key == "ledPersistence"
                                                    && node.kind == Kind::SevenSegment
                                                    && value_text == "true"
                                            {
                                                node.unsupported_options = true;
                                            }
                                            node.raw_attributes
                                                .insert(key.into(), xml[value.range()].into());
                                        }
                                    }
                                }
                            }
                        }
                        if let Kind::Analog(part) = node.kind {
                            if part.mechanical() {
                                node.initial = node.initial.min(node.analog.max_switch_position(part));
                            }
                            if let Some(pins) = analog_geometry {
                                node.analog.set_geometry(part, &pins);
                            }
                        }
                        node.splitter = splitter.map(|spec| {
                            Box::new(Splitter::new(spec.inputs, spec.outputs, spec.spacing))
                        });
                        node.raw_children.extend(
                            element
                                .children()
                                .filter(roxmltree::Node::is_element)
                                .filter(|n| {
                                    !matches!(
                                        n.tag_name().name(),
                                        "elementName" | "pos" | "elementAttributes"
                                    )
                                })
                                .map(|n| xml[n.range()].to_owned()),
                        );
                        circuit.nodes.push(node);
                    }
                }
                "wires" => {
                    for element in item.children().filter(|n| n.has_tag_name("wire")) {
                        let a = point(child(element, "p1"))?;
                        let b = point(child(element, "p2"))?;
                        if a != b {
                            circuit.wires.push(Wire(a, b));
                        }
                    }
                }
                "logicraftAnalog" => {
                    let defaults = AnalogSettings::default();
                    circuit.analog = Some(AnalogSettings {
                        step_ns: item
                            .attribute("stepNs")
                            .and_then(|value| value.parse().ok())
                            .filter(|ns| AnalogSettings::STEP_RANGE.contains(ns))
                            .unwrap_or(defaults.step_ns),
                        trapezoidal: item.attribute("integration") != Some("backwardEuler"),
                    });
                }
                "version" => {
                    if item
                        .text()
                        .and_then(|v| v.parse::<u32>().ok())
                        .is_some_and(|v| v > 2)
                    {
                        return Err("This circuit uses a newer file format.".into());
                    }
                }
                _ => circuit.raw_children.push(xml[item.range()].into()),
            }
        }
        for node in &circuit.nodes {
            match (circuit.analog, node.kind) {
                (Some(_), Kind::Analog(_) | Kind::Note | Kind::Rectangle)
                | (None, Kind::Note | Kind::Rectangle) => {}
                (Some(_), _) | (None, Kind::Analog(_)) => {
                    return Err("The circuit contains a part from another execution kernel.".into());
                }
                (None, _) => {}
            }
        }
        if circuit.analog.is_some() {
            crate::analog::geometry::separate_legacy_leads(&mut circuit);
        }
        Ok(circuit)
    }

    pub fn analog_circuit() -> Self {
        Self {
            analog: Some(AnalogSettings::default()),
            ..Self::default()
        }
    }

    pub fn to_xml(&self) -> String {
        self.xml_for(None)
    }

    fn xml_for(&self, directory: Option<&Path>) -> String {
        let mut xml = String::from(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<circuit>\n  <version>1</version>\n",
        );
        if let Some(settings) = self.analog {
            let integration = if settings.trapezoidal {
                "trapezoidal"
            } else {
                "backwardEuler"
            };
            let _ = writeln!(
                xml,
                "  <logicraftAnalog stepNs=\"{}\" integration=\"{integration}\"/>",
                settings.step_ns
            );
        }
        let root_elements: Vec<_> = self
            .raw_children
            .iter()
            .filter_map(|raw| {
                roxmltree::Document::parse(raw)
                    .ok()
                    .map(|doc| (doc.root_element().tag_name().name().to_owned(), raw))
            })
            .collect();
        if let Some((_, raw)) = root_elements.iter().find(|(tag, _)| tag == "attributes") {
            let _ = writeln!(xml, "  {raw}");
        } else {
            xml.push_str("  <attributes/>\n");
        }
        xml.push_str("  <visualElements>\n");
        for node in &self.nodes {
            let file_reference = directory.and_then(|directory| {
                node.module
                    .as_ref()
                    .filter(|module| !module.built_in)
                    .map(|module| crate::subcircuit::reference_from(directory, &module.path))
            });
            let element_id = if node.original_id == "DipSwitch" && node.bits > 1 {
                node.kind.id()
            } else {
                file_reference.as_deref().unwrap_or(&node.original_id)
            };
            let _ = writeln!(
                xml,
                "    <visualElement>\n      <elementName>{}</elementName>\n      <elementAttributes>",
                escape(element_id)
            );
            let mut attribute = |key: &str, value: &str| {
                let _ = writeln!(
                    xml,
                    "        <entry><string>{}</string>{value}</entry>",
                    escape(key)
                );
            };
            for (key, value) in &node.raw_attributes {
                attribute(key, value);
            }
            if let Kind::Analog(part) = node.kind {
                if part.parameter().is_some() {
                    attribute(
                        "logicraftAnalogValue",
                        &format!("<double>{}</double>", node.analog.value()),
                    );
                }
                if part.periodic() {
                    attribute(
                        "logicraftAnalogFrequency",
                        &format!("<double>{}</double>", node.analog.frequency()),
                    );
                }
                if part.has_series_resistance() {
                    attribute(
                        "logicraftAnalogSeriesResistance",
                        &format!("<double>{}</double>", node.analog.series_resistance()),
                    );
                }
                if part.mechanical() {
                    attribute(
                        "logicraftAnalogPosition",
                        &format!("<int>{}</int>", node.initial),
                    );
                }
                if part == AnalogPart::Spdt && node.analog.throw_count() != 2 {
                    attribute(
                        "logicraftAnalogThrows",
                        &format!("<int>{}</int>", node.analog.throw_count()),
                    );
                }
                if let Some(pins) = node.analog.geometry() {
                    let positions = pins[..node.analog.pins(part).len()]
                        .iter()
                        .map(|Point(x, y)| format!("{x},{y}"))
                        .collect::<Vec<_>>()
                        .join(" ");
                    attribute(
                        "logicraftAnalogGeometry",
                        &format!("<string>{positions}</string>"),
                    );
                }
                for i in 0..part.extras().len() {
                    attribute(
                        &format!("logicraftAnalogExtra{i}"),
                        &format!("<double>{}</double>", node.analog.extra(i)),
                    );
                }
            }
            if let Some(layout) = &node.module_layout {
                attribute(
                    "shapeType",
                    &format!("<shapeType>{}</shapeType>", escape(layout)),
                );
            }
            if let Some(spacing) = node.chip_pin_spacing {
                attribute(PIN_SPACING_KEY, &format!("<int>{spacing}</int>"));
            }
            if node.chip_view {
                attribute("logicraftChip", "<boolean>true</boolean>");
            }
            if node.module.as_ref().is_some_and(|module| module.built_in) {
                attribute("logicraftBuiltinChip", "<boolean>true</boolean>");
            }
            if let Some(pin) = node.pin_number {
                attribute("pinNumber", &format!("<string>{pin}</string>"));
            }
            if node.async_invert != 0 && !node.raw_attributes.contains_key("inverterConfig") {
                let mut value = String::from("<inverterConfig>");
                if node.kind.fan_in() {
                    for index in 0..62 {
                        if node.async_invert & (1 << index) != 0 {
                            let _ = write!(value, "<string>In_{}</string>", index + 1);
                        }
                    }
                } else {
                    for (index, name) in node.kind.inverted_pin_names().iter().enumerate() {
                        if !name.is_empty() && node.async_invert & (1 << index) != 0 {
                            let _ = write!(value, "<string>{name}</string>");
                        }
                    }
                }
                value.push_str("</inverterConfig>");
                attribute("inverterConfig", &value);
            }
            if !node.label.is_empty() {
                let field = match node.kind {
                    Kind::Note => "Description",
                    Kind::Tunnel => "NetName",
                    _ => "Label",
                };
                attribute(field, &format!("<string>{}</string>", escape(&node.label)));
            }
            if node.kind.light_color()
                && let Some([r, g, b]) = node.display.color
            {
                attribute(
                    "Color",
                    &format!(
                        "<awt-color><red>{r}</red><green>{g}</green><blue>{b}</blue><alpha>255</alpha></awt-color>"
                    ),
                );
            }
            if node.kind.number_format() && node.number_format != NumberFormat::Automatic {
                attribute(
                    "intFormat",
                    &format!("<intFormat>{}</intFormat>", node.number_format.xml()),
                );
            }
            if node.kind.display() {
                if node.display.size != 1 {
                    attribute("Size", &format!("<int>{}</int>", node.display.size));
                }
                if node.kind == Kind::SevenSegment && node.display.common {
                    attribute("commonCathode", "<boolean>true</boolean>");
                    if node.display.anode {
                        attribute(
                            "commonConnectionType",
                            "<de.neemann.digital.core.io.CommonConnectionType>anode</de.neemann.digital.core.io.CommonConnectionType>",
                        );
                    }
                }
            }
            if node.rotation != 0 {
                attribute(
                    "rotation",
                    &format!("<rotation rotation=\"{}\"/>", node.rotation),
                );
            }
            if node.kind == Kind::BitExtend {
                if node.bits != 8 {
                    attribute("inputBits", &format!("<int>{}</int>", node.bits));
                }
                if node.output_bits != 16 {
                    attribute("outputBits", &format!("<int>{}</int>", node.output_bits));
                }
            } else if node.bits != 1 {
                attribute("Bits", &format!("<int>{}</int>", node.bits));
            }
            if node.kind == Kind::Shift {
                if node.shift_right {
                    attribute("direction", "<direction>right</direction>");
                }
                if node.signed {
                    attribute("barrelSigned", "<boolean>true</boolean>");
                }
                if node.shift_mode != ShiftMode::Logical {
                    let mode = node.shift_mode.name().to_ascii_lowercase();
                    attribute(
                        "barrelShifterMode",
                        &format!("<barrelShifterMode>{mode}</barrelShifterMode>"),
                    );
                }
            }
            if node.kind.signed_arithmetic() && node.signed {
                attribute("Signed", "<boolean>true</boolean>");
            }
            if node.kind == Kind::CounterPreset && node.count_max != 0 {
                attribute("maxValue", &format!("<int>{}</int>", node.count_max as i32));
            }
            if node.kind == Kind::TFlipFlop && !node.with_enable {
                attribute("withEnable", "<boolean>false</boolean>");
            }
            if node.kind.writable_memory() && node.address_bits != 2 {
                attribute("AddrBits", &format!("<int>{}</int>", node.address_bits));
            }
            if node.kind == Kind::BusTransceiver && node.bus_spacing != 1 {
                attribute(
                    "splitterSpreading",
                    &format!("<int>{}</int>", node.bus_spacing),
                );
            }
            if node.kind == Kind::ParallelTerminal {
                attribute(
                    "termWidth",
                    &format!("<int>{}</int>", node.terminal.columns),
                );
                attribute("termHeight", &format!("<int>{}</int>", node.terminal.rows));
            }
            if let Some(image) = &node.ram_image {
                attribute(
                    if node.kind == Kind::Eeprom {
                        "Data"
                    } else {
                        "logicraftRamData"
                    },
                    &format!("<data>{}</data>", image.to_text()),
                );
            }
            if node.kind == Kind::SdCard {
                attribute(
                    "logicraftSdSizeMiB",
                    &format!("<int>{}</int>", node.sd_card.size_mib),
                );
                if !node.sd_card.image.is_empty() {
                    attribute(
                        "logicraftSdImage",
                        &format!("<string>{}</string>", escape(&node.sd_card.image)),
                    );
                }
            }
            if node.pin_layout != PinLayout::Default {
                attribute(
                    "logicraftPinLayout",
                    &format!("<string>{}</string>", node.pin_layout.id()),
                );
            }
            if node.kind == Kind::DigitalDivide && !node.remainder_positive {
                attribute("remainderPositive", "<boolean>false</boolean>");
            }
            if node.kind.can_blow() && node.initial != 0 {
                attribute("blown", "<boolean>true</boolean>");
            }
            if node.kind == Kind::StartupReset && !node.invert_output {
                attribute("invertOutput", "<boolean>false</boolean>");
            }
            if node.kind.read_only_memory() {
                if node.address_bits != 2 {
                    let key = if node.kind == Kind::LookupTable {
                        "Inputs"
                    } else {
                        "AddrBits"
                    };
                    attribute(key, &format!("<int>{}</int>", node.address_bits));
                }
                if let Some(image) = &node.rom {
                    attribute("Data", &format!("<data>{}</data>", image.to_text()));
                }
            }
            if node.kind == Kind::Driver {
                if node.flip_selector {
                    attribute("flipSelPos", "<boolean>true</boolean>");
                }
                if node.invert_output {
                    attribute("invertDriverOutput", "<boolean>true</boolean>");
                }
            }
            if node.kind.fan_in() && node.inputs != 2 {
                attribute("Inputs", &format!("<int>{}</int>", node.inputs));
            }
            if (node.kind.initial_storage_value() || node.kind == Kind::Demux) && node.initial != 0
            {
                attribute("Default", &format!("<long>{}</long>", node.initial as i64));
            }
            if let Some(splitter) = &node.splitter {
                attribute(
                    "Input Splitting",
                    &format!("<string>{}</string>", escape(&splitter.inputs)),
                );
                attribute(
                    "Output Splitting",
                    &format!("<string>{}</string>", escape(&splitter.outputs)),
                );
                if splitter.spacing != 1 {
                    attribute(
                        "splitterSpreading",
                        &format!("<int>{}</int>", splitter.spacing),
                    );
                }
            }
            if node.kind.has_selector()
                || matches!(node.kind, Kind::BitSelect | Kind::PinPriorityEncoder)
            {
                if node.selector_bits != 1 {
                    attribute(
                        "Selector Bits",
                        &format!("<int>{}</int>", node.selector_bits),
                    );
                }
                if node.flip_selector {
                    attribute("flipSelPos", "<boolean>true</boolean>");
                }
            }
            if node.kind == Kind::Constant {
                attribute("Value", &format!("<long>{}</long>", node.initial as i64));
            }
            if element_id == "DipSwitch" && node.initial & 1 != 0 {
                attribute("dipDefault", "<boolean>true</boolean>");
            }
            if (node.kind == Kind::Input
                || node.kind == Kind::DipSwitch && element_id != "DipSwitch")
                && (node.initial != 0 || node.high_z)
            {
                attribute(
                    "InDefault",
                    &format!(
                        "<value v=\"{}\" z=\"{}\"/>",
                        node.initial as i64, node.high_z
                    ),
                );
            }
            if node.kind == Kind::Input {
                if node.three_state {
                    attribute("isHighZ", "<boolean>true</boolean>");
                }
                if let Some(bidirectional) = node.bidirectional {
                    attribute(
                        "logicraftInOut",
                        &format!("<boolean>{bidirectional}</boolean>"),
                    );
                }
                if node.avoid_active_low {
                    attribute("avoidActiveLow", "<boolean>true</boolean>");
                }
            }
            if node.kind == Kind::Speaker && node.volume != 50 {
                attribute("logicraftVolume", &format!("<int>{}</int>", node.volume));
            }
            if node.kind == Kind::Speaker && node.speaker_buffer_ms != DEFAULT_SPEAKER_BUFFER_MS {
                attribute(
                    "logicraftSpeakerBuffer",
                    &format!("<int>{}</int>", node.speaker_buffer_ms),
                );
            }
            if node.kind == Kind::MatrixDisplay {
                attribute(
                    "logicraftMatrixWidth",
                    &format!("<int>{}</int>", node.matrix.width),
                );
                attribute(
                    "logicraftMatrixHeight",
                    &format!("<int>{}</int>", node.matrix.height),
                );
                attribute(
                    "logicraftMatrixDepth",
                    &format!("<int>{}</int>", node.matrix.depth),
                );
                let protocol = match node.matrix.protocol {
                    MatrixProtocol::Parallel => "parallel",
                    MatrixProtocol::Serial => "serial",
                    MatrixProtocol::Ili9341 => "ili9341",
                };
                attribute(
                    "logicraftMatrixProtocol",
                    &format!("<string>{protocol}</string>"),
                );
            }
            if matches!(node.kind, Kind::Terminal | Kind::Keyboard) {
                attribute(
                    "logicraftTerminal",
                    &format!("<string>{}</string>", node.terminal.encode()),
                );
            }
            if node.kind == Kind::DigitKeypad {
                let mode = match node.keypad_mode {
                    KeypadMode::Bus => "bus",
                    KeypadMode::Tone => "tone",
                };
                attribute("logicraftKeypadMode", &format!("<string>{mode}</string>"));
            }
            if node.kind.button() {
                if node.button.active_low != (node.kind == Kind::ResetButton) {
                    attribute(
                        "activeLow",
                        if node.button.active_low {
                            "<boolean>true</boolean>"
                        } else {
                            "<boolean>false</boolean>"
                        },
                    );
                }
                match node.button.mode {
                    ButtonMode::Hold => {}
                    ButtonMode::Toggle => {
                        attribute("logicraftButtonMode", "<string>toggle</string>")
                    }
                    ButtonMode::Clocked => {
                        attribute("logicraftButtonMode", "<string>clocked</string>")
                    }
                }
                if node.button.cycles != 1 {
                    attribute(
                        "logicraftButtonCycles",
                        &format!("<int>{}</int>", node.button.cycles),
                    );
                }
            }
            if node.kind == Kind::PropagationDelay && node.delay_cycles != 1 {
                attribute("delayTime", &format!("<int>{}</int>", node.delay_cycles));
            }
            if node.kind == Kind::DelayedBuffer && node.delay_cycles != 1 {
                attribute(
                    "logicraftDelayCycles",
                    &format!("<int>{}</int>", node.delay_cycles),
                );
            }
            if node.kind == Kind::Clock {
                if node.realtime {
                    attribute("runRealTime", "<boolean>true</boolean>");
                }
                if node.duty != 50 {
                    attribute("logicraftDuty", &format!("<int>{}</int>", node.duty));
                }
                if node.frequency != 1 {
                    attribute("Frequency", &format!("<int>{}</int>", node.frequency));
                }
            }
            if node.kind == Kind::Rectangle {
                attribute("RectWidth", &format!("<int>{}</int>", node.dimensions.0));
                attribute("RectHeight", &format!("<int>{}</int>", node.dimensions.1));
                let style = node.rectangle;
                if let Some(stroke) = style.stroke {
                    attribute(
                        "logicraftRectStroke",
                        &format!("<string>{:08x}</string>", u32::from_be_bytes(stroke)),
                    );
                }
                if style.stroke_width != RectangleStyle::default().stroke_width {
                    attribute(
                        "logicraftRectStrokeWidth",
                        &format!("<int>{}</int>", style.stroke_width),
                    );
                }
                if style.fill != RectangleStyle::default().fill {
                    attribute(
                        "logicraftRectFill",
                        &format!("<string>{:08x}</string>", u32::from_be_bytes(style.fill)),
                    );
                }
            }
            if node.wide {
                attribute("wideShape", "<boolean>true</boolean>");
            }
            if node.mirrored {
                attribute("mirror", "<boolean>true</boolean>");
            }
            let _ = writeln!(
                xml,
                "      </elementAttributes>\n      <pos x=\"{}\" y=\"{}\"/>",
                node.pos.0, node.pos.1
            );
            for child in &node.raw_children {
                let _ = writeln!(xml, "      {child}");
            }
            xml.push_str("    </visualElement>\n");
        }
        xml.push_str("  </visualElements>\n  <wires>\n");
        for Wire(Point(ax, ay), Point(bx, by)) in &self.wires {
            let _ = writeln!(
                xml,
                "    <wire><p1 x=\"{ax}\" y=\"{ay}\"/><p2 x=\"{bx}\" y=\"{by}\"/></wire>"
            );
        }
        xml.push_str("  </wires>\n");
        for raw in &self.raw_children {
            if !root_elements
                .iter()
                .any(|(tag, saved)| tag == "attributes" && *saved == raw)
            {
                let _ = writeln!(xml, "  {raw}");
            }
        }
        xml.push_str("</circuit>\n");
        xml
    }

    fn attributes(&self) -> Option<roxmltree::Document<'_>> {
        self.raw_children.iter().find_map(|raw| {
            let doc = roxmltree::Document::parse(raw).ok()?;
            doc.root_element().has_tag_name("attributes").then_some(doc)
        })
    }

    pub fn chip_settings(&self) -> (bool, Package) {
        let document = self.attributes();
        let attributes = document.as_ref().map(roxmltree::Document::root_element);
        let enabled =
            circuit_attribute(attributes, "shapeType").and_then(|n| n.text()) == Some("DIL");
        (enabled, Package::from_attributes(attributes))
    }

    pub fn configure_chip(&mut self, enabled: bool, package: Package, pins: &[(usize, u16)]) {
        if !enabled && !self.chip_settings().0 {
            return;
        }
        let mut attributes = String::from("<attributes>");
        let document = self.attributes();
        if let Some(document) = &document {
            let source = document.input_text();
            for entry in document
                .root_element()
                .children()
                .filter(roxmltree::Node::is_element)
            {
                let key = entry.first_element_child().and_then(|n| n.text());
                let current_chip = key == Some("shapeType")
                    && entry.last_element_child().and_then(|n| n.text()) == Some("DIL");
                if current_chip
                    || enabled
                        && matches!(
                            key,
                            Some("Width" | "pinCount" | "shapeType" | PIN_SPACING_KEY)
                        )
                {
                    continue;
                }
                attributes.push_str(&source[entry.range()]);
            }
        }
        if enabled {
            let _ = write!(
                attributes,
                "<entry><string>shapeType</string><shapeType>DIL</shapeType></entry><entry><string>Width</string><int>{}</int></entry><entry><string>pinCount</string><int>{}</int></entry>",
                package.width, package.count
            );
            if package.spacing != DEFAULT_PIN_SPACING {
                let _ = write!(
                    attributes,
                    "<entry><string>{PIN_SPACING_KEY}</string><int>{}</int></entry>",
                    package.spacing
                );
            }
        }
        attributes.push_str("</attributes>");
        self.raw_children.retain(|raw| {
            roxmltree::Document::parse(raw)
                .ok()
                .is_none_or(|doc| !doc.root_element().has_tag_name("attributes"))
        });
        self.raw_children.push(attributes);
        for &(index, number) in pins {
            let node = &mut self.nodes[index];
            node.raw_attributes.remove("pinNumber");
            node.pin_number = Some(number);
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let directory = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let target = path.canonicalize().ok().or_else(|| {
            directory
                .canonicalize()
                .ok()
                .zip(path.file_name())
                .map(|(dir, name)| dir.join(name))
        });
        if let Some(target) = target
            && self
                .nodes
                .iter()
                .filter_map(|node| node.module.as_ref())
                .any(|module| module.depends_on(&target))
        {
            return Err("Saving here would make a subcircuit reference itself.".into());
        }
        let xml = if self.nodes.iter().any(|node| node.module.is_some()) {
            self.xml_for(Some(directory))
        } else {
            self.to_xml()
        };
        let result = (|| {
            let mut temp = tempfile::NamedTempFile::new_in(directory)?;
            temp.write_all(xml.as_bytes())?;
            temp.persist(path).map_err(|e| e.error)?;
            Ok::<_, std::io::Error>(())
        })();
        result.map_err(|e| e.to_string())
    }

    pub fn unsupported(&self) -> usize {
        fn count(circuit: &Circuit, cache: &mut HashMap<*const Module, usize>) -> usize {
            circuit.nodes.iter().fold(0usize, |total, node| {
                let own = usize::from(
                    node.kind == Kind::Other
                        || node.library_options_unsupported()
                        || node.splitter.as_ref().is_some_and(|s| s.ports.is_err())
                        || node.kind == Kind::Subcircuit && !node.module_usable(),
                );
                let children = node.module.as_ref().map_or(0, |module| {
                    let key = Arc::as_ptr(module);
                    if let Some(&cached) = cache.get(&key) {
                        return cached;
                    }
                    let count = count(&module.circuit, cache);
                    cache.insert(key, count);
                    count
                });
                total.saturating_add(own).saturating_add(children)
            })
        }
        count(self, &mut HashMap::new())
    }

    pub fn has_sequential_parts(&self) -> bool {
        fn has_storage(
            circuit: &Circuit,
            seen: &mut std::collections::HashSet<*const Module>,
        ) -> bool {
            circuit.nodes.iter().any(|node| {
                node.kind.stores_data()
                    || node.module.as_ref().is_some_and(|module| {
                        seen.insert(Arc::as_ptr(module)) && has_storage(&module.circuit, seen)
                    })
            })
        }
        self.nodes.iter().any(|node| node.kind == Kind::Clock)
            || has_storage(self, &mut std::collections::HashSet::new())
    }
}

fn child<'a, 'b>(node: roxmltree::Node<'a, 'b>, name: &str) -> Option<roxmltree::Node<'a, 'b>> {
    node.children().find(|c| c.has_tag_name(name))
}

fn resolve_reference<'a, 'b>(mut node: roxmltree::Node<'a, 'b>) -> Option<roxmltree::Node<'a, 'b>> {
    for _ in 0..32 {
        let Some(reference) = node.attribute("reference") else {
            return Some(node);
        };
        let path = if let Some(path) = reference.strip_prefix('/') {
            node = node.document().root();
            path
        } else {
            reference
        };
        for step in path.split('/') {
            if step == ".." {
                node = node.parent()?;
            } else if step != "." {
                let (tag, number) = match step.split_once('[') {
                    Some((tag, n)) => (
                        tag,
                        n.strip_suffix(']')?.parse::<usize>().ok()?.checked_sub(1)?,
                    ),
                    None => (step, 0),
                };
                node = node
                    .children()
                    .filter(|c| c.has_tag_name(tag))
                    .nth(number)?;
            }
        }
    }
    None
}

fn point(node: Option<roxmltree::Node<'_, '_>>) -> Result<Point, String> {
    let coord = |name| {
        node.and_then(|n| n.attribute(name))
            .and_then(|v| v.parse::<i32>().ok())
            .filter(|v| (-10_000_000..=10_000_000).contains(v))
            .ok_or("Invalid circuit coordinates.".to_string())
    };
    Ok(Point(coord("x")?, coord("y")?))
}

pub fn number(text: &str) -> Option<u64> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok()
    } else if let Some(binary) = text.strip_prefix("0b").or_else(|| text.strip_prefix("0B")) {
        u64::from_str_radix(binary, 2).ok()
    } else if let Some(octal) = text.strip_prefix("0o").or_else(|| text.strip_prefix("0O")) {
        u64::from_str_radix(octal, 8).ok()
    } else {
        text.parse()
            .ok()
            .or_else(|| text.parse::<i64>().ok().map(|v| v as u64))
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
