use crate::circuit::{Kind, Pin, Point, Signal};

const HEX_SEGMENTS: [u16; 16] = [
    0x3F, 0x06, 0x5B, 0x4F, 0x66, 0x6D, 0x7D, 0x07, 0x7F, 0x6F, 0x77, 0x7C, 0x39, 0x5E, 0x79, 0x71,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplaySettings {
    pub size: u8,
    pub common: bool,
    pub anode: bool,
    pub color: Option<[u8; 3]>,
}

impl Default for DisplaySettings {
    fn default() -> Self {
        Self {
            size: 1,
            common: false,
            anode: false,
            color: None,
        }
    }
}

impl DisplaySettings {
    pub fn read_color(node: roxmltree::Node<'_, '_>) -> Option<[u8; 3]> {
        let channel = |name| {
            node.children()
                .find(|n| n.has_tag_name(name))?
                .text()?
                .parse()
                .ok()
        };
        Some([channel("red")?, channel("green")?, channel("blue")?])
    }

    pub fn pins(self, kind: Kind) -> Vec<Pin> {
        let input = |x, y, name, bits| Pin {
            offset: Point(x, y),
            output: false,
            name,
            channel: None,
            range: None,
            bits: Some(bits),
        };
        if kind != Kind::SevenSegment {
            return vec![
                input(
                    40,
                    140,
                    if kind == Kind::HexDisplay {
                        "Digit"
                    } else {
                        "Segments"
                    },
                    if kind == Kind::HexDisplay { 4 } else { 16 },
                ),
                input(60, 140, "Decimal point", 1),
            ];
        }
        let names = ["A", "B", "C", "D", "E", "F", "G", "Decimal point"];
        let mut pins: Vec<_> = names
            .into_iter()
            .enumerate()
            .map(|(i, name)| input((i % 4) as i32 * 20, (i / 4) as i32 * 140, name, 1))
            .collect();
        if self.common {
            pins.push(input(80, 140, "Common", 1));
        }
        pins
    }

    pub fn scale(self) -> f32 {
        (2.0 + f32::from(self.size)) / 4.0
    }

    pub fn lit(self, kind: Kind, signal: impl Fn(usize) -> Signal) -> (u16, bool) {
        if kind == Kind::SevenSegment {
            let energized = |i| {
                let on = Signal::Bits(1, 1);
                let off = Signal::Bits(0, 1);
                if self.common {
                    if self.anode {
                        signal(8) == on && signal(i) == off
                    } else {
                        signal(8) == off && signal(i) == on
                    }
                } else {
                    signal(i) == on
                }
            };
            let segments = (0..7).fold(0, |bits, i| bits | (u16::from(energized(i)) << i));
            return (segments, energized(7));
        }
        let segments = if let Signal::Bits(data, _) = signal(0) {
            if kind == Kind::HexDisplay {
                HEX_SEGMENTS[(data & 15) as usize]
            } else {
                data as u16
            }
        } else {
            0
        };
        (segments, signal(1) == Signal::Bits(1, 1))
    }
}
