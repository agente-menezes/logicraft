pub const KEYS: [&str; 12] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "*", "#"];
pub const KEY_BITS: u8 = KEYS.len() as u8;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum KeypadMode {
    #[default]
    Bus,
    Tone,
}

impl KeypadMode {
    pub const ALL: [Self; 2] = [Self::Bus, Self::Tone];

    pub fn name(self) -> &'static str {
        match self {
            Self::Bus => "12-bit key bus",
            Self::Tone => "Telephone tone (PWM)",
        }
    }
}

pub fn key_cell(key: usize) -> (usize, usize) {
    let slot = match key {
        0 => 10,
        1..=9 => key - 1,
        10 => 9,
        _ => 11,
    };
    (slot / 3, slot % 3)
}
