//! Seven-bit I²C target transport. The caller supplies resolved wire levels and pull-ups.

pub trait Device {
    fn address(&mut self, address: u8, read: bool) -> bool;
    fn write(&mut self, byte: u8) -> bool;
    fn read(&mut self) -> u8;
    fn stop(&mut self) {}
}

#[derive(Clone, Copy)]
enum Next {
    Idle,
    Receive,
    Send,
}

#[derive(Clone, Copy, Default)]
enum Phase {
    #[default]
    Idle,
    Receive {
        address: bool,
        value: u8,
        bits: u8,
        valid: bool,
    },
    AckSetup {
        low: bool,
        next: Next,
    },
    AckClock(Next),
    AckDone(Next),
    Send {
        value: u8,
        left: u8,
    },
    ReadAck,
}

#[derive(Default)]
pub struct Target {
    scl: Option<bool>,
    sda: Option<bool>,
    pull_low: bool,
    active: bool,
    phase: Phase,
}

impl Target {
    /// Returns true to drive SDA low and false to release it.
    pub fn update(
        &mut self,
        scl: Option<bool>,
        sda: Option<bool>,
        device: &mut impl Device,
    ) -> bool {
        let previous_clock = std::mem::replace(&mut self.scl, scl);
        let previous_data = std::mem::replace(&mut self.sda, sda);
        match (previous_clock, scl) {
            (Some(true), Some(true)) => match (previous_data, sda) {
                (Some(true), Some(false)) => {
                    self.active = true;
                    self.pull_low = false;
                    self.phase = Self::receiving(true);
                }
                (Some(false), Some(true)) => {
                    if std::mem::take(&mut self.active) {
                        device.stop();
                    }
                    self.pull_low = false;
                    self.phase = Phase::Idle;
                }
                _ => {}
            },
            (Some(false), Some(true)) => self.rising(sda, device),
            (Some(true), Some(false)) => self.falling(device),
            _ => {}
        }
        self.pull_low
    }

    fn receiving(address: bool) -> Phase {
        Phase::Receive {
            address,
            value: 0,
            bits: 0,
            valid: true,
        }
    }

    fn rising(&mut self, sda: Option<bool>, device: &mut impl Device) {
        self.phase = match self.phase {
            Phase::Receive {
                address,
                value,
                bits,
                valid,
            } => {
                let value = (value << 1) | u8::from(sda.unwrap_or(false));
                let valid = valid && sda.is_some();
                if bits < 7 {
                    Phase::Receive {
                        address,
                        value,
                        bits: bits + 1,
                        valid,
                    }
                } else {
                    let read = address && value & 1 != 0;
                    let ack = valid
                        && if address {
                            device.address(value >> 1, read)
                        } else {
                            device.write(value)
                        };
                    let next = match (ack, read) {
                        (false, _) => Next::Idle,
                        (true, false) => Next::Receive,
                        (true, true) => Next::Send,
                    };
                    Phase::AckSetup { low: ack, next }
                }
            }
            Phase::AckClock(next) => Phase::AckDone(next),
            Phase::Send { value, left } if left > 0 => Phase::Send {
                value,
                left: left - 1,
            },
            Phase::ReadAck => Phase::AckDone(if sda == Some(false) {
                Next::Send
            } else {
                Next::Idle
            }),
            phase => phase,
        };
    }

    fn falling(&mut self, device: &mut impl Device) {
        self.phase = match self.phase {
            Phase::AckSetup { low, next } => {
                self.pull_low = low;
                Phase::AckClock(next)
            }
            Phase::AckDone(next) => {
                self.pull_low = false;
                match next {
                    Next::Idle => Phase::Idle,
                    Next::Receive => Self::receiving(false),
                    Next::Send => {
                        let value = device.read();
                        self.pull_low = value & 0x80 == 0;
                        Phase::Send { value, left: 8 }
                    }
                }
            }
            Phase::Send { left: 0, .. } => {
                self.pull_low = false;
                Phase::ReadAck
            }
            Phase::Send { value, left } => {
                self.pull_low = value & (1 << (left - 1)) == 0;
                self.phase
            }
            phase => phase,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Memory {
        writes: Vec<u8>,
        reads: u8,
        stops: u8,
    }

    impl Device for Memory {
        fn address(&mut self, address: u8, _: bool) -> bool {
            address == 0x52
        }
        fn write(&mut self, byte: u8) -> bool {
            self.writes.push(byte);
            true
        }
        fn read(&mut self) -> u8 {
            self.reads += 1;
            0xa4 + self.reads
        }
        fn stop(&mut self) {
            self.stops += 1;
        }
    }

    #[test]
    fn addressed_write_repeated_start_read_and_stop() {
        let mut target = Target::default();
        let mut device = Memory::default();
        let mut low = false;
        let mut wire = |clock, released| {
            low = target.update(Some(clock), Some(released && !low), &mut device);
            let resolved = released && !low;
            // Feed the actual open-drain level back through the simulator's next delta.
            assert_eq!(target.update(Some(clock), Some(resolved), &mut device), low);
            resolved
        };
        let send = |wire: &mut dyn FnMut(bool, bool) -> bool, byte: u8| {
            for shift in (0..8).rev() {
                let bit = byte & (1 << shift) != 0;
                wire(false, bit);
                wire(true, bit);
            }
            wire(false, true);
            let ack = !wire(true, true);
            wire(false, true);
            ack
        };

        wire(true, true);
        wire(true, false);
        assert!(!send(&mut wire, 0xa2));
        wire(false, false);
        wire(true, false);
        wire(true, true);

        wire(true, false);
        assert!(send(&mut wire, 0xa4));
        assert!(send(&mut wire, 0x37));
        wire(false, true);
        wire(true, true);
        wire(true, false);
        assert!(send(&mut wire, 0xa5));

        for (expected, last) in [(0xa5, false), (0xa6, true)] {
            let mut value = 0;
            for _ in 0..8 {
                value = (value << 1) | u8::from(wire(true, true));
                wire(false, true);
            }
            assert_eq!(value, expected);
            wire(false, last);
            assert_eq!(wire(true, last), last);
            wire(false, last);
        }
        wire(false, false);
        wire(true, false);
        assert!(wire(true, true));
        assert_eq!(device.writes, [0x37]);
        assert_eq!(device.reads, 2);
        assert_eq!(device.stops, 2);
    }
}
