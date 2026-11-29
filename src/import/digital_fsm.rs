//! Compile Digital's example state machines into editable Logicraft circuits.
#[cfg(test)]
use crate::format::CircuitDocument as _;
use crate::{
    circuit::{Circuit, GRID, Kind, Node, Point, Wire},
    rom::RomImage,
};
use roxmltree::Node as Xml;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Arc,
};

type Values = BTreeMap<String, u64>;

struct State {
    number: u64,
    outputs: Values,
}

struct Transition {
    from: usize,
    to: usize,
    conditions: BTreeMap<String, bool>,
    outputs: Values,
}

pub fn load(path: &Path) -> Result<Circuit, String> {
    let xml = super::read_text(path)?;
    compile(&xml)
}

fn child<'a, 'input>(node: Xml<'a, 'input>, tag: &str) -> Option<Xml<'a, 'input>> {
    node.children().find(|child| child.has_tag_name(tag))
}

fn field<'a>(node: Xml<'a, '_>, tag: &str) -> &'a str {
    child(node, tag)
        .and_then(|value| value.text())
        .unwrap_or_default()
        .trim()
}

fn signal_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_alphanumeric() || c == '_')
    {
        Ok(name)
    } else {
        Err(format!("Unsupported state-machine signal name “{name}”."))
    }
}

fn parse_outputs(text: &str, widths: &mut BTreeMap<String, u8>) -> Result<Values, String> {
    let mut values = Values::new();
    for assignment in text
        .split(',')
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        let (name, word) = assignment
            .split_once('=')
            .ok_or_else(|| format!("Invalid state-machine output “{assignment}”."))?;
        let name = signal_name(name)?;
        let word = word.trim();
        let value = u64::from_str_radix(word, 2)
            .map_err(|_| format!("Unsupported state-machine output “{word}”."))?;
        let width = u8::try_from(word.len())
            .ok()
            .filter(|width| *width <= 64)
            .ok_or("A state-machine output exceeds 64 bits.")?;
        let previous = widths.entry(name.into()).or_default();
        *previous = (*previous).max(width);
        values.insert(name.into(), value);
    }
    Ok(values)
}

fn parse_condition(text: &str) -> Result<BTreeMap<String, bool>, String> {
    let mut conditions = BTreeMap::new();
    if text.is_empty() {
        return Ok(conditions);
    }
    for term in text.split('&').map(str::trim) {
        let (name, expected) = if let Some((name, value)) = term.split_once('=') {
            let expected = match value.trim() {
                "0" => false,
                "1" => true,
                _ => return Err(format!("Unsupported state-machine condition “{term}”.")),
            };
            (name, expected)
        } else {
            term.strip_prefix('!')
                .map_or((term, true), |name| (name, false))
        };
        let name = signal_name(name)?;
        if let Some(previous) = conditions.insert(name.into(), expected)
            && previous != expected
        {
            return Err(format!("Conflicting conditions for “{name}”."));
        }
    }
    Ok(conditions)
}

fn state_reference(node: Xml<'_, '_>, tag: &str, count: usize) -> Result<usize, String> {
    let reference = child(node, tag).and_then(|node| node.attribute("reference"));
    let index = reference
        .and_then(|reference| reference.strip_prefix("../../../states/state"))
        .and_then(|suffix| {
            if suffix.is_empty() {
                Some(1)
            } else {
                suffix
                    .strip_prefix('[')?
                    .strip_suffix(']')?
                    .parse::<usize>()
                    .ok()
            }
        });
    index
        .filter(|index| (1..=count).contains(index))
        .map(|index| index - 1)
        .ok_or_else(|| format!("Invalid state-machine reference for {tag}."))
}

pub fn compile(xml: &str) -> Result<Circuit, String> {
    let document = roxmltree::Document::parse(xml).map_err(|err| err.to_string())?;
    let root = document.root_element();
    if !root.has_tag_name("fsm") {
        return Err("This file is not a Digital state machine.".into());
    }
    let state_list = child(root, "states").ok_or("State machine has no states.")?;
    let mut start = None;
    let mut numbers = BTreeSet::new();
    let mut inputs = BTreeSet::new();
    let mut outputs = BTreeMap::new();
    let mut states = Vec::new();
    let mut transitions = Vec::new();
    for node in state_list
        .children()
        .filter(|node| node.has_tag_name("state"))
    {
        let number = field(node, "number")
            .parse::<u64>()
            .map_err(|_| "Invalid state number.")?;
        if !numbers.insert(number) {
            return Err("The state machine has duplicate state numbers.".into());
        }
        if field(node, "isInitial") == "true" && start.replace(number).is_some() {
            return Err("The state machine has multiple starting states.".into());
        }
        if field(node, "defaultDC") == "true" {
            return Err("State-machine don't-care defaults are unsupported.".into());
        }
        states.push(State {
            number,
            outputs: parse_outputs(field(node, "values"), &mut outputs)?,
        });
    }
    let initial = start.ok_or("State machine has no starting state.")?;
    let state_bits = numbers.last().copied().unwrap_or(1).max(1).ilog2() + 1;
    for node in child(root, "transitions")
        .into_iter()
        .flat_map(|node| node.children())
        .filter(|node| node.has_tag_name("transition"))
    {
        let conditions = parse_condition(field(node, "condition"))?;
        inputs.extend(conditions.keys().cloned());
        transitions.push(Transition {
            from: state_reference(node, "fromState", states.len())?,
            to: state_reference(node, "toState", states.len())?,
            conditions,
            outputs: parse_outputs(field(node, "values"), &mut outputs)?,
        });
    }
    let inputs: Vec<_> = inputs.into_iter().collect();
    // Bound the total number of evaluated truth rows as well as the width of each table.
    let address_bits = (state_bits as usize + inputs.len()).max(2);
    if address_bits > 16 || (1 << address_bits) * (outputs.len() + 1) > 262_144 {
        return Err("This state machine is too large to convert into lookup tables.".into());
    }
    let rows = 1 << address_bits;
    let state_mask = (1 << state_bits) - 1;
    let by_number: BTreeMap<_, _> = states
        .iter()
        .enumerate()
        .map(|(index, state)| (state.number, index))
        .collect();
    let compiled_transitions: Vec<_> = transitions
        .iter()
        .map(|transition| {
            let (mask, value) =
                transition
                    .conditions
                    .iter()
                    .fold((0_u64, 0_u64), |(mask, value), (name, &set)| {
                        let bit = 1
                            << (state_bits as usize
                                + inputs.binary_search(name).expect("known input"));
                        (mask | bit, value | if set { bit } else { 0 })
                    });
            (transition, mask, value)
        })
        .collect();
    let mut by_source = vec![Vec::new(); states.len()];
    for &(transition, mask, value) in &compiled_transitions {
        by_source[transition.from].push((transition, mask, value));
    }
    let output_names: Vec<_> = outputs.keys().collect();
    let widths: Vec<_> = std::iter::once(state_bits as u8)
        .chain(outputs.values().copied())
        .collect();
    let mut tables = vec![Vec::with_capacity(rows); widths.len()];
    for address in 0..rows as u64 {
        let current = address & state_mask;
        let mut next = initial;
        let mut values = Values::new();
        if let Some(&source) = by_number.get(&current) {
            next = current;
            values.clone_from(&states[source].outputs);
            let mut default = None;
            let mut conditional = None;
            for &(transition, mask, value) in &by_source[source] {
                if address & mask == value {
                    let active = if mask == 0 {
                        &mut default
                    } else {
                        &mut conditional
                    };
                    if active.replace(transition).is_some() {
                        return Err(
                            "Two transitions from the same state match the same inputs.".into()
                        );
                    }
                }
            }
            for transition in [default, conditional].into_iter().flatten() {
                next = states[transition.to].number;
                values.extend(
                    transition
                        .outputs
                        .iter()
                        .map(|(name, &value)| (name.clone(), value)),
                );
            }
        }
        tables[0].push(next);
        for (table, &name) in tables[1..].iter_mut().zip(&output_names) {
            table.push(values.get(name).copied().unwrap_or_default());
        }
    }
    let table_labels =
        std::iter::once("Next state").chain(output_names.iter().map(|name| name.as_str()));
    let mut circuit = Circuit::default();
    let state_net = |bit| format!("State bit {bit}");
    let input_net = |name: &str| format!("Input {name}");
    let tunnel = |circuit: &mut Circuit, position, label, rotation| {
        let mut node = Node::new(Kind::Tunnel, position, label);
        node.rotation = rotation;
        circuit.nodes.push(node);
    };

    for (index, name) in inputs.iter().enumerate() {
        let y = index as i32 * 3 * GRID;
        let start = Point(-420, y);
        let endpoint = Point(-360, y);
        let mut input = Node::new(Kind::Input, start, name);
        input.initial = 0;
        circuit.nodes.push(input);
        tunnel(&mut circuit, endpoint, input_net(name), 0);
        circuit.wires.push(Wire(start, endpoint));
    }

    let register_pos = Point(260, 0);
    let mut register = Node::new(Kind::Dff, register_pos, "State register");
    register.bits = state_bits as u8;
    register.initial = initial;
    let register_clock = register.transform(register.pins()[1].offset);
    let register_q = register.transform(register.pins()[2].offset);
    circuit.nodes.push(register);
    let clock_pos = Point(200, register_clock.1 + 2 * GRID);
    let mut clock = Node::new(Kind::Clock, clock_pos, "Clock");
    clock.realtime = false;
    circuit.nodes.push(clock);
    let bend = Point(register_clock.0 - GRID, clock_pos.1);
    let rise = Point(bend.0, register_clock.1);
    circuit.wires.extend([
        Wire(clock_pos, bend),
        Wire(bend, rise),
        Wire(rise, register_clock),
    ]);

    let splitter_pos = Point(360, 0);
    let mut splitter = Node::new(Kind::Splitter, splitter_pos, "");
    let bits = (0..state_bits).map(|_| "1").collect::<Vec<_>>().join(",");
    splitter.splitter = Some(Box::new(crate::bus::Splitter::new(
        state_bits.to_string(),
        bits,
        2,
    )));
    let pins = splitter.pins();
    circuit.wires.push(Wire(register_q, splitter_pos));
    for (bit, pin) in pins.iter().filter(|pin| pin.output).enumerate() {
        let source = splitter.transform(pin.offset);
        let end = Point(source.0 + 60, source.1);
        tunnel(&mut circuit, end, state_net(bit), 0);
        circuit.wires.push(Wire(source, end));
    }
    circuit.nodes.push(splitter);

    for (row, ((words, width), label)) in
        tables.into_iter().zip(widths).zip(table_labels).enumerate()
    {
        let pos = Point(0, row as i32 * (address_bits as i32 + 3) * GRID);
        let mut table = Node::new(Kind::LookupTable, pos, label);
        table.address_bits = address_bits as u8;
        table.bits = width;
        table.rom = Some(Arc::new(RomImage::from_words(words)?));
        let pins = table.pins();
        for (bit, pin) in pins.iter().filter(|pin| !pin.output).enumerate() {
            let (target, source) = (
                table.transform(pin.offset),
                Point(-60, pos.1 + pin.offset.1),
            );
            if bit < state_bits as usize {
                tunnel(&mut circuit, source, state_net(bit), 2);
            } else if let Some(name) = inputs.get(bit - state_bits as usize) {
                tunnel(&mut circuit, source, input_net(name), 2);
            } else {
                circuit.nodes.push(Node::new(Kind::Ground, source, ""));
            }
            circuit.wires.push(Wire(source, target));
        }
        let result = table.transform(pins.last().expect("lookup output").offset);
        circuit.nodes.push(table);
        if row == 0 {
            let corner = Point(160, result.1);
            let rise = Point(corner.0, register_pos.1);
            circuit.wires.push(Wire(result, corner));
            circuit.wires.push(Wire(corner, rise));
            circuit.wires.push(Wire(rise, register_pos));
        } else {
            let terminal = Point(180, result.1);
            let mut output = Node::new(Kind::Output, terminal, label);
            output.bits = width;
            circuit.nodes.push(output);
            circuit.wires.push(Wire(result, terminal));
        }
    }
    Ok(circuit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        circuit::Signal,
        sim::{Kernel, Simulator},
    };

    #[test]
    fn state_machine_uses_initial_state_clock_and_mealy_outputs_after_saving() {
        let document = r#"
<fsm>
    <states>
        <state><number>0</number><values>light=01</values></state>
        <state><number>1</number><isInitial>true</isInitial><values>light=10</values></state>
    </states>
    <transitions>
        <transition><fromState reference="../../../states/state[2]"/><toState reference="../../../states/state[2]"/></transition>
        <transition><fromState reference="../../../states/state[2]"/><toState reference="../../../states/state"/>
           <condition>advance = 1</condition><values>light=11, pulse=1</values>
        </transition>
    </transitions>
</fsm>"#;
        let circuit = compile(document).unwrap();
        let circuit = Circuit::from_json(&circuit.to_json()).unwrap();
        let index = |label| {
            circuit
                .nodes
                .iter()
                .position(|node| node.label == label)
                .unwrap()
        };
        let light = index("light");
        let pulse = index("pulse");
        let input = index("advance");
        let clock = index("Clock");
        for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
            let mut sim = Simulator::with_kernel(&circuit, kernel);
            let read = |sim: &Simulator, index| sim.read_node(index, &circuit.nodes[index]);
            assert_eq!(read(&sim, light), Signal::Bits(2, 2));
            assert_eq!(read(&sim, pulse), Signal::Bits(0, 1));
            sim.set_source(input, Signal::Bits(1, 1));
            sim.settle();
            assert_eq!(read(&sim, light), Signal::Bits(3, 2));
            assert_eq!(read(&sim, pulse), Signal::Bits(1, 1));
            sim.set_source(clock, Signal::Bits(1, 1));
            sim.settle();
            assert_eq!(read(&sim, light), Signal::Bits(1, 2));
            assert_eq!(read(&sim, pulse), Signal::Bits(0, 1));
        }
    }
    #[test]
    fn installed_decimal_counter_holds_advances_wraps_and_clears() {
        let Some(examples) = std::env::var_os("DIGITAL_EXAMPLES") else {
            return;
        };
        let circuit = load(&Path::new(&examples).join("fsm/counter10.fsm")).unwrap();
        let index = |label| {
            circuit
                .nodes
                .iter()
                .position(|node| node.label == label)
                .unwrap()
        };
        let (enable, clear, clock, count, overflow) = (
            index("en"),
            index("clr"),
            index("Clock"),
            index("D"),
            index("ov"),
        );
        let mut sim = Simulator::with_kernel(&circuit, Kernel::Dirty);
        let pulse = |sim: &mut Simulator| {
            for edge in [1, 0] {
                sim.set_source(clock, Signal::Bits(edge, 1));
                sim.settle();
            }
        };
        let count_at = |sim: &Simulator| sim.read_node(count, &circuit.nodes[count]);
        pulse(&mut sim);
        assert_eq!(count_at(&sim), Signal::Bits(0, 4));
        sim.set_source(enable, Signal::Bits(1, 1));
        sim.settle();
        for expected in 1..=9 {
            pulse(&mut sim);
            assert_eq!(count_at(&sim), Signal::Bits(expected, 4));
        }
        assert_eq!(
            sim.read_node(overflow, &circuit.nodes[overflow]),
            Signal::Bits(1, 1)
        );
        pulse(&mut sim);
        assert_eq!(count_at(&sim), Signal::Bits(0, 4));
        pulse(&mut sim);
        assert_eq!(count_at(&sim), Signal::Bits(1, 4));
        sim.set_source(clear, Signal::Bits(1, 1));
        sim.settle();
        pulse(&mut sim);
        assert_eq!(count_at(&sim), Signal::Bits(0, 4));
    }
}
