use super::support::bit;
use logic_workbench::circuit::{Circuit, Kind, Node, Point, Signal, Wire};
use logic_workbench::format::CircuitDocument as _;
use logic_workbench::sim::Simulator;
use logic_workbench::{chips, circuit, import, package, sim, subcircuit};

fn package_harness(
    number: &str,
) -> (
    Circuit,
    std::collections::HashMap<u16, usize>,
    std::collections::HashMap<u16, Point>,
) {
    let definition = chips::definition(chips::find(&format!("{number}.dig")).unwrap());
    let device = subcircuit::component(definition.clone(), Point(0, 0));
    let mut circuit = Circuit::default();
    let mut sources = std::collections::HashMap::new();
    let mut outputs = std::collections::HashMap::new();
    for (port, pin) in definition.ports.iter().zip(device.pins()) {
        let position = device.transform(pin.offset);
        if port.output || port.bidirectional {
            outputs.insert(port.number, position);
        }
        if !port.output {
            sources.insert(port.number, circuit.nodes.len());
            let mut source = Node::new(Kind::Input, position, port.name.clone());
            source.high_z = port.bidirectional;
            circuit.nodes.push(source);
        }
    }
    circuit.nodes.push(device);
    (circuit, sources, outputs)
}

#[test]
fn serial_latch_preserves_separate_clock_and_enable_semantics() {
    let (circuit, inputs, outputs) = package_harness("74HC595");
    let qa_through_qh = [15, 1, 2, 3, 4, 5, 6, 7];
    for kernel in [
        sim::Kernel::FullScan,
        sim::Kernel::Dirty,
        sim::Kernel::Planned,
    ] {
        let mut sim = Simulator::with_kernel(&circuit, kernel);
        let put = |sim: &mut Simulator, pin, value| {
            sim.set_source(inputs[&pin], bit(value));
            sim.settle();
        };
        let read = |sim: &Simulator, pin| sim.at(outputs[&pin]);
        put(&mut sim, 10, 1);
        for shift in (0..8).rev() {
            put(&mut sim, 14, (0xa5 >> shift) & 1);
            put(&mut sim, 11, 1);
            put(&mut sim, 11, 0);
        }
        assert_eq!(read(&sim, 9), bit(1));
        assert!(qa_through_qh.iter().all(|&pin| read(&sim, pin) == bit(0)));
        put(&mut sim, 12, 1);
        put(&mut sim, 12, 0);
        for (bit_index, pin) in qa_through_qh.into_iter().enumerate() {
            assert_eq!(read(&sim, pin), bit((0xa5 >> bit_index) & 1));
        }
        put(&mut sim, 13, 1);
        assert!(
            qa_through_qh
                .iter()
                .all(|&pin| read(&sim, pin) == Signal::Z)
        );
        assert_eq!(read(&sim, 9), bit(1));
        put(&mut sim, 10, 0);
        assert_eq!(read(&sim, 9), bit(0));
        put(&mut sim, 13, 0);
        assert_eq!(read(&sim, 15), bit(1));
        put(&mut sim, 12, 1);
        assert!(qa_through_qh.iter().all(|&pin| read(&sim, pin) == bit(0)));
        put(&mut sim, 10, 1);
        put(&mut sim, 12, 0);
        put(&mut sim, 14, 1);
        sim.set_source(inputs[&11], bit(1));
        sim.set_source(inputs[&12], bit(1));
        sim.settle();
        assert_eq!(read(&sim, 15), bit(0));
        put(&mut sim, 12, 0);
        put(&mut sim, 12, 1);
        assert_eq!(read(&sim, 15), bit(1));
    }
}

#[test]
fn serial_register_74594_clears_shift_and_output_independently() {
    let (circuit, inputs, outputs) = package_harness("74594");
    let parallel = [15, 1, 2, 3, 4, 5, 6, 7];
    for kernel in [
        sim::Kernel::FullScan,
        sim::Kernel::Dirty,
        sim::Kernel::Planned,
    ] {
        let mut sim = Simulator::with_kernel(&circuit, kernel);
        let put = |sim: &mut Simulator, pin, value| {
            sim.set_source(inputs[&pin], bit(value));
            sim.settle();
        };
        let read = |sim: &Simulator, pin| sim.at(outputs[&pin]);
        let word = |sim: &Simulator, expected: u64| {
            for (index, pin) in parallel.into_iter().enumerate() {
                assert_eq!(read(sim, pin), bit((expected >> index) & 1));
            }
        };
        put(&mut sim, 10, 1);
        put(&mut sim, 13, 1);
        for shift in (0..8).rev() {
            put(&mut sim, 14, (0x9a >> shift) & 1);
            put(&mut sim, 11, 1);
            put(&mut sim, 11, 0);
        }
        word(&sim, 0);
        put(&mut sim, 12, 1);
        put(&mut sim, 12, 0);
        word(&sim, 0x9a);
        put(&mut sim, 13, 0);
        word(&sim, 0);
        assert_eq!(read(&sim, 9), bit(1));
        put(&mut sim, 13, 1);
        put(&mut sim, 12, 1);
        word(&sim, 0x9a);
        put(&mut sim, 10, 0);
        assert_eq!(read(&sim, 9), bit(0));
        word(&sim, 0x9a);
        put(&mut sim, 12, 0);
        put(&mut sim, 12, 1);
        word(&sim, 0);
        put(&mut sim, 10, 1);
        put(&mut sim, 12, 0);
        put(&mut sim, 14, 1);
        sim.set_source(inputs[&11], bit(1));
        sim.set_source(inputs[&12], bit(1));
        sim.settle();
        word(&sim, 0);
        put(&mut sim, 12, 0);
        put(&mut sim, 12, 1);
        word(&sim, 1);
    }
}

#[test]
fn chip_catalog_is_portable_and_keeps_all_numbered_ports() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("chips.logicraft");
    for (index, chip) in chips::CATALOG.iter().enumerate() {
        let definition = chips::definition(index);
        let mut circuit = Circuit::default();
        let instance = subcircuit::component(definition.clone(), Point(500, 500));
        assert!(instance.module_chip());
        assert!(instance.module_usable());
        assert_eq!(definition.circuit.unsupported(), 0);
        let pins = instance.pins();
        assert_eq!(
            pins.iter()
                .map(|pin| pin.offset)
                .collect::<std::collections::HashSet<_>>()
                .len(),
            pins.len(),
            "{}",
            chip.number
        );
        assert_ne!(
            definition
                .ports
                .iter()
                .find(|p| p.name == "VCC")
                .unwrap()
                .number,
            definition
                .ports
                .iter()
                .find(|p| p.name == "GND")
                .unwrap()
                .number
        );
        circuit.nodes.push(instance);
        circuit.save(&file).unwrap();
        let local_copy = temp.path().join(format!("{}.dig", chip.number));
        std::fs::write(&local_copy, "A different local definition").unwrap();
        let reopened = import::load(&file).unwrap();
        assert_eq!(reopened.nodes, circuit.nodes);
        assert_eq!(reopened.unsupported(), 0);
    }
}

#[test]
fn screenshot_chips_follow_exhaustive_arithmetic_and_asynchronous_clear() {
    let (circuit, sources, outputs) = package_harness("7486");
    let mut sim = Simulator::new(&circuit);
    for a in 0..=1 {
        for b in 0..=1 {
            sim.set_source(sources[&1], bit(a));
            sim.set_source(sources[&2], bit(b));
            sim.settle();
            assert_eq!(sim.at(outputs[&3]), bit(a ^ b));
        }
    }

    let (circuit, sources, outputs) = package_harness("74283");
    let mut sim = Simulator::new(&circuit);
    for a in 0..16 {
        for b in 0..16 {
            for carry in 0..=1 {
                sim.set_source(sources[&7], bit(carry));
                for (i, (pa, pb)) in [5, 3, 14, 12].into_iter().zip([6, 2, 15, 11]).enumerate() {
                    sim.set_source(sources[&pa], bit((a >> i) & 1));
                    sim.set_source(sources[&pb], bit((b >> i) & 1));
                }
                sim.settle();
                for (i, pin) in [4, 1, 13, 10, 9].into_iter().enumerate() {
                    assert_eq!(sim.at(outputs[&pin]), bit(((a + b + carry) >> i) & 1));
                }
            }
        }
    }

    let (circuit, sources, outputs) = package_harness("74175");
    let mut sim = Simulator::new(&circuit);
    sim.set_source(sources[&1], bit(1));
    sim.set_source(sources[&4], bit(1));
    sim.settle();
    assert_eq!(sim.at(outputs[&2]), bit(0));
    sim.set_source(sources[&9], bit(1));
    sim.settle();
    assert_eq!(sim.at(outputs[&2]), bit(1));
    assert_eq!(sim.at(outputs[&3]), bit(0));
    assert_eq!(sim.at(outputs[&7]), bit(0));
    sim.set_source(sources[&1], bit(0));
    sim.settle();
    assert_eq!(sim.at(outputs[&2]), bit(0));
    assert_eq!(sim.at(outputs[&3]), bit(1));
    sim.set_source(sources[&1], bit(1));
    sim.settle();
    assert_eq!(sim.at(outputs[&2]), bit(0));
}

#[test]
fn custom_package_layout_survives_save_and_keeps_pin_identity_through_view_changes() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("Half.logicraft");
    let mut definition = Circuit::half_adder();
    definition.configure_chip(
        true,
        package::Package {
            width: 5,
            count: 12,
            spacing: 3,
        },
        &[(0, 1), (1, 5), (4, 12), (5, 8)],
    );
    definition.save(&file).unwrap();
    let module = import::module(&file).unwrap();
    let instance = subcircuit::component(module, Point(0, 0));
    assert_eq!(
        instance
            .pins()
            .iter()
            .map(|pin| pin.offset)
            .collect::<Vec<_>>(),
        [Point(0, 0), Point(0, 240), Point(120, 0), Point(120, 240)]
    );
    let mut circuit = Circuit {
        nodes: vec![
            instance.clone(),
            Node::new(Kind::Input, Point(-100, -200), "X"),
            Node::new(Kind::Input, Point(-100, 200), "Y"),
            Node::new(Kind::Output, Point(380, -200), "SUM"),
            Node::new(Kind::Output, Point(380, 200), "CARRY"),
        ],
        ..Circuit::default()
    };
    for (index, pin) in instance.pins().into_iter().enumerate() {
        circuit.wires.push(Wire(
            circuit.nodes[index + 1].pos,
            instance.transform(pin.offset),
        ));
    }
    let exercise = |circuit: &Circuit| {
        let mut sim = Simulator::new(circuit);
        sim.set_source(1, bit(1));
        sim.set_source(2, bit(1));
        sim.settle();
        assert_eq!(sim.at(circuit.nodes[3].pos), bit(0));
        assert_eq!(sim.at(circuit.nodes[4].pos), bit(1));
    };
    exercise(&circuit);
    let mut simple = instance.clone();
    simple.module_layout = Some(circuit::SymbolLayout::Simple);
    circuit.set_node(0, simple);
    exercise(&circuit);
    let mut tight = instance.clone();
    tight.chip_pin_spacing = Some(1);
    circuit.set_node(0, tight);
    assert_eq!(circuit.nodes[0].pins()[1].offset, Point(0, 80));
    exercise(&circuit);
    let saved = temp.path().join("Parent.logicraft");
    circuit.save(&saved).unwrap();
    let mut reopened = import::load(&saved).unwrap();
    assert_eq!(reopened.nodes[0].package().unwrap().spacing, 1);
    exercise(&reopened);
    reopened.set_node(0, instance);
    assert_eq!(reopened.nodes[0].package().unwrap().spacing, 3);
    exercise(&reopened);

    let mut raw = Circuit::half_adder();
    let mut xor = raw.nodes[2].clone();
    xor.chip_view = true;
    xor.chip_pin_spacing = Some(1);
    raw.set_node(2, xor);
    let restored = Circuit::from_json(&raw.to_json()).unwrap();
    assert!(restored.nodes[2].chip_view);
    assert_eq!(restored.nodes[2].pins()[1].offset, Point(0, 20));
    assert_eq!(Simulator::new(&restored).at(Point(380, 20)), bit(1));
}

#[test]
fn installed_74xx_xor_example_keeps_original_chip_pin_geometry() {
    let Some(folder) = std::env::var_os("DIGITAL_EXAMPLES") else {
        return;
    };
    let path = std::path::PathBuf::from(folder).join("74xx/74xx_xor.dig");
    let circuit = import::load(&path).unwrap();
    assert_eq!(circuit.unsupported(), 0);
    let inputs: Vec<_> = circuit
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.kind == Kind::Input)
        .map(|(i, _)| i)
        .collect();
    let output = circuit
        .nodes
        .iter()
        .find(|n| n.kind == Kind::Output)
        .unwrap()
        .pos;
    let mut sim = Simulator::new(&circuit);
    for a in 0..=1 {
        for b in 0..=1 {
            sim.set_source(inputs[0], bit(a));
            sim.set_source(inputs[1], bit(b));
            sim.settle();
            assert_eq!(sim.at(output), bit(a ^ b));
        }
    }
}

#[test]
fn catalog_decoder_mux_and_buffer_follow_their_enable_pins() {
    let (circuit, sources, outputs) = package_harness("74138");
    let mut sim = Simulator::new(&circuit);
    sim.set_source(sources[&6], bit(1));
    for address in 0..8 {
        for (i, pin) in [1, 2, 3].into_iter().enumerate() {
            sim.set_source(sources[&pin], bit((address >> i) & 1));
        }
        sim.settle();
        for (index, pin) in [15, 14, 13, 12, 11, 10, 9, 7].into_iter().enumerate() {
            assert_eq!(
                sim.at(outputs[&pin]),
                bit(u64::from(index != address as usize))
            );
        }
    }
    sim.set_source(sources[&4], bit(1));
    sim.settle();
    assert!(outputs.values().all(|&position| sim.at(position) == bit(1)));

    let (circuit, sources, outputs) = package_harness("74157");
    let mut sim = Simulator::new(&circuit);
    sim.set_source(sources[&3], bit(1));
    sim.set_source(sources[&1], bit(1));
    sim.settle();
    assert_eq!(sim.at(outputs[&4]), bit(1));
    sim.set_source(sources[&15], bit(1));
    sim.settle();
    assert_eq!(sim.at(outputs[&4]), bit(0));

    let (circuit, sources, outputs) = package_harness("74244");
    let mut sim = Simulator::new(&circuit);
    sim.set_source(sources[&2], bit(1));
    sim.set_source(sources[&11], bit(1));
    sim.settle();
    assert_eq!(sim.at(outputs[&18]), bit(1));
    assert_eq!(sim.at(outputs[&9]), bit(1));
    sim.set_source(sources[&19], bit(1));
    sim.settle();
    assert_eq!(sim.at(outputs[&18]), bit(1));
    assert_eq!(sim.at(outputs[&9]), Signal::Z);
}

#[test]
fn bus_transceivers_route_all_channels_and_release_when_disabled() {
    for (part, inverted) in [("74245", 0), ("74640", 1)] {
        let (circuit, inputs, pins) = package_harness(part);
        let file = tempfile::tempdir().unwrap();
        let path = file.path().join("Bus.logicraft");
        circuit.save(&path).unwrap();
        let circuit = import::load(&path).unwrap();
        let device = circuit.nodes.last().unwrap();
        let module = device.module.as_ref().unwrap();
        assert_eq!(module.ports.iter().filter(|p| p.bidirectional).count(), 16);
        assert_eq!(device.pins().len(), 20);
        assert_eq!(circuit.unsupported(), 0);
        let mut sim = Simulator::new(&circuit);
        assert!(pins.values().all(|&point| sim.at(point) == Signal::Z));

        sim.set_source(inputs[&1], bit(1));
        for channel in 1..=8 {
            sim.set_source(inputs[&(channel + 1)], bit(u64::from(channel % 2)));
        }
        sim.settle();
        for channel in 1..=8 {
            assert_eq!(
                sim.at(pins[&(19 - channel)]),
                bit(u64::from(channel % 2) ^ inverted)
            );
        }

        sim.set_source(inputs[&18], bit(inverted));
        sim.settle();
        assert_eq!(sim.at(pins[&18]), Signal::Conflict);
        sim.set_source(inputs[&19], bit(1));
        sim.settle();
        assert_eq!(sim.at(pins[&18]), bit(inverted));
        assert_eq!(sim.at(pins[&11]), Signal::Z);

        for channel in 1..=8 {
            sim.set_source(inputs[&(channel + 1)], Signal::Z);
            sim.set_source(inputs[&(19 - channel)], bit(u64::from(channel % 2)));
        }
        sim.set_source(inputs[&1], bit(0));
        sim.set_source(inputs[&19], bit(0));
        sim.settle();
        for channel in 1..=8 {
            assert_eq!(
                sim.at(pins[&(channel + 1)]),
                bit(u64::from(channel % 2) ^ inverted)
            );
        }

        for channel in 1..=8 {
            sim.set_source(inputs[&(19 - channel)], Signal::Z);
        }
        sim.set_source(inputs[&1], bit(1));
        sim.settle();
        assert!(pins.values().all(|&point| sim.at(point) == Signal::Z));
        assert!(!sim.oscillating);
    }
}

#[test]
fn custom_inout_pins_link_to_the_same_net_in_both_directions() {
    let files = tempfile::tempdir().unwrap();
    let child = files.path().join("Link.logicraft");
    let mut definition = Circuit::default();
    for (name, pos, number) in [("A", Point(0, 0), 1), ("B", Point(60, 0), 4)] {
        let mut pin = Node::new(Kind::Input, pos, name);
        pin.pin_number = Some(number);
        pin.bidirectional = Some(true);
        pin.high_z = true;
        pin.three_state = true;
        definition.nodes.push(pin);
    }
    definition.wires.push(Wire(Point(0, 0), Point(60, 0)));
    definition.save(&child).unwrap();
    let module = import::module(&child).unwrap();
    assert!(module.ports.iter().all(|p| p.bidirectional));
    let instance = subcircuit::component(module, Point(0, 0));
    let mut circuit = Circuit::default();
    let mut points = Vec::new();
    for pin in instance.pins() {
        let point = instance.transform(pin.offset);
        let mut source = Node::new(Kind::Input, point, pin.name);
        source.high_z = true;
        circuit.nodes.push(source);
        points.push(point);
    }
    circuit.nodes.push(instance);
    let mut sim = Simulator::new(&circuit);
    sim.set_source(0, bit(1));
    sim.settle();
    assert_eq!(sim.at(points[1]), bit(1));
    sim.set_source(0, Signal::Z);
    sim.set_source(1, bit(0));
    sim.settle();
    assert_eq!(sim.at(points[0]), bit(0));
}

#[test]
fn original_74245_definition_exposes_legacy_bus_inputs_as_inout() {
    let Some(examples) = std::env::var_os("DIGITAL_EXAMPLES") else {
        return;
    };
    let path = std::path::Path::new(&examples).join("../lib/DIL Chips/74xx/driver/74245.dig");
    let module = import::module(&path).unwrap();
    assert!(module.chip_default);
    assert_eq!(module.ports.iter().filter(|p| p.bidirectional).count(), 16);
    assert!(
        !module
            .ports
            .iter()
            .find(|p| p.name == "DIR")
            .unwrap()
            .bidirectional
    );
}
