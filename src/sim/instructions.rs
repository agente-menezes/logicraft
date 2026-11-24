use std::collections::VecDeque;

const LIMIT: usize = 512;

pub fn push_bounded<T>(queue: &mut VecDeque<T>, limit: usize, value: T) {
    if queue.len() == limit {
        queue.pop_front();
    }
    queue.push_back(value);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Instruction {
    pub address: u16,
    bytes: [u8; 3],
    len: u8,
}

impl Instruction {
    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }

    pub fn disassemble(&self) -> String {
        let (mnemonic, mode) = self.spec();
        if self.len < self.size() {
            return format!("{mnemonic} …");
        }
        let lo = self.bytes[1];
        let absolute = u16::from_le_bytes([lo, self.bytes[2]]);
        let operand = match mode {
            b'a' => "A".into(),
            b'i' => format!("#${lo:02X}"),
            b'z' => format!("${lo:02X}"),
            b'x' => format!("${lo:02X},X"),
            b'y' => format!("${lo:02X},Y"),
            b'b' => format!("${absolute:04X}"),
            b'X' => format!("${absolute:04X},X"),
            b'Y' => format!("${absolute:04X},Y"),
            b'p' => format!("(${lo:02X},X)"),
            b'q' => format!("(${lo:02X}),Y"),
            b'j' => format!("(${absolute:04X})"),
            b'r' => format!(
                "${:04X}",
                self.address
                    .wrapping_add(2)
                    .wrapping_add_signed(i16::from(lo as i8))
            ),
            _ => return mnemonic.into(),
        };
        format!("{mnemonic} {operand}")
    }

    fn spec(&self) -> (&str, u8) {
        let spec = OPCODES[usize::from(self.bytes[0])];
        (&spec[..3], spec.as_bytes()[3])
    }

    fn size(&self) -> u8 {
        match self.spec().1 {
            b'b' | b'X' | b'Y' | b'j' => 3,
            b'i' | b'z' | b'x' | b'y' | b'p' | b'q' | b'r' => 2,
            _ => 1,
        }
    }
}

#[derive(Default)]
pub(super) struct InstructionTrace {
    pub(super) rows: VecDeque<Instruction>,
    pending: bool,
}

impl InstructionTrace {
    pub(super) fn cancel(&mut self) {
        self.pending = false;
    }

    pub(super) fn read(&mut self, address: u16, value: u8, fetch: Option<bool>) {
        if let Some(accepted) = fetch {
            self.pending = accepted;
            if accepted {
                push_bounded(
                    &mut self.rows,
                    LIMIT,
                    Instruction {
                        address,
                        bytes: [value, 0, 0],
                        len: 1,
                    },
                );
            }
        } else if self.pending
            && let Some(row) = self.rows.back_mut()
            && row.len < row.size()
            && address == row.address.wrapping_add(u16::from(row.len))
        {
            row.bytes[usize::from(row.len)] = value;
            row.len += 1;
        }
    }
}

// NMOS opcode and addressing-mode lookup follows emu198x-mos-6502 0.6.0's decoder.
// The final letter specifies the operand format used by the trace.
#[rustfmt::skip]
const OPCODES: [&str; 256] = [
    "BRK ", "ORAp", "JAM ", "SLOp", "NOPz", "ORAz", "ASLz", "SLOz",
    "PHP ", "ORAi", "ASLa", "ANCi", "NOPb", "ORAb", "ASLb", "SLOb",
    "BPLr", "ORAq", "JAM ", "SLOq", "NOPx", "ORAx", "ASLx", "SLOx",
    "CLC ", "ORAY", "NOP ", "SLOY", "NOPX", "ORAX", "ASLX", "SLOX",
    "JSRb", "ANDp", "JAM ", "RLAp", "BITz", "ANDz", "ROLz", "RLAz",
    "PLP ", "ANDi", "ROLa", "ANCi", "BITb", "ANDb", "ROLb", "RLAb",
    "BMIr", "ANDq", "JAM ", "RLAq", "NOPx", "ANDx", "ROLx", "RLAx",
    "SEC ", "ANDY", "NOP ", "RLAY", "NOPX", "ANDX", "ROLX", "RLAX",
    "RTI ", "EORp", "JAM ", "SREp", "NOPz", "EORz", "LSRz", "SREz",
    "PHA ", "EORi", "LSRa", "ALRi", "JMPb", "EORb", "LSRb", "SREb",
    "BVCr", "EORq", "JAM ", "SREq", "NOPx", "EORx", "LSRx", "SREx",
    "CLI ", "EORY", "NOP ", "SREY", "NOPX", "EORX", "LSRX", "SREX",
    "RTS ", "ADCp", "JAM ", "RRAp", "NOPz", "ADCz", "RORz", "RRAz",
    "PLA ", "ADCi", "RORa", "ARRi", "JMPj", "ADCb", "RORb", "RRAb",
    "BVSr", "ADCq", "JAM ", "RRAq", "NOPx", "ADCx", "RORx", "RRAx",
    "SEI ", "ADCY", "NOP ", "RRAY", "NOPX", "ADCX", "RORX", "RRAX",
    "NOPi", "STAp", "NOPi", "SAXp", "STYz", "STAz", "STXz", "SAXz",
    "DEY ", "NOPi", "TXA ", "ANEi", "STYb", "STAb", "STXb", "SAXb",
    "BCCr", "STAq", "JAM ", "SHAq", "STYx", "STAx", "STXy", "SAXy",
    "TYA ", "STAY", "TXS ", "TASY", "SHYX", "STAX", "SHXY", "SHAY",
    "LDYi", "LDAp", "LDXi", "LAXp", "LDYz", "LDAz", "LDXz", "LAXz",
    "TAY ", "LDAi", "TAX ", "LXAi", "LDYb", "LDAb", "LDXb", "LAXb",
    "BCSr", "LDAq", "JAM ", "LAXq", "LDYx", "LDAx", "LDXy", "LAXy",
    "CLV ", "LDAY", "TSX ", "LASY", "LDYX", "LDAX", "LDXY", "LAXY",
    "CPYi", "CMPp", "NOPi", "DCPp", "CPYz", "CMPz", "DECz", "DCPz",
    "INY ", "CMPi", "DEX ", "AXSi", "CPYb", "CMPb", "DECb", "DCPb",
    "BNEr", "CMPq", "JAM ", "DCPq", "NOPx", "CMPx", "DECx", "DCPx",
    "CLD ", "CMPY", "NOP ", "DCPY", "NOPX", "CMPX", "DECX", "DCPX",
    "CPXi", "SBCp", "NOPi", "ISCp", "CPXz", "SBCz", "INCz", "ISCz",
    "INX ", "SBCi", "NOP ", "SBCi", "CPXb", "SBCb", "INCb", "ISCb",
    "BEQr", "SBCq", "JAM ", "ISCq", "NOPx", "SBCx", "INCx", "ISCx",
    "SED ", "SBCY", "NOP ", "ISCY", "NOPX", "SBCX", "INCX", "ISCX",
];
