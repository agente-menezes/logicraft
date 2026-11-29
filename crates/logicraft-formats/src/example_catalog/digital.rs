//! Curated Digital examples and dependency resolution.

#[cfg(test)]
use super::category_name;
use super::{Catalog, Entry, Library};
use crate::{
    circuit::Circuit,
    import::{Report, digital::Loader},
};
#[cfg(test)]
use std::fs;
use std::path::Path;

const FEATURED_CPU_MAX_HZ: u32 = 1_000;

macro_rules! featured_examples {
    ($( $category:literal => { $( $path:literal => $title:literal ),+ $(,)? } ),+ $(,)?) => {
        const FEATURED: &[(&str, &str, &str)] = &[$($(($path, $title, $category)),+),+];
    };
}

// Complete demonstrations, grouped by what their circuits teach.
featured_examples! {
    "Arithmetic" => {
        "combinatorial/HalfAdder.dig" => "Half adder",
        "combinatorial/FullAdder.dig" => "Full adder",
        "combinatorial/Adder8bit.dig" => "8-bit ripple-carry adder",
        "combinatorial/FullAdderCLA.dig" => "Carry-lookahead adder",
        "combinatorial/FullSubRC.dig" => "Ripple-borrow subtractor",
        "combinatorial/Comp7485.dig" => "4-bit magnitude comparator",
    },
    "Digital logic" => {
        "74xx/74xx_xor.dig" => "XOR with 7400 NAND gates",
        "combinatorial/Xor2.dig" => "XOR from basic gates",
        "combinatorial/mux.dig" => "Multiplexer",
    },
    "Sequential logic" => {
        "sequential/D-MS.dig" => "Master–slave D flip-flop",
        "74xx/hexCounter.dig" => "Three-digit hexadecimal counter",
        "sequential/RS.dig" => "Set–reset latch",
        "sequential/Prescaler.dig" => "Clock prescaler",
        "sequential/conway/cellLUT.dig" => "Game of Life cell with a lookup table",
    },
    "State machines" => {
        "fsm/counter10.fsm" => "Decimal counter with enable and clear",
        "fsm/SevenSegCounter.fsm" => "Seven-segment decimal counter",
        "fsm/rotDecoderMealy.fsm" => "Quadrature rotary encoder",
        "fsm/stepperHalfStep.fsm" => "Stepper motor half-step controller",
        "fsm/trafficLightMoore.fsm" => "Traffic-light controller",
        "fsm/trafficLightBlink.fsm" => "Traffic-light controller with flashing mode",
    },
    "Processors" => {
        "74xx/CrazySmallCPU.dig" => "Crazy Small CPU — Fibonacci",
    },
}

pub(super) fn catalog(folder: &Path) -> Result<Catalog, String> {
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
    Ok(Catalog {
        library: Library::Digital,
        root,
        entries,
    })
}

pub(super) fn load(root: &Path, entry: &Entry) -> Result<(Circuit, Report), String> {
    let mut circuit = entry.read(&mut Loader::for_examples(root))?;
    if circuit.unsupported() != 0 {
        return Err("This copy is missing a supported component or setting. Choose the original Digital installation.".into());
    }
    if entry.title == "CrazySmallCPU" {
        for node in &mut circuit.nodes {
            if node.kind == crate::circuit::Kind::Clock {
                // Digital ships this demo at its maximum speed setting.
                node.frequency = node.frequency.min(FEATURED_CPU_MAX_HZ);
            }
        }
    }
    Ok((circuit, crate::import::Report::default()))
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

#[cfg(test)]
fn scan(folder: &Path) -> Result<Catalog, String> {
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
        return Err("This folder contains no Digital circuit or state machine examples.".into());
    }
    entries.sort_by(|a, b| {
        a.category
            .to_lowercase()
            .cmp(&b.category.to_lowercase())
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
            .then_with(|| a.path.cmp(&b.path))
    });
    Ok(Catalog {
        library: Library::Digital,
        root,
        entries,
    })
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

        let catalog = scan(root).unwrap();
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
        let curated = catalog(root).unwrap();
        assert_eq!(curated.entries.len(), 1);
        assert_eq!(curated.entries[0].display_title, "Half adder");
        assert!(curated.load(1).is_err());
    }

    #[test]
    fn installed_example_catalog_loads_every_document() {
        let Some(path) = std::env::var_os("DIGITAL_EXAMPLES") else {
            return;
        };
        let root = Path::new(&path);
        assert_eq!(catalog(root).unwrap().entries.len(), FEATURED.len());
        let catalog = scan(root).unwrap();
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
