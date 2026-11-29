//! Protocol decoding for packed digital samples.

use crate::TraceRows;
use logicraft_circuit::Signal;

const BYTE_BITS: u32 = u8::BITS;
const UART_START_CENTER: f64 = 0.5;
const UART_FIRST_DATA_CENTER: f64 = UART_START_CENTER + 1.0;
const UART_STOP_CENTER: f64 = UART_FIRST_DATA_CENTER + BYTE_BITS as f64;

/// A decoded event spans sample indices `first..=last`.
#[derive(Debug, PartialEq, Eq)]
pub struct Event {
    pub first: usize,
    pub last: usize,
    pub label: String,
    pub error: bool,
}

fn bit(rows: &TraceRows, index: usize, column: usize) -> Option<bool> {
    level(rows.get(index)?, column)
}

fn level(row: &[Signal], column: usize) -> Option<bool> {
    row.get(column)?.logic_level()
}

/// Decodes conventional 8-N-1 UART from rows with matching, chronological times.
pub fn uart(rows: &TraceRows, times: &[f64], data: usize, baud: u32) -> Vec<Event> {
    if baud == 0 || times.len() != rows.len() {
        return Vec::new();
    }
    let period = 1.0 / f64::from(baud);
    let mut events = Vec::new();
    let mut available_at = f64::NEG_INFINITY;
    for index in 1..times.len() {
        let start = times[index];
        if start < available_at
            || bit(rows, index - 1, data) != Some(true)
            || bit(rows, index, data) != Some(false)
        {
            continue;
        }
        let bit_index = |offset: f64| {
            times
                .partition_point(|time| *time <= start + offset * period)
                .saturating_sub(1)
        };
        if start + UART_STOP_CENTER * period > *times.last().unwrap() {
            break;
        }
        let mut byte = 0u8;
        let mut valid = bit(rows, bit_index(UART_START_CENTER), data) == Some(false);
        for offset in 0..BYTE_BITS {
            match bit(
                rows,
                bit_index(UART_FIRST_DATA_CENTER + f64::from(offset)),
                data,
            ) {
                Some(high) => byte |= u8::from(high) << offset,
                None => valid = false,
            }
        }
        let last = bit_index(UART_STOP_CENTER);
        valid &= bit(rows, last, data) == Some(true);
        events.push(Event {
            first: index,
            last,
            label: if valid {
                format!("0x{byte:02X}")
            } else {
                "Framing error".into()
            },
            error: !valid,
        });
        available_at = start + UART_STOP_CENTER * period;
    }
    events
}

/// Decodes I²C start, stop, address and data events from sampled bus levels.
pub fn i2c(rows: &TraceRows, data: usize, clock: usize) -> Vec<Event> {
    let mut events = Vec::new();
    let mut word = 0u8;
    let mut bits = 0;
    let mut first = 0;
    let mut address = true;
    let mut active = false;
    let mut previous = (None, None);
    for (index, row) in rows.iter().enumerate() {
        let current = (level(row, clock), level(row, data));
        let before = std::mem::replace(&mut previous, current);
        let ((Some(clock_before), Some(data_before)), (Some(clock), Some(data))) =
            (before, current)
        else {
            active = false;
            continue;
        };
        if clock_before && clock && data_before != data {
            let label = if data {
                "STOP"
            } else if active {
                "RESTART"
            } else {
                "START"
            };
            events.push(Event {
                first: index,
                last: index,
                label: label.into(),
                error: false,
            });
            active = !data;
            address = true;
            bits = 0;
            word = 0;
        } else if active && !clock_before && clock {
            if bits == 0 {
                first = index;
            }
            if bits == BYTE_BITS {
                let value = if address {
                    format!(
                        "0x{:02X} {}",
                        word >> 1,
                        if word & 1 == 0 { "W" } else { "R" }
                    )
                } else {
                    format!("0x{word:02X}")
                };
                let ack = if data { "NACK" } else { "ACK" };
                events.push(Event {
                    first,
                    last: index,
                    label: format!("{value} {ack}"),
                    error: false,
                });
                address = false;
                bits = 0;
                word = 0;
            } else {
                word = word << 1 | u8::from(data);
                bits += 1;
            }
        }
    }
    events
}

/// SPI channels and sampling options.
#[derive(Clone, Copy)]
pub struct Spi {
    pub data: usize,
    pub clock: usize,
    /// Optional active-low chip select.
    pub select: Option<usize>,
    pub falling: bool,
    pub lsb_first: bool,
}

/// Decodes complete SPI bytes. Deasserting select discards an incomplete byte.
pub fn spi(rows: &TraceRows, config: Spi) -> Vec<Event> {
    let mut events = Vec::new();
    let mut bits = 0;
    let mut first = 0;
    let mut word = 0u8;
    let mut previous = (None, false);
    for (index, row) in rows.iter().enumerate() {
        let clock = level(row, config.clock);
        let selected = config
            .select
            .is_none_or(|select| level(row, select) == Some(false));
        let (clock_before, selected_before) = std::mem::replace(&mut previous, (clock, selected));
        if clock.is_none() || clock_before.is_none() || !selected || !selected_before {
            bits = 0;
            word = 0;
            continue;
        }
        if clock_before == Some(config.falling) && clock == Some(!config.falling) {
            let Some(data) = level(row, config.data) else {
                bits = 0;
                word = 0;
                continue;
            };
            if bits == 0 {
                first = index;
            }
            let shift = if config.lsb_first {
                bits
            } else {
                BYTE_BITS - 1 - bits
            };
            word |= u8::from(data) << shift;
            bits += 1;
            if bits == BYTE_BITS {
                events.push(Event {
                    first,
                    last: index,
                    label: format!("0x{word:02X}"),
                    error: false,
                });
                word = 0;
                bits = 0;
            }
        }
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use rstest::rstest;

    const DATA: usize = 0;
    const CLOCK: usize = 1;
    const SELECT: usize = 2;

    fn logic(high: bool) -> Signal {
        Signal::Bits(u64::from(high), 1)
    }

    #[derive(Default)]
    struct Capture {
        rows: TraceRows,
        times: Vec<f64>,
    }

    fn push(capture: &mut Capture, time: f64, bits: &[bool]) {
        let row: Vec<_> = bits.iter().copied().map(logic).collect();
        capture.rows.push(&row);
        capture.times.push(time);
    }

    fn i2c_byte(emit: &mut impl FnMut(bool, bool), byte: u8, nack: bool) {
        for shift in (0..BYTE_BITS).rev() {
            let data = byte & (1 << shift) != 0;
            emit(data, false);
            emit(data, true);
        }
        emit(nack, false);
        emit(nack, true);
    }

    #[rstest]
    #[case::valid(true, "0xA5")]
    #[case::framing_error(false, "Framing error")]
    fn uart_uses_uneven_sample_spacing(#[case] stop: bool, #[case] label: &str) {
        let mut frame = Capture::default();
        let baud = 9600;
        let period = 1.0 / f64::from(baud);
        push(&mut frame, 0.0, &[true]);
        push(&mut frame, period, &[false]);
        for bit in 0..8 {
            let time = f64::from(bit + 2) * period;
            push(&mut frame, time, &[0xA5 & (1 << bit) != 0]);
            push(&mut frame, time + period * 0.1, &[0xA5 & (1 << bit) != 0]);
        }
        push(&mut frame, 10.0 * period, &[stop]);
        push(&mut frame, 11.0 * period, &[true]);
        let events = uart(&frame.rows, &frame.times, DATA, baud);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].label, label);
        assert_eq!(events[0].error, !stop);
    }

    #[test]
    fn i2c_decodes_start_address_direction_ack_data_nack_and_stop() {
        let mut frame = Capture::default();
        let mut emit = |data, clock| {
            let time = frame.rows.len() as f64 / 400_000.0;
            push(&mut frame, time, &[data, clock]);
        };
        emit(true, true);
        emit(false, true);
        for (byte, nack) in [(0xA1, false), (0x52, true)] {
            i2c_byte(&mut emit, byte, nack);
        }
        emit(false, false);
        emit(false, true);
        emit(true, true);
        let events = i2c(&frame.rows, DATA, CLOCK);
        assert_eq!(
            events
                .iter()
                .map(|event| event.label.as_str())
                .collect::<Vec<_>>(),
            ["START", "0x50 R ACK", "0x52 NACK", "STOP"]
        );
    }

    #[test]
    fn i2c_restarts_address_decoding_without_a_stop() {
        let mut frame = Capture::default();
        let mut emit = |data, clock| {
            let time = frame.rows.len() as f64;
            push(&mut frame, time, &[data, clock]);
        };
        emit(true, true);
        emit(false, true);
        i2c_byte(&mut emit, 0xA0, false);
        emit(true, false);
        emit(true, true);
        emit(false, true);
        i2c_byte(&mut emit, 0xA1, false);
        emit(true, true);
        let events = i2c(&frame.rows, DATA, CLOCK);
        assert_eq!(
            events
                .iter()
                .map(|event| event.label.as_str())
                .collect::<Vec<_>>(),
            ["START", "0x50 W ACK", "RESTART", "0x50 R ACK", "STOP"]
        );
    }

    #[test]
    fn spi_without_chip_select_emits_only_complete_bytes() {
        let mut waveform = Capture::default();
        let spi = Spi {
            data: DATA,
            clock: CLOCK,
            select: None,
            falling: false,
            lsb_first: false,
        };
        let mut emit = |data, clock| {
            let next = waveform.rows.len() as f64;
            push(&mut waveform, next, &[data, clock]);
        };
        for bit in (0..BYTE_BITS).rev() {
            let high = 0xab & (1 << bit) != 0;
            emit(high, false);
            emit(high, true);
        }
        emit(true, false);
        emit(true, true);
        let events = super::spi(&waveform.rows, spi);
        assert_eq!(
            events,
            [Event {
                first: 1,
                last: (2 * BYTE_BITS - 1) as usize,
                label: "0xAB".into(),
                error: false,
            }]
        );
    }

    proptest! {
        #[test]
        fn spi_only_decodes_complete_selected_words(
            byte in any::<u8>(),
            falling in any::<bool>(),
            lsb_first in any::<bool>(),
            discarded_bits in 1..BYTE_BITS,
        ) {
            let mut rows = TraceRows::default();
            let idle = logic(falling);
            let active = logic(!falling);
            for _ in 0..discarded_bits {
                rows.push(&[logic(true), idle, logic(false)]);
                rows.push(&[logic(true), active, logic(false)]);
            }
            rows.push(&[logic(false), idle, logic(true)]);
            rows.push(&[logic(false), active, logic(true)]);
            rows.push(&[Signal::Unknown, idle, logic(false)]);
            rows.push(&[Signal::Unknown, active, logic(false)]);
            let first = rows.len() + 1;
            for bit in 0..BYTE_BITS {
                let bit = if lsb_first { bit } else { BYTE_BITS - 1 - bit };
                let data = byte & (1 << bit) != 0;
                // The value on the unsampled edge is deliberately opposite.
                rows.push(&[logic(!data), idle, logic(false)]);
                rows.push(&[logic(data), active, logic(false)]);
            }
            let config = Spi { data: DATA, clock: CLOCK, select: Some(SELECT), falling, lsb_first };
            let events = super::spi(&rows, config);
            prop_assert_eq!(events, [Event {
                first,
                last: rows.len() - 1,
                label: format!("0x{byte:02X}"),
                error: false,
            }]);
        }
    }
}
