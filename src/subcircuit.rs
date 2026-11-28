use crate::circuit::{Circuit, GRID, Kind, Node, Point, Symbol, SymbolLayout};
use crate::package::Package;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
};

/// Maximum nesting used by the circuit file readers.
pub(crate) const REFERENCE_LIMIT: usize = 32;

#[derive(Debug)]
pub(crate) enum ReferenceError {
    Cycle,
    Depth,
}

/// The files and embedded definitions on the current branch of a load.
/// Descending borrows the parent, so a failed load cannot leave a file active.
pub(crate) struct References<'a> {
    parent: Option<&'a References<'a>>,
    file: Option<&'a Path>,
    remaining: usize,
}

impl<'a> References<'a> {
    pub(crate) fn root(file: Option<&'a Path>, remaining: usize) -> Self {
        Self {
            parent: None,
            file,
            remaining,
        }
    }

    pub(crate) fn file<'b>(&'b self, path: &'b Path) -> Result<References<'b>, ReferenceError> {
        let mut ancestor = Some(self);
        while let Some(reference) = ancestor {
            if reference.file == Some(path) {
                return Err(ReferenceError::Cycle);
            }
            ancestor = reference.parent;
        }
        self.descend(Some(path))
    }

    pub(crate) fn embedded(&self) -> Result<References<'_>, ReferenceError> {
        self.descend(None)
    }

    fn descend<'b>(&'b self, file: Option<&'b Path>) -> Result<References<'b>, ReferenceError> {
        let remaining = self.remaining.checked_sub(1).ok_or(ReferenceError::Depth)?;
        Ok(References {
            parent: Some(self),
            file,
            remaining,
        })
    }
}

#[cfg(test)]
#[test]
fn reference_depth_counts_embedded_scopes_and_files_on_each_branch() {
    let root = References::root(Some(Path::new("/root.logicraft")), 2);
    let embedded = root.embedded().unwrap();
    let child_path = Path::new("/child.logicraft");
    let child = embedded.file(child_path).unwrap();
    assert!(matches!(
        child.file(Path::new("/root.logicraft")),
        Err(ReferenceError::Cycle)
    ));
    assert!(matches!(child.embedded(), Err(ReferenceError::Depth)));
    assert!(matches!(
        child.file(Path::new("/leaf.logicraft")),
        Err(ReferenceError::Depth)
    ));
    assert!(root.file(child_path).is_ok());
    assert!(embedded.file(Path::new("/leaf.logicraft")).is_ok());
}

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
    /// The definition is stored inside the circuit that uses it.
    pub embedded: bool,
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

    pub(crate) fn from_circuit(path: PathBuf, circuit: Circuit) -> Result<Self, String> {
        if circuit.analog.is_some() {
            return Err("Analog circuits cannot be inserted as digital subcircuits.".into());
        }
        let symbol = &circuit.symbol;
        let generic = symbol.generic;
        let width = i32::from(
            symbol
                .width
                .clamp(*Symbol::WIDTH.start(), *Symbol::WIDTH.end()),
        );
        let custom = if symbol.layout == SymbolLayout::Custom {
            symbol.custom_pins.clone()
        } else {
            Default::default()
        };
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
        let (package, numbers) = Package::from_symbol(symbol)
            .assign(ports.iter().map(|port| circuit.nodes[port.node].pin_number));
        for (port, number) in ports.iter_mut().zip(numbers) {
            port.number = number;
        }
        let supported_layout = match symbol.layout {
            SymbolLayout::Default | SymbolLayout::Simple | SymbolLayout::Dil => true,
            SymbolLayout::Custom => ports.iter().all(|port| port.custom_offset.is_some()),
            SymbolLayout::Unsupported(_) => false,
        };
        let chip_default = symbol.layout == SymbolLayout::Dil;
        Ok(Self {
            path,
            circuit,
            ports,
            supported_layout,
            generic,
            chip_default,
            package,
            built_in: false,
            embedded: false,
        })
    }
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
