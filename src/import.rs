//! Readers for circuits saved by other applications. Every reader returns a
//! circuit in the native model together with a report of what it dropped.
pub mod circuitjs;
pub mod digital;
pub mod digital_fsm;
pub mod logisim;

#[cfg(test)]
use crate::format::CircuitDocument as _;
use crate::circuit::Circuit;
use crate::format::Source;
pub use crate::format::read_text;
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

    #[cfg(any(test, feature = "internals"))]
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
        match self {
            Self::Native => Ok((source.native()?, Report::default())),
            Self::Digital => digital::load_source(source),
            Self::StateMachine => Ok((digital_fsm::compile(&source.text)?, Report::default())),
            Self::CircuitJs => circuitjs::parse(&source.text),
            Self::Logisim => logisim::parse(&source.text),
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
#[cfg(any(test, feature = "internals"))]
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
            "/tests/fixtures/legacy/voltdivide.logicraft"
        ));
        let opened = open(path).unwrap();
        assert_eq!(opened.format, Format::Digital);
        assert!(opened.report.is_empty(), "{:?}", opened.report.lines());
        let shipped = Circuit::from_json(include_str!("../examples/analog/voltdivide.logicraft"));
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
        report.unsupported("Relay");
        assert_eq!(
            report.lines(),
            [
                "Dropped “small” on And. (×2)",
                "Unsupported component Relay."
            ]
        );
    }

    /// Deterministic damage: truncations, single-character replacements and
    /// numbers swapped for extreme values.
    fn mutations(seed: &str) -> Vec<String> {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64 ^ seed.len() as u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let boundaries: Vec<usize> = seed.char_indices().map(|(index, _)| index).collect();
        let mut out = Vec::new();
        for step in 0..40 {
            let cut = boundaries[boundaries.len() * step / 40];
            out.push(seed[..cut].to_owned());
        }
        const REPLACEMENTS: &[&str] = &[
            "{", "}", "[", "]", "\"", "<", ">", "/", "=", ",", ":", "-", "0", "9", " ", "\n", "x",
            "\u{0}", "é", "",
        ];
        for _ in 0..300 {
            let at = boundaries[next() as usize % boundaries.len()];
            let width = seed[at..].chars().next().map_or(0, char::len_utf8);
            let replacement = REPLACEMENTS[next() as usize % REPLACEMENTS.len()];
            out.push(format!(
                "{}{replacement}{}",
                &seed[..at],
                &seed[at + width..]
            ));
        }
        const NUMBERS: &[&str] = &[
            "0",
            "-1",
            "1",
            "255",
            "65536",
            "4294967296",
            "99999999999999999999",
            "1e309",
            "-0.0",
            "0.5",
            "NaN",
            "18446744073709551615",
        ];
        let digits: Vec<(usize, usize)> = {
            let bytes = seed.as_bytes();
            let mut runs = Vec::new();
            let mut index = 0;
            while index < bytes.len() {
                if bytes[index].is_ascii_digit() {
                    let start = index;
                    while index < bytes.len()
                        && (bytes[index].is_ascii_digit() || bytes[index] == b'.')
                    {
                        index += 1;
                    }
                    runs.push((start, index));
                } else {
                    index += 1;
                }
            }
            runs
        };
        for _ in 0..if digits.is_empty() { 0 } else { 400 } {
            let (start, end) = digits[next() as usize % digits.len()];
            let number = NUMBERS[next() as usize % NUMBERS.len()];
            out.push(format!("{}{number}{}", &seed[..start], &seed[end..]));
        }
        out
    }

    /// A reader must reject or accept damaged input without panicking, and
    /// whatever it accepts must save, reload and simulate.
    fn survive(name: &str, seed: &str, read: fn(&str) -> Result<Circuit, String>) {
        assert!(read(seed).is_ok(), "{name}: the seed itself must be valid");
        let mut accepted = 0;
        for text in mutations(seed) {
            let outcome = std::panic::catch_unwind(|| {
                let Ok(circuit) = read(&text) else {
                    return false;
                };
                let saved = circuit.to_json();
                let reread = Circuit::from_json(&saved).expect("a saved circuit reloads");
                assert_eq!(reread.to_json(), saved, "saving is stable");
                // Large memories are valid but slow to allocate in a test.
                if circuit.nodes.iter().all(|node| node.address_bits <= 12) {
                    if let Some(settings) = circuit.analog {
                        let mut solver = crate::analog::Solver::new(&circuit, settings);
                        for _ in 0..5 {
                            solver.advance();
                        }
                    } else {
                        let mut sim = crate::sim::Simulator::new(&circuit);
                        sim.settle();
                    }
                }
                true
            });
            match outcome {
                Ok(valid) => accepted += usize::from(valid),
                Err(_) => panic!("{name} failed on:\n{text}"),
            }
        }
        assert!(accepted > 0, "{name}: no mutation was accepted");
    }

    #[test]
    fn damaged_native_documents_never_panic() {
        let mut digital = Circuit::half_adder();
        for (kind, at) in [
            (crate::circuit::Kind::Splitter, 0),
            (crate::circuit::Kind::Rom, 1),
            (crate::circuit::Kind::CounterPreset, 2),
            (crate::circuit::Kind::Mux, 3),
            (crate::circuit::Kind::Terminal, 4),
            (crate::circuit::Kind::MatrixDisplay, 5),
            (crate::circuit::Kind::Shift, 6),
            (crate::circuit::Kind::RamDual, 7),
            (crate::circuit::Kind::Clock, 8),
            (crate::circuit::Kind::BitExtend, 9),
        ] {
            let mut node =
                crate::circuit::Node::new(kind, crate::circuit::Point(600, at * 200), "");
            node.bits = 8;
            node.inputs = 3;
            node.selector_bits = 2;
            node.address_bits = 4;
            node.frequency = 5;
            node.count_max = 9;
            node.rom = Some(Arc::new(
                crate::rom::RomImage::from_text("1,2,3*ff").unwrap(),
            ));
            digital.nodes.push(node);
        }
        digital.nodes.push(crate::subcircuit::component(
            crate::chips::definition(0),
            crate::circuit::Point(900, 0),
        ));
        survive("native digital", &digital.to_json(), |text| {
            Circuit::from_json(text)
        });
        survive(
            "native analog",
            include_str!("../examples/analog/ceamp.logicraft"),
            Circuit::from_json,
        );
    }

    #[test]
    fn damaged_foreign_documents_never_panic() {
        survive(
            "Digital",
            include_str!("../tests/fixtures/legacy/voltdivide.logicraft"),
            digital::from_xml,
        );
        survive(
            "Digital logic",
            r#"<circuit><version>1</version><attributes><entry><string>Width</string><int>5</int></entry></attributes>
            <visualElements><visualElement><elementName>And</elementName><elementAttributes>
            <entry><string>Inputs</string><int>3</int></entry><entry><string>Bits</string><int>4</int></entry>
            <entry><string>rotation</string><rotation rotation="1"/></entry></elementAttributes><pos x="20" y="40"/></visualElement>
            <visualElement><elementName>Splitter</elementName><elementAttributes>
            <entry><string>Input Splitting</string><string>4,4</string></entry>
            <entry><string>Output Splitting</string><string>8</string></entry></elementAttributes><pos x="200" y="40"/></visualElement>
            <visualElement><elementName>ROM</elementName><elementAttributes>
            <entry><string>AddrBits</string><int>4</int></entry><entry><string>Bits</string><int>8</int></entry>
            <entry><string>Data</string><data>1,2,3*ff</data></entry></elementAttributes><pos x="400" y="40"/></visualElement>
            <visualElement><elementName>Clock</elementName><elementAttributes>
            <entry><string>Frequency</string><int>10</int></entry></elementAttributes><pos x="0" y="200"/></visualElement>
            </visualElements><wires><wire><p1 x="0" y="0"/><p2 x="20" y="40"/></wire></wires></circuit>"#,
            digital::from_xml,
        );
        survive(
            "CircuitJS1",
            include_str!("../tests/fixtures/circuitjs/circuits/ceamp.txt"),
            |text| circuitjs::parse(text).map(|(circuit, _)| circuit),
        );
        survive(
            "CircuitJS1 switches",
            include_str!("../tests/fixtures/circuitjs/circuits/potdivide.txt"),
            |text| circuitjs::parse(text).map(|(circuit, _)| circuit),
        );
        survive(
            "Logisim-evolution",
            r##"<project source="3.8.0" version="1.0"><lib desc="#Wiring" name="0"/><lib desc="#Gates" name="1"/>
            <lib desc="#Memory" name="4"/><main name="main"/>
            <circuit name="main"><comp lib="0" loc="(60,110)" name="Pin"><a name="label" val="A"/><a name="width" val="4"/></comp>
            <comp lib="1" loc="(200,120)" name="NAND Gate"><a name="inputs" val="3"/><a name="negate1" val="true"/><a name="facing" val="south"/></comp>
            <comp lib="4" loc="(300,100)" name="J-K Flip-Flop"><a name="trigger" val="falling"/></comp>
            <comp loc="(500,200)" name="sub"><a name="facing" val="north"/></comp>
            <wire from="(60,110)" to="(160,110)"/><wire from="(320,160)" to="(320,200)"/></circuit>
            <circuit name="sub"><a name="appearance" val="classic"/>
            <comp lib="0" loc="(100,100)" name="Pin"><a name="label" val="I"/></comp>
            <comp lib="0" loc="(200,100)" name="Pin"><a name="type" val="output"/><a name="facing" val="west"/></comp>
            <comp lib="1" loc="(150,100)" name="NOT Gate"><a name="size" val="20"/></comp>
            <wire from="(100,100)" to="(130,100)"/><wire from="(150,100)" to="(200,100)"/></circuit></project>"##,
            |text| logisim::parse(text).map(|(circuit, _)| circuit),
        );
        survive(
            "Digital state machine",
            "<fsm><states><state><values>Y=1</values><position x=\"0\" y=\"0\"/><number>0</number><name>a</name><radius>70</radius><isInitial>true</isInitial></state>\
             <state><values></values><position x=\"200\" y=\"0\"/><number>1</number><name>b</name><radius>70</radius></state></states>\
             <transitions><transition><values></values><position x=\"100\" y=\"0\"/><fromState reference=\"../../../states/state\"/>\
             <toState reference=\"../../../states/state[2]\"/><condition>A</condition></transition></transitions></fsm>",
            digital_fsm::compile,
        );
    }
}
