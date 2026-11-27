use crate::circuit::{GRID, Kind, Pin, Point, Signal};

const HEX_SEGMENTS: [u16; 16] = [
    0x3F, 0x06, 0x5B, 0x4F, 0x66, 0x6D, 0x7D, 0x07, 0x7F, 0x6F, 0x77, 0x7C, 0x39, 0x5E, 0x79, 0x71,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BusSide {
    Left,
    Right,
    Top,
    Bottom,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_segments_read_the_decimal_point_and_ignore_undriven_bits() {
        let mut display = DisplaySettings {
            bus_side: Some(BusSide::Left),
            ..Default::default()
        };
        let kind = Kind::SevenSegment;
        assert_eq!(display.pins(kind)[0].bits, Some(8));
        assert_eq!(display.lit(kind, |_| Signal::Bits(0xa5, 8)), (0x25, true));
        display.active_low = true;
        let partial = Signal::PartialBus {
            value: 0x00,
            driven: 0x82,
            width: 8,
        };
        assert_eq!(display.lit(kind, |_| partial), (0x02, true));
        assert_eq!(display.lit(kind, |_| Signal::Z), (0, false));
        display.decimal_point = false;
        assert_eq!(display.pins(kind)[0].bits, Some(7));
        assert_eq!(display.lit(kind, |_| Signal::Bits(0x7e, 7)), (1, false));
    }
}

impl BusSide {
    pub const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Top, Self::Bottom];

    pub fn id(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Top => "top",
            Self::Bottom => "bottom",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Top => "Top",
            Self::Bottom => "Bottom",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplaySettings {
    pub size: u8,
    pub common: bool,
    pub anode: bool,
    pub color: Option<[u8; 3]>,
    pub bus_side: Option<BusSide>,
    pub decimal_point: bool,
    pub active_low: bool,
}

impl Default for DisplaySettings {
    fn default() -> Self {
        Self {
            size: 1,
            common: false,
            anode: false,
            color: None,
            bus_side: None,
            decimal_point: true,
            active_low: false,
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
        let width = self.segment_count();
        let mut pins = if let Some(side) = self.bus_side {
            let (Point(left, top), Point(right, bottom)) = self.body();
            let center = |a: i32, b: i32| (a + b + GRID).div_euclid(2 * GRID) * GRID;
            let outside_before = |edge: i32| (edge - 8).div_euclid(GRID) * GRID;
            let outside_after = |edge: i32| (edge + 8 + GRID - 1).div_euclid(GRID) * GRID;
            let Point(x, y) = match side {
                BusSide::Left => Point(outside_before(left), center(top, bottom)),
                BusSide::Right => Point(outside_after(right), center(top, bottom)),
                BusSide::Top => Point(center(left, right), outside_before(top)),
                BusSide::Bottom => Point(center(left, right), outside_after(bottom)),
            };
            vec![input(x, y, "Segments", width as u8)]
        } else {
            let names = ["A", "B", "C", "D", "E", "F", "G", "Decimal point"];
            names
                .into_iter()
                .take(width)
                .enumerate()
                .map(|(i, name)| input((i % 4) as i32 * 20, (i / 4) as i32 * 140, name, 1))
                .collect()
        };
        if self.common {
            pins.push(input(80, 140, "Common", 1));
        }
        pins
    }

    pub fn scale(self) -> f32 {
        (2.0 + f32::from(self.size)) / 4.0
    }

    pub fn body(self) -> (Point, Point) {
        let scale = self.scale();
        (
            Point(
                (70.0 - 80.0 * scale).round() as i32,
                (139.0 - 139.0 * scale).round() as i32,
            ),
            Point(70, 139),
        )
    }

    fn segment_count(self) -> usize {
        if self.decimal_point { 8 } else { 7 }
    }

    pub fn lit(self, kind: Kind, signal: impl Fn(usize) -> Signal) -> (u16, bool) {
        if kind == Kind::SevenSegment {
            let width = self.segment_count();
            let packed = self.bus_side.is_some();
            if self.common
                && signal(if packed { 1 } else { width }) != Signal::Bits(u64::from(self.anode), 1)
            {
                return (0, false);
            }
            let active_low = if self.common {
                self.anode
            } else {
                self.active_low
            };
            let lit = if packed {
                let (value, driven) = match signal(0) {
                    Signal::Bits(value, bits) if usize::from(bits) == width => (value, u64::MAX),
                    Signal::PartialBus {
                        value,
                        driven,
                        width: bits,
                    } if usize::from(bits) == width => (value, driven),
                    _ => (0, 0),
                };
                ((if active_low { !value } else { value }) & driven) as u16
            } else {
                let on = Signal::Bits(u64::from(!active_low), 1);
                (0..width).fold(0, |bits, i| bits | (u16::from(signal(i) == on) << i))
            };
            return (lit & 0x7f, self.decimal_point && lit & 0x80 != 0);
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
