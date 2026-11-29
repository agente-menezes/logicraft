use logicraft_circuit::Signal;
use logicraft_trace::{TraceHistory, TraceRows};
use proptest::prelude::*;
use std::collections::VecDeque;

fn signal(value: u8) -> Signal {
    match value {
        0 => Signal::Z,
        1 => Signal::Unknown,
        2 => Signal::Conflict,
        value => Signal::Bits(u64::from(value), u8::BITS as u8),
    }
}

proptest! {
    #[test]
    fn history_matches_a_queue_through_wrap_and_resize(
        width in 0usize..=4,
        initial_capacity in 1usize..=12,
        updates in prop::collection::vec((prop::option::of(1usize..=12), any::<i16>(), any::<[u8; 4]>()), 1..80),
    ) {
        let mut capacity = initial_capacity;
        let mut history = TraceHistory::default();
        let mut reference = VecDeque::<(f64, Vec<Signal>)>::new();
        for (resize, raw_time, raw_row) in updates {
            if let Some(new_capacity) = resize {
                capacity = new_capacity;
                history.trim(capacity);
            }
            let time = f64::from(raw_time);
            let row = raw_row[..width].iter().copied().map(signal).collect::<Vec<_>>();
            history.push(time, capacity, row.iter().copied());
            let monotonic_time = reference.back().map_or(time, |(last, _)| time.max(*last));
            reference.push_back((monotonic_time, row));
            while reference.len() > capacity {
                reference.pop_front();
            }

            let (times, rows) = history.snapshot();
            prop_assert!(times.iter().copied().eq(reference.iter().map(|(time, _)| *time)));
            prop_assert!(rows.iter().eq(reference.iter().map(|(_, row)| row.as_slice())));
        }
    }

    #[test]
    fn remove_columns_matches_independent_rows(
        width in 0usize..=4,
        input in prop::collection::vec(any::<[u8; 4]>(), 0..32),
        removals in prop::collection::vec(0usize..=5, 0..8),
    ) {
        let mut original = TraceRows::default();
        let mut reference = Vec::new();
        for row in input {
            let row = row[..width].iter().copied().map(signal).collect::<Vec<_>>();
            original.push(&row);
            reference.push(row);
        }
        let mut edited = original.clone();
        for column in removals {
            edited.remove_column(column);
            for row in &mut reference {
                if column < row.len() {
                    row.remove(column);
                }
            }
            prop_assert!(edited.iter().eq(reference.iter().map(Vec::as_slice)));
            prop_assert!(edited.get(edited.len()).is_none());
        }
        prop_assert!(original.iter().all(|row| row.len() == width));
    }
}
