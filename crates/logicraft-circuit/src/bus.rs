use crate::signal::MAX_BUS_WIDTH;

const MAX_SPLITTER_PINS_PER_SIDE: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BitRange {
    pub start: u8,
    pub width: u8,
}

impl BitRange {
    fn end(self) -> u8 {
        self.start + self.width
    }

    pub fn label(self) -> String {
        if self.width == 1 {
            self.start.to_string()
        } else {
            format!("{}–{}", self.start, self.end() - 1)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ports {
    pub inputs: Vec<BitRange>,
    pub outputs: Vec<BitRange>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Splitter {
    pub inputs: String,
    pub outputs: String,
    pub spacing: u8,
    pub ports: Result<Ports, &'static str>,
}

impl Splitter {
    pub fn new(inputs: String, outputs: String, spacing: u8) -> Self {
        let ports = (|| {
            let inputs = parse_ports(&inputs)?;
            let outputs = parse_ports(&outputs)?;
            let mut sorted = inputs.clone();
            sorted.sort_unstable_by_key(|range| range.start);
            let mut width = 0;
            for range in sorted {
                if range.start != width {
                    return Err("Input ranges must cover each bit once, starting at bit 0.");
                }
                width = range.end();
            }
            if outputs.iter().any(|range| range.end() > width) {
                return Err("An output refers to a bit outside the input bus.");
            }
            Ok(Ports { inputs, outputs })
        })();
        Self {
            inputs,
            outputs,
            spacing,
            ports,
        }
    }
}

impl Default for Splitter {
    fn default() -> Self {
        Self::new("4,4".into(), "8".into(), 1)
    }
}

fn parse_ports(text: &str) -> Result<Vec<BitRange>, &'static str> {
    const SYNTAX: &str = "Use widths (4,4), ranges (0-3,4-7), or repeats (1*8).";
    const WIDTH: &str = "Bus positions and widths must fit within 64 bits.";
    let mut ports = Vec::new();
    let mut end = 0;
    for token in text
        .split(',')
        .filter(|token| !token.is_empty())
        .map(str::trim)
    {
        let (start, width, count) = if let Some((width, count)) = token.split_once('*') {
            (
                end,
                integer(width).ok_or(SYNTAX)?,
                integer(count).ok_or(SYNTAX)?,
            )
        } else if let Some((a, b)) = token.split_once('-') {
            let a = integer(a).ok_or(SYNTAX)?;
            let b = integer(b).ok_or(SYNTAX)?;
            if a >= MAX_BUS_WIDTH || b >= MAX_BUS_WIDTH {
                return Err(WIDTH);
            }
            (a.min(b), a.abs_diff(b) + 1, 1)
        } else {
            (end, integer(token).ok_or(SYNTAX)?, 1)
        };
        for i in 0..u16::from(count) {
            let position = u16::from(start) + i * u16::from(width);
            if width == 0 || position + u16::from(width) > u16::from(MAX_BUS_WIDTH) {
                return Err(WIDTH);
            }
            if ports.len() == MAX_SPLITTER_PINS_PER_SIDE {
                return Err("Use at most 256 pins per side.");
            }
            let range = BitRange {
                start: position as u8,
                width,
            };
            end = end.max(range.end());
            ports.push(range);
        }
    }
    if ports.is_empty() {
        ports.push(BitRange { start: 0, width: 1 });
    }
    Ok(ports)
}

fn integer(text: &str) -> Option<u8> {
    let text = text.trim();
    let text = text.strip_prefix('+').unwrap_or(text);
    if let Some(hex) = crate::numeric::hex_digits(text).or_else(|| text.strip_prefix('#')) {
        u8::from_str_radix(hex, 16).ok()
    } else if text.len() > 1 && text.starts_with('0') {
        u8::from_str_radix(text, 8).ok()
    } else {
        text.parse().ok()
    }
}
