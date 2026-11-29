use crate::format::CircuitDocument as _;
use super::{Kernel, Simulator, bits};
use crate::circuit::{Circuit, Kind, Node, Point, Signal, Wire};
use crate::rom::RomImage;
use std::sync::Arc;

const KERNELS: [Kernel; 3] = [Kernel::FullScan, Kernel::Dirty, Kernel::Planned];

/// Wire each input independently so a misplaced pin also fails the test.
fn fixture(dut: Node, input_values: &[u64]) -> Circuit {
    let mut circuit = Circuit::default();
    let pins = dut.pins();
    let inputs = pins.iter().take_while(|pin| !pin.output);
    for (index, (pin, &value)) in inputs.zip(input_values).enumerate() {
        let pos = Point(-160, (index as i32 + 1) * -40);
        let mut source = Node::new(Kind::Input, pos, "");
        source.bits = pin.bits.unwrap_or(1);
        source.initial = value;
        circuit.nodes.push(source);
        circuit.wires.push(Wire(pos, dut.transform(pin.offset)));
    }
    circuit.nodes.push(dut);
    circuit
}

fn start(kind: Kind, values: &[u64], kernel: Kernel) -> (Circuit, Simulator, Vec<Point>) {
    let mut node = Node::new(kind, Point(0, 0), "");
    node.bits = if kind.initial_storage_value() { 1 } else { 8 };
    let pins = node
        .positioned_pins()
        .filter_map(|(pin, point)| pin.output.then_some(point))
        .collect();
    let circuit = fixture(node, values);
    let sim = Simulator::with_kernel(&circuit, kernel);
    (circuit, sim, pins)
}

#[test]
fn block_ram_reads_before_write_and_holds_between_edges() {
    for kernel in KERNELS {
        let (_, mut sim, q) = start(Kind::RamBlock, &[2, 0x5a, 1, 0], kernel);
        sim.set_source(3, bits(1, 1));
        sim.settle();
        assert_eq!(sim.at(q[0]), bits(0, 8));
        assert_eq!(sim.register_words(0, 4).unwrap().get(2), bits(0x5a, 8));
        sim.set_source(2, bits(0, 1));
        sim.set_source(3, bits(0, 1));
        sim.settle();
        assert_eq!(sim.at(q[0]), bits(0, 8));
        sim.set_source(3, bits(1, 1));
        sim.settle();
        assert_eq!(sim.at(q[0]), bits(0x5a, 8));
    }
}

#[test]
fn independent_ram_ports_and_tristate_read_controls() {
    for kernel in KERNELS {
        let (_, mut sim, q) = start(Kind::RamDualAccess, &[1, 0, 0, 1, 0xa5, 1], kernel);
        assert_eq!(sim.at(q[0]), Signal::Z);
        sim.set_source(1, bits(1, 1));
        sim.settle();
        assert_eq!(sim.at(q[0]), Signal::Z);
        assert_eq!(sim.at(q[1]), bits(0xa5, 8));
        sim.set_source(2, bits(1, 1));
        sim.set_source(5, bits(2, 2));
        sim.settle();
        assert_eq!(sim.at(q[0]), bits(0xa5, 8));
        assert_eq!(sim.at(q[1]), bits(0, 8));

        let (_, mut sim, q) = start(Kind::RamDual, &[1, 0x5a, 1, 0, 1], kernel);
        sim.set_source(3, bits(1, 1));
        sim.settle();
        assert_eq!(sim.at(q[0]), bits(0x5a, 8));
        sim.set_source(4, bits(0, 1));
        sim.settle();
        assert_eq!(sim.at(q[0]), Signal::Z);

        let (_, mut sim, q) = start(Kind::RamAsync, &[1, 0x3c, 1], kernel);
        assert_eq!(sim.at(q[0]), bits(0x3c, 8));
        sim.set_source(1, bits(0xc3, 8));
        sim.settle();
        assert_eq!(sim.at(q[0]), bits(0xc3, 8));
    }
}

#[test]
fn shared_ram_bus_can_write_then_read_on_the_same_terminal() {
    for kernel in KERNELS {
        for kind in [Kind::RamSingle, Kind::RamSelected] {
            let mut node = Node::new(kind, Point(0, 0), "");
            node.bits = 8;
            let data = node.positioned_pins().last().unwrap().1;
            let mut circuit = fixture(node, &[2, 1, 0, 0]);
            let source = Point(180, 0);
            let mut bus_driver = Node::new(Kind::Input, source, "");
            bus_driver.bits = 8;
            bus_driver.initial = 0xb6;
            circuit.nodes.push(bus_driver);
            circuit.wires.push(Wire(source, data));
            let mut sim = Simulator::with_kernel(&circuit, kernel);
            sim.set_source(2, bits(1, 1));
            sim.settle();
            assert_eq!(sim.register_words(0, 4).unwrap().get(2), bits(0xb6, 8));
            sim.set_source(2, bits(0, 1));
            sim.set_source(5, Signal::Z);
            sim.set_source(3, bits(1, 1));
            sim.settle();
            assert_eq!(sim.at(data), bits(0xb6, 8));
        }
    }
}

#[test]
fn eeprom_inverted_controls_write_to_the_address_latched_on_entry() {
    let mut node = Node::new(Kind::Eeprom, Point(0, 0), "");
    node.bits = 8;
    node.address_bits = 4;
    node.async_invert = 0b1111;
    let offsets: Vec<_> = node.pins().into_iter().map(|pin| pin.offset).collect();
    assert_eq!(
        offsets,
        [
            Point(0, 0),
            Point(0, 20),
            Point(0, 60),
            Point(0, 80),
            Point(60, 40)
        ]
    );

    let data = Point(60, 40);
    let mut circuit = fixture(node, &[0xd, 0, 1, 1]);
    let source = Point(180, 0);
    let mut driver = Node::new(Kind::Input, source, "");
    driver.bits = 8;
    driver.initial = 0xb6;
    circuit.nodes.push(driver);
    circuit.wires.push(Wire(source, data));

    for kernel in KERNELS {
        let mut sim = Simulator::with_kernel(&circuit, kernel);
        sim.set_source(2, bits(0, 1));
        sim.settle();
        sim.set_source(0, bits(0xc, 4));
        sim.settle();
        sim.set_source(2, bits(1, 1));
        sim.settle();
        let words = sim.register_words(0, 4).unwrap();
        assert_eq!(words.get(2), bits(0xb6, 8));
        assert_eq!(words.get(3), bits(0, 8));

        sim.set_source(5, Signal::Z);
        sim.set_source(0, bits(0xd, 4));
        sim.set_source(3, bits(0, 1));
        sim.settle();
        assert_eq!(sim.at(data), bits(0xb6, 8));
    }
}

#[test]
fn bus_transceiver_preserves_floating_lanes_in_both_directions() {
    let mut node = Node::new(Kind::BusTransceiver, Point(0, 0), "");
    node.bits = 4;
    let terminals: Vec<_> = node
        .positioned_pins()
        .filter_map(|(pin, point)| pin.output.then_some((point, pin.bits.unwrap())))
        .collect();
    let mut circuit = fixture(node, &[1]);
    for &(point, width) in &terminals {
        let mut source = Node::new(Kind::Input, point, "");
        source.bits = width;
        source.high_z = true;
        circuit.nodes.push(source);
    }
    let [bus, bit0, bit1, bit2, bit3] = std::array::from_fn(|index| terminals[index].0);
    for kernel in KERNELS {
        let mut sim = Simulator::with_kernel(&circuit, kernel);
        let partial = Signal::PartialBus {
            value: 1,
            driven: 0b1001,
            width: 4,
        };
        sim.set_source(2, partial);
        sim.settle();
        assert_eq!(
            [sim.at(bit0), sim.at(bit1), sim.at(bit2), sim.at(bit3)],
            [bits(1, 1), Signal::Z, Signal::Z, bits(0, 1)]
        );

        sim.set_source(0, bits(0, 1));
        sim.set_source(2, Signal::Z);
        sim.set_source(3, bits(1, 1));
        sim.set_source(6, bits(0, 1));
        sim.settle();
        assert_eq!(sim.at(bus), partial);
        sim.set_source(3, Signal::Unknown);
        sim.set_source(6, Signal::Conflict);
        sim.settle();
        assert_eq!(sim.at(bus), Signal::Conflict);
    }
}

#[test]
fn dual_rom_and_lookup_table_addressing() {
    let image = Arc::new(RomImage::from_text("a b c d").unwrap());
    for kernel in KERNELS {
        let mut node = Node::new(Kind::RomDual, Point(0, 0), "");
        node.rom = Some(image.clone());
        node.bits = 4;
        let circuit = fixture(node, &[3, 1, 1, 0]);
        let mut sim = Simulator::with_kernel(&circuit, kernel);
        assert_eq!(sim.at(Point(60, 0)), bits(0xd, 4));
        assert_eq!(sim.at(Point(60, 20)), Signal::Z);
        sim.set_source(3, bits(1, 1));
        sim.settle();
        assert_eq!(sim.at(Point(60, 20)), bits(0xb, 4));

        let mut node = Node::new(Kind::LookupTable, Point(0, 0), "");
        node.rom = Some(image.clone());
        node.bits = 4;
        let circuit = fixture(node, &[1, 0]);
        let sim = Simulator::with_kernel(&circuit, kernel);
        assert_eq!(sim.at(Point(60, 20)), bits(0xb, 4));
    }
}

#[test]
fn flip_flops_capture_on_edges_and_async_set_wins() {
    for kernel in KERNELS {
        let (_, mut sim, q) = start(Kind::JkAsync, &[0, 1, 0, 1, 0], kernel);
        assert_eq!(sim.at(q[0]), bits(0, 1));
        sim.set_source(2, bits(1, 1));
        sim.settle();
        assert_eq!(sim.at(q[0]), bits(1, 1));
        sim.set_source(4, bits(1, 1));
        sim.settle();
        assert_eq!(sim.at(q[0]), bits(0, 1));
        assert_eq!(sim.at(q[1]), bits(1, 1));
        sim.set_source(0, bits(1, 1));
        sim.settle();
        assert_eq!(sim.at(q[0]), bits(1, 1));

        let (_, mut sim, q) = start(Kind::SrFlipFlop, &[1, 0, 0], kernel);
        assert_eq!(sim.at(q[0]), bits(0, 1));
        sim.set_source(1, bits(1, 1));
        sim.settle();
        assert_eq!(sim.at(q[0]), bits(1, 1));
        sim.set_source(0, bits(0, 1));
        sim.set_source(2, bits(1, 1));
        sim.settle();
        assert_eq!(sim.at(q[0]), bits(1, 1));
    }
}

#[test]
fn seeded_random_matches_java_next_long() {
    for kernel in KERNELS {
        let mut node = Node::new(Kind::Prng, Point(0, 0), "");
        node.bits = 64;
        let circuit = fixture(node, &[0, 1, 1, 0]);
        let mut sim = Simulator::with_kernel(&circuit, kernel);
        sim.set_source(3, bits(1, 1));
        sim.settle();
        assert_eq!(sim.at(Point(60, 40)), bits(0xbb20_b45f_d4d9_5138, 64));
    }
}

#[test]
fn propagation_delay_keeps_propagating_when_the_net_has_yet_to_change() {
    for kernel in KERNELS {
        let mut node = Node::new(Kind::PropagationDelay, Point(0, 0), "");
        node.delay_cycles = 5;
        let circuit = fixture(node, &[0]);
        let mut sim = Simulator::with_kernel(&circuit, kernel);
        let q = Point(40, 0);
        assert_eq!(sim.at(q), bits(0, 1));
        sim.set_source(0, bits(1, 1));
        sim.settle();
        assert_eq!(sim.at(q), bits(1, 1));
        assert!(!sim.view.oscillating);
    }
}

#[test]
fn digital_diodes_pass_one_polarity_and_fuse_connects_both_ways() {
    for kernel in KERNELS {
        for (kind, pass, y) in [(Kind::DiodeForward, 1, 20), (Kind::DiodeBackward, 0, -20)] {
            let circuit = fixture(Node::new(kind, Point(0, 0), ""), &[pass]);
            let mut sim = Simulator::with_kernel(&circuit, kernel);
            assert_eq!(sim.at(Point(0, y)), bits(pass, 1));
            sim.set_source(0, bits(1 - pass, 1));
            sim.settle();
            assert_eq!(sim.at(Point(0, y)), Signal::Z);
        }
        let fuse = Node::new(Kind::Fuse, Point(0, 0), "");
        let mut circuit = Circuit::default();
        circuit.nodes.push(fuse);
        let mut source = Node::new(Kind::Input, Point(20, 0), "");
        source.initial = 1;
        circuit.nodes.push(source);
        let sim = Simulator::with_kernel(&circuit, kernel);
        assert_eq!(sim.at(Point(0, 0)), bits(1, 1));
        circuit.nodes[0].initial = 1;
        let sim = Simulator::with_kernel(&circuit, kernel);
        assert_eq!(sim.at(Point(0, 0)), Signal::Z);
    }
}

#[test]
fn imported_attributes_and_nondefault_pin_geometry_round_trip() {
    let xml = r#"<circuit><visualElements>
        <visualElement><elementName>LookUpTable</elementName><elementAttributes>
          <entry><string>Inputs</string><int>4</int></entry>
          <entry><string>Data</string><data>0,1,0,1</data></entry>
        </elementAttributes><pos x="0" y="0"/></visualElement>
        <visualElement><elementName>Delay</elementName><elementAttributes>
          <entry><string>delayTime</string><int>3</int></entry>
        </elementAttributes><pos x="0" y="0"/></visualElement>
        <visualElement><elementName>RAMSinglePortSel</elementName><elementAttributes>
          <entry><string>AddrBits</string><int>13</int></entry>
          <entry><string>inverterConfig</string><inverterConfig><string>CS</string><string>WE</string></inverterConfig></entry>
        </elementAttributes><pos x="0" y="0"/></visualElement>
        <visualElement><elementName>Reset</elementName><elementAttributes>
          <entry><string>invertOutput</string><boolean>false</boolean></entry>
        </elementAttributes><pos x="0" y="0"/></visualElement>
        </visualElements></circuit>"#;
    let circuit = crate::import::digital::from_xml(xml).unwrap();
    assert_eq!(circuit.unsupported(), 0);
    let lut: Vec<_> = circuit.nodes[0]
        .pins()
        .iter()
        .map(|pin| pin.offset)
        .collect();
    assert_eq!(
        lut,
        [
            Point(0, 0),
            Point(0, 20),
            Point(0, 60),
            Point(0, 80),
            Point(60, 40)
        ]
    );
    assert_eq!(circuit.nodes[1].delay_cycles, 3);
    assert_eq!(circuit.nodes[2].address_bits, 13);
    let select = circuit.nodes[2].pins()[1];
    assert!(select.inverted);
    assert_eq!(select.offset, Point(0, 20));
    assert!(!circuit.nodes[3].invert_output);
    let reopened = Circuit::from_json(&circuit.to_json()).unwrap();
    assert_eq!(circuit.nodes, reopened.nodes);
}

#[test]
fn pin_encoder_priority_and_signed_division_match_digital() {
    for kernel in KERNELS {
        let mut encoder = Node::new(Kind::PinPriorityEncoder, Point(0, 0), "");
        encoder.selector_bits = 2;
        let circuit = fixture(encoder, &[1, 0, 1, 0]);
        let circuit = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(circuit.nodes[4].selector_bits, 2);
        let mut sim = Simulator::with_kernel(&circuit, kernel);
        assert_eq!(sim.at(Point(80, 0)), bits(2, 2));
        sim.set_source(0, bits(0, 1));
        sim.set_source(2, bits(0, 1));
        sim.settle();
        assert_eq!(sim.at(Point(80, 0)), bits(0, 2));
        assert_eq!(sim.at(Point(80, 20)), bits(0, 1));

        let mut div = Node::new(Kind::DigitalDivide, Point(0, 0), "");
        div.signed = true;
        div.bits = 8;
        let circuit = fixture(div, &[(-7_i8) as u8 as u64, 3]);
        let mut sim = Simulator::with_kernel(&circuit, kernel);
        assert_eq!(sim.at(Point(60, 0)), bits((-3_i8) as u8 as u64, 8));
        assert_eq!(sim.at(Point(60, 20)), bits(2, 8));
        sim.set_source(1, bits(0, 8));
        sim.settle();
        assert_eq!(sim.at(Point(60, 0)), bits((-7_i8) as u8 as u64, 8));
        assert_eq!(sim.at(Point(60, 20)), bits(0, 8));
    }
}

#[test]
fn installed_digital_lookup_table_import_settles() {
    let Some(examples) = std::env::var_os("DIGITAL_EXAMPLES") else {
        return;
    };
    let original =
        crate::import::load(&std::path::Path::new(&examples).join("sequential/conway/cellLUT.dig"))
            .unwrap();
    assert_eq!(original.unsupported(), 0);
    let table = original
        .nodes
        .iter()
        .find(|node| node.kind == Kind::LookupTable)
        .unwrap();
    assert_eq!(table.address_bits, 11);
    assert_eq!(table.rom.as_ref().unwrap().len(), 2048);
    // Exercise the original table and circuit wiring with both input extremes.
    let mut sim = Simulator::with_kernel(&original, Kernel::Dirty);
    let (index, out) = original
        .nodes
        .iter()
        .enumerate()
        .find(|(_, node)| node.kind == Kind::Output)
        .unwrap();
    let input_indices: Vec<_> = original
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(index, node)| (node.kind == Kind::Input).then_some(index))
        .collect();
    assert!(!input_indices.is_empty());
    for value in 0..=1 {
        for &i in &input_indices {
            sim.set_source(i, bits(value, original.nodes[i].bits));
        }
        sim.settle();
        assert!(matches!(sim.read_node(index, out), Signal::Bits(..)));
    }
}

#[test]
fn startup_reset_asserts_then_releases_without_retriggering_on_edit() {
    for kernel in KERNELS {
        let mut reset = Node::new(Kind::StartupReset, Point(-260, 0), "");
        reset.invert_output = false;
        let shift = Node::new(Kind::JkAsync, Point(0, 0), "");
        let mut circuit = fixture(shift, &[0, 0, 0, 0, 0]);
        circuit.wires[0].0 = reset.pos;
        circuit.nodes.push(reset);
        let mut sim = Simulator::with_kernel(&circuit, kernel);
        assert_eq!(sim.at(Point(0, 0)), bits(0, 1));
        assert_eq!(sim.at(Point(60, 0)), bits(1, 1));
        sim.set_source(4, bits(1, 1));
        sim.settle();
        assert_eq!(sim.at(Point(60, 0)), bits(0, 1));
        sim.set_source(4, bits(0, 1));
        sim.settle();
        let mut after = circuit.clone();
        after
            .nodes
            .push(Node::new(Kind::Note, Point(500, 500), "edit"));
        sim = sim.after_edit(&circuit, &after);
        assert_eq!(sim.at(Point(60, 0)), bits(0, 1));
    }
}
