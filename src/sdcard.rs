//! File-backed SPI-mode SDHC card. Images are raw 512-byte sectors.

use crate::atomic_file::{self, Operation, Publish};
use crate::spi::Mode0;
use std::collections::VecDeque;
use std::fs::{File, OpenOptions, symlink_metadata};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

pub const MAX_SIZE_MIB: u32 = 32_768;
const SECTOR: usize = 512;
const IDLE: u8 = 1;
const ILLEGAL_COMMAND: u8 = 4;
const CRC_ERROR: u8 = 8;
const ADDRESS_ERROR: u8 = 32;
const PARAMETER_ERROR: u8 = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub image: String,
    pub size_mib: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            image: String::new(),
            size_mib: 32,
        }
    }
}

impl Settings {
    fn sectors(&self) -> u64 {
        u64::from(self.size_mib.clamp(1, MAX_SIZE_MIB)) * 2048
    }
}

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
pub struct Card {
    spi: Mode0,
    image: Option<Arc<Mutex<File>>>,
    error: Option<Arc<str>>,
    idle: bool,
    application: bool,
    crc_enabled: bool,
    command: [u8; 6],
    command_len: usize,
    response: VecDeque<u8>,
    transfer: Transfer,
    write_packet: Vec<u8>,
}

impl Default for Card {
    fn default() -> Self {
        Self {
            spi: Mode0::default(),
            image: None,
            error: None,
            idle: true,
            application: false,
            crc_enabled: false,
            command: [0; 6],
            command_len: 0,
            response: VecDeque::new(),
            transfer: Transfer::Command,
            write_packet: Vec::new(),
        }
    }
}

impl Card {
    pub fn error(&self) -> Option<&Arc<str>> {
        self.error.as_ref()
    }

    /// Present a driven bit only while CS is low. Indeterminate MOSI aborts the current transfer.
    pub fn update(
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
                if self.write_packet.len() == SECTOR + 2 {
                    let mut packet = std::mem::take(&mut self.write_packet);
                    self.finish_write(settings, &packet);
                    packet.clear();
                    self.write_packet = packet;
                }
            } else {
                match (byte, *multiple) {
                    (0xfe, false) | (0xfc, true) => {
                        self.write_packet.reserve(SECTOR + 2);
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
                let capacity = (settings.sectors() / 1024 - 1) as u32;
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
            (_, 16) => self.response.push_back(if arg == SECTOR as u32 {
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
        let mut data = [0; SECTOR];
        if self.access(settings, |file| {
            file.seek(SeekFrom::Start(block * SECTOR as u64))?;
            file.read_exact(&mut data)
        }) {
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
        let (payload, crc) = packet.split_at(SECTOR);
        let token = if self.crc_enabled && crc != crc16(payload).to_be_bytes() {
            0x0b
        } else if block < settings.sectors()
            && self.access(settings, |file| write_sector(file, block, payload))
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
        operation: impl FnOnce(&mut File) -> io::Result<()>,
    ) -> bool {
        let Some(image) = self.image(settings) else {
            return false;
        };
        let result = operation(&mut image.lock().unwrap());
        self.error = result.err().map(|error| Arc::from(error.to_string()));
        self.error.is_none()
    }

    fn image(&mut self, settings: &Settings) -> Option<&Arc<Mutex<File>>> {
        if self.image.is_none() {
            match open_image(
                Path::new(&settings.image),
                settings.sectors() * SECTOR as u64,
            ) {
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

fn open_image(path: &Path, capacity: u64) -> io::Result<File> {
    if !path.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Choose an image file before accessing the card.",
        ));
    }
    let metadata = match symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            match atomic_file::write_with(path, Publish::Create, |image| {
                lock_image(image)?;
                // ftruncate on Unix leaves freshly extended space as a sparse hole.
                image.set_len(capacity)?;
                image.sync_data()
            }) {
                Ok(file) => return Ok(file),
                Err(error)
                    if matches!(error.operation, Operation::Publish)
                        && error.source.kind() == io::ErrorKind::AlreadyExists =>
                {
                    symlink_metadata(path)?
                }
                Err(error) => return Err(error.source),
            }
        }
        Err(error) => return Err(error),
        Ok(metadata) => metadata,
    };
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "The SD image must be a regular file.",
        ));
    }
    let file = OpenOptions::new().read(true).write(true).open(path)?;
    lock_image(&file)?;
    let actual = file.metadata()?.len();
    if actual != capacity {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "The SD image is {actual} bytes. The configured capacity requires {capacity} bytes."
            ),
        ));
    }
    Ok(file)
}

fn lock_image(file: &File) -> io::Result<()> {
    file.try_lock()
        .map_err(|error| io::Error::other(format!("Cannot lock SD image: {error}")))
}

fn write_sector(file: &mut File, block: u64, data: &[u8]) -> io::Result<()> {
    let offset = block * SECTOR as u64;
    file.seek(SeekFrom::Start(offset))?;
    let mut previous = [0; SECTOR];
    file.read_exact(&mut previous)?;
    if previous == data {
        return Ok(());
    }
    file.seek(SeekFrom::Start(offset))?;
    if let Err(error) = file.write_all(data).and_then(|()| file.sync_data()) {
        file.seek(SeekFrom::Start(offset))?;
        file.write_all(&previous)?;
        file.sync_data()?;
        return Err(error);
    }
    Ok(())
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
    fn spi_crc_matches_sd_command_and_data_vectors() {
        assert_eq!(crc7(&[0x40, 0, 0, 0, 0]), 0x95);
        assert_eq!(crc7(&[0x48, 0, 0, 1, 0xaa]), 0x87);
        assert_eq!(crc16(b"123456789"), 0x31c3);
    }

    #[test]
    fn shared_image_is_locked_and_a_mismatched_image_is_never_resized() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("card.img");
        let file = open_image(&path, 1024).unwrap();
        assert!(open_image(&path, 1024).is_err());
        drop(file);
        assert!(open_image(&path, 2048).is_err());
        assert_eq!(path.metadata().unwrap().len(), 1024);
        assert!(open_image(&path, 1024).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn image_open_rejects_a_symlink_to_a_regular_file() {
        let directory = tempfile::tempdir().unwrap();
        let image = directory.path().join("card.img");
        let link = directory.path().join("linked.img");
        drop(open_image(&image, 1024).unwrap());
        std::os::unix::fs::symlink(&image, &link).unwrap();
        assert_eq!(
            open_image(&link, 1024).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[cfg(unix)]
    #[test]
    fn new_image_and_unwritten_sectors_stay_sparse() {
        use std::os::unix::fs::{FileExt, MetadataExt};

        let directory = tempfile::tempdir().unwrap();
        let capacity = 64 * 1024 * 1024;
        let file = open_image(&directory.path().join("card.img"), capacity).unwrap();
        let metadata = file.metadata().unwrap();
        assert_eq!(metadata.len(), capacity);
        assert_eq!(metadata.blocks(), 0);

        let written = [0xa5; 512];
        file.write_all_at(&written, capacity - 512).unwrap();
        file.sync_data().unwrap();
        let mut read = [0xff; 512];
        file.read_exact_at(&mut read, capacity / 2).unwrap();
        assert_eq!(read, [0; 512]);
        file.read_exact_at(&mut read, capacity - 512).unwrap();
        assert_eq!(read, written);
        assert!(file.metadata().unwrap().blocks() * 512 < capacity / 2);
    }
}
