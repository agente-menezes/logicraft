use super::{Node, Signal, bits};
use crate::rom::RomImage;
use std::{collections::BTreeMap, sync::Arc};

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
        if self.get(address) == value {
            return;
        }
        let index = address / BANK_PAGE_WORDS;
        let page = if let Some(page) = self.pages.get_mut(&index) {
            page
        } else {
            let initial =
                std::array::from_fn(|offset| self.initial_at(index * BANK_PAGE_WORDS + offset));
            self.pages.entry(index).or_insert_with(|| Arc::new(initial))
        };
        Arc::make_mut(page)[address % BANK_PAGE_WORDS] = value;
    }

    fn initial_at(&self, address: usize) -> Signal {
        let word = self
            .initial
            .as_ref()
            .map_or(0, |image| image.word(address as u32));
        bits(word, self.width)
    }

    pub(super) fn patch(&mut self, start: usize, image: &RomImage) {
        let last_write = self.last_write;
        for address in 0..image.len() {
            self.write(
                start + address as usize,
                bits(image.word(address), self.width),
            );
        }
        self.last_write = last_write;
    }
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
