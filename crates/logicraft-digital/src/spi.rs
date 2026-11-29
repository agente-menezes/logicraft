//! MSB-first SPI peripheral transport for CPOL=0, CPHA=0.

#[derive(Clone)]
pub(crate) struct Mode0 {
    clock_high: bool,
    selected: bool,
    bits: u8,
    input: u8,
    invalid: bool,
    output: u8,
    next: u8,
}

impl Default for Mode0 {
    fn default() -> Self {
        Self {
            clock_high: false,
            selected: false,
            bits: 0,
            input: 0,
            invalid: false,
            output: 0xff,
            next: 0xff,
        }
    }
}

impl Mode0 {
    /// A completed byte contains an error if any sampled MOSI bit was indeterminate.
    pub(crate) fn update(
        &mut self,
        selected: bool,
        clock: Option<bool>,
        data: Option<bool>,
    ) -> Option<Result<u8, ()>> {
        if !selected {
            let clock_high = clock.unwrap_or(self.clock_high);
            *self = Self {
                clock_high,
                ..Self::default()
            };
            return None;
        }
        self.selected = true;
        let high = clock?;
        let was_high = std::mem::replace(&mut self.clock_high, high);
        match (was_high, high) {
            (false, true) => {
                self.input = (self.input << 1) | u8::from(data.unwrap_or(false));
                self.invalid |= data.is_none();
                self.bits = (self.bits + 1) % 8;
                if self.bits == 0 {
                    return Some(if std::mem::take(&mut self.invalid) {
                        Err(())
                    } else {
                        Ok(self.input)
                    });
                }
            }
            (true, false) => {
                self.output = if self.bits == 0 {
                    std::mem::replace(&mut self.next, 0xff)
                } else {
                    self.output << 1
                };
            }
            _ => {}
        }
        None
    }

    /// Queue a byte to present on the falling edge that starts the next byte.
    pub(crate) fn reply(&mut self, value: u8) {
        self.next = value;
    }

    pub(crate) fn miso(&self) -> Option<bool> {
        self.selected.then_some(self.output & 0x80 != 0)
    }
}
