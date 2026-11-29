//! SPI-mode SDHC device with host-supplied sector storage.

use crate::spi::Mode0;
use logicraft_circuit::sdcard::{SECTOR_BYTES, Settings};
use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex};

/// Storage for a single mounted card image.
pub trait SectorStorage: Send {
    fn read_sector(&mut self, block: u64, data: &mut [u8; SECTOR_BYTES]) -> io::Result<()>;
    fn write_sector(&mut self, block: u64, data: &[u8; SECTOR_BYTES]) -> io::Result<()>;
}

/// Opens an image on the first SD command that actually needs storage.
pub type ImageFactory = Arc<dyn Fn(&Settings) -> io::Result<Box<dyn SectorStorage>> + Send + Sync>;
type SharedStorage = Arc<Mutex<Box<dyn SectorStorage>>>;

const COMMAND_BYTES: usize = 6;
const DATA_CRC_BYTES: usize = 2;
const CSD_CAPACITY_UNIT_SECTORS: u64 = 1024;
const IDLE: u8 = 1;
const ILLEGAL_COMMAND: u8 = 4;
const CRC_ERROR: u8 = 8;
const ADDRESS_ERROR: u8 = 32;
const PARAMETER_ERROR: u8 = 64;

#[derive(Clone, Default)]
enum Transfer {
    #[default]
    Command,
    Read(u64),
    Write {
        block: u64,
        multiple: bool,
        collecting: bool,
    },
}

#[derive(Clone)]
pub(crate) struct Card {
    spi: Mode0,
    open_image: ImageFactory,
    image: Option<SharedStorage>,
    error: Option<Arc<str>>,
    idle: bool,
    application: bool,
    crc_enabled: bool,
    command: [u8; COMMAND_BYTES],
    command_len: usize,
    response: VecDeque<u8>,
    transfer: Transfer,
    write_packet: Vec<u8>,
}

impl Card {
    pub(crate) fn new(open_image: ImageFactory) -> Self {
        Self {
            spi: Mode0::default(),
            open_image,
            image: None,
            error: None,
            idle: true,
            application: false,
            crc_enabled: false,
            command: [0; COMMAND_BYTES],
            command_len: 0,
            response: VecDeque::new(),
            transfer: Transfer::Command,
            write_packet: Vec::new(),
        }
    }

    pub(crate) fn error(&self) -> Option<&Arc<str>> {
        self.error.as_ref()
    }

    /// Present a driven bit only while CS is low. Indeterminate MOSI aborts the current transfer.
    pub(crate) fn update(
        &mut self,
        settings: &Settings,
        selected: bool,
        clock: Option<bool>,
        mosi: Option<bool>,
    ) -> Option<bool> {
        let byte = self.spi.update(selected, clock, mosi);
        if !selected {
            if self.command_len != 0
                || !self.response.is_empty()
                || !matches!(self.transfer, Transfer::Command)
            {
                self.abort();
            }
        } else if let Some(byte) = byte {
            if let Ok(value) = byte {
                self.receive(settings, value);
            } else {
                self.abort();
            }
            let value = self.next(settings);
            self.spi.reply(value);
        }
        self.spi.miso()
    }

    fn abort(&mut self) {
        self.command_len = 0;
        self.response.clear();
        self.transfer = Transfer::Command;
        self.write_packet.clear();
    }

    fn receive(&mut self, settings: &Settings, byte: u8) {
        if let Transfer::Write {
            multiple,
            collecting,
            ..
        } = &mut self.transfer
        {
            if *collecting {
                self.write_packet.push(byte);
                if self.write_packet.len() == SECTOR_BYTES + DATA_CRC_BYTES {
                    let mut packet = std::mem::take(&mut self.write_packet);
                    self.finish_write(settings, &packet);
                    packet.clear();
                    self.write_packet = packet;
                }
            } else {
                match (byte, *multiple) {
                    (0xfe, false) | (0xfc, true) => {
                        self.write_packet.reserve(SECTOR_BYTES + DATA_CRC_BYTES);
                        *collecting = true;
                    }
                    (0xfd, true) => {
                        self.transfer = Transfer::Command;
                        self.response.extend([0x00, 0xff]);
                    }
                    _ => {}
                }
            }
            return;
        }

        if self.command_len == 0
            && (byte & 0xc0 != 0x40 || matches!(self.transfer, Transfer::Read(_)) && byte != 0x4c)
        {
            return;
        }
        self.command[self.command_len] = byte;
        self.command_len += 1;
        if self.command_len == self.command.len() {
            self.command_len = 0;
            self.execute(settings);
        }
    }

    fn execute(&mut self, settings: &Settings) {
        let [code, a, b, c, d, check] = self.command;
        let code = code & 0x3f;
        let arg = u32::from_be_bytes([a, b, c, d]);
        let application = std::mem::take(&mut self.application);
        let status = u8::from(self.idle);
        if check & 1 == 0
            || (self.crc_enabled || matches!(code, 0 | 8)) && check != crc7(&self.command[..5])
        {
            self.response.extend([0xff, status | CRC_ERROR]);
            return;
        }
        if code == 12 {
            self.abort();
            self.response.extend([0xff, status, 0x00, 0xff]);
            return;
        }

        self.response.push_back(0xff);
        match (application, code) {
            (_, 0) => {
                self.idle = true;
                self.crc_enabled = false;
                if self.image(settings).is_some() {
                    self.response.push_back(IDLE);
                }
            }
            (_, 8) if arg & 0xfff00 == 0x100 => self.response.extend([status, 0, 0, c, d]),
            (_, 8) => self.response.push_back(status | PARAMETER_ERROR),
            (_, 55) => {
                self.application = true;
                self.response.push_back(status);
            }
            (true, 41) => {
                if arg & (1 << 30) != 0 && self.image(settings).is_some() {
                    self.idle = false;
                }
                self.response.push_back(u8::from(self.idle));
            }
            (true, 23) => self.response.push_back(status),
            (_, 58) => {
                let ready = if self.idle { 0 } else { 0xc0 };
                self.response.extend([status, ready, 0xff, 0x80, 0]);
            }
            (_, 59) => {
                self.crc_enabled = arg & 1 != 0;
                self.response.push_back(status);
            }
            (_, 13) => self.response.extend([status, 0]),
            (_, 9 | 10 | 16 | 17 | 18 | 24 | 25) if self.idle => self.response.push_back(IDLE),
            (_, 9) => {
                let mut csd = [
                    0x40, 0x0e, 0x00, 0x32, 0x5b, 0x59, 0, 0, 0, 0, 0x7f, 0x80, 0x0a, 0x40, 0, 0,
                ];
                let capacity = (settings.sectors() / CSD_CAPACITY_UNIT_SECTORS - 1) as u32;
                csd[7..10].copy_from_slice(&capacity.to_be_bytes()[1..]);
                csd[15] = crc7(&csd[..15]);
                self.response.push_back(0);
                self.data_packet(&csd);
            }
            (_, 10) => {
                let mut cid = *b"\x7fLGSDIMG\x10\x00\x00\x00\x01\x01\x61\x00";
                cid[15] = crc7(&cid[..15]);
                self.response.push_back(0);
                self.data_packet(&cid);
            }
            (_, 16) => self.response.push_back(if arg == SECTOR_BYTES as u32 {
                0
            } else {
                PARAMETER_ERROR
            }),
            (_, 17 | 18 | 24 | 25) if u64::from(arg) >= settings.sectors() => {
                self.response.push_back(ADDRESS_ERROR)
            }
            (_, 17) => {
                self.response.push_back(0);
                self.read_block(settings, u64::from(arg));
            }
            (_, 18) => {
                self.response.push_back(0);
                self.transfer = Transfer::Read(u64::from(arg));
            }
            (_, 24 | 25) => {
                self.response.push_back(0);
                self.transfer = Transfer::Write {
                    block: u64::from(arg),
                    multiple: code == 25,
                    collecting: false,
                };
            }
            _ => self.response.push_back(status | ILLEGAL_COMMAND),
        }
    }

    fn next(&mut self, settings: &Settings) -> u8 {
        if self.response.is_empty()
            && self.command_len == 0
            && let Transfer::Read(block) = self.transfer
        {
            if self.read_block(settings, block) {
                self.transfer = Transfer::Read(block + 1);
            } else {
                self.transfer = Transfer::Command;
            }
        }
        self.response.pop_front().unwrap_or(0xff)
    }

    fn data_packet(&mut self, payload: &[u8]) {
        self.response.extend([0xff, 0xfe]);
        self.response.extend(payload);
        self.response.extend(crc16(payload).to_be_bytes());
    }

    fn read_block(&mut self, settings: &Settings, block: u64) -> bool {
        if block >= settings.sectors() {
            self.response.push_back(0x08);
            return false;
        }
        let mut data = [0; SECTOR_BYTES];
        if self.access(settings, |file| file.read_sector(block, &mut data)) {
            self.data_packet(&data);
            true
        } else {
            self.response.push_back(0x01);
            false
        }
    }

    fn finish_write(&mut self, settings: &Settings, packet: &[u8]) {
        let Transfer::Write {
            block, multiple, ..
        } = std::mem::take(&mut self.transfer)
        else {
            unreachable!();
        };
        let (payload, crc) = packet.split_at(SECTOR_BYTES);
        let payload: &[u8; SECTOR_BYTES] = payload.try_into().unwrap();
        let token = if self.crc_enabled && crc != crc16(payload).to_be_bytes() {
            0x0b
        } else if block < settings.sectors()
            && self.access(settings, |file| file.write_sector(block, payload))
        {
            0x05
        } else {
            0x0d
        };
        self.response.extend([token, 0x00, 0xff]);
        if multiple {
            self.transfer = Transfer::Write {
                block: block + u64::from(token == 0x05),
                multiple,
                collecting: false,
            };
        }
    }

    fn access(
        &mut self,
        settings: &Settings,
        operation: impl FnOnce(&mut dyn SectorStorage) -> io::Result<()>,
    ) -> bool {
        let Some(image) = self.image(settings) else {
            return false;
        };
        let result = operation(image.lock().unwrap().as_mut());
        self.error = result.err().map(|error| Arc::from(error.to_string()));
        self.error.is_none()
    }

    fn image(&mut self, settings: &Settings) -> Option<&SharedStorage> {
        if self.image.is_none() {
            match (self.open_image)(settings) {
                Ok(file) => {
                    self.image = Some(Arc::new(Mutex::new(file)));
                    self.error = None;
                }
                Err(error) => self.error = Some(Arc::from(error.to_string())),
            }
        }
        self.image.as_ref()
    }
}

fn crc7(bytes: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &byte in bytes {
        let mut value = byte;
        for _ in 0..8 {
            crc <<= 1;
            if (crc ^ value) & 0x80 != 0 {
                crc ^= 0x09;
            }
            value <<= 1;
        }
    }
    (crc << 1) | 1
}

fn crc16(bytes: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &byte in bytes {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = (crc << 1) ^ if crc & 0x8000 != 0 { 0x1021 } else { 0 };
        }
    }
    crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_headless_card_lazily_opens_and_shares_in_memory_sectors() {
        struct MemoryImage([u8; SECTOR_BYTES]);

        impl SectorStorage for MemoryImage {
            fn read_sector(&mut self, block: u64, data: &mut [u8; SECTOR_BYTES]) -> io::Result<()> {
                assert_eq!(block, 0);
                *data = self.0;
                Ok(())
            }

            fn write_sector(&mut self, block: u64, data: &[u8; SECTOR_BYTES]) -> io::Result<()> {
                assert_eq!(block, 0);
                self.0 = *data;
                Ok(())
            }
        }

        let settings = Settings::default();
        let mut card = Card::new(Arc::new(|_| Ok(Box::new(MemoryImage([0; SECTOR_BYTES])))));
        assert!(!card.read_block(&settings, settings.sectors()));
        assert!(card.image.is_none());
        card.response.clear();
        assert!(card.read_block(&settings, 0));
        card.response.clear();
        let mut second_view = card.clone();

        let pattern = [0xa5; SECTOR_BYTES];
        let mut packet = pattern.to_vec();
        packet.extend(crc16(&pattern).to_be_bytes());
        card.transfer = Transfer::Write {
            block: 0,
            multiple: false,
            collecting: true,
        };
        card.finish_write(&settings, &packet);
        assert_eq!(card.response.pop_front(), Some(0x05));
        assert!(second_view.read_block(&settings, 0));
        assert!(
            second_view
                .response
                .iter()
                .skip(2)
                .take(SECTOR_BYTES)
                .copied()
                .eq(pattern)
        );
    }

    #[test]
    fn spi_crc_matches_sd_command_and_data_vectors() {
        assert_eq!(crc7(&[0x40, 0, 0, 0, 0]), 0x95);
        assert_eq!(crc7(&[0x48, 0, 0, 1, 0xaa]), 0x87);
        assert_eq!(crc16(b"123456789"), 0x31c3);
    }
}
