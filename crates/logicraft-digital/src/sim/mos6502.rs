use super::{Signal, bits, instructions::InstructionTrace};
use emu198x_mos_6502::M6502;

#[derive(Clone)]
pub(super) struct Cpu {
    core: M6502,
    clock: Option<u64>,
    reset_held: bool,
}

impl Default for Cpu {
    fn default() -> Self {
        let mut core = M6502::new();
        core.reset();
        Self {
            core,
            clock: None,
            reset_held: false,
        }
    }
}

impl Cpu {
    pub(super) fn reconnect(&self) -> Self {
        Self {
            // Establish the new circuit's clock level before accepting an edge.
            clock: None,
            ..self.clone()
        }
    }

    pub(super) fn cycle(
        &mut self,
        control: [Option<u64>; 6],
        data: Signal,
        trace: Option<&mut InstructionTrace>,
    ) -> [Signal; 4] {
        let [clock, reset, rdy, irq, nmi, so] = control;
        let falling = self.clock == Some(1) && clock == Some(0);
        self.clock = clock;
        let core = &mut self.core;
        if reset == Some(0) {
            if !self.reset_held && core.total_cycles != 0 {
                core.reset();
            }
            self.reset_held = true;
            if let Some(trace) = trace {
                trace.cancel();
            }
        } else {
            self.reset_held = false;
            if falling {
                // Complete the bus transaction and publish the next cycle's pins.
                core.irq = irq == Some(0);
                core.nmi = nmi == Some(0);
                core.so = so != Some(0);
                let read_byte = match data {
                    Signal::Bits(value, 8) => Some(value as u8),
                    Signal::Z => Some(0xff),
                    _ => None,
                };
                core.rdy = rdy != Some(0) && read_byte.is_some();
                core.data_in = read_byte.unwrap_or(0xff);
                let sample = trace
                    .as_ref()
                    .filter(|_| core.rdy && core.rw && core.reset_phase == 0 && !core.halted)
                    .map(|_| (core.addr, core.data_in, core.sync, core.regs.pc));
                core.tick();
                if let (Some(trace), Some((address, byte, sync, pc))) = (trace, sample) {
                    // An interrupt can discard a SYNC read without advancing PC.
                    trace.read(
                        address,
                        byte,
                        sync.then(|| core.regs.pc == pc.wrapping_add(1)),
                    );
                }
            }
        }
        [
            bits(u64::from(core.addr), 16),
            bits(u64::from(core.rw), 1),
            bits(u64::from(core.sync), 1),
            if core.rw {
                Signal::Z
            } else {
                bits(u64::from(core.data), 8)
            },
        ]
    }
}
