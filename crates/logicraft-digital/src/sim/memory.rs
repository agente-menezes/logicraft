use super::{Node, Signal, bits};
use crate::rom::RomImage;
use std::sync::Arc;

const BANK_PAGE_WORDS: usize = 64;

#[derive(Clone)]
pub struct RegisterWords {
    count: usize,
    width: u8,
    initial: Option<Arc<RomImage>>,
    // The written pages, up to the last one. Other pages hold the initial words.
    pages: Vec<Option<Arc<[Signal; BANK_PAGE_WORDS]>>>,
    pub last_write: Option<usize>,
}

impl RegisterWords {
    pub(super) fn new(node: &Node) -> Self {
        Self {
            count: 1 << node.address_bits,
            width: node.bits,
            initial: node.ram_image.clone(),
            pages: Vec::new(),
            last_write: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn get(&self, address: usize) -> Signal {
        if address >= self.count {
            return Signal::Unknown;
        }
        match self.pages.get(address / BANK_PAGE_WORDS) {
            Some(Some(page)) => page[address % BANK_PAGE_WORDS],
            _ => self.initial_at(address),
        }
    }

    pub(super) fn write(&mut self, address: usize, value: Signal) {
        if address >= self.count {
            return;
        }
        self.last_write = Some(address);
        let index = address / BANK_PAGE_WORDS;
        let offset = address % BANK_PAGE_WORDS;
        let initial = self.initial.as_deref();
        let width = self.width;
        match self.pages.get_mut(index) {
            Some(Some(page)) => {
                if page[offset] != value {
                    Arc::make_mut(page)[offset] = value;
                }
            }
            _ => {
                if initial_word(initial, width, address) != value {
                    let mut page = std::array::from_fn(|offset| {
                        initial_word(initial, width, index * BANK_PAGE_WORDS + offset)
                    });
                    page[offset] = value;
                    if self.pages.len() <= index {
                        self.pages.resize(index + 1, None);
                    }
                    self.pages[index] = Some(Arc::new(page));
                }
            }
        }
    }

    fn initial_at(&self, address: usize) -> Signal {
        initial_word(self.initial.as_deref(), self.width, address)
    }

    pub(super) fn patch(&mut self, start: usize, image: &RomImage) {
        let end = start.saturating_add(image.len() as usize).min(self.count);
        let initial = self.initial.as_deref();
        let width = self.width;
        let mut words = image.words().map(|word| bits(word, width));
        let mut buffer = [Signal::Z; BANK_PAGE_WORDS];
        let mut address = start;
        while address < end {
            let index = address / BANK_PAGE_WORDS;
            let offset = address % BANK_PAGE_WORDS;
            let count = (BANK_PAGE_WORDS - offset).min(end - address);
            let values = &mut buffer[..count];
            for (slot, word) in values.iter_mut().zip(words.by_ref()) {
                *slot = word;
            }
            let range = offset..offset + count;
            match self.pages.get_mut(index) {
                Some(Some(page)) => {
                    if page[range.clone()] != *values {
                        Arc::make_mut(page)[range].copy_from_slice(values);
                    }
                }
                _ => {
                    if values.iter().enumerate().any(|(offset, &value)| {
                        initial_word(initial, width, address + offset) != value
                    }) {
                        let mut page = std::array::from_fn(|offset| {
                            initial_word(initial, width, index * BANK_PAGE_WORDS + offset)
                        });
                        page[range].copy_from_slice(values);
                        if self.pages.len() <= index {
                            self.pages.resize(index + 1, None);
                        }
                        self.pages[index] = Some(Arc::new(page));
                    }
                }
            }
            address += count;
        }
    }
}

fn initial_word(image: Option<&RomImage>, width: u8, address: usize) -> Signal {
    bits(image.map_or(0, |image| image.word(address as u32)), width)
}

#[derive(Default)]
pub(super) struct SramWrite {
    sample: Option<(usize, Signal)>,
}

impl SramWrite {
    pub(super) fn update(
        &mut self,
        [cs, _, we]: [Option<u64>; 3],
        address: Option<usize>,
        data: Signal,
    ) -> Option<(usize, Signal)> {
        match (cs, we) {
            (Some(0), Some(0)) => {
                if let (Some(address), Signal::Bits(..)) = (address, data) {
                    self.sample = Some((address, data));
                } else if self
                    .sample
                    .is_some_and(|(previous, _)| Some(previous) != address)
                {
                    self.sample = None;
                }
                None
            }
            (Some(1), _) | (_, Some(1)) => self.sample.take(),
            _ => {
                self.sample = None;
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::{Kind, Point};

    #[test]
    fn patch_preserves_neighbors_and_snapshots_across_page_boundaries() {
        let mut node = Node::new(Kind::Sram, Point(0, 0), "");
        node.bits = 8;
        node.address_bits = 8;
        node.ram_image = Some(Arc::new(RomImage::from_text("256*11").unwrap()));
        let mut bank = RegisterWords::new(&node);
        bank.write(62, bits(0x22, 8));
        let snapshot = bank.clone();

        let patch = RomImage::from_text("aa,bb,cc").unwrap();
        bank.patch(63, &patch);
        assert_eq!(
            (62..=66)
                .map(|address| bank.get(address))
                .collect::<Vec<_>>(),
            [0x22, 0xaa, 0xbb, 0xcc, 0x11].map(|word| bits(word, 8)),
        );
        assert_eq!(bank.last_write, Some(62));
        assert_eq!(snapshot.get(63), bits(0x11, 8));
        assert_eq!(snapshot.get(64), bits(0x11, 8));

        let snapshot = bank.clone();
        bank.patch(63, &patch);
        for page in 0..2 {
            let (current, kept) = (&bank.pages[page], &snapshot.pages[page]);
            assert!(Arc::ptr_eq(
                current.as_ref().unwrap(),
                kept.as_ref().unwrap()
            ));
        }
        bank.patch(128, &RomImage::from_text("64*11").unwrap());
        assert!(bank.pages.get(2).is_none_or(Option::is_none));
    }
}
