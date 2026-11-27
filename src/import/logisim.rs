//! Importer for Logisim-evolution projects (`.circ`).
//!
//! A project holds several circuits. The main circuit becomes the imported
//! circuit and every circuit it uses becomes an embedded definition. Pin
//! positions follow Logisim-evolution's sources: a native component is placed
//! so one pin lands on the original location, and each other connected pin
//! gets a wire, or a pair of tunnels where a wire would touch another net.
use super::Report;
use crate::circuit::{Circuit, GRID, Kind, Node, Point, SymbolLayout, Wire, number};
use crate::displays::BusSide;
use crate::subcircuit::{self, Module};
use roxmltree::Node as Xml;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

const MAX_COORDINATE: i32 = 1_000_000;
const MAX_DEPTH: usize = 32;
/// Logisim's 10-unit grid maps onto the 20-unit grid.
const SCALE: i32 = GRID / 10;

pub fn parse(text: &str) -> Result<(Circuit, Report), String> {
    let document = roxmltree::Document::parse(text).map_err(|e| e.to_string())?;
    let root = document.root_element();
    if !root.has_tag_name("project") {
        return Err("This file is not a Logisim-evolution project.".into());
    }
    // Original Logisim ended at 2.7.x. Logisim-evolution starts at 2.8.
    let source = root.attribute("source").unwrap_or_default();
    let mut version = source
        .split('.')
        .map(|part| part.parse::<u32>().unwrap_or(0));
    let (major, minor) = (version.next().unwrap_or(0), version.next().unwrap_or(0));
    if !source.is_empty() && (major, minor) < (2, 8) {
        return Err(format!(
            "The file was saved by Logisim {source}. Open and save it in Logisim-evolution first."
        ));
    }
    let libraries = root
        .children()
        .filter(|node| node.has_tag_name("lib"))
        .filter_map(|node| Some((node.attribute("name")?, node.attribute("desc")?)))
        .collect();
    let circuits: Vec<(&str, Xml)> = root
        .children()
        .filter(|node| node.has_tag_name("circuit"))
        .filter_map(|node| Some((node.attribute("name")?, node)))
        .collect();
    let main = root
        .children()
        .find(|node| node.has_tag_name("main"))
        .and_then(|node| node.attribute("name"))
        .or_else(|| circuits.first().map(|(name, _)| *name))
        .ok_or("The project contains no circuit.")?;
    let mut project = Project {
        libraries,
        circuits,
        modules: HashMap::new(),
        active: HashSet::new(),
        report: Report::default(),
    };
    let circuit = project.circuit(main)?;
    Ok((circuit, project.report))
}

struct Project<'a> {
    libraries: HashMap<&'a str, &'a str>,
    circuits: Vec<(&'a str, Xml<'a, 'a>)>,
    modules: HashMap<String, Result<Arc<Module>, String>>,
    active: HashSet<String>,
    report: Report,
}

/// One `<comp>` element with its attributes.
struct Component<'a> {
    library: &'a str,
    name: &'a str,
    at: Point,
    attributes: HashMap<&'a str, &'a str>,
}

impl Component<'_> {
    fn text(&self, name: &str) -> Option<&str> {
        self.attributes.get(name).copied()
    }

    fn integer(&self, name: &str, default: u64) -> u64 {
        self.text(name)
            .and_then(|value| value.parse().ok())
            .unwrap_or(default)
    }

    fn bits(&self) -> u8 {
        self.integer("width", 1).clamp(1, 64) as u8
    }

    /// Quarter turns counter-clockwise from east.
    fn facing(&self, default: u8) -> u8 {
        self.text("facing").map_or(default, turns)
    }
}

fn turns(facing: &str) -> u8 {
    match facing {
        "north" => 1,
        "west" => 2,
        "south" => 3,
        _ => 0,
    }
}

fn rotate(Point(x, y): Point, turns: u8) -> Point {
    match turns % 4 {
        1 => Point(y, -x),
        2 => Point(-x, -y),
        3 => Point(-y, x),
        _ => Point(x, y),
    }
}

fn location(text: &str) -> Option<Point> {
    let (x, y) = text
        .trim()
        .strip_prefix('(')?
        .strip_suffix(')')?
        .split_once(',')?;
    let coordinate = |value: &str| {
        value
            .trim()
            .parse::<i32>()
            .ok()
            .filter(|value| value.abs() <= MAX_COORDINATE)
            .map(|value| value * SCALE)
    };
    Some(Point(coordinate(x)?, coordinate(y)?))
}

/// A native component with the original location of each pin it maps.
struct Placement {
    node: Node,
    /// Original pin location and the index of the native pin it becomes.
    pins: Vec<(Point, usize)>,
    /// The entry of `pins` that the native component is aligned on.
    anchor: usize,
    /// Native inputs that are held low because nothing drove them.
    low: Vec<usize>,
}

impl Placement {
    fn single(node: Node, at: Point) -> Self {
        Self {
            node,
            pins: vec![(at, 0)],
            anchor: 0,
            low: Vec::new(),
        }
    }
}

/// Flip-flop port offsets in Logisim units: data inputs, clock, Q, ¬Q, reset
/// and preset, for the classic and the current appearance.
fn flip_flop_ports(inputs: usize, classic: bool) -> Vec<Point> {
    let mut ports = match (classic, inputs) {
        (true, 1) => vec![Point(-40, 20), Point(-40, 0)],
        (true, _) => vec![Point(-40, 0), Point(-40, 20), Point(-40, 10)],
        (false, 1) => vec![Point(-10, 10), Point(-10, 50)],
        (false, _) => vec![Point(-10, 10), Point(-10, 30), Point(-10, 50)],
    };
    ports.extend(if classic {
        [Point(0, 0), Point(0, 20), Point(-10, 30), Point(-30, 30)]
    } else {
        [Point(50, 10), Point(50, 50), Point(20, 60), Point(20, 0)]
    });
    ports
        .into_iter()
        .map(|Point(x, y)| Point(x * SCALE, y * SCALE))
        .collect()
}

/// Input offsets of a multi-input gate facing east, in Logisim units, after
/// `AbstractGate.getInputOffset`.
fn gate_inputs(inputs: usize, size: i32, axis: i32, negated: u64) -> Vec<Point> {
    let count = inputs as i32;
    let (start, distance, lower) = if count <= 3 {
        if size < 40 {
            (-5, 10, 10)
        } else if size < 60 || count <= 2 {
            (-10, 20, 20)
        } else {
            (-15, 30, 30)
        }
    } else if count == 4 && size >= 60 {
        (-5, 20, 0)
    } else {
        (-5, 10, 10)
    };
    (0..count)
        .map(|index| {
            let y = if count % 2 == 1 {
                start * (count - 1) + distance * index
            } else {
                let mut y = start * count + distance * index;
                if index >= count / 2 {
                    y += lower;
                }
                if count == 4 && size >= 60 {
                    y -= 10;
                }
                y
            };
            let bubble = if negated >> index & 1 == 1 { 10 } else { 0 };
            Point(-(axis + bubble), y)
        })
        .collect()
}

impl<'a> Project<'a> {
    fn module(&mut self, name: &str, depth: usize) -> Result<Arc<Module>, String> {
        if let Some(module) = self.modules.get(name) {
            return module.clone();
        }
        if depth >= MAX_DEPTH || !self.active.insert(name.to_owned()) {
            return Err(format!("The circuit {name} contains itself."));
        }
        let result = self.definition(name, depth).and_then(|circuit| {
            let mut module = Module::from_circuit(name.into(), circuit)?;
            module.embedded = true;
            Ok(Arc::new(module))
        });
        self.active.remove(name);
        self.modules.insert(name.to_owned(), result.clone());
        result
    }

    fn circuit(&mut self, name: &str) -> Result<Circuit, String> {
        self.active.insert(name.to_owned());
        let circuit = self.definition(name, 0);
        self.active.remove(name);
        circuit
    }

    fn definition(&mut self, name: &str, depth: usize) -> Result<Circuit, String> {
        let element = self
            .circuits
            .iter()
            .find(|(candidate, _)| *candidate == name)
            .map(|(_, element)| *element)
            .ok_or_else(|| format!("The project has no circuit named {name}."))?;
        let attribute = |wanted: &str| {
            element
                .children()
                .find(|node| node.has_tag_name("a") && node.attribute("name") == Some(wanted))
                .and_then(|node| node.attribute("val"))
        };
        let mut wires = Vec::new();
        for wire in element.children().filter(|node| node.has_tag_name("wire")) {
            let ends = wire
                .attribute("from")
                .and_then(location)
                .zip(wire.attribute("to").and_then(location));
            let (from, to) = ends.ok_or("A wire has invalid coordinates.")?;
            if from != to {
                wires.push(Wire(from, to));
            }
        }
        let mut components = Vec::new();
        for comp in element.children().filter(|node| node.has_tag_name("comp")) {
            let at = comp
                .attribute("loc")
                .and_then(location)
                .ok_or("A component has invalid coordinates.")?;
            let name = comp
                .attribute("name")
                .ok_or("A component is missing its type.")?;
            let library = comp
                .attribute("lib")
                .map(|id| self.libraries.get(id).copied().unwrap_or("unknown library"))
                .unwrap_or_default();
            let attributes = comp
                .children()
                .filter(|node| node.has_tag_name("a"))
                .filter_map(|node| {
                    let value = node.attribute("val").or_else(|| node.text())?;
                    Some((node.attribute("name")?, value))
                })
                .collect();
            components.push(Component {
                library,
                name,
                at,
                attributes,
            });
        }

        // Definitions are converted first, so their notes reach the report.
        for component in components.iter().filter(|c| c.library.is_empty()) {
            let _ = self.module(component.name, depth + 1);
        }
        // A pin is connected when a wire or another component's pin meets it.
        let mut meetings = HashMap::<Point, usize>::new();
        let sketches: Vec<Option<Vec<Point>>> = components
            .iter()
            .map(|component| self.original_pins(component, depth))
            .collect();
        for point in sketches.iter().flatten().flatten() {
            *meetings.entry(*point).or_default() += 1;
        }
        let connected = |point: Point| {
            meetings.get(&point).copied().unwrap_or(0) > 1
                || wires.iter().any(|wire| wire.contains(point))
        };

        let mut circuit = Circuit::default();
        let mut adapters = Vec::new();
        let mut labels = HashSet::new();
        let mut originals = HashMap::new();
        let mut unnamed = 0;
        for component in &components {
            let Some(mut placement) = self.place(component, &connected, depth) else {
                continue;
            };
            let node = &mut placement.node;
            if matches!(node.kind, Kind::Input | Kind::Output | Kind::Clock) {
                // Subcircuit ports are told apart by their labels.
                let base = node.label.trim().to_owned();
                let mut label = base.clone();
                while label.is_empty() || !labels.insert(label.clone()) {
                    unnamed += 1;
                    label = if base.is_empty() {
                        format!("pin{unnamed}")
                    } else {
                        format!("{base}{unnamed}")
                    };
                }
                originals.insert(label.clone(), base);
                node.label = label;
            }
            let offsets: Vec<Point> = node.pins().iter().map(|pin| pin.offset).collect();
            if let Some(&(target, pin)) = placement.pins.get(placement.anchor)
                && let Some(&offset) = offsets.get(pin)
            {
                node.pos = Point(0, 0);
                node.pos = target.sub(node.transform(offset));
            }
            for &(original, pin) in &placement.pins {
                let Some(&offset) = offsets.get(pin) else {
                    continue;
                };
                let native = node.transform(offset);
                if native != original && connected(original) {
                    adapters.push((original, native));
                }
            }
            for &pin in &placement.low {
                if let Some(&offset) = offsets.get(pin) {
                    let at = node.transform(offset);
                    circuit.nodes.push(Node::new(Kind::Ground, at, ""));
                }
            }
            circuit.nodes.push(placement.node);
        }
        circuit.wires = wires;
        self.connect(&mut circuit, adapters, name);

        if depth > 0 {
            self.appearance(
                &mut circuit,
                element,
                attribute("appearance"),
                name,
                &originals,
            );
        }
        Ok(circuit)
    }

    /// The original pin locations of a component, used to find which pins
    /// have something attached before the native component is chosen.
    fn original_pins(&mut self, component: &Component, depth: usize) -> Option<Vec<Point>> {
        let connected = |_| true;
        let placement = self.place_quietly(component, &connected, depth)?;
        Some(placement.pins.iter().map(|&(point, _)| point).collect())
    }

    fn place_quietly(
        &mut self,
        component: &Component,
        connected: &dyn Fn(Point) -> bool,
        depth: usize,
    ) -> Option<Placement> {
        let report = std::mem::take(&mut self.report);
        let placement = self.place(component, connected, depth);
        self.report = report;
        placement
    }

    fn place(
        &mut self,
        component: &Component,
        connected: &dyn Fn(Point) -> bool,
        depth: usize,
    ) -> Option<Placement> {
        let at = component.at;
        let label = component.text("label").unwrap_or_default();
        let simple = |kind: Kind, rotation: u8| {
            let mut node = Node::new(kind, at, label);
            node.rotation = rotation % 4;
            node
        };
        if component.library.is_empty() {
            let module = match self.module(component.name, depth + 1) {
                Ok(module) => module,
                Err(error) => {
                    self.report.note(format!(
                        "Subcircuit {} was skipped: {error}",
                        component.name
                    ));
                    return None;
                }
            };
            let mut node = subcircuit::component(Arc::clone(&module), at);
            node.original_id = component.name.to_owned();
            node.label = label.to_owned();
            node.rotation = component.facing(0);
            let pins = node
                .pins()
                .iter()
                .enumerate()
                .map(|(index, pin)| (node.transform(pin.offset), index))
                .collect();
            return Some(Placement {
                node,
                pins,
                anchor: 0,
                low: Vec::new(),
            });
        }
        let placement = match (component.library, component.name) {
            ("#Wiring", "Pin") => {
                let output = component.text("type") == Some("output")
                    || component.text("output") == Some("true");
                let mut node = if output {
                    simple(Kind::Output, component.facing(0) + 2)
                } else {
                    simple(Kind::Input, component.facing(0))
                };
                node.bits = component.bits();
                Placement::single(node, at)
            }
            ("#Wiring", "Clock") => Placement::single(simple(Kind::Clock, component.facing(0)), at),
            ("#Wiring", "Constant") => {
                let mut node = simple(Kind::Constant, component.facing(0));
                node.bits = component.bits();
                node.initial = component.text("value").and_then(number).unwrap_or(1);
                if node.bits < 64 {
                    node.initial &= (1 << node.bits) - 1;
                }
                node.label.clear();
                Placement::single(node, at)
            }
            ("#Wiring", "Tunnel") => {
                let mut node = simple(Kind::Tunnel, component.facing(2) + 2);
                node.bits = component.bits();
                Placement::single(node, at)
            }
            ("#Wiring", "Pull Resistor") => {
                let kind = match component.text("pull") {
                    Some("1") => Kind::PullUp,
                    Some("X") => {
                        self.report
                            .unsupported("Logisim pull resistor to the error value");
                        return None;
                    }
                    _ => Kind::PullDown,
                };
                Placement::single(simple(kind, 0), at)
            }
            ("#Wiring", "Power") | ("#Wiring", "Ground") => {
                let kind = if component.name == "Power" {
                    Kind::Power
                } else {
                    Kind::Ground
                };
                let mut node = simple(kind, 0);
                node.bits = component.bits();
                Placement::single(node, at)
            }
            ("#Wiring", "Probe") => Placement::single(simple(Kind::Probe, 0), at),
            ("#I/O", "LED") => Placement::single(simple(Kind::Led, component.facing(2) + 2), at),
            ("#I/O", "Button") => Placement::single(simple(Kind::Button, component.facing(0)), at),
            ("#I/O", "7-Segment Display") => {
                let mut node = simple(Kind::SevenSegment, 0);
                node.display.decimal_point = component.text("decimalPoint") != Some("false");
                node.display.active_low = component.text("active") == Some("false");
                node.display.color = component
                    .text("color")
                    .and_then(crate::format::read_rgb)
                    .or(Some([240, 0, 0]));
                if component.text("inputmode") == Some("bus") {
                    let (side, pin) = match component.text("busside") {
                        Some("east") => (BusSide::Right, Point(40, 30)),
                        Some("north") => (BusSide::Top, Point(10, 0)),
                        Some("south") => (BusSide::Bottom, Point(10, 60)),
                        _ => (BusSide::Left, Point(-10, 30)),
                    };
                    node.display.bus_side = Some(side);
                    return Some(Placement::single(
                        node,
                        at.add(Point(pin.0 * SCALE, pin.1 * SCALE)),
                    ));
                }
                let pins = [
                    (20, 0),
                    (30, 0),
                    (20, 60),
                    (10, 60),
                    (0, 60),
                    (10, 0),
                    (0, 0),
                    (30, 60),
                ]
                .into_iter()
                .take(if node.display.decimal_point { 8 } else { 7 })
                .enumerate()
                .map(|(index, (x, y))| (at.add(Point(x * SCALE, y * SCALE)), index))
                .collect();
                Placement {
                    node,
                    pins,
                    anchor: 0,
                    low: Vec::new(),
                }
            }
            ("#Base", "Text") => {
                let text = component.text("text").unwrap_or_default();
                if text.trim().is_empty() {
                    return None;
                }
                let node = Node::new(Kind::Note, at, text);
                return Some(Placement {
                    node,
                    pins: Vec::new(),
                    anchor: 0,
                    low: Vec::new(),
                });
            }
            ("#Gates", "NOT Gate") | ("#Gates", "Buffer") => {
                let facing = component.facing(0);
                let inverter = component.name == "NOT Gate";
                let size = if inverter {
                    component.integer("size", 30) as i32
                } else {
                    20
                };
                let mut node = simple(if inverter { Kind::Not } else { Kind::Buffer }, facing);
                node.bits = component.bits();
                node.wide = inverter && size >= 30;
                let input = at.add(rotate(Point(-size * SCALE, 0), facing));
                Placement {
                    node,
                    pins: vec![(input, 0), (at, 1)],
                    anchor: 1,
                    low: Vec::new(),
                }
            }
            ("#Gates", gate) => {
                let (kind, bonus, negates) = match gate {
                    "AND Gate" => (Kind::And, 0, false),
                    "OR Gate" => (Kind::Or, 0, false),
                    "NAND Gate" => (Kind::Nand, 0, true),
                    "NOR Gate" => (Kind::Nor, 0, true),
                    "XOR Gate" => (Kind::Xor, 10, false),
                    "XNOR Gate" => (Kind::Xnor, 10, true),
                    other => {
                        self.report.unsupported(&format!("Logisim {other}"));
                        return None;
                    }
                };
                let facing = component.facing(0);
                let inputs = component.integer("inputs", 2).clamp(2, 62) as usize;
                let size = component.integer("size", 50) as i32;
                let negated = (0..inputs)
                    .filter(|index| component.text(&format!("negate{index}")) == Some("true"))
                    .fold(0u64, |mask, index| mask | 1 << index);
                let axis = size + bonus + if negates { 10 } else { 0 };
                // West and south facings mirror the inputs instead of
                // rotating them, which keeps input 0 at the top or left.
                let original: Vec<Point> = gate_inputs(inputs, size, axis, negated)
                    .into_iter()
                    .map(|Point(x, y)| {
                        let y = if facing >= 2 { -y } else { y };
                        at.add(rotate(Point(x * SCALE, y * SCALE), facing))
                    })
                    .collect();
                // Logisim ignores gate inputs that nothing is connected to.
                let mut live: Vec<usize> = (0..inputs)
                    .filter(|&index| connected(original[index]))
                    .collect();
                if live.len() < 2 {
                    if live.len() < inputs.min(2) {
                        self.report.note(format!(
                            "A {gate} has fewer than two connected inputs and may read as undefined."
                        ));
                    }
                    live = (0..2).collect();
                }
                if matches!(kind, Kind::Xor | Kind::Xnor)
                    && live.len() > 2
                    && component.text("xor") != Some("odd")
                {
                    self.report.note(format!(
                        "A {gate} with more than two inputs tests odd parity instead of exactly one input."
                    ));
                }
                let mut node = simple(kind, facing);
                node.bits = component.bits();
                node.inputs = live.len() as u8;
                // The wide symbol is one grid interval longer, which matches
                // Logisim's exclusive-or gates and medium symbols best.
                node.wide = size + bonus >= 40;
                // Native inputs run top to bottom in the unrotated symbol.
                let mut order: Vec<usize> = (0..live.len()).collect();
                if facing >= 2 {
                    order.reverse();
                }
                let mut pins = Vec::new();
                for (native, &source) in order.iter().zip(&live) {
                    if negated >> source & 1 == 1 {
                        node.async_invert |= 1 << native;
                    }
                    pins.push((original[source], *native));
                }
                pins.push((at, live.len()));
                Placement {
                    anchor: pins.len() - 1,
                    node,
                    pins,
                    low: Vec::new(),
                }
            }
            ("#Memory", "D Flip-Flop")
            | ("#Memory", "T Flip-Flop")
            | ("#Memory", "J-K Flip-Flop")
            | ("#Memory", "S-R Flip-Flop") => {
                let data = if matches!(component.name, "D Flip-Flop" | "T Flip-Flop") {
                    1
                } else {
                    2
                };
                let classic = component.text("appearance") == Some("classic");
                let ports: Vec<Point> = flip_flop_ports(data, classic)
                    .into_iter()
                    .map(|offset| at.add(offset))
                    .collect();
                let (clock, q, not_q, reset, preset) =
                    (data, data + 1, data + 2, data + 3, data + 4);
                let asynchronous = connected(ports[reset]) || connected(ports[preset]);
                // Native pin indices: data inputs, clock, Q, ¬Q, clear, set.
                let (kind, map): (Kind, [usize; 7]) = match (component.name, asynchronous) {
                    ("D Flip-Flop", false) => (Kind::Dff, [0, 0, 1, 2, 3, 9, 9]),
                    ("D Flip-Flop", true) => (Kind::DffAsync, [1, 0, 2, 4, 5, 3, 0]),
                    ("J-K Flip-Flop", false) => (Kind::JkFlipFlop, [0, 2, 1, 3, 4, 9, 9]),
                    ("J-K Flip-Flop", true) => (Kind::JkAsync, [1, 3, 2, 5, 6, 4, 0]),
                    ("T Flip-Flop", _) => (Kind::TFlipFlop, [0, 0, 1, 2, 3, 9, 9]),
                    _ => (Kind::SrFlipFlop, [0, 2, 1, 3, 4, 9, 9]),
                };
                if asynchronous && !matches!(kind, Kind::DffAsync | Kind::JkAsync) {
                    self.report.note(format!(
                        "The preset and reset inputs of a {} were dropped.",
                        component.name
                    ));
                }
                let mut node = simple(kind, 0);
                match component.text("trigger") {
                    None | Some("rising") => {}
                    Some("falling") => node.async_invert |= 1 << map[2],
                    Some(other) => self.report.note(format!(
                        "A {} with {other}-level trigger was imported as rising-edge.",
                        component.name
                    )),
                }
                let mut pins = vec![(ports[0], map[0])];
                if data == 2 {
                    pins.push((ports[1], map[1]));
                }
                pins.push((ports[clock], map[2]));
                pins.push((ports[q], map[3]));
                pins.push((ports[not_q], map[4]));
                let mut low = Vec::new();
                for (port, native) in [(reset, map[5]), (preset, map[6])] {
                    if native == 9 {
                        continue;
                    }
                    if connected(ports[port]) {
                        pins.push((ports[port], native));
                    } else {
                        low.push(native);
                    }
                }
                Placement {
                    anchor: if data == 2 { 3 } else { 2 },
                    node,
                    pins,
                    low,
                }
            }
            (library, name) => {
                let library = library.trim_start_matches('#');
                self.report
                    .unsupported(&format!("Logisim {library} component {name}"));
                return None;
            }
        };
        Some(placement)
    }

    /// Joins each original pin location to the native pin that replaced it.
    fn connect(&mut self, circuit: &mut Circuit, adapters: Vec<(Point, Point)>, name: &str) {
        if adapters.is_empty() {
            return;
        }
        let mut occupied = HashMap::<Point, usize>::new();
        for node in &circuit.nodes {
            for pin in node.pins() {
                *occupied.entry(node.transform(pin.offset)).or_default() += 1;
            }
        }
        for &Wire(a, b) in &circuit.wires {
            *occupied.entry(a).or_default() += 1;
            *occupied.entry(b).or_default() += 1;
        }
        for &(original, _) in &adapters {
            *occupied.entry(original).or_default() += 1;
        }
        let mut tunnels = 0;
        for (original, native) in adapters {
            // The native pin must not sit on a net it was never part of.
            let shorted = occupied.get(&native).copied().unwrap_or(0) > 1
                || circuit.wires.iter().any(|wire| wire.contains(native));
            if shorted {
                self.report.note(format!(
                    "A pin in {name} overlaps another connection at ({}, {}). Check that area.",
                    native.0, native.1
                ));
            }
            let wire = Wire(original, native);
            let crosses = occupied
                .keys()
                .any(|&point| point != original && point != native && wire.contains(point));
            if crosses || shorted {
                tunnels += 1;
                let label = format!("import {tunnels}");
                for at in [original, native] {
                    circuit
                        .nodes
                        .push(Node::new(Kind::Tunnel, at, label.as_str()));
                }
            } else {
                circuit.wires.push(wire);
            }
        }
    }

    /// Records where the pins of a circuit sit on its symbol, so instances
    /// connect at the locations the project's wires end on.
    fn appearance(
        &mut self,
        circuit: &mut Circuit,
        element: Xml,
        style: Option<&str>,
        name: &str,
        originals: &HashMap<String, String>,
    ) {
        let ports: Vec<(usize, Point, bool, u8)> = circuit
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| matches!(node.kind, Kind::Input | Kind::Output))
            .map(|(index, node)| {
                let output = node.kind == Kind::Output;
                // An output pin was turned around to face its wire.
                let facing = if output {
                    node.rotation + 2
                } else {
                    node.rotation
                } % 4;
                (index, node.pos, output, facing)
            })
            .collect();
        let mut pins = BTreeMap::new();
        let custom = element.children().find(|node| node.has_tag_name("appear"));
        let centre = |node: Xml| -> Option<Point> {
            let value = |name: &str| node.attribute(name)?.trim().parse::<f64>().ok();
            let (x, y) = (value("x")?, value("y")?);
            let (w, h) = (
                value("width").unwrap_or(0.0),
                value("height").unwrap_or(0.0),
            );
            Some(Point(
                (x + w / 2.0).round() as i32 * SCALE,
                (y + h / 2.0).round() as i32 * SCALE,
            ))
        };
        match (style, custom) {
            (Some("custom"), Some(appear)) => {
                let anchor = appear
                    .descendants()
                    .find(|node| {
                        node.has_tag_name("circ-anchor") || node.has_tag_name("circ-origin")
                    })
                    .and_then(centre);
                let Some(anchor) = anchor else {
                    self.report
                        .note(format!("The custom symbol of {name} has no anchor."));
                    return;
                };
                for port in appear.descendants().filter(|n| n.has_tag_name("circ-port")) {
                    let pin = port
                        .attribute("pin")
                        .and_then(|pin| location(&format!("({pin})")));
                    let (Some(pin), Some(at)) = (pin, centre(port)) else {
                        continue;
                    };
                    if let Some(&(index, ..)) = ports.iter().find(|(_, pos, ..)| *pos == pin) {
                        pins.insert(circuit.nodes[index].label.clone(), at.sub(anchor));
                    }
                }
            }
            (Some("logisim_evolution"), _) => {
                let side = |output: bool| {
                    let mut side: Vec<_> = ports.iter().filter(|port| port.2 == output).collect();
                    side.sort_by_key(|(_, Point(x, y), ..)| (*y, *x));
                    side
                };
                let (west, east) = (side(false), side(true));
                let fixed = element
                    .children()
                    .find(|node| {
                        node.has_tag_name("a")
                            && node.attribute("name") == Some("circuitnamedboxfixedsize")
                    })
                    .and_then(|node| node.attribute("val"))
                    != Some("false");
                let longest = |side: &[&(usize, Point, bool, u8)]| {
                    side.iter()
                        .map(|(index, ..)| {
                            let label = &circuit.nodes[*index].label;
                            originals.get(label).unwrap_or(label).chars().count()
                        })
                        .max()
                        .unwrap_or(0) as i32
                        * 8
                };
                let text = if fixed {
                    200
                } else {
                    (longest(&west) + longest(&east) + 35).max(name.chars().count() as i32 * 8 + 15)
                };
                let width = (text / 10) * 10 + 20;
                // The anchor is the first output, or the first input.
                let shift = if east.is_empty() { 0 } else { -width };
                for (row, (index, ..)) in west.iter().enumerate() {
                    let at = Point(shift * SCALE, row as i32 * 20 * SCALE);
                    pins.insert(circuit.nodes[*index].label.clone(), at);
                }
                for (row, (index, ..)) in east.iter().enumerate() {
                    let at = Point(0, row as i32 * 20 * SCALE);
                    pins.insert(circuit.nodes[*index].label.clone(), at);
                }
            }
            (None | Some("classic"), _) => {
                // A pin sits on the edge opposite to the way it faces.
                let edge = |facing: u8| -> Vec<usize> {
                    let mut side: Vec<_> = ports.iter().filter(|port| port.3 == facing).collect();
                    if facing % 2 == 0 {
                        side.sort_by_key(|(_, Point(x, y), ..)| (*y, *x));
                    } else {
                        side.sort_by_key(|(_, Point(x, y), ..)| (*x, *y));
                    }
                    side.into_iter().map(|(index, ..)| *index).collect()
                };
                // Pins facing east sit on the west edge, and so on.
                let (west, south, east, north) = (edge(0), edge(1), edge(2), edge(3));
                let dimension = |this: usize, others: usize| match (this, others) {
                    (0..=2, _) => 30,
                    (this, 0) => 10 * this as i32,
                    (this, _) => 10 * this as i32 + 10,
                };
                let offset = |facing: usize, opposite: usize, others: usize| {
                    let this = facing.max(opposite);
                    let base = match this {
                        0 | 1 if others == 0 => 15,
                        0..=2 => 10,
                        _ if others == 0 => 5,
                        _ => 10,
                    };
                    base + 10 * ((this - facing) / 2) as i32
                };
                let vertical = north.len().max(south.len());
                let horizontal = east.len().max(west.len());
                let (width, height) = (
                    dimension(vertical, horizontal),
                    dimension(horizontal, vertical),
                );
                let north_at = offset(north.len(), south.len(), horizontal);
                let south_at = offset(south.len(), north.len(), horizontal);
                let east_at = offset(east.len(), west.len(), vertical);
                let west_at = offset(west.len(), east.len(), vertical);
                let anchor = if !east.is_empty() {
                    Point(width, east_at)
                } else if !north.is_empty() {
                    Point(north_at, 0)
                } else if !west.is_empty() {
                    Point(0, west_at)
                } else {
                    Point(south_at, height)
                };
                let mut put = |side: &[usize], start: Point, step: Point| {
                    for (row, index) in side.iter().enumerate() {
                        let row = row as i32;
                        let at = Point(start.0 + step.0 * row, start.1 + step.1 * row).sub(anchor);
                        pins.insert(
                            circuit.nodes[*index].label.clone(),
                            Point(at.0 * SCALE, at.1 * SCALE),
                        );
                    }
                };
                put(&west, Point(0, west_at), Point(0, 10));
                put(&east, Point(width, east_at), Point(0, 10));
                put(&north, Point(north_at, 0), Point(10, 0));
                put(&south, Point(south_at, height), Point(10, 0));
            }
            (Some(other), _) => {
                self.report.note(format!(
                    "The {other} symbol of {name} is not supported. Its instances may be connected wrongly."
                ));
                return;
            }
        }
        if circuit.nodes.iter().any(|node| node.kind == Kind::Clock) {
            self.report.note(format!(
                "A clock inside {name} is not supported. Its instances are marked as unsupported."
            ));
        }
        circuit.symbol.layout = SymbolLayout::Custom;
        circuit.symbol.custom_pins = pins;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::Signal;
    use crate::sim::Simulator;

    const LIBRARIES: &str = r##"<lib desc="#Wiring" name="0"/><lib desc="#Gates" name="1"/>
        <lib desc="#Plexers" name="2"/><lib desc="#Memory" name="4"/>
        <lib desc="#I/O" name="5"/><lib desc="#Base" name="8"/>"##;

    fn project(circuits: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="no"?>
            <project source="3.8.0" version="1.0">{LIBRARIES}<main name="main"/>{circuits}</project>"#
        )
    }

    fn pin(label: &str, x: i32, y: i32, extra: &str) -> String {
        format!(
            r#"<comp lib="0" loc="({x},{y})" name="Pin"><a name="label" val="{label}"/>{extra}</comp>"#
        )
    }

    fn output(label: &str, x: i32, y: i32) -> String {
        pin(
            label,
            x,
            y,
            r#"<a name="facing" val="west"/><a name="type" val="output"/>"#,
        )
    }

    fn wire(ax: i32, ay: i32, bx: i32, by: i32) -> String {
        format!(r#"<wire from="({ax},{ay})" to="({bx},{by})"/>"#)
    }

    fn import(circuits: &str) -> (Circuit, Vec<String>) {
        let (circuit, report) = parse(&project(circuits)).unwrap();
        // Every import must survive a save in the native format.
        let reread = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(reread, circuit);
        (circuit, report.lines())
    }

    /// Drives the labelled inputs and reads the labelled outputs.
    struct Bench {
        circuit: Circuit,
        sim: Simulator,
    }

    impl Bench {
        fn new(circuit: Circuit) -> Self {
            assert_eq!(circuit.unsupported(), 0);
            let sim = Simulator::new(&circuit);
            Self { circuit, sim }
        }

        fn index(&self, label: &str) -> usize {
            self.circuit
                .nodes
                .iter()
                .position(|node| {
                    node.label == label && matches!(node.kind, Kind::Input | Kind::Output)
                })
                .unwrap_or_else(|| panic!("no pin {label}"))
        }

        fn set(&mut self, label: &str, value: u64) {
            let index = self.index(label);
            let bits = self.circuit.nodes[index].bits;
            self.sim.set_source(index, Signal::Bits(value, bits));
            self.sim.settle();
        }

        fn get(&self, label: &str) -> Signal {
            let index = self.index(label);
            self.sim.read_node(index, &self.circuit.nodes[index])
        }

        fn bit(&self, label: &str) -> u64 {
            match self.get(label) {
                Signal::Bits(value, _) => value,
                other => panic!("{label} reads {other:?}"),
            }
        }
    }

    #[test]
    fn narrow_gates_land_on_their_original_pins_without_adapters() {
        // Narrow gates: XOR inputs are 40 behind the output, AND inputs 30.
        let body = [
            pin("A", 60, 110, ""),
            pin("B", 60, 130, ""),
            r#"<comp lib="1" loc="(200,120)" name="XOR Gate"><a name="size" val="30"/></comp>"#
                .into(),
            r#"<comp lib="1" loc="(200,180)" name="AND Gate"><a name="size" val="30"/></comp>"#
                .into(),
            output("S", 240, 120),
            output("C", 240, 180),
            wire(60, 110, 100, 110),
            wire(100, 110, 160, 110),
            wire(60, 130, 120, 130),
            wire(120, 130, 160, 130),
            wire(100, 110, 100, 170),
            wire(100, 170, 170, 170),
            wire(120, 130, 120, 190),
            wire(120, 190, 170, 190),
            wire(200, 120, 240, 120),
            wire(200, 180, 240, 180),
        ]
        .concat();
        let (circuit, report) = import(&format!(r#"<circuit name="main">{body}</circuit>"#));
        assert!(report.is_empty(), "{report:?}");
        assert_eq!(circuit.wires.len(), 10, "no adapter wires are needed");
        assert!(circuit.nodes.iter().all(|node| node.kind != Kind::Tunnel));
        let mut bench = Bench::new(circuit);
        for (a, b) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            bench.set("A", a);
            bench.set("B", b);
            assert_eq!((bench.bit("S"), bench.bit("C")), (a ^ b, a & b), "{a} {b}");
        }
    }

    #[test]
    fn gates_of_other_sizes_and_facings_are_joined_by_adapters() {
        // (facing, gate location, input locations for a medium 2-input gate,
        // output pin location). Medium inputs are 50 behind, 20 to each side.
        for (facing, at, inputs, out) in [
            ("east", (200, 200), [(150, 180), (150, 220)], (260, 200)),
            ("west", (200, 200), [(250, 180), (250, 220)], (140, 200)),
            ("north", (200, 200), [(180, 250), (220, 250)], (200, 140)),
            ("south", (200, 200), [(180, 150), (220, 150)], (200, 260)),
        ] {
            let body = [
                pin("A", 20, 20, ""),
                pin("B", 20, 380, ""),
                format!(
                    r#"<comp lib="1" loc="({},{})" name="NAND Gate">
                       <a name="facing" val="{facing}"/><a name="negate1" val="true"/></comp>"#,
                    at.0, at.1
                ),
                output("Y", out.0, out.1),
                wire(at.0, at.1, out.0, out.1),
            ]
            .concat();
            // Input 0 sits 60 behind the output (medium size plus the output
            // bubble); the negated input 1 sits a further 10 back.
            let behind = |(x, y): (i32, i32), extra: i32| match facing {
                "east" => (x - 10 - extra, y),
                "west" => (x + 10 + extra, y),
                "north" => (x, y + 10 + extra),
                _ => (x, y - 10 - extra),
            };
            let (first, second) = (behind(inputs[0], 0), behind(inputs[1], 10));
            // Tunnels stand in for the wiring from each pin to its input.
            let tunnel = |label: &str, (x, y): (i32, i32)| {
                format!(
                    r#"<comp lib="0" loc="({x},{y})" name="Tunnel"><a name="label" val="{label}"/></comp>"#
                )
            };
            let nets = [
                tunnel("a", (20, 20)),
                tunnel("a", first),
                tunnel("b", (20, 380)),
                tunnel("b", second),
            ]
            .concat();
            let (circuit, report) =
                import(&format!(r#"<circuit name="main">{body}{nets}</circuit>"#));
            assert!(report.is_empty(), "{facing}: {report:?}");
            let mut bench = Bench::new(circuit);
            for (a, b) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                bench.set("A", a);
                bench.set("B", b);
                // NAND with its second input negated.
                assert_eq!(bench.bit("Y"), 1 - (a & (1 - b)), "{facing} {a} {b}");
            }
        }
    }

    #[test]
    fn unconnected_gate_inputs_are_ignored() {
        // A five-input narrow OR gate with only inputs 1 and 3 wired. Its
        // inputs sit 30 behind the output at y offsets −20, −10, 0, 10, 20.
        let body = [
            pin("A", 100, 190, ""),
            pin("B", 100, 210, ""),
            r#"<comp lib="1" loc="(200,200)" name="OR Gate">
               <a name="size" val="30"/><a name="inputs" val="5"/></comp>"#
                .into(),
            output("Y", 240, 200),
            wire(100, 190, 170, 190),
            wire(100, 210, 170, 210),
            wire(200, 200, 240, 200),
        ]
        .concat();
        let (circuit, report) = import(&format!(r#"<circuit name="main">{body}</circuit>"#));
        assert!(report.is_empty(), "{report:?}");
        let gate = circuit
            .nodes
            .iter()
            .find(|node| node.kind == Kind::Or)
            .unwrap();
        assert_eq!(gate.inputs, 2);
        let mut bench = Bench::new(circuit);
        for (a, b) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            bench.set("A", a);
            bench.set("B", b);
            assert_eq!(bench.bit("Y"), a | b);
        }
    }

    fn inverter(appearance: &str, extra: &str) -> String {
        format!(
            r#"<circuit name="inv"><a name="appearance" val="{appearance}"/>{extra}{}{}
               <comp lib="1" loc="(150,100)" name="NOT Gate"/>{}{}</circuit>"#,
            pin("A", 100, 100, ""),
            output("Y", 200, 100),
            wire(100, 100, 120, 100),
            wire(150, 100, 200, 100),
        )
    }

    #[test]
    fn subcircuit_pins_follow_each_symbol_style() {
        let custom = r#"<appear><rect height="20" width="40" x="50" y="50"/>
            <circ-anchor facing="east" x="90" y="60"/>
            <circ-port dir="in" pin="100,100" x="50" y="60"/>
            <circ-port dir="out" pin="200,100" x="90" y="60"/></appear>"#;
        // The instance output is at its location. The input is one symbol
        // width to the west: 220 for the fixed-size box, 30 for the classic
        // box, and 40 as drawn in the custom symbol.
        for (style, extra, width) in [
            ("logisim_evolution", "", 220),
            ("classic", "", 30),
            ("custom", custom, 40),
        ] {
            let main = [
                pin("X", 20, 200, ""),
                r#"<comp loc="(300,200)" name="inv"/>"#.into(),
                output("Z", 340, 200),
                wire(20, 200, 300 - width, 200),
                wire(300, 200, 340, 200),
            ]
            .concat();
            let (circuit, report) = import(&format!(
                r#"<circuit name="main">{main}</circuit>{}"#,
                inverter(style, extra)
            ));
            assert!(report.is_empty(), "{style}: {report:?}");
            assert_eq!(circuit.wires.len(), 2, "{style}");
            let mut bench = Bench::new(circuit);
            for x in [0, 1] {
                bench.set("X", x);
                assert_eq!(bench.bit("Z"), 1 - x, "{style}");
            }
        }
    }

    #[test]
    fn nested_and_rotated_subcircuits_keep_their_connections() {
        // `twice` chains two inverters. Facing south turns the instance a
        // quarter turn clockwise: its input moves 220 above its output.
        let twice = format!(
            r#"<circuit name="twice"><a name="appearance" val="logisim_evolution"/>{}{}
               <comp loc="(400,100)" name="inv"/><comp loc="(700,100)" name="inv"/>{}{}{}</circuit>"#,
            pin("I", 100, 100, ""),
            output("O", 800, 100),
            wire(100, 100, 180, 100),
            wire(400, 100, 480, 100),
            wire(700, 100, 800, 100),
        );
        let main = [
            pin("X", 300, 20, r#"<a name="facing" val="south"/>"#),
            r#"<comp loc="(300,300)" name="twice"><a name="facing" val="south"/></comp>"#.into(),
            pin(
                "Z",
                300,
                340,
                r#"<a name="facing" val="north"/><a name="type" val="output"/>"#,
            ),
            wire(300, 20, 300, 80),
            wire(300, 300, 300, 340),
        ]
        .concat();
        let (circuit, report) = import(&format!(
            r#"<circuit name="main">{main}</circuit>{twice}{}"#,
            inverter("logisim_evolution", "")
        ));
        assert!(report.is_empty(), "{report:?}");
        let text = circuit.to_json();
        assert!(
            text.contains("\"twice\": {") && text.contains("\"inv\": {"),
            "{text}"
        );
        let mut bench = Bench::new(circuit);
        for x in [0, 1] {
            bench.set("X", x);
            assert_eq!(bench.bit("Z"), x);
        }
    }

    #[test]
    fn flip_flops_map_their_clock_data_and_asynchronous_inputs() {
        // The current D flip-flop symbol: D at (−10, 10) and clock at
        // (−10, 50) from its location, Q at (50, 10), reset at (20, 60).
        let common = [
            pin("D", 100, 110, ""),
            pin("C", 100, 150, ""),
            output("Q", 300, 110),
            wire(100, 110, 190, 110),
            wire(100, 150, 190, 150),
            wire(250, 110, 300, 110),
        ]
        .concat();
        let plain = format!(
            r#"<circuit name="main">{common}<comp lib="4" loc="(200,100)" name="D Flip-Flop"/></circuit>"#
        );
        let (circuit, report) = import(&plain);
        assert!(report.is_empty(), "{report:?}");
        assert!(circuit.nodes.iter().any(|node| node.kind == Kind::Dff));
        let mut bench = Bench::new(circuit);
        bench.set("C", 0);
        bench.set("D", 1);
        bench.set("C", 1);
        assert_eq!(bench.bit("Q"), 1);
        bench.set("D", 0);
        assert_eq!(bench.bit("Q"), 1);
        bench.set("C", 0);
        bench.set("C", 1);
        assert_eq!(bench.bit("Q"), 0);

        let falling = plain.replace(
            r#"name="D Flip-Flop"/>"#,
            r#"name="D Flip-Flop"><a name="trigger" val="falling"/></comp>"#,
        );
        let mut bench = Bench::new(import(&falling).0);
        bench.set("C", 1);
        bench.set("D", 1);
        bench.set("C", 0);
        assert_eq!(bench.bit("Q"), 1);

        let reset = format!(
            r#"<circuit name="main">{common}<comp lib="4" loc="(200,100)" name="D Flip-Flop"/>{}{}</circuit>"#,
            pin("R", 220, 220, r#"<a name="facing" val="north"/>"#),
            wire(220, 160, 220, 220),
        );
        let (circuit, report) = import(&reset);
        assert!(report.is_empty(), "{report:?}");
        assert!(circuit.nodes.iter().any(|node| node.kind == Kind::DffAsync));
        let mut bench = Bench::new(circuit);
        bench.set("R", 0);
        bench.set("C", 0);
        bench.set("D", 1);
        bench.set("C", 1);
        assert_eq!(bench.bit("Q"), 1);
        bench.set("R", 1);
        assert_eq!(bench.bit("Q"), 0);
    }

    #[test]
    fn constants_buses_and_notes_carry_their_attributes() {
        let body = [
            r#"<comp lib="0" loc="(100,100)" name="Constant"><a name="width" val="8"/><a name="value" val="0xa5"/></comp>"#.into(),
            pin(
                "Y",
                200,
                100,
                r#"<a name="facing" val="west"/><a name="output" val="true"/><a name="width" val="8"/>"#,
            ),
            wire(100, 100, 200, 100),
            r#"<comp lib="8" loc="(150,60)" name="Text"><a name="text" val="A &amp; B"/></comp>"#.into(),
        ]
        .concat();
        let (circuit, report) = import(&format!(r#"<circuit name="main">{body}</circuit>"#));
        assert!(report.is_empty(), "{report:?}");
        let note = circuit
            .nodes
            .iter()
            .find(|node| node.kind == Kind::Note)
            .unwrap();
        assert_eq!(note.label, "A & B");
        let bench = Bench::new(circuit);
        assert_eq!(bench.get("Y"), Signal::Bits(0xa5, 8));
    }

    #[test]
    fn seven_segment_51_imports_all_bus_sides_and_inverted_separate_inputs() {
        for (name, bus_side, (dx, dy)) in [
            ("west", BusSide::Left, (-10, 30)),
            ("east", BusSide::Right, (40, 30)),
            ("north", BusSide::Top, (10, 0)),
            ("south", BusSide::Bottom, (10, 60)),
        ] {
            let (x, y) = (160 + dx, 160 + dy);
            let body = format!(
                r#"<circuit name="main">{}
                <comp lib="0" loc="({}, {y})" name="Constant"><a name="width" val="7"/><a name="value" val="0x3f"/></comp>
                <comp lib="5" loc="(160,160)" name="7-Segment Display">
                  <a name="inputmode" val="bus"/><a name="busside" val="{name}"/>
                  <a name="decimalPoint" val="false"/>
                </comp></circuit>"#,
                wire(x - 100, y, x, y),
                x - 100
            );
            let (circuit, report) = import(&body);
            assert!(report.is_empty(), "{report:?}");
            let display = circuit
                .nodes
                .iter()
                .find(|node| node.kind == Kind::SevenSegment)
                .unwrap();
            assert_eq!(display.display.bus_side, Some(bus_side));
            let (_, pin) = display.positioned_pins().next().unwrap();
            assert_eq!(pin, Point(x * SCALE, y * SCALE));
            let sim = Simulator::new(&circuit);
            assert_eq!(
                display.display.lit(display.kind, |_| sim.at(pin)),
                (0x3f, false)
            );
        }
        let body = format!(
            r#"<circuit name="main">{}
             <comp lib="0" loc="(180,60)" name="Constant"><a name="value" val="0x0"/></comp>
             <comp lib="5" loc="(160,160)" name="7-Segment Display">
               <a name="active" val="false"/>
             </comp></circuit>"#,
            wire(180, 60, 180, 160)
        );
        let (circuit, report) = import(&body);
        assert!(report.is_empty(), "{report:?}");
        let display = circuit
            .nodes
            .iter()
            .find(|node| node.kind == Kind::SevenSegment)
            .unwrap();
        let sim = Simulator::new(&circuit);
        assert_eq!(
            display.display.lit(display.kind, |i| {
                sim.at(display.positioned_pins().nth(i).unwrap().1)
            }),
            (1, false),
        );
    }

    #[test]
    fn unsupported_content_is_reported_and_invalid_files_are_rejected() {
        let body = [
            r#"<comp lib="0" loc="(100,100)" name="Splitter"/>"#,
            r#"<comp lib="2" loc="(100,200)" name="Multiplexer"/>"#,
            r#"<comp lib="2" loc="(100,300)" name="Multiplexer"/>"#,
            r#"<comp lib="9" loc="(100,400)" name="Mystery"/>"#,
            r#"<comp loc="(100,500)" name="absent"/>"#,
            r#"<comp loc="(100,600)" name="main"/>"#,
        ]
        .concat();
        let (circuit, report) = import(&format!(r#"<circuit name="main">{body}</circuit>"#));
        assert!(circuit.nodes.is_empty());
        assert_eq!(
            report,
            [
                "Subcircuit absent was skipped: The project has no circuit named absent.",
                "Subcircuit main was skipped: The circuit main contains itself.",
                "Unsupported component Logisim Plexers component Multiplexer. (×2)",
                "Unsupported component Logisim Wiring component Splitter.",
                "Unsupported component Logisim unknown library component Mystery.",
            ]
        );

        for (text, reason) in [
            ("".to_owned(), ""),
            ("<circuit/>".to_owned(), "not a Logisim-evolution project"),
            (
                r#"<project source="2.7.1" version="1.0"><circuit name="main"/></project>"#
                    .to_owned(),
                "Logisim 2.7.1",
            ),
            (r#"<project source="3.8.0"/>"#.to_owned(), "no circuit"),
            (
                project(r#"<circuit name="other"/>"#),
                "no circuit named main",
            ),
            (
                project(r#"<circuit name="main"><wire from="(0,0)" to="(x,0)"/></circuit>"#),
                "wire has invalid coordinates",
            ),
            (
                project(
                    r#"<circuit name="main"><comp lib="0" loc="(0,99999999)" name="Pin"/></circuit>"#,
                ),
                "component has invalid coordinates",
            ),
        ] {
            let error = parse(&text).err().unwrap_or_else(|| panic!("{text}"));
            assert!(error.contains(reason), "{text} → {error}");
        }
    }
}
#[cfg(test)]
mod corpus {
    #[test]
    fn external_projects_import_without_failing() {
        let Some(folder) = std::env::var_os("LOGISIM_EXAMPLES") else {
            return;
        };
        let mut files = 0;
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|extension| extension != "circ") {
                continue;
            }
            files += 1;
            let opened = crate::import::open(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
            let text = opened.circuit.to_json();
            assert_eq!(
                crate::circuit::Circuit::from_json(&text).unwrap(),
                opened.circuit
            );
            let mut sim = crate::sim::Simulator::new(&opened.circuit);
            sim.settle();
            if std::env::var_os("LOGICRAFT_IMPORT_AUDIT").is_some() {
                eprintln!("{path:?}: {:?}", opened.report.lines());
            }
        }
        assert!(files > 0);
    }
}
