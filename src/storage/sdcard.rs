//! File-backed storage for the simulator's SD card device.

use crate::atomic_file::{self, Operation, Publish};
pub use logicraft_circuit::sdcard::{MAX_SIZE_MIB, SECTOR_BYTES, Settings};
use logicraft_digital::{
    sdcard::{ImageFactory, SectorStorage},
    sim::Simulator,
};
use std::fs::{File, OpenOptions, symlink_metadata};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;

pub fn mount(simulator: &mut Simulator, image: String) {
    simulator.mount_sd_image(image, image_factory());
}

pub(crate) fn image_factory() -> ImageFactory {
    Arc::new(open_storage)
}

fn open_storage(settings: &Settings) -> io::Result<Box<dyn SectorStorage>> {
    open_image(
        Path::new(&settings.image),
        settings.sectors() * SECTOR_BYTES as u64,
    )
    .map(|image| Box::new(FileStorage(image)) as Box<dyn SectorStorage>)
}

struct FileStorage(File);

impl SectorStorage for FileStorage {
    fn read_sector(&mut self, block: u64, data: &mut [u8; SECTOR_BYTES]) -> io::Result<()> {
        self.0.seek(SeekFrom::Start(block * SECTOR_BYTES as u64))?;
        self.0.read_exact(data)
    }

    fn write_sector(&mut self, block: u64, data: &[u8; SECTOR_BYTES]) -> io::Result<()> {
        write_sector(&mut self.0, block, data)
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
    let offset = block * SECTOR_BYTES as u64;
    file.seek(SeekFrom::Start(offset))?;
    let mut previous = [0; SECTOR_BYTES];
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

#[cfg(test)]
mod tests {
    use super::*;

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
