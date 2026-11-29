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

    /// A native component at this location, carrying the label.
    fn node(&self, kind: Kind, rotation: u8) -> Node {
        let mut node = Node::new(kind, self.at, self.text("label").unwrap_or_default());
        node.rotation = rotation % 4;
        node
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

/// A seven-segment display with one bus pin or one pin per segment.
fn seven_segment(component: &Component) -> Placement {
    let at = component.at;
    let mut node = component.node(Kind::SevenSegment, 0);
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
        return Placement::single(node, at + Point(pin.0 * SCALE, pin.1 * SCALE));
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
    .map(|(index, (x, y))| (at + Point(x * SCALE, y * SCALE), index))
    .collect();
    Placement {
        node,
        pins,
        anchor: 0,
        low: Vec::new(),
    }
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
                node.pos = target - node.transform(offset);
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
        if component.library.is_empty() {
            return self.place_subcircuit(component, depth);
        }
        let placement = match (component.library, component.name) {
            ("#Wiring", "Pin") => {
                let output = component.text("type") == Some("output")
                    || component.text("output") == Some("true");
                let mut node = if output {
                    component.node(Kind::Output, component.facing(0) + 2)
                } else {
                    component.node(Kind::Input, component.facing(0))
                };
                node.bits = component.bits();
                Placement::single(node, at)
            }
            ("#Wiring", "Clock") => {
                Placement::single(component.node(Kind::Clock, component.facing(0)), at)
            }
            ("#Wiring", "Constant") => {
                let mut node = component.node(Kind::Constant, component.facing(0));
                node.bits = component.bits();
                node.initial = component.text("value").and_then(number).unwrap_or(1);
                if node.bits < 64 {
                    node.initial &= (1 << node.bits) - 1;
                }
                node.label.clear();
                Placement::single(node, at)
            }
            ("#Wiring", "Tunnel") => {
                let mut node = component.node(Kind::Tunnel, component.facing(2) + 2);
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
                Placement::single(component.node(kind, 0), at)
            }
            ("#Wiring", "Power") | ("#Wiring", "Ground") => {
                let kind = if component.name == "Power" {
                    Kind::Power
                } else {
                    Kind::Ground
                };
                let mut node = component.node(kind, 0);
                node.bits = component.bits();
                Placement::single(node, at)
            }
            ("#Wiring", "Probe") => Placement::single(component.node(Kind::Probe, 0), at),
            ("#I/O", "LED") => {
                Placement::single(component.node(Kind::Led, component.facing(2) + 2), at)
            }
            ("#I/O", "Button") => {
                Placement::single(component.node(Kind::Button, component.facing(0)), at)
            }
            ("#I/O", "7-Segment Display") => seven_segment(component),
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
                let mut node =
                    component.node(if inverter { Kind::Not } else { Kind::Buffer }, facing);
                node.bits = component.bits();
                node.wide = inverter && size >= 30;
                let input = at + rotate(Point(-size * SCALE, 0), facing);
                Placement {
                    node,
                    pins: vec![(input, 0), (at, 1)],
                    anchor: 1,
                    low: Vec::new(),
                }
            }
            ("#Gates", gate) => return self.place_gate(component, gate, connected),
            ("#Memory", "D Flip-Flop")
            | ("#Memory", "T Flip-Flop")
            | ("#Memory", "J-K Flip-Flop")
            | ("#Memory", "S-R Flip-Flop") => self.place_flip_flop(component, connected),
            (library, name) => {
                let library = library.trim_start_matches('#');
                self.report
                    .unsupported(&format!("Logisim {library} component {name}"));
                return None;
            }
        };
        Some(placement)
    }

    fn place_subcircuit(&mut self, component: &Component, depth: usize) -> Option<Placement> {
        let at = component.at;
        let label = component.text("label").unwrap_or_default();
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
        Some(Placement {
            node,
            pins,
            anchor: 0,
            low: Vec::new(),
        })
    }

    fn place_gate(
        &mut self,
        component: &Component,
        gate: &str,
        connected: &dyn Fn(Point) -> bool,
    ) -> Option<Placement> {
        let at = component.at;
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
                at + rotate(Point(x * SCALE, y * SCALE), facing)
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
        let mut node = component.node(kind, facing);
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
        Some(Placement {
            anchor: pins.len() - 1,
            node,
            pins,
            low: Vec::new(),
        })
    }

    fn place_flip_flop(
        &mut self,
        component: &Component,
        connected: &dyn Fn(Point) -> bool,
    ) -> Placement {
        /// Marks a flip-flop input that the native kind does not have.
        const ABSENT: usize = usize::MAX;
        let at = component.at;
        let data = if matches!(component.name, "D Flip-Flop" | "T Flip-Flop") {
            1
        } else {
            2
        };
        let classic = component.text("appearance") == Some("classic");
        let ports: Vec<Point> = flip_flop_ports(data, classic)
            .into_iter()
            .map(|offset| at + offset)
            .collect();
        let (clock, q, not_q, reset, preset) = (data, data + 1, data + 2, data + 3, data + 4);
        let asynchronous = connected(ports[reset]) || connected(ports[preset]);
        // Native pin indices: data inputs, clock, Q, ¬Q, clear, set.
        let (kind, map): (Kind, [usize; 7]) = match (component.name, asynchronous) {
            ("D Flip-Flop", false) => (Kind::Dff, [0, 0, 1, 2, 3, ABSENT, ABSENT]),
            ("D Flip-Flop", true) => (Kind::DffAsync, [1, 0, 2, 4, 5, 3, 0]),
            ("J-K Flip-Flop", false) => (Kind::JkFlipFlop, [0, 2, 1, 3, 4, ABSENT, ABSENT]),
            ("J-K Flip-Flop", true) => (Kind::JkAsync, [1, 3, 2, 5, 6, 4, 0]),
            ("T Flip-Flop", _) => (Kind::TFlipFlop, [0, 0, 1, 2, 3, ABSENT, ABSENT]),
            _ => (Kind::SrFlipFlop, [0, 2, 1, 3, 4, ABSENT, ABSENT]),
        };
        if asynchronous && !matches!(kind, Kind::DffAsync | Kind::JkAsync) {
            self.report.note(format!(
                "The preset and reset inputs of a {} were dropped.",
                component.name
            ));
        }
        let mut node = component.node(kind, 0);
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
            if native == ABSENT {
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
        let ports: Vec<Port> = circuit
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, Kind::Input | Kind::Output))
            .map(|node| {
                let output = node.kind == Kind::Output;
                Port {
                    label: node.label.clone(),
                    width: originals
                        .get(&node.label)
                        .unwrap_or(&node.label)
                        .chars()
                        .count() as i32
                        * 8,
                    at: node.pos,
                    output,
                    // An output pin was turned around to face its wire.
                    facing: (node.rotation + if output { 2 } else { 0 }) % 4,
                }
            })
            .collect();
        let custom = element.children().find(|node| node.has_tag_name("appear"));
        let pins = match (style, custom) {
            (Some("custom"), Some(appear)) => match custom_symbol(appear, &ports) {
                Some(pins) => pins,
                None => {
                    self.report
                        .note(format!("The custom symbol of {name} has no anchor."));
                    return;
                }
            },
            (Some("logisim_evolution"), _) => {
                let fixed = element
                    .children()
                    .find(|node| {
                        node.has_tag_name("a")
                            && node.attribute("name") == Some("circuitnamedboxfixedsize")
                    })
                    .and_then(|node| node.attribute("val"))
                    != Some("false");
                evolution_symbol(&ports, fixed, name)
            }
            (None | Some("classic"), _) => classic_symbol(&ports),
            (Some(other), _) => {
                self.report.note(format!(
                    "The {other} symbol of {name} is not supported. Its instances may be connected wrongly."
                ));
                return;
            }
        };
        if circuit.nodes.iter().any(|node| node.kind == Kind::Clock) {
            self.report.note(format!(
                "A clock inside {name} is not supported. Its instances are marked as unsupported."
            ));
        }
        circuit.symbol.layout = SymbolLayout::Custom;
        circuit.symbol.custom_pins = pins;
    }
}

/// A pin of a circuit as its symbol sees it.
struct Port {
    label: String,
    /// Width of the label as Logisim first saved it, at 8 units a character.
    width: i32,
    /// Location inside the circuit, which a custom symbol refers to.
    at: Point,
    output: bool,
    /// Quarter turns counter-clockwise from east.
    facing: u8,
}

type SymbolPins = BTreeMap<String, Point>;

/// Pin offsets of a symbol drawn in the appearance editor, or `None` when it
/// has no anchor. Each offset runs from the anchor to a port marker.
fn custom_symbol(appear: Xml, ports: &[Port]) -> Option<SymbolPins> {
    let centre = |node: Xml| -> Option<Point> {
        let value = |name: &str| node.attribute(name)?.trim().parse::<f64>().ok();
        let (x, y) = (value("x")?, value("y")?);
        // Older files store the corner and size of a marker.
        let (w, h) = (
            value("width").unwrap_or(0.0),
            value("height").unwrap_or(0.0),
        );
        Some(Point(
            (x + w / 2.0).round() as i32 * SCALE,
            (y + h / 2.0).round() as i32 * SCALE,
        ))
    };
    let anchor = appear
        .descendants()
        .find(|node| node.has_tag_name("circ-anchor") || node.has_tag_name("circ-origin"))
        .and_then(centre)?;
    let mut pins = SymbolPins::new();
    for marker in appear.descendants().filter(|n| n.has_tag_name("circ-port")) {
        let pin = marker
            .attribute("pin")
            .and_then(|pin| location(&format!("({pin})")));
        let (Some(pin), Some(at)) = (pin, centre(marker)) else {
            continue;
        };
        if let Some(port) = ports.iter().find(|port| port.at == pin) {
            pins.insert(port.label.clone(), at - anchor);
        }
    }
    Some(pins)
}

/// Pin offsets of the current default symbol: inputs down the west edge and
/// outputs down the east edge of a named box, 20 units apart. The anchor is
/// the first output, or the first input when there is no output.
fn evolution_symbol(ports: &[Port], fixed: bool, name: &str) -> SymbolPins {
    let side = |output: bool| {
        let mut side: Vec<&Port> = ports.iter().filter(|port| port.output == output).collect();
        side.sort_by_key(|port| (port.at.1, port.at.0));
        side
    };
    let (west, east) = (side(false), side(true));
    let longest = |side: &[&Port]| side.iter().map(|port| port.width).max().unwrap_or(0);
    let text = if fixed {
        200
    } else {
        (longest(&west) + longest(&east) + 35).max(name.chars().count() as i32 * 8 + 15)
    };
    let width = (text / 10) * 10 + 20;
    let shift = if east.is_empty() { 0 } else { -width };
    let mut pins = SymbolPins::new();
    for (side, x) in [(west, shift), (east, 0)] {
        for (row, port) in side.into_iter().enumerate() {
            let at = Point(x * SCALE, row as i32 * 20 * SCALE);
            pins.insert(port.label.clone(), at);
        }
    }
    pins
}

/// Pin offsets of the classic symbol, after `DefaultClassicAppearance`: a
/// pin sits on the edge opposite to the way it faces, 10 units apart.
fn classic_symbol(ports: &[Port]) -> SymbolPins {
    let edge = |facing: u8| -> Vec<&Port> {
        let mut side: Vec<&Port> = ports.iter().filter(|port| port.facing == facing).collect();
        if facing.is_multiple_of(2) {
            side.sort_by_key(|port| (port.at.1, port.at.0));
        } else {
            side.sort_by_key(|port| (port.at.0, port.at.1));
        }
        side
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
    let mut pins = SymbolPins::new();
    for (side, start, step) in [
        (west, Point(0, west_at), Point(0, 10)),
        (east, Point(width, east_at), Point(0, 10)),
        (north, Point(north_at, 0), Point(10, 0)),
        (south, Point(south_at, height), Point(10, 0)),
    ] {
        for (row, port) in side.into_iter().enumerate() {
            let row = row as i32;
            let at = Point(start.0 + step.0 * row, start.1 + step.1 * row) - anchor;
            pins.insert(port.label.clone(), Point(at.0 * SCALE, at.1 * SCALE));
        }
    }
    pins
}
