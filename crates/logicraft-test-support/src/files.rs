use std::fs;
use std::path::{Component, Path, PathBuf};

pub const EMPTY_DIGITAL_CIRCUIT: &str = "<circuit><version>2</version></circuit>";

/// A test-owned file tree. Dropping it also removes every fixture it created.
pub struct TestFiles(tempfile::TempDir);

impl Default for TestFiles {
    fn default() -> Self {
        Self(tempfile::tempdir().expect("create temporary fixture directory"))
    }
}

impl TestFiles {
    pub fn path(&self) -> &Path {
        self.0.path()
    }

    /// Writes fixture bytes, creating any nested directories beneath the root.
    pub fn write(&self, relative: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> PathBuf {
        let relative = relative.as_ref();
        assert!(
            relative.file_name().is_some()
                && relative
                    .components()
                    .all(|part| matches!(part, Component::Normal(_))),
            "fixture paths are file names relative to the temporary root"
        );
        let path = self.path().join(relative);
        fs::create_dir_all(path.parent().unwrap()).expect("create fixture parent directories");
        fs::write(&path, contents)
            .unwrap_or_else(|error| panic!("write test fixture {}: {error}", path.display()));
        path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_fixture_files_are_removed_with_their_owner() {
        let path = {
            let files = TestFiles::default();
            let path = files.write("category/example.dig", EMPTY_DIGITAL_CIRCUIT);
            assert_eq!(fs::read_to_string(&path).unwrap(), EMPTY_DIGITAL_CIRCUIT);
            files.path().to_owned()
        };
        assert!(!path.exists());
    }
}
