use crate::circuit::{GRID, Point, Symbol};
use std::collections::HashSet;

pub const MAX_PACKAGE_PINS: u16 = 2048;
pub const DEFAULT_PIN_SPACING: u16 = 2;
pub const MAX_PIN_SPACING: u16 = 16;

pub fn parse_pin_spacing(text: &str) -> Option<u16> {
    text.parse::<u16>()
        .ok()
        .filter(|n| (1..=MAX_PIN_SPACING).contains(n))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Package {
    pub width: u16,
    pub count: u16,
    pub spacing: u16,
}

impl Package {
    pub fn from_symbol(symbol: &Symbol) -> Self {
        Self {
            width: symbol
                .width
                .clamp(*Symbol::WIDTH.start(), *Symbol::WIDTH.end()),
            count: symbol.pin_count.min(MAX_PACKAGE_PINS),
            spacing: if (1..=MAX_PIN_SPACING).contains(&symbol.pin_spacing) {
                symbol.pin_spacing
            } else {
                DEFAULT_PIN_SPACING
            },
        }
    }

    pub fn assign(self, pins: impl IntoIterator<Item = Option<u16>>) -> (Self, Vec<u16>) {
        let mut used = HashSet::new();
        let mut numbers: Vec<_> = pins
            .into_iter()
            .map(|n| n.filter(|&n| n > 0 && n <= MAX_PACKAGE_PINS && used.insert(n)))
            .collect();
        let mut free = (1..=MAX_PACKAGE_PINS).filter(|n| !used.contains(n));
        for pin in &mut numbers {
            if pin.is_none() {
                *pin = free.next();
            }
        }
        let numbers: Vec<_> = numbers.into_iter().flatten().collect();
        let count = self
            .count
            .max(numbers.iter().copied().max().unwrap_or(0))
            .max(2)
            .next_multiple_of(2);
        (Self { count, ..self }, numbers)
    }

    pub fn offset(self, number: u16) -> Point {
        let (x, row) = if number <= self.count / 2 {
            (0, number - 1)
        } else {
            (i32::from(self.width + 1) * GRID, self.count - number)
        };
        Point(x, i32::from(row) * i32::from(self.spacing) * GRID)
    }

    pub fn body(self) -> (Point, Point) {
        let Point(right, bottom) = self.offset(self.count / 2 + 1);
        (Point(12, -GRID), Point(right - 12, bottom + GRID))
    }
}
