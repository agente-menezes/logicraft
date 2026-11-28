use super::{Node, Signal, bits};
use crate::rom::RomImage;
use std::{
    collections::{BTreeMap, btree_map::Entry},
    sync::Arc,
};

const BANK_PAGE_WORDS: usize = 64;

#[derive(Clone)]
pub struct RegisterWords {
    count: usize,
    width: u8,
    initial: Option<Arc<RomImage>>,
    pages: BTreeMap<usize, Arc<[Signal; BANK_PAGE_WORDS]>>,
    pub last_write: Option<usize>,
}

impl RegisterWords {
    pub(super) fn new(node: &Node) -> Self {
        Self {
            count: 1 << node.address_bits,
            width: node.bits,
            initial: node.ram_image.clone(),
            pages: BTreeMap::new(),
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
        self.pages.get(&(address / BANK_PAGE_WORDS)).map_or_else(
            || self.initial_at(address),
            |page| page[address % BANK_PAGE_WORDS],
        )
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
        match self.pages.entry(index) {
            Entry::Occupied(mut entry) => {
                if entry.get()[offset] != value {
                    Arc::make_mut(entry.get_mut())[offset] = value;
                }
            }
            Entry::Vacant(entry) => {
                if initial_word(initial, width, address) != value {
                    let mut page = std::array::from_fn(|offset| {
                        initial_word(initial, width, index * BANK_PAGE_WORDS + offset)
                    });
                    page[offset] = value;
                    entry.insert(Arc::new(page));
                }
            }
        }
    }

    fn initial_at(&self, address: usize) -> Signal {
        initial_word(self.initial.as_deref(), self.width, address)
    }

    pub(super) fn patch(&mut self, start: usize, image: &RomImage) {
        let last_write = self.last_write;
        for (offset, word) in image.words().enumerate() {
            self.write(start + offset, bits(word, self.width));
        }
        self.last_write = last_write;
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
