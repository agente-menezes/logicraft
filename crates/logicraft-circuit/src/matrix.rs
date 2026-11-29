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

    pub fn pixel_index(self, x: u64, y: u64) -> Option<usize> {
        (x < u64::from(self.width) && y < u64::from(self.height))
            .then(|| y as usize * usize::from(self.width) + x as usize)
    }
}
