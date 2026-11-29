pub const MAX_BUS_WIDTH: u8 = u64::BITS as u8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Z,
    Unknown,
    Conflict,
    Bits(u64, u8),
    PartialBus { value: u64, driven: u64, width: u8 },
}

pub struct DrivenLanes {
    pub value: u64,
    pub driven: u64,
    pub width: u8,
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
}

impl Signal {
    #[inline]
    pub fn logic_level(self) -> Option<bool> {
        match self {
            Self::Bits(value, 1) => Some(value != 0),
            _ => None,
        }
    }

    #[inline]
    pub fn driven_lanes(self) -> Option<DrivenLanes> {
        match self {
            Self::Bits(value, width) => Some(DrivenLanes {
                value,
                driven: mask(width),
                width,
            }),
            Self::PartialBus {
                value,
                driven,
                width,
            } => Some(DrivenLanes {
                value,
                driven,
                width,
            }),
            _ => None,
        }
    }

    #[inline]
    pub fn from_driven_lanes(value: u64, driven: u64, width: u8) -> Self {
        let width_mask = mask(width);
        let driven = driven & width_mask;
        if driven == 0 {
            Self::Z
        } else if driven == width_mask {
            Self::Bits(value & width_mask, width)
        } else {
            Self::PartialBus {
                value: value & driven,
                driven,
                width,
            }
        }
    }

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

#[inline]
pub fn mask(bits: u8) -> u64 {
    u64::MAX >> (MAX_BUS_WIDTH - bits)
}
