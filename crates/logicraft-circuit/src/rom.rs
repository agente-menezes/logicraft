use std::fmt::Write;
use std::ops::Range;
use std::sync::OnceLock;

pub const MAX_ADDRESS_BITS: u8 = 24;
pub const CAPACITY: u32 = 1 << MAX_ADDRESS_BITS;

// Longer images are read by searching the runs.
const DECODED_WORDS: u32 = 1 << 16;

#[derive(Clone, Debug, Default)]
pub struct RomImage {
    // Each run ends at an exclusive address. Repeated values stay compressed.
    runs: Vec<(u32, u64)>,
    // Every word of a short image, filled in by its first read.
    decoded: OnceLock<Box<[u64]>>,
}

impl PartialEq for RomImage {
    fn eq(&self, other: &Self) -> bool {
        self.runs == other.runs
    }
}

impl Eq for RomImage {}

impl RomImage {
    pub fn from_words(words: impl IntoIterator<Item = u64>) -> Result<Self, &'static str> {
        let mut image = Self::default();
        for word in words {
            image.push(1, word)?;
        }
        Ok(image)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, &'static str> {
        Self::from_words(bytes.iter().copied().map(u64::from))
    }

    pub fn fits(&self, start: u32, capacity: u32, max_word: u64) -> bool {
        start <= capacity
            && self.len() <= capacity - start
            && self.runs.iter().all(|&(_, word)| word <= max_word)
    }

    pub fn patched(&self, start: u32, patch: &Self) -> Result<Self, &'static str> {
        let end = start
            .checked_add(patch.len())
            .filter(|&end| end <= CAPACITY)
            .ok_or("Memory patch exceeds the address limit.")?;
        if patch.is_empty() {
            return Ok(self.clone());
        }
        let mut image = Self::default();
        self.copy_range(&mut image, 0, start)?;
        patch.copy_range(&mut image, 0, patch.len())?;
        self.copy_range(&mut image, end, self.len().max(end))?;
        Ok(image)
    }

    fn copy_range(&self, target: &mut Self, start: u32, end: u32) -> Result<(), &'static str> {
        for (count, word) in self.runs_in(start..end) {
            target.push(count, word)?;
        }
        Ok(())
    }

    fn runs_in(&self, range: Range<u32>) -> impl Iterator<Item = (u32, u64)> + '_ {
        let mut address = range.start;
        let first = self.runs.partition_point(|&(end, _)| end <= address);
        let mut runs = self.runs[first..].iter().copied();
        std::iter::from_fn(move || {
            if address >= range.end {
                return None;
            }
            let (stop, word) = runs.next().unwrap_or((range.end, 0));
            let stop = stop.min(range.end);
            let count = stop - address;
            address = stop;
            Some((count, word))
        })
    }

    pub fn words_in(&self, range: Range<u32>) -> impl Iterator<Item = u64> + '_ {
        self.runs_in(range)
            .flat_map(|(count, word)| std::iter::repeat_n(word, count as usize))
    }

    pub fn from_text(text: &str) -> Result<Self, &'static str> {
        let mut image = Self::default();
        for word in text
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
        {
            let (count, word) = match word.split_once('*') {
                Some((count, word)) => (
                    count
                        .parse::<u32>()
                        .ok()
                        .filter(|&n| n != 0)
                        .ok_or("Enter a positive repeat count.")?,
                    word,
                ),
                None => (1, word),
            };
            let hex = crate::numeric::hex_digits(word).unwrap_or(word);
            let value = u64::from_str_radix(hex, 16)
                .map_err(|_| "Enter hexadecimal words up to 64 bits.")?;
            image.push(count, value)?;
        }
        Ok(image)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn len(&self) -> u32 {
        self.runs.last().map_or(0, |&(end, _)| end)
    }

    pub fn push(&mut self, count: u32, word: u64) -> Result<(), &'static str> {
        let end = self
            .len()
            .checked_add(count)
            .filter(|&n| n <= CAPACITY)
            .ok_or("ROM data exceeds the 24-bit address limit.")?;
        self.decoded = OnceLock::new();
        if let Some(run) = self.runs.last_mut()
            && run.1 == word
        {
            run.0 = end;
        } else {
            self.runs.push((end, word));
        }
        Ok(())
    }

    #[inline]
    pub fn word(&self, address: u32) -> u64 {
        if self.len() <= DECODED_WORDS {
            let decoded = self.decoded.get_or_init(|| self.words().collect());
            return decoded.get(address as usize).copied().unwrap_or(0);
        }
        self.runs
            .get(self.runs.partition_point(|&(end, _)| end <= address))
            .map_or(0, |&(_, word)| word)
    }

    pub fn words(&self) -> impl Iterator<Item = u64> + '_ {
        let mut start = 0;
        self.runs.iter().flat_map(move |&(end, word)| {
            let count = end - start;
            start = end;
            std::iter::repeat_n(word, count as usize)
        })
    }

    pub fn to_text(&self) -> String {
        let mut text = String::new();
        let mut start = 0;
        for &(end, word) in &self.runs {
            if start != 0 {
                text.push(',');
            }
            if end - start > 1 {
                let _ = write!(text, "{}*", end - start);
            }
            let _ = write!(text, "{word:x}");
            start = end;
        }
        text
    }
}

pub fn export_words(
    mut output: impl std::io::Write,
    width: u8,
    addresses: Range<usize>,
    mut read: impl FnMut(usize) -> Option<u64>,
) -> std::io::Result<()> {
    for address in addresses {
        let word = read(address).ok_or_else(|| {
            std::io::Error::other(format!("Address 0x{address:X} has no known value."))
        })?;
        if width == 8 {
            output.write_all(&[word as u8])?;
        } else {
            writeln!(output, "{word:X}")?;
        }
    }
    output.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequential_ranges_clip_runs_and_include_uninitialized_words() {
        let image = RomImage::from_text("3*12,2*34,56").unwrap();
        assert_eq!(
            image.words_in(2..8).collect::<Vec<_>>(),
            [0x12, 0x34, 0x34, 0x56, 0, 0]
        );
        assert_eq!(image.words_in(7..9).collect::<Vec<_>>(), [0, 0]);
        assert_eq!(image.words_in(3..3).count(), 0);
        let patch = RomImage::from_text("2*ff").unwrap();
        assert_eq!(
            image.patched(7, &patch).unwrap().to_text(),
            "3*12,2*34,56,0,2*ff"
        );
    }
}
