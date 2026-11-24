//! Deadline-driven UART 8N1 and the keyboard's PS/2 transmit framing.
use std::collections::VecDeque;

#[derive(Clone, Copy)]
pub enum TxFormat {
    Uart(u32),
    Ps2,
}

pub struct TxPins {
    pub data: bool,
    pub clock: Option<bool>,
}

const MAX_QUEUED_BYTES: usize = 16_384;

#[derive(Default)]
pub struct Transmitter {
    queue: VecDeque<u8>,
    byte: u8,
    phase: u8,
    deadline: Option<f64>,
}

impl Transmitter {
    pub fn active(&self) -> bool {
        !self.queue.is_empty() || self.deadline.is_some()
    }

    pub fn deadline(&self) -> Option<f64> {
        self.deadline
    }

    pub fn shift(&mut self, by: f64) {
        if let Some(at) = &mut self.deadline {
            *at += by;
        }
    }

    pub fn queue(&mut self, bytes: &[u8]) {
        self.queue.extend(
            bytes
                .iter()
                .copied()
                .take(MAX_QUEUED_BYTES.saturating_sub(self.queue.len())),
        );
    }

    pub fn arm(&mut self, now: f64) {
        if self.deadline.is_none() && !self.queue.is_empty() {
            self.deadline = Some(now);
        }
    }

    pub fn tick(&mut self, now: f64, format: TxFormat) -> TxPins {
        let ps2 = matches!(format, TxFormat::Ps2);
        if self.phase == 0 {
            let Some(byte) = self.queue.pop_front() else {
                self.deadline = None;
                return TxPins {
                    data: true,
                    clock: ps2.then_some(true),
                };
            };
            self.byte = byte;
        }
        let bits = if ps2 { self.phase / 3 } else { self.phase };
        let data = match bits {
            0 => 0,
            1..=8 => u64::from((self.byte >> (bits - 1)) & 1),
            9 if ps2 => u64::from(self.byte.count_ones().is_multiple_of(2)),
            _ => 1,
        };
        // PS/2 places data before a falling clock edge and holds it until clock returns high.
        let output = TxPins {
            data: data != 0,
            clock: ps2.then_some(self.phase % 3 != 1),
        };
        let (frame, rate) = match format {
            TxFormat::Uart(baud) => (10, baud),
            TxFormat::Ps2 => (33, 36_000),
        };
        self.phase = (self.phase + 1) % frame;
        self.deadline = Some(now + 1.0 / f64::from(rate));
        output
    }
}

#[derive(Default)]
pub struct Receiver {
    last: Option<bool>,
    deadline: Option<f64>,
    bit: u8,
    byte: u8,
}

impl Receiver {
    pub fn deadline(&self) -> Option<f64> {
        self.deadline
    }

    pub fn shift(&mut self, by: f64) {
        if let Some(at) = &mut self.deadline {
            *at += by;
        }
    }

    pub fn observe(&mut self, value: Option<bool>, now: f64, baud: u32) {
        if self.last == Some(true) && value == Some(false) && self.deadline.is_none() {
            self.deadline = Some(now + 0.5 / f64::from(baud));
            self.bit = 0;
            self.byte = 0;
        }
        self.last = value;
    }

    pub fn tick(&mut self, value: Option<bool>, now: f64, baud: u32) -> Option<u8> {
        self.deadline = None;
        let high = value?;
        match self.bit {
            0 if high => return None,
            1..=8 => self.byte |= u8::from(high) << (self.bit - 1),
            9 => return high.then_some(self.byte),
            _ => {}
        }
        self.bit += 1;
        self.deadline = Some(now + 1.0 / f64::from(baud));
        None
    }
}
