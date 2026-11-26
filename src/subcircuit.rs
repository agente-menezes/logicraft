use crate::circuit::{Circuit, GRID, Kind, Node, Point};
use crate::package::{Package, attribute};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    pub node: usize,
    pub name: String,
    pub output: bool,
    pub bidirectional: bool,
    pub bits: u8,
    pub number: u16,
    default_offset: Point,
    custom_offset: Option<Point>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Module {
    pub path: PathBuf,
    pub circuit: Circuit,
    pub ports: Vec<Port>,
    pub supported_layout: bool,
    pub generic: bool,
    pub chip_default: bool,
    pub package: Package,
    pub built_in: bool,
}

impl Module {
    pub fn offset(&self, port: &Port, simple: bool) -> Point {
        if simple {
            port.default_offset
        } else {
            port.custom_offset.unwrap_or(port.default_offset)
        }
    }

    pub fn depends_on(&self, path: &Path) -> bool {
        fn contains(module: &Module, path: &Path, seen: &mut HashSet<*const Module>) -> bool {
            seen.insert(module)
                && (module.path == path
                    || module
                        .circuit
                        .nodes
                        .iter()
                        .filter_map(|node| node.module.as_deref())
                        .any(|child| contains(child, path, seen)))
        }
        contains(self, path, &mut HashSet::new())
    }

    pub(crate) fn from_circuit(path: PathBuf, circuit: Circuit, xml: &str) -> Result<Self, String> {
        if circuit.analog.is_some() {
            return Err("Analog circuits cannot be inserted as digital subcircuits.".into());
        }
        let document = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
        let attributes = document
            .root_element()
            .children()
            .find(|n| n.has_tag_name("attributes"));
        let get = |name| attribute(attributes, name);
        let generic = get("isGeneric").and_then(|node| node.text()) == Some("true");
        let width = get("Width")
            .and_then(|n| n.text())
            .and_then(|v| v.parse::<i32>().ok())
            .unwrap_or(3)
            .clamp(2, 100);
        let layout = get("shapeType").and_then(|n| n.text()).unwrap_or("DEFAULT");
        let mut custom = HashMap::new();
        if layout == "CUSTOM"
            && let Some(shape) = get("customShape")
        {
            for entry in shape
                .children()
                .find(|n| n.has_tag_name("pins"))
                .into_iter()
                .flat_map(|n| n.children())
                .filter(|n| n.has_tag_name("entry"))
            {
                let name = entry
                    .children()
                    .find(|n| n.has_tag_name("string"))
                    .and_then(|n| n.text());
                let pos = entry.descendants().find(|n| n.has_tag_name("pos"));
                if let (Some(name), Some(pos)) = (name, pos)
                    && let (Some(x), Some(y)) = (coordinate(pos, "x"), coordinate(pos, "y"))
                {
                    custom.insert(name, Point(x, y));
                }
            }
        }
        let bidirectional = crate::sim::bidirectional_ports(&circuit);
        let mut ports = Vec::new();
        let mut names = HashSet::new();
        for output in [false, true] {
            for (index, (node_index, node)) in circuit
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, n)| {
                    if output {
                        n.kind == Kind::Output
                    } else {
                        matches!(n.kind, Kind::Input | Kind::Clock)
                    }
                })
                .enumerate()
            {
                let name = node.label.trim();
                if name.is_empty() || !names.insert(name) {
                    return Err(
                        "Subcircuit inputs, outputs, and clocks need distinct labels.".into(),
                    );
                }
                ports.push(Port {
                    node: node_index,
                    name: name.into(),
                    output,
                    bidirectional: bidirectional.contains(&node_index),
                    bits: node.bits,
                    number: 0,
                    default_offset: Point(
                        if output { width * GRID } else { 0 },
                        index as i32 * GRID,
                    ),
                    custom_offset: custom.get(name).copied(),
                });
            }
        }
        if ports.len() > 1_024 {
            return Err("The subcircuit has too many public pins.".into());
        }
        if ports.is_empty() && !generic {
            return Err("The subcircuit needs at least one labeled pin.".into());
        }
        let (package, numbers) = Package::from_attributes(attributes)
            .assign(ports.iter().map(|port| circuit.nodes[port.node].pin_number));
        for (port, number) in ports.iter_mut().zip(numbers) {
            port.number = number;
        }
        let supported_layout = matches!(layout, "DEFAULT" | "SIMPLE" | "DIL")
            || layout == "CUSTOM" && ports.iter().all(|port| port.custom_offset.is_some());
        Ok(Self {
            path,
            circuit,
            ports,
            supported_layout,
            generic,
            chip_default: layout == "DIL",
            package,
            built_in: false,
        })
    }
}

fn coordinate(node: roxmltree::Node<'_, '_>, name: &str) -> Option<i32> {
    node.attribute(name)?
        .parse::<i32>()
        .ok()
        .filter(|v| v.abs_diff(0) <= 1_000_000)
}

pub struct Loader {
    library: PathBuf,
    active: HashSet<PathBuf>,
    cache: HashMap<PathBuf, Arc<Module>>,
    files_by_name: Option<HashMap<String, Option<PathBuf>>>,
    installed_library: Option<PathBuf>,
    installed_files: Option<HashMap<String, Option<PathBuf>>>,
}

impl Loader {
    pub fn new(path: &Path) -> Self {
        let canonical = path.canonicalize().ok();
        let parent = canonical
            .as_deref()
            .unwrap_or(path)
            .parent()
            .unwrap_or(Path::new("."));
        if let Some(examples) = parent.ancestors().find(|folder| {
            folder.file_name().is_some_and(|name| name == "examples")
                && folder
                    .parent()
                    .is_some_and(|install| install.join("Digital.jar").is_file())
        }) {
            return Self::for_examples(examples);
        }
        Self::with_library(parent, None)
    }

    fn with_library(library: &Path, installed_library: Option<PathBuf>) -> Self {
        Self {
            library: library.to_owned(),
            active: HashSet::new(),
            cache: HashMap::new(),
            files_by_name: None,
            installed_library,
            installed_files: None,
        }
    }

    pub fn for_examples(examples: &Path) -> Self {
        Self::with_library(
            examples,
            examples.parent().map(|directory| directory.join("lib")),
        )
    }

    pub fn circuit(&mut self, path: &Path) -> Result<Circuit, String> {
        self.read(path).map(|(circuit, _)| circuit)
    }

    pub fn module(&mut self, path: &Path) -> Result<Arc<Module>, String> {
        let canonical = path.canonicalize().map_err(|e| e.to_string())?;
        if let Some(module) = self.cache.get(&canonical) {
            return Ok(Arc::clone(module));
        }
        let (circuit, xml) = self.read(&canonical)?;
        let module = Arc::new(Module::from_circuit(canonical.clone(), circuit, &xml)?);
        self.cache.insert(canonical, Arc::clone(&module));
        Ok(module)
    }

    fn resolve(&mut self, parent: &Path, reference: &str) -> Option<PathBuf> {
        let normalized = reference.replace('\\', "/");
        let candidate = parent.join(&normalized);
        if candidate.is_file() {
            return Some(candidate);
        }
        // A bare filename can refer to a circuit in a subfolder of the top file's library.
        if Path::new(&normalized).components().count() != 1 {
            return None;
        }
        if let Some(path) = self
            .files_by_name
            .get_or_insert_with(|| index_files(&self.library))
            .get(&normalized)
        {
            return path.clone();
        }
        let library = self.installed_library.as_ref()?;
        self.installed_files
            .get_or_insert_with(|| index_files(library))
            .get(&normalized)
            .and_then(Clone::clone)
    }

    fn read(&mut self, path: &Path) -> Result<(Circuit, String), String> {
        let canonical = path.canonicalize().map_err(|e| e.to_string())?;
        if self.active.len() >= 32 || !self.active.insert(canonical.clone()) {
            return Err("Circular or excessively deep subcircuit reference.".into());
        }
        let result = (|| {
            let xml = fs::read_to_string(&canonical).map_err(|e| e.to_string())?;
            let mut circuit = Circuit::from_xml(&xml)?;
            let parent = canonical.parent().unwrap_or(Path::new("."));
            for node in &mut circuit.nodes {
                if node.kind == Kind::SdCard && !node.sd_card.image.is_empty() {
                    let image = Path::new(&node.sd_card.image);
                    if image.is_relative() {
                        node.sd_card.image = parent.join(image).to_string_lossy().into_owned();
                    }
                }
                if node.kind != Kind::Subcircuit || node.module.is_some() {
                    continue;
                }
                let module = if let Some(path) = self.resolve(parent, &node.original_id) {
                    self.module(&path)
                } else {
                    crate::chips::find(&node.original_id)
                        .map(crate::chips::definition)
                        .ok_or_else(|| format!("Could not find subcircuit {}.", node.original_id))
                };
                match module {
                    Ok(definition) => node.module = Some(definition),
                    Err(error) => node.module_error = Some(error),
                }
            }
            apply_stored_roms(&mut circuit, &xml)?;
            Ok((circuit, xml))
        })();
        self.active.remove(&canonical);
        result
    }
}

fn apply_stored_roms(circuit: &mut Circuit, xml: &str) -> Result<(), String> {
    if !xml.contains("<storedRoms>") {
        return Ok(());
    }
    let attributes = roxmltree::Document::parse(xml).map_err(|error| error.to_string())?;
    let root = attributes
        .root_element()
        .children()
        .find(|item| item.has_tag_name("attributes"));
    let Some(roms) = attribute(root, "romContent").filter(|roms| roms.has_tag_name("storedRoms"))
    else {
        return Ok(());
    };
    for node in &mut circuit.nodes {
        let Some(data) = attribute(Some(roms), &node.label) else {
            continue;
        };
        let image = Arc::new(crate::rom::RomImage::from_xml(data)?);
        if node.kind.read_only_memory() {
            node.rom = Some(image);
        } else if node.kind == Kind::Eeprom {
            node.ram_image = Some(image);
        } else if let Some(module) = &mut node.module
            && module
                .circuit
                .nodes
                .iter()
                .any(|part| part.kind == Kind::Eeprom && part.label == "*")
        {
            for part in &mut Arc::make_mut(module).circuit.nodes {
                if part.kind == Kind::Eeprom && part.label == "*" {
                    part.ram_image = Some(Arc::clone(&image));
                }
            }
        }
    }
    Ok(())
}

fn index_files(folder: &Path) -> HashMap<String, Option<PathBuf>> {
    let mut files = HashMap::new();
    let mut pending = vec![folder.to_owned()];
    let mut visited = 0;
    while let Some(dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > 10_000 {
                return files;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file() && entry.path().extension().is_some_and(|ext| ext == "dig") {
                let name = entry.file_name().to_string_lossy().into_owned();
                files
                    .entry(name)
                    .and_modify(|value| *value = None)
                    .or_insert_with(|| Some(entry.path()));
            }
        }
    }
    files
}

pub fn component(module: Arc<Module>, position: Point) -> Node {
    let name = module
        .path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let mut node = Node::new(Kind::Subcircuit, position, "");
    node.original_id = name;
    node.rotation = u8::from(module.chip_default);
    node.module = Some(module);
    node
}

pub fn reference_from(directory: &Path, target: &Path) -> String {
    let Some(directory) = directory.canonicalize().ok() else {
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
    relative.to_string_lossy().replace('\\', "/")
}
