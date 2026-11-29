//! Readers for circuits saved by other applications. Every reader returns a
//! circuit in the native model together with a report of what it dropped.
pub mod circuitjs;
pub mod digital;
pub mod digital_fsm;
pub mod logisim;

use crate::circuit::Circuit;
#[cfg(test)]
use crate::format::CircuitDocument as _;
use crate::format::Source;
pub use crate::format::read_text;
use crate::subcircuit::Module;
use std::{collections::BTreeMap, path::Path, sync::Arc};

/// What an importer could not carry over, with repeated entries counted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    entries: BTreeMap<String, usize>,
    unsupported_components: bool,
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
        self.unsupported_components = true;
        self.note(format!("Unsupported component {element}."));
    }

    pub fn merge(&mut self, other: Self) {
        self.unsupported_components |= other.unsupported_components;
        for (text, count) in other.entries {
            *self.entries.entry(text).or_default() += count;
        }
    }

    pub fn has_unsupported_components(&self) -> bool {
        self.unsupported_components
    }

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

    fn read(self, source: &Source) -> Result<(Circuit, Report), String> {
        let (mut circuit, report) = match self {
            Self::Native => return Ok((source.native()?, Report::default())),
            Self::Digital => digital::load_source(source),
            Self::StateMachine => Ok((digital_fsm::compile(&source.text)?, Report::default())),
            Self::CircuitJs => circuitjs::parse(&source.text),
            Self::Logisim => logisim::parse(&source.text),
        }?;
        join_imported_contacts(&mut circuit);
        Ok((circuit, report))
    }
}

/// An analog source connects a part or a wire that touches the middle of a
/// wire. The circuit model connects only at wire ends, so split those wires.
pub(crate) fn join_imported_contacts(circuit: &mut Circuit) {
    if circuit.analog.is_some() {
        circuit.join_contacts();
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
        return match xml_root(body)? {
            "circuit" => Some(Format::Digital),
            "fsm" => Some(Format::StateMachine),
            "cir" => Some(Format::CircuitJs),
            "project" => Some(Format::Logisim),
            _ => None,
        };
    }
    // A CircuitJS1 text export starts with its `$` options line.
    if body.starts_with("$ ") {
        return Some(Format::CircuitJs);
    }
    let extension = path.extension()?;
    [
        (crate::format::EXTENSION, Format::Native),
        ("dig", Format::Digital),
        ("fsm", Format::StateMachine),
        ("circ", Format::Logisim),
    ]
    .into_iter()
    .find_map(|(candidate, format)| extension.eq_ignore_ascii_case(candidate).then_some(format))
}

fn xml_root(mut rest: &str) -> Option<&str> {
    // Detection only needs the first tag. Leave validation to the importer.
    while let Some((_, after_open)) = rest.split_once('<') {
        rest = if after_open.starts_with("!--") {
            after_open.split_once("-->")?.1
        } else if after_open.starts_with('?') {
            after_open.split_once("?>")?.1
        } else if after_open.starts_with('!') {
            after_open
        } else {
            let end = after_open
                .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '.')))
                .unwrap_or(after_open.len());
            return Some(&after_open[..end]);
        };
    }
    None
}

/// Loads a circuit as a subcircuit definition. A native file stays an
/// external reference; an imported one is embedded in the circuit using it.
pub fn module(path: &Path) -> Result<Arc<Module>, String> {
    let (source, format) = open_source(path)?;
    match format {
        Format::Native => {
            let (circuit, _) = format.read(&source)?;
            Module::from_circuit(source.path, circuit).map(Arc::new)
        }
        Format::Digital => digital::module_source(&source),
        Format::CircuitJs => {
            Err("Analog circuits cannot be inserted as digital subcircuits.".into())
        }
        Format::StateMachine | Format::Logisim => {
            let (circuit, _) = format.read(&source)?;
            let name = path.file_stem().unwrap_or_default();
            let mut module = Module::from_circuit(name.into(), circuit)?;
            module.embedded = true;
            Ok(Arc::new(module))
        }
    }
}

fn open_source(path: &Path) -> Result<(Source, Format), String> {
    let source = Source::open(path)?;
    let format = detect(path, &source.text).ok_or("The file format is not recognised.")?;
    Ok((source, format))
}

/// Opens a native circuit or imports a foreign one, discarding the report.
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
    let (source, format) = open_source(path)?;
    let (circuit, report) = format.read(&source)?;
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
        assert_eq!(
            detect("a.dig", "\u{feff} {\"format\":1}"),
            Some(Format::Native)
        );
        assert_eq!(
            detect(
                "a.logicraft",
                "<?xml version=\"1.0\"?>\n<!-- c -->\n<circuit>"
            ),
            Some(Format::Digital)
        );
        assert_eq!(detect("a.txt", "<fsm>"), Some(Format::StateMachine));
        assert_eq!(
            detect(
                "a.circ",
                "<!-- example <circuit> --><?note <fsm> ?><project>"
            ),
            Some(Format::Logisim)
        );
        assert_eq!(detect("a.dig", "<html>"), None);
        assert_eq!(detect("a.dig", ""), Some(Format::Digital));
        assert_eq!(detect("a.FSM", "garbage"), Some(Format::StateMachine));
        assert_eq!(detect("a.txt", "garbage"), None);
        assert_eq!(
            detect("a.txt", "$ 1 5.0E-6 10 50 5.0\nw 0 0 16 0 0"),
            Some(Format::CircuitJs)
        );
        assert_eq!(detect("a.txt", "<cir f=\"1\">"), Some(Format::CircuitJs));
        assert_eq!(detect("a", ""), None);
    }

    #[test]
    fn a_file_in_the_previous_logicraft_encoding_opens_as_an_import() {
        let path = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/legacy/voltdivide.logicraft"
        ));
        let opened = open(path).unwrap();
        assert_eq!(opened.format, Format::Digital);
        assert!(opened.report.is_empty(), "{:?}", opened.report.lines());
        let shipped = Circuit::from_json(include_str!(
            "../../examples/analog/voltdivide.logicraft"
        ));
        assert_eq!(opened.circuit, shipped.unwrap());
    }

    #[test]
    fn detected_documents_decode_without_reopening_the_root_file() {
        let directory = tempfile::tempdir().unwrap();
        let native = directory.path().join("root.logicraft");
        Circuit::default().save(&native).unwrap();
        let source = Source::open(&native).unwrap();
        std::fs::remove_file(&native).unwrap();
        assert_eq!(source.native().unwrap(), Circuit::default());

        let leaf = directory.path().join("Leaf.dig");
        std::fs::write(
            &leaf,
            r#"<circuit><visualElements>
                <visualElement><elementName>Out</elementName><elementAttributes>
                    <entry><string>Label</string><string>Y</string></entry>
                </elementAttributes><pos x="0" y="0"/></visualElement>
            </visualElements></circuit>"#,
        )
        .unwrap();
        let root = directory.path().join("Root.dig");
        std::fs::write(
            &root,
            r#"<circuit><visualElements>
                <visualElement><elementName>In</elementName><elementAttributes>
                    <entry><string>Label</string><string>A</string></entry>
                </elementAttributes><pos x="0" y="0"/></visualElement>
                <visualElement><elementName>Leaf.dig</elementName><pos x="80" y="0"/></visualElement>
            </visualElements></circuit>"#,
        )
        .unwrap();
        let opened = open(&root).unwrap();
        assert_eq!(opened.format, Format::Digital);
        let source = Source::open(&root).unwrap();
        std::fs::remove_file(&root).unwrap();
        let (decoded, report) = digital::load_source(&source).unwrap();
        assert_eq!(decoded, opened.circuit);
        assert_eq!(report, opened.report);
        assert_eq!(
            decoded.nodes[1].module.as_ref().unwrap().path,
            leaf.canonicalize().unwrap()
        );
        assert!(digital::module_source(&source).unwrap().embedded);
    }

    #[test]
    fn report_counts_repeated_entries() {
        let mut report = Report::default();
        report.dropped("And", "small");
        report.dropped("And", "small");
        assert!(!report.has_unsupported_components());
        let mut nested = Report::default();
        nested.unsupported("Relay");
        report.merge(nested);
        assert!(report.has_unsupported_components());
        assert_eq!(
            report.lines(),
            [
                "Dropped “small” on And. (×2)",
                "Unsupported component Relay."
            ]
        );
    }
}
