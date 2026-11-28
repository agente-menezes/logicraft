use crate::circuit::Signal;
use std::ops::{Index, Range};

/// A published digital capture has the same channels in every row.
#[derive(Clone, Default)]
pub struct TraceRows {
    values: Vec<Signal>,
    width: usize,
    len: usize,
}

impl TraceRows {
    pub(super) fn with_capacity(rows: usize, width: usize) -> Self {
        Self {
            values: Vec::with_capacity(rows * width),
            width,
            len: 0,
        }
    }

    pub(crate) fn push(&mut self, values: &[Signal]) {
        if self.len == 0 {
            self.width = values.len();
        }
        assert_eq!(self.width, values.len());
        self.values.extend_from_slice(values);
        self.len += 1;
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn get(&self, row: usize) -> Option<&[Signal]> {
        if row >= self.len {
            return None;
        }
        let start = row * self.width;
        Some(&self.values[start..start + self.width])
    }

    pub fn range(&self, range: Range<usize>) -> impl Iterator<Item = &[Signal]> {
        assert!(range.start <= range.end && range.end <= self.len);
        range.map(|row| &self[row])
    }

    #[cfg(test)]
    pub fn iter(&self) -> impl Iterator<Item = &[Signal]> {
        self.range(0..self.len)
    }

    #[cfg(test)]
    pub fn back(&self) -> Option<&[Signal]> {
        self.get(self.len.checked_sub(1)?)
    }

    pub(super) fn remove_column(&mut self, column: usize) {
        if column >= self.width {
            return;
        }
        let mut index = 0;
        self.values.retain(|_| {
            let keep = index != column;
            index += 1;
            if index == self.width {
                index = 0;
            }
            keep
        });
        self.width -= 1;
    }
}

impl Index<usize> for TraceRows {
    type Output = [Signal];

    fn index(&self, row: usize) -> &Self::Output {
        self.get(row).expect("trace row out of bounds")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_the_last_channel_keeps_the_rows_addressable() {
        let mut trace = TraceRows::default();
        trace.push(&[Signal::Z]);
        trace.push(&[Signal::Conflict]);
        let original = trace.clone();
        trace.remove_column(0);
        assert_eq!(trace.len(), 2);
        assert_eq!(trace.get(1), Some(&[][..]));
        assert!(trace.get(2).is_none());
        assert_eq!(trace.range(0..2).count(), 2);
        assert_eq!(&original[1], &[Signal::Conflict]);
    }
}
