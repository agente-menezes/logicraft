use crate::{circuit::Circuit, import::digital::Loader};
#[cfg(test)]
use std::fs;
use std::path::{Path, PathBuf};

/// The application whose installed examples a catalog lists.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Library {
    Digital,
    CircuitJs,
}

impl Library {
    pub fn title(self) -> &'static str {
        match self {
            Self::Digital => "Digital example library",
            Self::CircuitJs => "CircuitJS1 example library",
        }
    }

    /// What to choose when no installation was found.
    pub fn folder_hint(self) -> &'static str {
        match self {
            Self::Digital => "Choose the Digital installation or its examples folder.",
            Self::CircuitJs => "Choose the CircuitJS1 application or its circuits folder.",
        }
    }
}

pub struct Catalog {
    pub library: Library,
    pub(crate) root: PathBuf,
    pub entries: Vec<Entry>,
}

pub struct Entry {
    pub(crate) path: PathBuf,
    pub title: String,
    pub category: String,
    pub display_title: String,
    pub display_category: String,
    pub state_machine: bool,
    pub(crate) search: String,
}

// A representative library of complete demonstrations, excluding internal building blocks.
const FEATURED: &[(&str, &str, &str)] = &[
    ("combinatorial/HalfAdder.dig", "Half adder", "Arithmetic"),
    ("combinatorial/FullAdder.dig", "Full adder", "Arithmetic"),
    (
        "combinatorial/Adder8bit.dig",
        "8-bit ripple-carry adder",
        "Arithmetic",
    ),
    (
        "combinatorial/FullAdderCLA.dig",
        "Carry-lookahead adder",
        "Arithmetic",
    ),
    (
        "combinatorial/FullSubRC.dig",
        "Ripple-borrow subtractor",
        "Arithmetic",
    ),
    (
        "combinatorial/Comp7485.dig",
        "4-bit magnitude comparator",
        "Arithmetic",
    ),
    (
        "74xx/74xx_xor.dig",
        "XOR with 7400 NAND gates",
        "Digital logic",
    ),
    (
        "combinatorial/Xor2.dig",
        "XOR from basic gates",
        "Digital logic",
    ),
    ("combinatorial/mux.dig", "Multiplexer", "Digital logic"),
    (
        "sequential/D-MS.dig",
        "Master–slave D flip-flop",
        "Sequential logic",
    ),
    (
        "74xx/hexCounter.dig",
        "Three-digit hexadecimal counter",
        "Sequential logic",
    ),
    ("sequential/RS.dig", "Set–reset latch", "Sequential logic"),
    (
        "sequential/Prescaler.dig",
        "Clock prescaler",
        "Sequential logic",
    ),
    (
        "sequential/conway/cellLUT.dig",
        "Game of Life cell with a lookup table",
        "Sequential logic",
    ),
    (
        "fsm/counter10.fsm",
        "Decimal counter with enable and clear",
        "State machines",
    ),
    (
        "fsm/SevenSegCounter.fsm",
        "Seven-segment decimal counter",
        "State machines",
    ),
    (
        "fsm/rotDecoderMealy.fsm",
        "Quadrature rotary encoder",
        "State machines",
    ),
    (
        "fsm/stepperHalfStep.fsm",
        "Stepper motor half-step controller",
        "State machines",
    ),
    (
        "fsm/trafficLightMoore.fsm",
        "Traffic-light controller",
        "State machines",
    ),
    (
        "fsm/trafficLightBlink.fsm",
        "Traffic-light controller with flashing mode",
        "State machines",
    ),
    (
        "74xx/CrazySmallCPU.dig",
        "Crazy Small CPU — Fibonacci",
        "Processors",
    ),
];

impl Entry {
    pub fn section(&self) -> &str {
        self.category.split(" / ").next().unwrap_or_default()
    }

    pub fn matches(&self, terms: &[&str]) -> bool {
        terms.iter().all(|term| self.search.contains(term))
    }
}

impl Catalog {
    /// Finds the library where its application installs it.
    pub fn discover(library: Library) -> Option<Self> {
        if library == Library::CircuitJs {
            return crate::circuitjs_examples::discover();
        }
        let mut candidates = Vec::new();
        if let Some(path) = std::env::var_os("DIGITAL_EXAMPLES") {
            candidates.push(PathBuf::from(path));
        }
        #[cfg(target_os = "macos")]
        candidates.push(PathBuf::from("/Applications/Digital/examples"));
        candidates
            .into_iter()
            .find_map(|path| Self::curated(&path).ok())
    }

    /// Lists the library in a folder the user chose.
    pub fn choose(library: Library, folder: &Path) -> Result<Self, String> {
        match library {
            Library::Digital => Self::curated(folder),
            Library::CircuitJs => crate::circuitjs_examples::catalog(folder),
        }
    }

    pub fn curated(folder: &Path) -> Result<Self, String> {
        let folder = if folder.join("examples").is_dir() {
            folder.join("examples")
        } else {
            folder.to_owned()
        };
        let root = folder.canonicalize().map_err(|error| error.to_string())?;
        let mut entries: Vec<_> = FEATURED
            .iter()
            .filter_map(|&(relative, title, category)| {
                let path = root.join(relative);
                let state_machine = path.extension().is_some_and(|ext| ext == "fsm");
                let original = path.file_stem()?.to_string_lossy().into_owned();
                path.is_file().then(|| Entry {
                    path,
                    title: original.clone(),
                    category: category.into(),
                    display_title: title.into(),
                    display_category: category.into(),
                    state_machine,
                    search: format!("{original} {relative} {title} {category}").to_lowercase(),
                })
            })
            .collect();
        let mut loader = Loader::for_examples(&root);
        entries.retain(|entry| {
            entry
                .read(&mut loader)
                .is_ok_and(|circuit| circuit.unsupported() == 0)
        });
        entries.sort_by(|a, b| {
            a.category
                .cmp(&b.category)
                .then(a.display_title.cmp(&b.display_title))
        });
        if entries.is_empty() {
            return Err("Choose the Digital installation or its original examples folder.".into());
        }
        Ok(Self {
            library: Library::Digital,
            root,
            entries,
        })
    }

    #[cfg(test)]
    pub fn scan(folder: &Path) -> Result<Self, String> {
        let root = if folder.join("examples").is_dir() {
            folder.join("examples")
        } else {
            folder.to_owned()
        };
        let root = root.canonicalize().map_err(|err| err.to_string())?;
        let mut entries = Vec::new();
        let mut pending = vec![root.clone()];
        while let Some(directory) = pending.pop() {
            for item in fs::read_dir(&directory).map_err(|err| err.to_string())? {
                let item = item.map_err(|err| err.to_string())?;
                let kind = item.file_type().map_err(|err| err.to_string())?;
                let path = item.path();
                if kind.is_dir() {
                    pending.push(path);
                    continue;
                }
                if !kind.is_file() {
                    continue;
                }
                let state_machine = match path.extension().and_then(|ext| ext.to_str()) {
                    Some(ext) if ext.eq_ignore_ascii_case("fsm") => true,
                    Some(ext) if ext.eq_ignore_ascii_case("dig") => false,
                    _ => continue,
                };
                let title = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let relative = directory.strip_prefix(&root).expect("catalog subfolder");
                let category = if relative.as_os_str().is_empty() {
                    "General".to_owned()
                } else {
                    relative
                        .iter()
                        .map(|part| part.to_string_lossy())
                        .collect::<Vec<_>>()
                        .join(" / ")
                };
                let display_title = readable_name(&title);
                let display_category = category
                    .split(" / ")
                    .map(category_name)
                    .collect::<Vec<_>>()
                    .join(" / ");
                let search =
                    format!("{title} {category} {display_title} {display_category}").to_lowercase();
                entries.push(Entry {
                    path,
                    title,
                    category,
                    display_title,
                    display_category,
                    state_machine,
                    search,
                });
            }
        }
        if entries.is_empty() {
            return Err(
                "This folder contains no Digital circuit or state machine examples.".into(),
            );
        }
        entries.sort_by(|a, b| {
            a.category
                .to_lowercase()
                .cmp(&b.category.to_lowercase())
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
                .then_with(|| a.path.cmp(&b.path))
        });
        Ok(Self {
            library: Library::Digital,
            root,
            entries,
        })
    }

    /// Opens an example. A CircuitJS1 example also returns what its import
    /// left out or changed.
    pub fn load(&self, index: usize) -> Result<(Circuit, crate::import::Report), String> {
        let entry = &self.entries[index];
        if self.library == Library::CircuitJs {
            let text = std::fs::read_to_string(&entry.path).map_err(|error| error.to_string())?;
            return crate::import::circuitjs::parse(&text);
        }
        let mut circuit = entry.read(&mut Loader::for_examples(&self.root))?;
        if circuit.unsupported() != 0 {
            return Err("This copy is missing a supported component or setting. Choose the original Digital installation.".into());
        }
        if entry.title == "CrazySmallCPU" {
            for node in &mut circuit.nodes {
                if node.kind == crate::circuit::Kind::Clock {
                    // Digital ships this demo at its maximum speed setting.
                    node.frequency = node.frequency.min(1_000);
                }
            }
        }
        Ok((circuit, crate::import::Report::default()))
    }
}

impl Entry {
    fn read(&self, loader: &mut Loader) -> Result<Circuit, String> {
        if self.state_machine {
            crate::import::digital_fsm::load(&self.path)
        } else {
            loader.circuit(&self.path)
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

#[cfg(test)]
fn readable_name(name: &str) -> String {
    let mut title = String::new();
    let mut chars = name.chars().peekable();
    let mut previous: Option<char> = None;
    while let Some(c) = chars.next() {
        if c == '-' || c == '_' || c.is_whitespace() {
            if !title.is_empty() && !title.ends_with(' ') {
                title.push(' ');
            }
        } else {
            if c.is_uppercase()
                && previous.is_some_and(|p| {
                    p.is_lowercase()
                        || (p.is_uppercase() && chars.peek().is_some_and(|n| n.is_lowercase()))
                })
            {
                title.push(' ');
            }
            if title.is_empty() {
                title.extend(c.to_uppercase());
            } else {
                title.push(c);
            }
        }
        previous = Some(c);
    }
    if title.trim().is_empty() {
        return name.to_owned();
    }
    title.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::Kind;

    #[test]
    fn discovers_nested_categories_and_imports_without_a_save_path() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        let category = root.join("examples/Sequential/Counters");
        fs::create_dir_all(&category).unwrap();
        let lib = root.join("lib/chips");
        fs::create_dir_all(&lib).unwrap();

        fs::write(
            lib.join("nested-device.dig"),
            r#"<circuit><version>1</version><visualElements><visualElement>
            <elementName>Out</elementName><elementAttributes>
            <entry><string>Label</string><string>Q</string></entry>
            </elementAttributes><pos x="0" y="0"/></visualElement></visualElements><wires/></circuit>"#,
        )
        .unwrap();
        let source = category.join("Counter.dig");
        fs::write(
            &source,
            r#"<circuit><version>1</version><visualElements><visualElement>
            <elementName>nested-device.dig</elementName><elementAttributes/>
            <pos x="0" y="0"/></visualElement></visualElements><wires/></circuit>"#,
        )
        .unwrap();
        let original = fs::read(&source).unwrap();
        fs::write(category.join("instructions.md"), "ignored").unwrap();

        let catalog = Catalog::scan(root).unwrap();
        assert_eq!(catalog.entries.len(), 1);
        assert!(catalog.entries[0].matches(&["counter", "sequential"]));
        assert_eq!(catalog.entries[0].category, "Sequential / Counters");
        let (loaded, _) = catalog.load(0).unwrap();
        assert_eq!(loaded.unsupported(), 0);
        assert_eq!(fs::read(&source).unwrap(), original);
    }

    #[test]
    fn curated_catalog_filters_unlisted_and_broken_files() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        fs::create_dir(root.join("combinatorial")).unwrap();
        for (name, contents) in [
            ("HalfAdder.dig", "<circuit><version>2</version></circuit>"),
            (
                "FullAdder.dig",
                r#"<circuit><visualElements><visualElement><elementName>Missing.dig</elementName><pos x="0" y="0"/></visualElement></visualElements></circuit>"#,
            ),
            ("Unlisted.dig", "<circuit><version>2</version></circuit>"),
        ] {
            fs::write(root.join("combinatorial").join(name), contents).unwrap();
        }
        let curated = Catalog::curated(root).unwrap();
        assert_eq!(curated.entries.len(), 1);
        assert_eq!(curated.entries[0].display_title, "Half adder");
    }

    #[test]
    fn curated_examples_have_working_outputs() {
        use crate::{
            circuit::Signal,
            sim::{Kernel, Simulator},
        };
        let Some(root) = std::env::var_os("DIGITAL_EXAMPLES") else {
            return;
        };
        let catalog = Catalog::curated(Path::new(&root)).unwrap();
        assert_eq!(catalog.entries.len(), FEATURED.len());
        let mut failed = Vec::new();
        for (index, entry) in catalog.entries.iter().enumerate() {
            let (circuit, _) = catalog.load(index).unwrap();
            if circuit.unsupported() != 0 {
                failed.push(format!(
                    "{}: {} unsupported parts",
                    entry.title,
                    circuit.unsupported()
                ));
                continue;
            }
            let signals: Vec<_> = circuit
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, node)| node.kind == Kind::Output)
                .collect();
            let mut sim = Simulator::with_kernel(&circuit, Kernel::Dirty);
            let inputs: Vec<_> = circuit
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, node)| matches!(node.kind, Kind::Input | Kind::Clock))
                .collect();
            let mut has_value = vec![false; signals.len()];
            for step in 0..12 {
                for (slot, &(index, node)) in inputs.iter().enumerate() {
                    let value = if entry.title == "RS" {
                        // Exercise hold, set and reset without asserting both controls.
                        u64::from(step % 3 == slot as u64 + 1)
                    } else if node.kind == Kind::Clock {
                        step & 1
                    } else if step < 4 {
                        u64::from(step & 1 == 1) * crate::circuit::mask(node.bits)
                    } else {
                        (step + slot as u64) & crate::circuit::mask(node.bits)
                    };
                    sim.set_source(index, Signal::Bits(value, node.bits));
                }
                sim.settle();
                assert!(!sim.oscillating, "{} at step {step}", entry.display_title);
                for ((i, node), has_value) in signals.iter().zip(&mut has_value) {
                    *has_value |= matches!(sim.read_node(*i, node), Signal::Bits(..));
                }
            }
            if signals.is_empty() || has_value.iter().any(|&seen| !seen) {
                let names: Vec<_> = signals
                    .iter()
                    .zip(has_value)
                    .filter(|(_, seen)| !seen)
                    .map(|((_, node), _)| node.label.as_str())
                    .collect();
                failed.push(format!("{}: disconnected outputs {names:?}", entry.title));
            }
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }

    #[test]
    fn curated_comparator_and_subtractor_match_arithmetic_for_every_input() {
        use crate::{circuit::Signal, sim::Simulator};
        let Some(root) = std::env::var_os("DIGITAL_EXAMPLES") else {
            return;
        };
        let catalog = Catalog::curated(Path::new(&root)).unwrap();
        let file = |name: &str| {
            catalog
                .entries
                .iter()
                .position(|entry| entry.title == name)
                .unwrap()
        };

        let comparator = catalog.load(file("Comp7485")).unwrap().0;
        let mut sim = Simulator::new(&comparator);
        let pin = |name: &str| {
            comparator
                .nodes
                .iter()
                .position(|node| node.label == name)
                .unwrap_or_else(|| panic!("{name}"))
        };
        let signals = ["P<Q", "P=Q", "P>Q"].map(pin);
        sim.set_source(pin("P=Q_i"), Signal::Bits(1, 1));
        for p in 0_u64..16 {
            for q in 0_u64..16 {
                for shift in 0..4 {
                    sim.set_source(
                        pin(&format!("P_{shift}")),
                        Signal::Bits((p >> shift) & 1, 1),
                    );
                    sim.set_source(
                        pin(&format!("Q_{shift}")),
                        Signal::Bits((q >> shift) & 1, 1),
                    );
                }
                sim.settle();
                assert_eq!(
                    signals.map(|index| sim.read_node(index, &comparator.nodes[index])),
                    [p < q, p == q, p > q].map(|value| Signal::Bits(value.into(), 1)),
                    "compare {p} and {q}",
                );
            }
        }

        let subtractor = catalog.load(file("FullSubRC")).unwrap().0;
        let mut sim = Simulator::new(&subtractor);
        let pin = |name: &str| {
            subtractor
                .nodes
                .iter()
                .position(|node| node.label == name)
                .unwrap_or_else(|| panic!("{name}"))
        };
        let outputs = ["S_0", "S_1", "S_2", "S_3", "C"].map(pin);
        for a in 0_u64..16 {
            for b in 0_u64..16 {
                for borrow in [0, 1] {
                    for shift in 0..4 {
                        sim.set_source(
                            pin(&format!("A_{shift}")),
                            Signal::Bits((a >> shift) & 1, 1),
                        );
                        sim.set_source(
                            pin(&format!("B_{shift}")),
                            Signal::Bits((b >> shift) & 1, 1),
                        );
                    }
                    sim.set_source(pin("C_{-1}"), Signal::Bits(borrow, 1));
                    sim.settle();
                    let expected = a.wrapping_sub(b + borrow) & 31;
                    assert_eq!(
                        outputs.map(|index| sim.read_node(index, &subtractor.nodes[index])),
                        std::array::from_fn(|shift| Signal::Bits((expected >> shift) & 1, 1)),
                        "subtract {a} - {b} - {borrow}"
                    );
                }
            }
        }
    }

    #[test]
    fn installed_example_catalog_loads_every_document() {
        let Some(path) = std::env::var_os("DIGITAL_EXAMPLES") else {
            return;
        };
        let catalog = Catalog::scan(Path::new(&path)).unwrap();
        if Path::new(&path) == Path::new("/Applications/Digital/examples") {
            assert_eq!(catalog.entries.len(), 198);
            assert_eq!(
                catalog
                    .entries
                    .iter()
                    .filter(|entry| entry.state_machine)
                    .count(),
                9
            );
        }
        let mut unsupported = 0;
        let mut machines = 0;
        for entry in &catalog.entries {
            let circuit = entry
                .read(&mut Loader::for_examples(&catalog.root))
                .unwrap_or_else(|err| panic!("{}: {err}", entry.path.display()));
            if entry.state_machine {
                machines += 1;
                assert_eq!(circuit.unsupported(), 0, "{}", entry.title);
                let sim = crate::sim::Simulator::new(&circuit);
                for (index, node) in circuit
                    .nodes
                    .iter()
                    .enumerate()
                    .filter(|(_, node)| node.kind == Kind::Output)
                {
                    assert!(
                        matches!(sim.read_node(index, node), crate::circuit::Signal::Bits(..)),
                        "{}",
                        entry.title
                    );
                }
            } else if circuit.unsupported() != 0 {
                unsupported += 1;
                if std::env::var_os("LOGICRAFT_EXAMPLE_AUDIT").is_some() {
                    eprintln!(
                        "{} / {}: {} unsupported",
                        entry.category,
                        entry.title,
                        circuit.unsupported()
                    );
                    for node in &circuit.nodes {
                        if node.kind == Kind::Other
                            || node.library_options_unsupported()
                            || node.kind == Kind::Subcircuit && !node.module_usable()
                        {
                            eprintln!("  {}: {:?}", node.original_id, node.module_error);
                        }
                    }
                }
            }
        }
        eprintln!(
            "{} documents opened, {machines} state machines, {unsupported} circuits with unsupported parts or settings",
            catalog.entries.len()
        );
    }
}

#[cfg(test)]
mod cpu_tests {
    use crate::format::CircuitDocument as _;
    use super::*;
    use crate::{
        circuit::{Kind, Signal},
        runtime::Runtime,
        sim::{Kernel, Simulator},
    };

    #[test]
    fn crazy_small_cpu_runs_its_fibonacci_program() {
        let Some(root) = std::env::var_os("DIGITAL_EXAMPLES") else {
            return;
        };
        let root = Path::new(&root);
        let path = root.join("74xx/CrazySmallCPU.dig");
        let original = crate::import::load(&path).unwrap();
        assert_eq!(original.unsupported(), 0);
        let catalog = Catalog::curated(root).unwrap();
        let index = catalog
            .entries
            .iter()
            .position(|entry| entry.path == path)
            .unwrap();
        let circuit = catalog.load(index).unwrap().0;
        assert_eq!(circuit.unsupported(), 0);
        let saved = tempfile::tempdir().unwrap();
        let path = saved.path().join("Fibonacci.logicraft");
        circuit.save(&path).unwrap();
        let circuit = crate::import::load(&path).unwrap();
        assert_eq!(circuit.unsupported(), 0);
        let clock = circuit
            .nodes
            .iter()
            .position(|node| node.kind == Kind::Clock)
            .unwrap();
        let terminal = circuit
            .nodes
            .iter()
            .position(|node| node.kind == Kind::ParallelTerminal)
            .unwrap();
        for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
            let mut sim = Simulator::with_kernel(&circuit, kernel);
            for step in 0..729 {
                for level in [1, 0] {
                    sim.set_source(clock, Signal::Bits(level, 1));
                    sim.settle();
                }
                assert!(!sim.oscillating, "{kernel:?} cycle {step}");
            }
            let screen = &sim.terminal(0, terminal).unwrap().screen;
            let bytes: Vec<_> = screen.cells.iter().map(|cell| cell.byte).collect();
            let transcript: Vec<_> = bytes
                .chunks(screen.columns)
                .map(|row| String::from_utf8_lossy(row).trim_end().to_owned())
                .filter(|row| !row.is_empty())
                .collect();
            assert!(
                transcript.iter().any(|line| line.contains("6765")),
                "{kernel:?}: {transcript:?}"
            );
        }

        assert!(original.nodes[clock].clock_unpaced());
        let mut runtime = Runtime::manual(original);
        for edge in 0..(2 * 729) {
            assert_eq!(runtime.advance(f64::from(edge) / 20_000.0), Some(0.0));
        }
        let frame = runtime.sample().unwrap();
        assert_eq!(frame.updates, 2 * 729);
        assert!(!frame.clock_limited);
        let screen = &frame.signals.terminal(0, terminal).unwrap().screen;
        assert!(screen.cells.windows(4).any(|cells| {
            cells
                .iter()
                .map(|cell| cell.byte)
                .eq(b"6765".iter().copied())
        }));
    }
}
