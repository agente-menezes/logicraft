//! Discovery and loading for example libraries installed with other simulators.

mod circuitjs;
mod digital;

use crate::{
    circuit::Circuit,
    import::{Report, read_text},
};
use std::path::{Path, PathBuf};

/// The application whose installed examples a catalog lists.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Library {
    Digital,
    CircuitJs,
}

struct Installation {
    title: &'static str,
    folder_hint: &'static str,
    environment: &'static str,
    default_path: &'static str,
}

impl Library {
    fn installation(self) -> Installation {
        match self {
            Self::Digital => Installation {
                title: "Digital example library",
                folder_hint: "Choose the Digital installation or its examples folder.",
                environment: "DIGITAL_EXAMPLES",
                default_path: "/Applications/Digital/examples",
            },
            Self::CircuitJs => Installation {
                title: "CircuitJS1 example library",
                folder_hint: "Choose the CircuitJS1 application or its circuits folder.",
                environment: "CIRCUITJS_EXAMPLES",
                default_path: "/Applications/CircuitJS1.app",
            },
        }
    }

    pub fn title(self) -> &'static str {
        self.installation().title
    }

    /// What to choose when no installation was found.
    pub fn folder_hint(self) -> &'static str {
        self.installation().folder_hint
    }

    pub(crate) fn locations(self) -> impl Iterator<Item = PathBuf> {
        let installation = self.installation();
        std::env::var_os(installation.environment)
            .map(PathBuf::from)
            .into_iter()
            .chain(cfg!(target_os = "macos").then(|| PathBuf::from(installation.default_path)))
    }
}

pub struct Catalog {
    pub library: Library,
    root: PathBuf,
    pub entries: Vec<Entry>,
}

pub struct Entry {
    path: PathBuf,
    pub title: String,
    pub category: String,
    pub display_title: String,
    pub display_category: String,
    pub state_machine: bool,
    search: String,
}

impl Entry {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn section(&self) -> &str {
        self.category.split(" / ").next().unwrap_or_default()
    }

    pub fn matches(&self, terms: &[&str]) -> bool {
        terms.iter().all(|term| self.search.contains(term))
    }
}

impl Catalog {
    /// Checks the configured location, followed by the platform default.
    pub fn discover(library: Library) -> Option<Self> {
        library
            .locations()
            .find_map(|path| Self::choose(library, &path).ok())
    }

    /// Lists the library in a folder the user chose.
    pub fn choose(library: Library, folder: &Path) -> Result<Self, String> {
        match library {
            Library::Digital => digital::catalog(folder),
            Library::CircuitJs => circuitjs::catalog(folder),
        }
    }

    /// Opens a listed example with the same file resolution as its catalogue.
    pub fn load(&self, index: usize) -> Result<(Circuit, Report), String> {
        let entry = self.entries.get(index).ok_or("No example at that index.")?;
        match self.library {
            Library::Digital => digital::load(&self.root, entry),
            Library::CircuitJs => crate::import::circuitjs::parse(&read_text(&entry.path)?),
        }
    }
}

pub fn category_name(folder: &str) -> String {
    match folder {
        "fsm" => "State machines".into(),
        "cmos" => "CMOS".into(),
        "nmos" => "NMOS".into(),
        "hdl" => "HDL".into(),
        "pld" => "PLD".into(),
        "misc" => "Miscellaneous".into(),
        folder => folder.to_owned(),
    }
}
