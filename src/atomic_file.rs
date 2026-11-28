use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub(crate) enum Publish {
    Replace,
    Create,
}

pub(crate) enum Operation {
    CreateTemporary,
    WriteTemporary,
    Publish,
}

pub(crate) struct Error {
    pub operation: Operation,
    pub path: PathBuf,
    pub source: io::Error,
}

pub(crate) fn parent_directory(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

/// Sync the staged contents before publishing a file in its destination directory.
pub(crate) fn write(path: &Path, bytes: &[u8], publish: Publish) -> Result<(), Error> {
    let directory = parent_directory(path);
    let mut temporary = tempfile::NamedTempFile::new_in(directory).map_err(|source| Error {
        operation: Operation::CreateTemporary,
        path: directory.into(),
        source,
    })?;
    temporary
        .write_all(bytes)
        .and_then(|()| temporary.as_file().sync_all())
        .map_err(|source| Error {
            operation: Operation::WriteTemporary,
            path: temporary.path().into(),
            source,
        })?;
    match publish {
        Publish::Replace => temporary.persist(path),
        Publish::Create => temporary.persist_noclobber(path),
    }
    .map(|_| ())
    .map_err(|error| Error {
        operation: Operation::Publish,
        path: path.into(),
        source: error.error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_preserves_an_existing_file_and_discards_the_staged_contents() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("document");
        std::fs::write(&path, b"original").unwrap();

        let Err(error) = write(&path, b"replacement", Publish::Create) else {
            panic!("create unexpectedly replaced the existing file");
        };
        assert!(matches!(error.operation, Operation::Publish));
        assert_eq!(error.path, path);
        assert_eq!(error.source.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
    }
}
