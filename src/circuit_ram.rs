//! Shared pin layouts for imported RAM and EEPROM devices.
use super::{GRID, Kind, Node, Pin, Point};

#[derive(Clone, Copy)]
enum Role {
    Address,
    SecondAddress,
    DataIn,
    WriteEnable,
    Clock,
    ReadEnable,
    Select,
    DataOut,
    SharedData,
}

impl Role {
    fn output(self) -> bool {
        matches!(self, Self::DataOut | Self::SharedData)
    }

    fn width(self, node: &Node) -> u8 {
        match self {
            Self::Address | Self::SecondAddress => node.address_bits,
            Self::DataIn | Self::DataOut | Self::SharedData => node.bits,
            Self::WriteEnable | Self::Clock | Self::ReadEnable | Self::Select => 1,
        }
    }
}

struct PinSpec {
    role: Role,
    row: i32,
    name: &'static str,
}

const fn pin(role: Role, row: i32, name: &'static str) -> PinSpec {
    PinSpec { role, row, name }
}

#[derive(Clone, Copy)]
pub(crate) struct RamInputs {
    pub(crate) address: u8,
    pub(crate) second_address: Option<u8>,
    pub(crate) data: u8,
    pub(crate) write_enable: u8,
    pub(crate) clock: Option<u8>,
    pub(crate) read_enable: Option<u8>,
    pub(crate) select: Option<u8>,
}

pub(crate) struct RamLayout {
    pins: &'static [PinSpec],
    invert_inputs: bool,
    pub(crate) shared_bus: bool,
    pub(crate) inputs: RamInputs,
}

impl RamLayout {
    const fn new(pins: &'static [PinSpec], invert_inputs: bool) -> Self {
        assert!(pins.len() <= u8::MAX as usize);
        let (mut address, mut data, mut write_enable) = (None, None, None);
        let (mut second_address, mut clock, mut read_enable, mut select) = (None, None, None, None);
        let mut shared_bus = false;
        let mut index = 0;
        while index < pins.len() {
            let slot = index as u8;
            match pins[index].role {
                Role::Address => address = Some(slot),
                Role::SecondAddress => second_address = Some(slot),
                Role::DataIn => data = Some(slot),
                Role::WriteEnable => write_enable = Some(slot),
                Role::Clock => clock = Some(slot),
                Role::ReadEnable => read_enable = Some(slot),
                Role::Select => select = Some(slot),
                Role::DataOut => {}
                Role::SharedData => {
                    // The simulator duplicates the final, shared pin before its output.
                    assert!(
                        index + 1 == pins.len(),
                        "shared RAM bus must be the last pin"
                    );
                    data = Some(slot);
                    shared_bus = true;
                }
            }
            index += 1;
        }
        Self {
            pins,
            invert_inputs,
            shared_bus,
            inputs: RamInputs {
                address: address.expect("RAM address pin"),
                second_address,
                data: data.expect("RAM data input or shared bus"),
                write_enable: write_enable.expect("RAM write enable pin"),
                clock,
                read_enable,
                select,
            },
        }
    }

    /// `legacy` puts each inverted input one grid interval further out.
    pub(super) fn schematic_pins(&self, node: &Node, legacy: bool) -> Vec<Pin> {
        self.pins
            .iter()
            .enumerate()
            .map(|(index, pin)| {
                let output = pin.role.output();
                let inverted =
                    !output && self.invert_inputs && node.async_invert & (1 << index) != 0;
                let x = if output {
                    3 * GRID
                } else if inverted && legacy {
                    -GRID
                } else {
                    0
                };
                Pin {
                    offset: Point(x, pin.row * GRID),
                    output,
                    inverted,
                    name: pin.name,
                    channel: None,
                    range: None,
                    bits: Some(pin.role.width(node)),
                }
            })
            .collect()
    }
}

use Role::*;

static ASYNC: RamLayout = RamLayout::new(
    &[
        pin(Address, 0, "A"),
        pin(DataIn, 1, "D"),
        pin(WriteEnable, 2, "we"),
        pin(DataOut, 1, "Q"),
    ],
    false,
);

static DUAL: RamLayout = RamLayout::new(
    &[
        pin(Address, 0, "A"),
        pin(DataIn, 1, "Din"),
        pin(WriteEnable, 2, "str"),
        pin(Clock, 3, "C"),
        pin(ReadEnable, 4, "ld"),
        pin(DataOut, 2, "D"),
    ],
    false,
);

static BLOCK: RamLayout = RamLayout::new(
    &[
        pin(Address, 0, "A"),
        pin(DataIn, 1, "Din"),
        pin(WriteEnable, 3, "str"),
        pin(Clock, 4, "C"),
        pin(DataOut, 2, "D"),
    ],
    false,
);

static DUAL_ACCESS: RamLayout = RamLayout::new(
    &[
        pin(WriteEnable, 0, "str"),
        pin(Clock, 1, "C"),
        pin(ReadEnable, 2, "ld"),
        pin(Address, 3, "1A"),
        pin(DataIn, 4, "1Din"),
        pin(SecondAddress, 5, "2A"),
        pin(DataOut, 0, "1D"),
        pin(DataOut, 1, "2D"),
    ],
    false,
);

static SINGLE: RamLayout = RamLayout::new(
    &[
        pin(Address, 0, "A"),
        pin(WriteEnable, 1, "str"),
        pin(Clock, 3, "C"),
        pin(ReadEnable, 4, "ld"),
        pin(SharedData, 2, "D"),
    ],
    false,
);

static SELECTED: RamLayout = RamLayout::new(
    &[
        pin(Address, 0, "A"),
        pin(Select, 1, "CS"),
        pin(WriteEnable, 3, "WE"),
        pin(ReadEnable, 4, "OE"),
        pin(SharedData, 2, "D"),
    ],
    true,
);

#[inline]
pub(crate) fn layout(kind: Kind) -> Option<&'static RamLayout> {
    match kind {
        Kind::RamAsync => Some(&ASYNC),
        Kind::RamDual => Some(&DUAL),
        Kind::RamBlock => Some(&BLOCK),
        Kind::RamDualAccess => Some(&DUAL_ACCESS),
        Kind::RamSingle => Some(&SINGLE),
        Kind::RamSelected | Kind::Eeprom => Some(&SELECTED),
        _ => None,
    }
}
