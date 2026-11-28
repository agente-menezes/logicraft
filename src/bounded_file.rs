use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

#[derive(Debug)]
pub(crate) enum Error {
    Open(io::Error),
    Read(io::Error),
    TooLarge,
}

/// Reject oversized files before allocating and keep the read bounded if the file grows.
pub(crate) fn read(path: &Path, limit: usize) -> Result<Vec<u8>, Error> {
    let file = File::open(path).map_err(Error::Open)?;
    let size = file.metadata().map_err(Error::Read)?.len();
    if size > limit as u64 {
        return Err(Error::TooLarge);
    }
    let mut bytes = Vec::with_capacity((size as usize).saturating_add(1));
    file.take((limit as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(Error::Read)?;
    if bytes.len() > limit {
        return Err(Error::TooLarge);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_size_reads_and_over_limit_files_are_rejected() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("input");
        std::fs::write(&path, b"abc").unwrap();
        assert!(matches!(read(&path, 2), Err(Error::TooLarge)));
        assert_eq!(read(&path, 3).unwrap(), b"abc");
    }
}
