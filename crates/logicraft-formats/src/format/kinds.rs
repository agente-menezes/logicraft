use crate::analog::Part as AnalogPart;
use crate::circuit::Kind;
use std::collections::HashMap;
use std::sync::LazyLock;

// Each digital spelling is declared once for both directions of the codec.
// The exhaustive encoding match also covers kinds outside the editor library.
macro_rules! native_ids {
    ($($kind:ident => $id:literal),+ $(,)?) => {
        /// The stable native document identifier for a component kind.
        pub fn kind_id(kind: Kind) -> &'static str {
            match kind {
                $(Kind::$kind => $id,)+
                Kind::Analog(part) => part.native_id(),
            }
        }

        pub(super) fn kind_from_id(id: &str) -> Option<Kind> {
            static ANALOG_KINDS: LazyLock<HashMap<&'static str, AnalogPart>> =
                LazyLock::new(|| AnalogPart::ALL.iter().map(|&part| (part.native_id(), part)).collect());
            match id {
                $($id => Some(Kind::$kind),)+
                _ => ANALOG_KINDS.get(id).copied().map(Kind::Analog),
            }
        }
    };
}

native_ids! {
    Input => "input",
    Button => "button",
    ResetButton => "resetButton",
    DipSwitch => "dipSwitch",
    Output => "output",
    LedArray => "ledArray",
    MatrixDisplay => "matrixDisplay",
    Terminal => "terminal",
    DigitKeypad => "digitKeypad",
    Keyboard => "keyboard",
    Speaker => "speaker",
    Clock => "clock",
    Constant => "constant",
    Ground => "ground",
    Power => "power",
    PullUp => "pullUp",
    PullDown => "pullDown",
    Led => "led",
    Probe => "probe",
    And => "and",
    Or => "or",
    Not => "not",
    Xor => "xor",
    Nand => "nand",
    Nor => "nor",
    Xnor => "xnor",
    Dff => "dff",
    DffAsync => "dffAsync",
    JkFlipFlop => "jkFlipFlop",
    TFlipFlop => "tFlipFlop",
    DLatch => "dLatch",
    SrLatch => "srLatch",
    ShiftRegister => "shiftRegister",
    RegisterBank => "registerBank",
    Sram => "sram",
    Buffer => "buffer",
    DelayedBuffer => "delayedBuffer",
    Mux => "mux",
    Demux => "demux",
    Decoder => "decoder",
    PriorityEncoder => "priorityEncoder",
    Add => "add",
    Subtract => "subtract",
    Multiply => "multiply",
    Divide => "divide",
    Compare => "compare",
    Negate => "negate",
    BitCount => "bitCount",
    BitExtend => "bitExtend",
    BitSelect => "bitSelect",
    Shift => "shift",
    Counter => "counter",
    CounterPreset => "counterPreset",
    Rom => "rom",
    SdCard => "sdCard",
    Mos6502 => "mos6502",
    Driver => "driver",
    Register => "register",
    Splitter => "splitter",
    Tunnel => "tunnel",
    SevenSegment => "sevenSegment",
    HexDisplay => "hexDisplay",
    SixteenSegment => "sixteenSegment",
    Subcircuit => "subcircuit",
    Note => "note",
    Rectangle => "rectangle",
    Test => "test",
    PropagationDelay => "propagationDelay",
    Prng => "prng",
    PolarityLed => "polarityLed",
    PinPriorityEncoder => "pinPriorityEncoder",
    DigitalDivide => "digitalDivide",
    StartupReset => "startupReset",
    DiodeForward => "diodeForward",
    DiodeBackward => "diodeBackward",
    Fuse => "fuse",
    NoConnect => "noConnect",
    RgbLed => "rgbLed",
    LightBulb => "lightBulb",
    SrFlipFlop => "srFlipFlop",
    JkAsync => "jkAsync",
    RomDual => "romDual",
    LookupTable => "lookupTable",
    RamAsync => "ramAsync",
    RamDual => "ramDual",
    RamBlock => "ramBlock",
    RamDualAccess => "ramDualAccess",
    RamSingle => "ramSingle",
    RamSelected => "ramSelected",
    Eeprom => "eeprom",
    BusTransceiver => "busTransceiver",
    PowerCheck => "powerCheck",
    ParallelTerminal => "parallelTerminal",
    Other => "other",
}
