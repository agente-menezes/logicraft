use crate::circuit::mask;
use crate::spi::Mode0;

pub const MAX_MATRIX_SIZE: u16 = 320;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MatrixProtocol {
    #[default]
    Parallel,
    Serial,
    Ili9341,
}

impl MatrixProtocol {
    pub const ALL: [Self; 3] = [Self::Parallel, Self::Serial, Self::Ili9341];

    pub fn name(self) -> &'static str {
        match self {
            Self::Parallel => "Simple parallel",
            Self::Serial => "Serial pixels",
            Self::Ili9341 => "ILI9341 SPI",
        }
    }

    pub fn instructions(self) -> &'static str {
        match self {
            Self::Parallel => "Set X, Y, and Color, then raise Write to store one pixel.",
            Self::Serial => {
                "Hold CS low and clock in each pixel, most significant bit first. Pixels fill rows left to right. Raising CS restarts at the top-left."
            }
            Self::Ili9341 => {
                "Use 4-wire SPI with CS active low and DC low for commands. Supports address windows, pixel writes, RGB565/RGB666, and display control."
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MatrixSettings {
    pub width: u16,
    pub height: u16,
    pub depth: u8,
    pub protocol: MatrixProtocol,
}

impl Default for MatrixSettings {
    fn default() -> Self {
        Self {
            width: 16,
            height: 12,
            depth: 8,
            protocol: MatrixProtocol::Parallel,
        }
    }
}

impl MatrixSettings {
    pub fn screen_size(self) -> (i32, i32) {
        let (width, height) = (i32::from(self.width), i32::from(self.height));
        let longest = width.max(height).max(1);
        (
            (176 * width / longest).max(12),
            (176 * height / longest).max(12),
        )
    }

    pub const DEPTHS: [(u8, &str); 5] = [
        (1, "1-bit monochrome"),
        (8, "8-bit RGB332"),
        (16, "16-bit RGB565"),
        (18, "18-bit RGB666"),
        (24, "24-bit RGB888"),
    ];

    pub fn inputs(self) -> &'static [&'static str] {
        match self.protocol {
            MatrixProtocol::Parallel => &["X", "Y", "Color", "Write"],
            MatrixProtocol::Serial => &["SCK", "MOSI", "CS#"],
            MatrixProtocol::Ili9341 => &["SCK", "MOSI", "CS#", "DC"],
        }
    }

    pub fn pin_width(self, index: usize) -> u8 {
        let address_bits = |size: u16| (u16::BITS - (size - 1).leading_zeros()).max(1) as u8;
        match (self.protocol, index) {
            (MatrixProtocol::Parallel, 0) => address_bits(self.width),
            (MatrixProtocol::Parallel, 1) => address_bits(self.height),
            (MatrixProtocol::Parallel, 2) => self.depth,
            _ => 1,
        }
    }

    pub fn pixel_count(self) -> usize {
        usize::from(self.width) * usize::from(self.height)
    }

    fn pixel_index(self, x: u64, y: u64) -> Option<usize> {
        (x < u64::from(self.width) && y < u64::from(self.height))
            .then(|| y as usize * usize::from(self.width) + x as usize)
    }
}

fn channels(depth: u8) -> [u8; 3] {
    match depth {
        8 => [3, 3, 2],
        16 => [5, 6, 5],
        18 => [6, 6, 6],
        _ => [8, 8, 8],
    }
}

fn rgb(value: u64, depth: u8) -> u32 {
    if depth == 1 {
        return if value == 0 { 0 } else { 0xffffff };
    }
    let [r, g, b] = channels(depth);
    let expand = |shift, width| ((value >> shift) & mask(width)) * 255 / mask(width);
    ((expand(g + b, r) << 16) | (expand(b, g) << 8) | expand(0, b)) as u32
}

fn reduce(rgb: u32, depth: u8) -> u32 {
    if depth == 1 {
        return if rgb == 0 { 0 } else { 0xffffff };
    }
    let [r, g, b] = channels(depth);
    let channel = |shift: u32, bits: u8| u64::from((rgb >> shift) & 255) >> (8 - bits);
    self::rgb(
        (channel(16, r) << (g + b)) | (channel(8, g) << b) | channel(0, b),
        depth,
    )
}

pub enum MatrixEffect {
    Pixel(usize, u32),
    Visible(bool),
}

#[derive(Clone)]
pub struct MatrixState {
    clock_high: bool,
    serial_pixel: usize,
    word: u64,
    word_bits: u8,
    invalid_word: bool,
    spi: Mode0,
    display: SpiDisplay,
}

impl MatrixState {
    pub fn new(settings: MatrixSettings) -> Self {
        Self {
            clock_high: false,
            serial_pixel: 0,
            word: 0,
            word_bits: 0,
            invalid_word: false,
            spi: Mode0::default(),
            display: SpiDisplay::new(settings),
        }
    }

    pub fn tick(
        &mut self,
        settings: MatrixSettings,
        read: impl Fn(usize) -> Option<u64>,
    ) -> Option<MatrixEffect> {
        if settings.protocol == MatrixProtocol::Ili9341 {
            let byte = self.spi.update(
                read(2) == Some(0),
                read(0).map(|bit| bit == 1),
                read(1).map(|bit| bit != 0),
            )?;
            return match byte {
                Ok(value) => self.display.byte(settings, read(3)? != 0, value),
                Err(()) => {
                    self.display.count = 0;
                    self.display.command = 0;
                    None
                }
            };
        }
        let clock = if settings.protocol == MatrixProtocol::Parallel {
            3
        } else {
            0
        };
        let rising = read(clock).is_some_and(|level| {
            let high = level == 1;
            !std::mem::replace(&mut self.clock_high, high) && high
        });
        if settings.protocol == MatrixProtocol::Parallel {
            if !rising {
                return None;
            }
            let index = settings.pixel_index(read(0)?, read(1)?)?;
            return Some(MatrixEffect::Pixel(index, rgb(read(2)?, settings.depth)));
        }
        if read(2) != Some(0) {
            self.word_bits = 0;
            self.invalid_word = false;
            self.serial_pixel = 0;
            return None;
        }
        if !rising {
            return None;
        }
        let bit = read(1);
        self.invalid_word |= bit.is_none();
        let width = settings.depth;
        self.word = (self.word << 1) | (bit.unwrap_or_default() & 1);
        self.word_bits += 1;
        if self.word_bits < width {
            return None;
        }
        self.word_bits = 0;
        if std::mem::take(&mut self.invalid_word) {
            return None;
        }
        let word = self.word & mask(width);
        let pixel = self.serial_pixel;
        self.serial_pixel = (pixel + 1) % settings.pixel_count();
        Some(MatrixEffect::Pixel(pixel, rgb(word, settings.depth)))
    }
}

#[derive(Clone)]
struct SpiDisplay {
    columns: [u16; 2],
    rows: [u16; 2],
    x: u16,
    y: u16,
    command: u8,
    data: [u8; 4],
    count: usize,
    format: u8,
    address_mode: u8,
    on: bool,
    awake: bool,
}

impl SpiDisplay {
    fn new(settings: MatrixSettings) -> Self {
        Self {
            columns: [0, settings.width - 1],
            rows: [0, settings.height - 1],
            x: 0,
            y: 0,
            command: 0,
            data: [0; 4],
            count: 0,
            format: 6,
            address_mode: 0,
            on: false,
            awake: false,
        }
    }

    fn byte(&mut self, settings: MatrixSettings, dc: bool, value: u8) -> Option<MatrixEffect> {
        if !dc {
            self.count = 0;
            self.command = value;
            match value {
                0x01 => {
                    let format = self.format;
                    let address_mode = self.address_mode;
                    *self = Self::new(settings);
                    self.format = format;
                    self.address_mode = address_mode;
                    if address_mode & 0x20 != 0 {
                        self.columns[1] = settings.height - 1;
                        self.rows[1] = settings.width - 1;
                    }
                }
                0x10 => self.awake = false,
                0x11 => self.awake = true,
                0x28 => self.on = false,
                0x29 => self.on = true,
                0x2c => {
                    self.x = self.columns[0];
                    self.y = self.rows[0];
                }
                _ => {}
            }
            return matches!(value, 0x01 | 0x10 | 0x11 | 0x28 | 0x29)
                .then(|| MatrixEffect::Visible(self.on && self.awake));
        }
        match self.command {
            0x2a | 0x2b => {
                self.data[self.count] = value;
                self.count += 1;
                if self.count == 4 {
                    let range = [
                        u16::from_be_bytes([self.data[0], self.data[1]]),
                        u16::from_be_bytes([self.data[2], self.data[3]]),
                    ];
                    if range[0] <= range[1] {
                        if self.command == 0x2a {
                            self.columns = range;
                        } else {
                            self.rows = range;
                        }
                    }
                    self.command = 0;
                }
            }
            0x36 => {
                self.address_mode = value;
                self.command = 0;
            }
            0x3a => {
                if matches!(value & 7, 5 | 6) {
                    self.format = value & 7;
                }
                self.command = 0;
            }
            0x2c | 0x3c => {
                self.data[self.count] = value;
                self.count += 1;
                let packed = match (self.format, self.count) {
                    (5, 2) => rgb(
                        u64::from(u16::from_be_bytes([self.data[0], self.data[1]])),
                        16,
                    ),
                    (6, 3) => {
                        let [r, g, b, _] = self.data.map(|byte| u64::from(byte >> 2));
                        rgb((r << 12) | (g << 6) | b, 18)
                    }
                    _ => return None,
                };
                self.count = 0;
                let (mut x, mut y) = (i32::from(self.x), i32::from(self.y));
                if self.x < self.columns[1] {
                    self.x += 1;
                } else {
                    self.x = self.columns[0];
                    self.y = if self.y < self.rows[1] {
                        self.y + 1
                    } else {
                        self.rows[0]
                    };
                }
                let transposed = self.address_mode & 0x20 != 0;
                let (columns, rows) = if transposed {
                    (settings.height, settings.width)
                } else {
                    (settings.width, settings.height)
                };
                if self.address_mode & 0x40 != 0 {
                    x = i32::from(columns) - 1 - x;
                }
                if self.address_mode & 0x80 != 0 {
                    y = i32::from(rows) - 1 - y;
                }
                if transposed {
                    std::mem::swap(&mut x, &mut y);
                }
                let packed = if self.address_mode & 8 != 0 {
                    (packed >> 16) | (packed & 0xff00) | ((packed & 0xff) << 16)
                } else {
                    packed
                };
                return settings
                    .pixel_index(x as u64, y as u64)
                    .map(|index| MatrixEffect::Pixel(index, reduce(packed, settings.depth)));
            }
            _ => {}
        }
        None
    }
}
