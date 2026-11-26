//! Readers for circuits saved by other applications. Every reader returns a
//! circuit in the native model together with a report of what it dropped.
#[path = "import/circuitjs.rs"]
pub mod circuitjs;
#[path = "import/digital.rs"]
pub mod digital;
#[path = "import/digital_fsm.rs"]
pub mod digital_fsm;
#[path = "import/logisim.rs"]
pub mod logisim;

pub use crate::format::read_text;
use crate::circuit::Circuit;
use crate::subcircuit::Module;
use std::{collections::BTreeMap, path::Path, sync::Arc};

/// What an importer could not carry over, with repeated entries counted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    entries: BTreeMap<String, usize>,
}

impl Report {
    pub fn note(&mut self, text: impl Into<String>) {
        *self.entries.entry(text.into()).or_default() += 1;
    }

    /// Records a property or child element that has no counterpart.
    pub fn dropped(&mut self, element: &str, property: &str) {
        self.note(format!("Dropped “{property}” on {element}."));
    }

    /// Records a component that was kept as an inert placeholder.
    pub fn unsupported(&mut self, element: &str) {
        self.note(format!("Unsupported component {element}."));
    }

    pub fn merge(&mut self, other: Self) {
        for (text, count) in other.entries {
            *self.entries.entry(text).or_default() += count;
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn lines(&self) -> Vec<String> {
        self.entries
            .iter()
            .map(|(text, &count)| {
                if count > 1 {
                    format!("{text} (×{count})")
                } else {
                    text.clone()
                }
            })
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Native,
    Digital,
    StateMachine,
    CircuitJs,
    Logisim,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Self::Native => "Logicraft",
            Self::Digital => "Digital",
            Self::StateMachine => "Digital state machine",
            Self::CircuitJs => "CircuitJS1",
            Self::Logisim => "Logisim-evolution",
        }
    }
}

/// File extensions offered when importing.
pub const EXTENSIONS: &[&str] = &["dig", "fsm", "circ", "txt"];

/// Identifies a document by its content, using the extension only when the
/// content is ambiguous.
pub fn detect(path: &Path, text: &str) -> Option<Format> {
    let body = text.trim_start_matches('\u{feff}').trim_start();
    if body.starts_with('{') {
        return Some(Format::Native);
    }
    if body.starts_with('<') {
        // The root element follows the XML declaration, comments and doctype.
        let mut rest = body;
        while let Some(start) = rest.find('<') {
            rest = &rest[start + 1..];
            if rest.starts_with(['?', '!']) {
                continue;
            }
            let name: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
                .collect();
            return match name.as_str() {
                "circuit" => Some(Format::Digital),
                "fsm" => Some(Format::StateMachine),
                "cir" => Some(Format::CircuitJs),
                "project" => Some(Format::Logisim),
                _ => None,
            };
        }
    }
    // A CircuitJS1 text export starts with its `$` options line.
    if body.starts_with("$ ") {
        return Some(Format::CircuitJs);
    }
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    match extension.as_str() {
        "logicraft" => Some(Format::Native),
        "dig" => Some(Format::Digital),
        "fsm" => Some(Format::StateMachine),
        "circ" => Some(Format::Logisim),
        _ => None,
    }
}

/// Loads a circuit as a subcircuit definition. A native file stays an
/// external reference; an imported one is embedded in the circuit using it.
pub fn module(path: &Path) -> Result<Arc<Module>, String> {
    let text = read_text(path)?;
    match detect(path, &text).ok_or("The file format is not recognised.")? {
        Format::Native => {
            let canonical = path.canonicalize().map_err(|e| e.to_string())?;
            let circuit = Circuit::load(&canonical)?;
            Module::from_circuit(canonical, circuit).map(Arc::new)
        }
        Format::Digital => digital::Loader::new(path).module(path),
        Format::StateMachine => {
            let name = path.file_stem().unwrap_or_default();
            let mut module = Module::from_circuit(name.into(), digital_fsm::compile(&text)?)?;
            module.embedded = true;
            Ok(Arc::new(module))
        }
        Format::CircuitJs => {
            Err("Analog circuits cannot be inserted as digital subcircuits.".into())
        }
        Format::Logisim => {
            let name = path.file_stem().unwrap_or_default();
            let mut module = Module::from_circuit(name.into(), logisim::parse(&text)?.0)?;
            module.embedded = true;
            Ok(Arc::new(module))
        }
    }
}

/// Opens a native circuit or imports a foreign one, discarding the report.
#[cfg_attr(not(test), allow(dead_code))]
pub fn load(path: &Path) -> Result<Circuit, String> {
    open(path).map(|opened| opened.circuit)
}

pub struct Opened {
    pub circuit: Circuit,
    pub report: Report,
    pub format: Format,
}

/// Opens a native circuit or imports a foreign one.
pub fn open(path: &Path) -> Result<Opened, String> {
    let text = read_text(path)?;
    let format = detect(path, &text).ok_or("The file format is not recognised.")?;
    let (circuit, report) = match format {
        Format::Native => (Circuit::load(path)?, Report::default()),
        Format::Digital => digital::load(path)?,
        Format::StateMachine => (digital_fsm::compile(&text)?, Report::default()),
        Format::CircuitJs => circuitjs::parse(&text)?,
        Format::Logisim => logisim::parse(&text)?,
    };
    Ok(Opened {
        circuit,
        report,
        format,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documents_are_identified_by_content_before_extension() {
        let detect = |name: &str, text: &str| detect(Path::new(name), text);
        assert_eq!(detect("a.dig", "\u{feff} {\"format\":1}"), Some(Format::Native));
        assert_eq!(
            detect("a.logicraft", "<?xml version=\"1.0\"?>\n<!-- c -->\n<circuit>"),
            Some(Format::Digital)
        );
        assert_eq!(detect("a.txt", "<fsm>"), Some(Format::StateMachine));
        assert_eq!(detect("a.dig", "<html>"), None);
        assert_eq!(detect("a.dig", ""), Some(Format::Digital));
        assert_eq!(detect("a.FSM", "garbage"), Some(Format::StateMachine));
        assert_eq!(detect("a.txt", "garbage"), None);
        assert_eq!(detect("a.txt", "$ 1 5.0E-6 10 50 5.0\nw 0 0 16 0 0"), Some(Format::CircuitJs));
        assert_eq!(detect("a.txt", "<cir f=\"1\">"), Some(Format::CircuitJs));
        assert_eq!(detect("a", ""), None);
    }

    #[test]
    fn a_file_in_the_previous_logicraft_encoding_opens_as_an_import() {
        let path = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/legacy/voltdivide.logicraft"
        ));
        let opened = open(path).unwrap();
        assert_eq!(opened.format, Format::Digital);
        assert!(opened.report.is_empty(), "{:?}", opened.report.lines());
        let shipped = Circuit::from_json(include_str!("../examples/analog/voltdivide.logicraft"));
        assert_eq!(opened.circuit, shipped.unwrap());
    }

    #[test]
    fn report_counts_repeated_entries() {
        let mut report = Report::default();
        report.dropped("And", "small");
        report.dropped("And", "small");
        report.unsupported("Relay");
        assert_eq!(
            report.lines(),
            ["Dropped “small” on And. (×2)", "Unsupported component Relay."]
        );
    }
}
