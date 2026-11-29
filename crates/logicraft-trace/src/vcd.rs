//! Waveform export from a captured set of samples.

use crate::TraceRows;
use logicraft_circuit::{MAX_BUS_WIDTH, Signal};
use std::fmt::Write as _;
use std::io::{self, Write};
use std::ops::Range;

const CHUNK_BYTES: usize = 8 * 1024;
const NANOSECONDS_PER_SECOND: f64 = 1e9;
const NIBBLE_BITS: usize = u8::BITS as usize / 2;
const NIBBLE_MASK: u64 = (1 << NIBBLE_BITS) - 1;

/// Writes a VCD range from packed rows and channel metadata in column order.
/// If the timestamps do not cover the capture, each sample represents one tick.
pub fn write<'a>(
    destination: &mut dyn Write,
    rows: &TraceRows,
    times: &[f64],
    first_update: u64,
    channels: impl ExactSizeIterator<Item = (&'a str, u8)>,
    range: Range<usize>,
) -> io::Result<()> {
    let invalid_range = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "The VCD capture range is empty or invalid.",
        )
    };
    if channels.len() == 0 || range.is_empty() || range.end > rows.len() {
        return Err(invalid_range());
    }
    let first = &rows[range.start];
    if first.len() != channels.len() {
        return Err(invalid_range());
    }
    let first_selected_update = first_update
        .checked_add(range.start as u64)
        .ok_or_else(invalid_range)?;
    let timed = times.len() == rows.len();
    let origin = times.get(range.start).copied().unwrap_or(0.0);
    let basis = if timed {
        "Elapsed simulation time in nanoseconds."
    } else {
        "One tick per simulation update."
    };
    let mut output = format!(
        "$timescale 1 ns $end\n$comment Capture starts at update {first_selected_update}. {basis} $end\n$scope module circuit $end\n"
    );
    let mut observed_widths = vec![None; channels.len()];
    for sample in rows.range(range.clone()) {
        for (observed, &signal) in observed_widths.iter_mut().zip(sample) {
            if let Signal::Bits(_, width) = signal {
                *observed = (*observed).max(Some(width));
            }
        }
    }
    let wires: Vec<_> = channels
        .zip(observed_widths)
        .enumerate()
        .map(|(column, ((label, declared_width), observed))| {
            let width = observed.unwrap_or(declared_width);
            let mut reference: String = label
                .chars()
                .map(|ch| {
                    if ch.is_ascii_alphanumeric() || ch == '_' {
                        ch
                    } else {
                        '_'
                    }
                })
                .collect();
            if !reference.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_') {
                reference.insert(0, '_');
            }
            let identifier = format!("s{column}");
            let _ = writeln!(
                output,
                "$var wire {width} {identifier} {reference}_{column} $end"
            );
            (width, identifier)
        })
        .collect();
    output.push_str("$upscope $end\n$enddefinitions $end\n#0\n$dumpvars\n");
    for (column, &signal) in first.iter().enumerate() {
        let (width, identifier) = &wires[column];
        vcd_value(&mut output, *width, identifier, signal);
    }
    output.push_str("$end\n");
    for row in range.start + 1..range.end {
        if output.len() >= CHUNK_BYTES {
            destination.write_all(output.as_bytes())?;
            output.clear();
        }
        let tick = if timed {
            ((times[row] - origin).max(0.0) * NANOSECONDS_PER_SECOND).round() as u64
        } else {
            (row - range.start) as u64
        };
        let _ = writeln!(output, "#{tick}");
        for (column, (&before, &after)) in rows[row - 1].iter().zip(&rows[row]).enumerate() {
            if before != after {
                let (width, identifier) = &wires[column];
                vcd_value(&mut output, *width, identifier, after);
            }
        }
    }
    destination.write_all(output.as_bytes())
}

fn vcd_value(output: &mut String, width: u8, identifier: &str, signal: Signal) {
    let (prefix, separator) = if width == 1 { ("", "") } else { ("b", " ") };
    match signal {
        Signal::Bits(value, _) if width <= MAX_BUS_WIDTH => {
            const BINARY: [&str; 1 << NIBBLE_BITS] = [
                "0000", "0001", "0010", "0011", "0100", "0101", "0110", "0111", "1000", "1001",
                "1010", "1011", "1100", "1101", "1110", "1111",
            ];
            let bits = usize::from(width).max((u64::BITS - value.leading_zeros()).max(1) as usize);
            let first_width = (bits - 1) % NIBBLE_BITS + 1;
            let remaining = bits - first_width;
            let leading = BINARY[((value >> remaining) & NIBBLE_MASK) as usize];
            output.push_str(prefix);
            output.push_str(&leading[NIBBLE_BITS - first_width..]);
            for shift in (0..remaining).step_by(NIBBLE_BITS).rev() {
                output.push_str(BINARY[((value >> shift) & NIBBLE_MASK) as usize]);
            }
            output.push_str(separator);
            output.push_str(identifier);
            output.push('\n');
        }
        Signal::Bits(value, _) => {
            let _ = writeln!(
                output,
                "{prefix}{value:0width$b}{separator}{identifier}",
                width = width as usize
            );
        }
        Signal::PartialBus { .. } => {
            let binary = signal.display();
            let _ = writeln!(output, "b{} {identifier}", binary[2..].to_ascii_lowercase());
        }
        Signal::Z => {
            let _ = writeln!(output, "{prefix}z{separator}{identifier}");
        }
        Signal::Unknown | Signal::Conflict => {
            let _ = writeln!(output, "{prefix}x{separator}{identifier}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_rejects_missing_channel_metadata_without_writing_a_partial_dump() {
        let mut rows = TraceRows::default();
        rows.push(&[Signal::Bits(0, 1), Signal::Z]);
        let mut output = Vec::new();
        let failure = write(
            &mut output,
            &rows,
            &[0.0],
            0,
            [("clk", 1)].into_iter(),
            0..1,
        )
        .unwrap_err();
        assert_eq!(failure.kind(), io::ErrorKind::InvalidInput);
        assert!(output.is_empty());
    }
}
