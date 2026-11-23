use crate::circuit::{Kind, Signal};
use crate::keypad::{KEY_BITS, Tone};
use crate::sim::Simulator;
use crate::terminal::{KeyboardMode, Telnet, TelnetStatus, TerminalSettings};
use std::collections::{HashMap, VecDeque};

const MAX_QUEUED_BYTES: usize = 16_384;

#[derive(Default)]
struct Transmitter {
    queue: VecDeque<u8>,
    byte: u8,
    phase: u8,
    deadline: Option<f64>,
}

impl Transmitter {
    fn queue(&mut self, bytes: &[u8]) {
        self.queue.extend(
            bytes
                .iter()
                .copied()
                .take(MAX_QUEUED_BYTES.saturating_sub(self.queue.len())),
        );
    }

    fn arm(&mut self, now: f64) {
        if self.deadline.is_none() && !self.queue.is_empty() {
            self.deadline = Some(now);
        }
    }

    fn tick(&mut self, now: f64, baud: u32, ps2: bool) -> Signal {
        if self.phase == 0 {
            let Some(byte) = self.queue.pop_front() else {
                self.deadline = None;
                return Signal::Bits(if ps2 { 3 } else { 1 }, if ps2 { 2 } else { 1 });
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
        let output = if ps2 {
            // Place data before a falling edge and hold it until the clock returns high.
            Signal::Bits(data | (u64::from(self.phase % 3 != 1) << 1), 2)
        } else {
            Signal::Bits(data, 1)
        };
        let (frame, rate) = if ps2 { (33, 36_000) } else { (10, baud) };
        self.phase = (self.phase + 1) % frame;
        self.deadline = Some(now + 1.0 / f64::from(rate));
        output
    }
}

#[derive(Default)]
struct Receiver {
    last: Option<bool>,
    deadline: Option<f64>,
    bit: u8,
    byte: u8,
}

impl Receiver {
    fn observe(&mut self, value: Option<bool>, now: f64, baud: u32) {
        if self.last == Some(true) && value == Some(false) && self.deadline.is_none() {
            self.deadline = Some(now + 0.5 / f64::from(baud));
            self.bit = 0;
            self.byte = 0;
        }
        self.last = value;
    }

    fn tick(&mut self, value: Option<bool>, now: f64, baud: u32) -> Option<u8> {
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

struct Port {
    index: usize,
    key: (usize, usize),
    settings: TerminalSettings,
    kind: Kind,
    tx: Transmitter,
    rx: Receiver,
    telnet: Option<Telnet>,
}

impl Port {
    fn receive_level(&self, sim: &Simulator) -> Option<bool> {
        match sim.peripheral_input(self.index, 0) {
            Signal::Bits(value, 1) => Some(value != 0),
            _ => None,
        }
    }

    fn can_send(&self) -> bool {
        if self.kind == Kind::Terminal {
            self.settings.tx
        } else {
            self.settings.keyboard_mode != KeyboardMode::Matrix
        }
    }
}

#[derive(Default)]
pub struct Peripherals {
    ports: Vec<Port>,
    tones: Vec<(usize, Tone)>,
}

impl Peripherals {
    pub fn build(sim: &mut Simulator, previous: Self, network: bool, preserve: bool) -> Self {
        let mut available: HashMap<_, _> = previous
            .ports
            .into_iter()
            .filter_map(|port| Some((port.settings.port, port.telnet?)))
            .filter(|(_, telnet)| preserve && telnet.status() != TelnetStatus::Unavailable)
            .collect();
        let mut ports = Vec::new();
        for (index, key, kind, settings) in sim.terminal_nodes() {
            let telnet = (kind == Kind::Terminal && settings.telnet && network).then(|| {
                available
                    .remove(&settings.port)
                    .unwrap_or_else(|| Telnet::bind(settings.port))
            });
            if kind == Kind::Terminal {
                let status = telnet.as_ref().map_or(TelnetStatus::Off, Telnet::status);
                sim.terminal_status(key, status);
            }
            ports.push(Port {
                index,
                key,
                settings,
                kind,
                tx: Transmitter::default(),
                rx: Receiver::default(),
                telnet,
            });
        }
        let tones = sim
            .tone_keypads()
            .map(|index| (index, Tone::default()))
            .collect();
        let mut rack = Self { ports, tones };
        rack.observe(sim, 0.0);
        rack
    }

    pub fn enqueue(&mut self, sim: &mut Simulator, index: usize, bytes: &[u8]) {
        if let Some(port) = self
            .ports
            .iter_mut()
            .find(|port| port.key == (0, index) && port.can_send())
        {
            port.tx.queue(bytes);
            if port.kind == Kind::Terminal && port.settings.local_echo {
                for &byte in bytes {
                    sim.terminal_byte(port.key, byte);
                }
            }
        }
    }

    pub fn observe(&mut self, sim: &Simulator, now: f64) {
        for port in &mut self.ports {
            if port.kind == Kind::Terminal && port.settings.rx {
                port.rx
                    .observe(port.receive_level(sim), now, port.settings.baud);
            }
        }
    }

    pub fn arm(&mut self, now: f64) {
        for port in &mut self.ports {
            port.tx.arm(now);
        }
    }

    pub fn keypad_button(
        &mut self,
        sim: &mut Simulator,
        index: usize,
        key: Option<u8>,
        now: f64,
        running: bool,
    ) {
        let Some((_, tone)) = self
            .tones
            .iter_mut()
            .find(|(candidate, _)| *candidate == index)
        else {
            return;
        };
        let key = key.filter(|&key| key < KEY_BITS);
        sim.set_source(index, Signal::Bits(key.map_or(0, |key| 1 << key), KEY_BITS));
        if key.is_some() || !running {
            tone.select(key, now);
            sim.set_keypad_pwm(index, false);
        } else {
            tone.release(now);
        }
    }

    pub fn deadline(&self) -> Option<f64> {
        self.ports
            .iter()
            .flat_map(|port| [port.rx.deadline, port.tx.deadline])
            .flatten()
            .chain(self.tones.iter().filter_map(|(_, tone)| tone.deadline()))
            .min_by(f64::total_cmp)
    }

    pub fn shift(&mut self, by: f64) {
        for port in &mut self.ports {
            for deadline in [&mut port.rx.deadline, &mut port.tx.deadline]
                .into_iter()
                .flatten()
            {
                *deadline += by;
            }
        }
        for (_, tone) in &mut self.tones {
            tone.shift(by);
        }
    }

    pub fn tick(&mut self, sim: &mut Simulator, now: f64) {
        for (index, tone) in &mut self.tones {
            if tone.deadline().is_some_and(|at| (at - now).abs() < 1e-9) {
                sim.set_keypad_pwm(*index, tone.tick(now));
            }
        }
        for port in &mut self.ports {
            if port.rx.deadline.is_some_and(|at| (at - now).abs() < 1e-9) {
                let input = port.receive_level(sim);
                if let Some(byte) = port.rx.tick(input, now, port.settings.baud) {
                    if let Some(net) = &mut port.telnet {
                        net.send(byte);
                    }
                    if let Some(reply) = sim.terminal_byte(port.key, byte)
                        && port.settings.tx
                    {
                        port.tx.queue(reply);
                        port.tx.arm(now);
                    }
                }
            }
        }
        for port in &mut self.ports {
            if port.tx.deadline.is_some_and(|at| (at - now).abs() < 1e-9) {
                let ps2 =
                    port.kind == Kind::Keyboard && port.settings.keyboard_mode == KeyboardMode::Ps2;
                sim.set_source(port.index, port.tx.tick(now, port.settings.baud, ps2));
            }
        }
    }

    pub fn poll_network(&mut self, sim: &mut Simulator) -> bool {
        let mut changed = false;
        for port in &mut self.ports {
            if let Some(telnet) = &mut port.telnet {
                let mut data = Vec::new();
                telnet.poll(&mut data);
                changed |= sim.terminal_status(port.key, telnet.status());
                if !data.is_empty() && port.settings.tx {
                    port.tx.queue(&data);
                    if port.settings.local_echo {
                        for byte in data {
                            sim.terminal_byte(port.key, byte);
                        }
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    pub fn network_active(&self) -> bool {
        self.ports.iter().any(|port| port.telnet.is_some())
    }

    pub fn active(&self) -> bool {
        self.tones.iter().any(|(_, tone)| tone.deadline().is_some())
            || self.ports.iter().any(|port| {
                port.telnet.is_some()
                    || !port.tx.queue.is_empty()
                    || port.tx.deadline.is_some()
                    || port.rx.deadline.is_some()
            })
    }
}
