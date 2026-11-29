pub const BAUD_RANGE: std::ops::RangeInclusive<u32> = 50..=115_200;
pub const COLUMNS: std::ops::RangeInclusive<u8> = 8..=132;
pub const ROWS: std::ops::RangeInclusive<u8> = 2..=60;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeyboardMode {
    #[default]
    Uart,
    Ps2,
    Matrix,
}

impl KeyboardMode {
    pub const ALL: [Self; 3] = [Self::Uart, Self::Ps2, Self::Matrix];
    pub fn name(self) -> &'static str {
        match self {
            Self::Uart => "UART",
            Self::Ps2 => "PS/2",
            Self::Matrix => "Row / column",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalSettings {
    pub baud: u32,
    pub columns: u8,
    pub rows: u8,
    pub depth: u8,
    pub rx: bool,
    pub tx: bool,
    pub local_echo: bool,
    pub telnet: bool,
    pub port: u16,
    pub keyboard_mode: KeyboardMode,
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            baud: 9_600,
            columns: 40,
            rows: 12,
            depth: 4,
            rx: true,
            tx: false,
            local_echo: false,
            telnet: false,
            port: 2323,
            keyboard_mode: KeyboardMode::Uart,
        }
    }
}
