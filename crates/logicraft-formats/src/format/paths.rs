//! Reference paths used when reading and writing circuit documents.
use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};

pub(crate) fn normalize_reference(reference: &str) -> Cow<'_, str> {
    if reference.contains('\\') {
        Cow::Owned(reference.replace('\\', "/"))
    } else {
        Cow::Borrowed(reference)
    }
}

pub(crate) fn resolve_image(directory: Option<&Path>, image: String) -> String {
    let Some(directory) = directory else {
        return image;
    };
    if image.is_empty() || Path::new(&image).is_absolute() {
        return image;
    }
    directory.join(&image).to_string_lossy().into_owned()
}

#[derive(Clone, Copy)]
pub(super) enum Destination<'a> {
    Memory,
    File {
        canonical_directory: Option<&'a Path>,
    },
}

impl Destination<'_> {
    pub(super) fn module_reference(self, original: &str, target: &Path) -> String {
        match self {
            Self::Memory => original.to_owned(),
            Self::File {
                canonical_directory,
            } => relative_reference(canonical_directory, target),
        }
    }

    pub(super) fn image_reference(self, image: &str) -> String {
        if let Self::File {
            canonical_directory: Some(directory),
        } = self
            && let Ok(relative) = Path::new(image).strip_prefix(directory)
        {
            return portable(relative);
        }
        image.to_owned()
    }
}

pub(crate) fn relative_reference(canonical_directory: Option<&Path>, target: &Path) -> String {
    let Some(directory) = canonical_directory else {
        return target.to_string_lossy().into_owned();
    };
    let mut from = directory.components().peekable();
    let mut to = target.components().peekable();
    let mut shared = false;
    while from.peek().is_some() && from.peek() == to.peek() {
        shared = true;
        from.next();
        to.next();
    }
    if !shared {
        return target.to_string_lossy().into_owned();
    }
    let mut relative = PathBuf::new();
    for _ in from {
        relative.push("..");
    }
    relative.extend(to.map(|component| component.as_os_str()));
    portable(&relative)
}

fn portable(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}
