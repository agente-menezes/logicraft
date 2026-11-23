use std::fmt::Write;

pub const MAX_ADDRESS_BITS: u8 = 24;
const CAPACITY: u32 = 1 << MAX_ADDRESS_BITS;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RomImage {
    // Each run ends at an exclusive address. Repeated values stay compressed.
    runs: Vec<(u32, u64)>,
}

impl RomImage {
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
            let hex = word
                .strip_prefix("0x")
                .or_else(|| word.strip_prefix("0X"))
                .unwrap_or(word);
            let value = u64::from_str_radix(hex, 16)
                .map_err(|_| "Enter hexadecimal words up to 64 bits.")?;
            image.push(count, value)?;
        }
        Ok(image)
    }

    pub fn from_xml(value: roxmltree::Node<'_, '_>) -> Result<Self, &'static str> {
        let mut fields = value.children().filter(roxmltree::Node::is_element);
        let Some(length) = fields.next() else {
            return Self::from_text(value.text().unwrap_or_default());
        };
        let length = length
            .text()
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|&n| n <= CAPACITY)
            .ok_or("Invalid ROM length.")?;
        let mut image = Self::default();
        for field in fields {
            let word = field
                .text()
                .and_then(|s| s.parse::<i64>().ok())
                .ok_or("Invalid ROM word.")?;
            image.push(1, word as u64)?;
        }
        if image.len() > length {
            return Err("ROM data exceeds its declared length.");
        }
        if image.len() < length {
            image.push(length - image.len(), 0)?;
        }
        Ok(image)
    }

    pub fn len(&self) -> u32 {
        self.runs.last().map_or(0, |&(end, _)| end)
    }

    fn push(&mut self, count: u32, word: u64) -> Result<(), &'static str> {
        let end = self
            .len()
            .checked_add(count)
            .filter(|&n| n <= CAPACITY)
            .ok_or("ROM data exceeds the 24-bit address limit.")?;
        if let Some(run) = self.runs.last_mut()
            && run.1 == word
        {
            run.0 = end;
        } else {
            self.runs.push((end, word));
        }
        Ok(())
    }

    pub fn word(&self, address: u32) -> u64 {
        self.runs
            .get(self.runs.partition_point(|&(end, _)| end <= address))
            .map_or(0, |&(_, word)| word)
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
