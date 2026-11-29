use logic_workbench::format::CircuitDocument as _;
use circuit::{Circuit, Kind, Node, Point, Signal, Wire};
use examples::Example;
use logic_workbench::{
    bus, chips, circuit, examples, import, keypad, matrix, package, rom, sim, subcircuit,
};
use sim::{Simulator, TruthTable};

fn bit(value: u64) -> Signal {
    Signal::Bits(value, 1)
}

#[test]
fn terminal_defaults_to_receive_only_and_retains_explicit_transmit() {
    let mut terminal = Node::new(Kind::Terminal, Point(0, 0), "");
    let pin_names = |node: &Node| {
        node.pins()
            .into_iter()
            .map(|pin| pin.name)
            .collect::<Vec<_>>()
    };
    assert_eq!(pin_names(&terminal), ["RX"]);

    terminal.terminal.tx = true;
    let circuit = empty_with(vec![terminal], vec![]);
    let saved = circuit.to_json();
    let reopened = Circuit::from_json(&saved).unwrap();
    assert_eq!(pin_names(&reopened.nodes[0]), ["RX", "TX"]);
    assert_eq!(Simulator::new(&reopened).at(Point(0, 20)), bit(1));
}

#[test]
fn button_modes_respect_polarity_and_the_final_sampling_edge() {
    use circuit::ButtonMode;
    let mut button = Node::new(Kind::Button, Point(0, 0), "");
    let circuit = empty_with(vec![button.clone()], vec![]);
    let mut sim = Simulator::new(&circuit);
    assert_eq!(sim.at(button.pos), bit(0));
    sim.press_button(0, true);
    sim.settle();
    assert_eq!(sim.at(button.pos), bit(1));
    sim.press_button(0, false);
    sim.settle();
    assert_eq!(sim.at(button.pos), bit(0));

    button.button.mode = ButtonMode::Toggle;
    button.button.active_low = true;
    let circuit = empty_with(vec![button.clone()], vec![]);
    let mut sim = Simulator::new(&circuit);
    for (press, level) in [(true, 0), (false, 0), (true, 1), (false, 1)] {
        sim.press_button(0, press);
        sim.settle();
        assert_eq!(sim.at(button.pos), bit(level));
    }

    let mut reset = Node::new(Kind::ResetButton, Point(0, 0), "Reset");
    assert!(reset.button.active_low);
    reset.button.mode = ButtonMode::Clocked;
    reset.button.cycles = 2;
    let clock = Node::new(Kind::Clock, Point(-100, 20), "Clock");
    let dff = Node::new(Kind::Dff, Point(160, 0), "");
    let circuit = empty_with(
        vec![reset, clock, dff],
        vec![
            Wire(Point(-100, 20), Point(-60, 20)),
            Wire(Point(-60, 20), Point(160, 20)),
            Wire(Point(0, 0), Point(160, 0)),
        ],
    );
    let reopened = Circuit::from_json(&circuit.to_json()).unwrap();
    assert_eq!(circuit.nodes, reopened.nodes);
    let mut sim = Simulator::new(&reopened);
    assert_eq!(sim.at(Point(0, 0)), bit(1));
    sim.press_button(0, true);
    sim.settle();
    sim.press_button(0, false);
    sim.settle();
    assert_eq!(sim.at(Point(0, 0)), bit(0));
    for (level, output, captured) in [(1, 0, 0), (0, 0, 0), (1, 1, 0), (0, 1, 0), (1, 1, 1)] {
        sim.set_source(1, bit(level));
        sim.settle();
        assert_eq!(sim.at(Point(0, 0)), bit(output));
        assert_eq!(sim.at(Point(220, 0)), bit(captured));
    }
}

#[test]
fn lcd_serial_and_ili9341_write_pixels_through_real_circuit_pins() {
    use matrix::MatrixProtocol;
    let fixture = |protocol, depth| {
        let mut lcd = Node::new(Kind::MatrixDisplay, Point(160, 0), "");
        lcd.matrix.width = 4;
        lcd.matrix.height = 3;
        lcd.matrix.depth = depth;
        lcd.matrix.protocol = protocol;
        let pins = lcd.pins();
        let mut nodes = vec![lcd];
        let mut wires = Vec::new();
        for (index, pin) in pins.into_iter().enumerate() {
            let mut input = Node::new(Kind::Input, pin.offset, pin.name);
            input.initial = u64::from(index == 2);
            nodes.push(input);
            wires.push(Wire(pin.offset, Point(160, pin.offset.1)));
        }
        let circuit = empty_with(nodes, wires);
        let reopened = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(reopened.nodes, circuit.nodes);
        Simulator::new(&reopened)
    };
    let set = |sim: &mut Simulator, index, value| {
        sim.set_source(index, bit(value));
        sim.settle();
    };
    let send = |sim: &mut Simulator, value: u32, width| {
        for shift in (0..width).rev() {
            set(sim, 2, u64::from((value >> shift) & 1));
            set(sim, 1, 1);
            set(sim, 1, 0);
        }
    };

    let mut serial = fixture(MatrixProtocol::Serial, 8);
    send(&mut serial, 0xe0, 8);
    assert!(serial.matrix_pixels(0, 0).is_none());
    set(&mut serial, 3, 0);
    send(&mut serial, 0xe0, 8);
    send(&mut serial, 0x03, 8);
    assert_eq!(
        &serial.matrix_pixels(0, 0).unwrap()[..3],
        &[0xff0000, 0xff, 0]
    );
    set(&mut serial, 3, 1);
    set(&mut serial, 3, 0);
    send(&mut serial, 0x1c, 8);
    assert_eq!(serial.matrix_pixels(0, 0).unwrap()[0], 0xff00);

    let mut spi = fixture(MatrixProtocol::Ili9341, 18);
    let spi_byte = |sim: &mut Simulator, dc, byte| {
        set(sim, 4, dc);
        set(sim, 3, 0);
        send(sim, byte, 8);
        set(sim, 3, 1);
    };
    let command = |sim: &mut Simulator, byte, payload: &[u32]| {
        spi_byte(sim, 0, byte);
        for &data in payload {
            spi_byte(sim, 1, data);
        }
    };
    command(&mut spi, 0x3a, &[0x55]);
    command(&mut spi, 0x2a, &[0, 1, 0, 2]);
    command(&mut spi, 0x2b, &[0, 1, 0, 1]);
    command(&mut spi, 0x2c, &[0xf8, 0, 0, 0x1f]);
    assert!(spi.matrix_pixels(0, 0).is_none());
    command(&mut spi, 0x11, &[]);
    command(&mut spi, 0x29, &[]);
    assert_eq!(
        &spi.matrix_pixels(0, 0).unwrap()[4..8],
        &[0, 0xff0000, 0xff, 0]
    );
    let snapshot = spi.signal_view();
    command(&mut spi, 0x3a, &[0x66]);
    command(&mut spi, 0x2c, &[0, 0xfc, 0]);
    assert_eq!(spi.matrix_pixels(0, 0).unwrap()[5], 0xff00);
    assert_eq!(snapshot.matrix_pixels(0, 0).unwrap()[5], 0xff0000);
    command(&mut spi, 0x28, &[]);
    assert!(spi.matrix_pixels(0, 0).is_none());
}

fn empty_with(nodes: Vec<Node>, wires: Vec<Wire>) -> Circuit {
    Circuit {
        nodes,
        wires,
        ..Circuit::default()
    }
}

#[test]
fn half_adder_enumerates_all_input_pairs() {
    let table = TruthTable::analyze(&Circuit::half_adder()).unwrap();
    assert_eq!(table.inputs, ["A", "B"]);
    assert_eq!(table.outputs, ["SUM", "CARRY"]);
    assert_eq!(
        table.rows,
        [
            (vec![bit(0), bit(0)], vec![bit(0), bit(0)]),
            (vec![bit(0), bit(1)], vec![bit(1), bit(0)]),
            (vec![bit(1), bit(0)], vec![bit(1), bit(0)]),
            (vec![bit(1), bit(1)], vec![bit(0), bit(1)]),
        ]
    );
}

#[test]
fn crossings_are_separate_until_a_wire_ends_there() {
    let low = Node::new(Kind::Input, Point(-40, 0), "A");
    let high = Node::new(Kind::Constant, Point(0, -40), "B");
    let mut circuit = empty_with(
        vec![low, high],
        vec![
            Wire(Point(-40, 0), Point(40, 0)),
            Wire(Point(0, -40), Point(0, 40)),
        ],
    );
    let sim = Simulator::new(&circuit);
    assert_eq!(sim.at(Point(40, 0)), bit(0));
    assert_eq!(sim.at(Point(0, 40)), bit(1));
    circuit.wire_path(&[Point(0, 0), Point(20, 20)]);
    let sim = Simulator::new(&circuit);
    assert_eq!(sim.at(Point(40, 0)), Signal::Conflict);
    assert_eq!(sim.at(Point(0, 40)), Signal::Conflict);
    assert_eq!(sim.conflicts(), 1);
}

#[test]
fn flip_flop_captures_only_on_rising_edges_and_edits_preserve_its_state() {
    let data = Node::new(Kind::Input, Point(-60, 0), "D");
    let clock = Node::new(Kind::Clock, Point(-60, 20), "C");
    let ff = Node::new(Kind::Dff, Point(0, 0), "FF");
    let mut circuit = empty_with(
        vec![data, clock, ff],
        vec![
            Wire(Point(-60, 0), Point(0, 0)),
            Wire(Point(-60, 20), Point(0, 20)),
        ],
    );
    let mut sim = Simulator::new(&circuit);
    let q = Point(60, 0);
    let q_inverse = Point(60, 40);
    assert_eq!(sim.at(q), bit(0));
    sim.set_source(0, bit(1));
    sim.settle();
    assert_eq!(sim.at(q), bit(0));
    sim.set_source(1, bit(1));
    sim.settle();
    assert_eq!(sim.at(q), bit(1));
    assert_eq!(sim.at(q_inverse), bit(0));

    let before = circuit.clone();
    circuit
        .nodes
        .insert(0, Node::new(Kind::Note, Point(80, 80), "Untimed"));
    sim = sim.after_edit(&before, &circuit);
    assert_eq!(sim.at(q), bit(1));
    sim.set_source(1, bit(0));
    sim.settle();
    assert_eq!(sim.at(q), bit(1));
    sim.set_source(2, bit(0));
    sim.settle();
    assert_eq!(sim.at(q), bit(1));
    sim.set_source(2, bit(1));
    sim.settle();
    assert_eq!(sim.at(q), bit(0));
    assert_eq!(sim.at(q_inverse), bit(1));
}

#[test]
fn wide_buses_invert_at_full_width_and_report_width_mismatches() {
    let mut c = Node::new(Kind::Constant, Point(-40, 0), "Input");
    c.bits = 64;
    c.initial = 1u64 << 63;
    let mut gate = Node::new(Kind::Not, Point(0, 0), "INV");
    gate.bits = 64;
    let mut output = Node::new(Kind::Output, Point(80, 0), "Out");
    output.bits = 64;
    let mut circuit = empty_with(
        vec![c, gate, output],
        vec![
            Wire(Point(-40, 0), Point(0, 0)),
            Wire(Point(40, 0), Point(80, 0)),
        ],
    );
    assert_eq!(
        Simulator::new(&circuit).at(Point(80, 0)),
        Signal::Bits(i64::MAX as u64, 64)
    );
    circuit.nodes[2].bits = 63;
    assert_eq!(Simulator::new(&circuit).at(Point(80, 0)), Signal::Conflict);
}

#[test]
fn rotation_moves_pin_connections_and_survives_saving() {
    let mut circuit = Circuit::half_adder();
    let old = circuit.nodes[2].pos;
    circuit.move_node(2, old, 1);
    assert_eq!(Simulator::new(&circuit).at(Point(380, 20)), bit(1));
    assert_eq!(
        Circuit::from_json(&circuit.to_json()).unwrap().nodes,
        circuit.nodes
    );
}

#[test]
fn an_unsupported_component_is_reported_and_kept_as_a_placeholder() {
    let (circuit, report) = import::digital::parse(
        r#"
        <circuit><version>1</version><attributes/><visualElements>
        <visualElement><elementName>ExternalUnsupported</elementName><elementAttributes>
        <entry><string>Label</string><string>A &amp; B</string></entry>
        <entry><string>Bits</string><int>32</int></entry>
        <entry><string>Data</string><data>00,01</data></entry>
        </elementAttributes><pos x="-20" y="20"/></visualElement>
        </visualElements><wires/><measurementOrdering/></circuit>
    "#,
    )
    .unwrap();
    assert_eq!(circuit.unsupported(), 1);
    assert_eq!(circuit.nodes[0].name(), "ExternalUnsupported");
    assert_eq!(circuit.nodes[0].label, "A & B");
    assert_eq!(
        report.lines(),
        [
            "Dropped “Bits” on ExternalUnsupported.",
            "Dropped “Data” on ExternalUnsupported.",
            "Unsupported component ExternalUnsupported.",
        ]
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("project.logicraft");
    circuit.save(&path).unwrap();
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains(r#""kind": "other""#) && saved.contains("ExternalUnsupported"));
    assert_eq!(import::load(&path).unwrap(), circuit);
}

#[test]
fn shipped_combinational_examples_agree_with_arithmetic() {
    let Some(folder) = std::env::var_os("DIGITAL_EXAMPLES") else {
        return;
    };
    let folder = std::path::PathBuf::from(folder).join("combinatorial");
    for (file, expected_inputs) in [
        ("HalfAdder.dig", 2),
        ("FullAdder.dig", 3),
        ("FullAdderNaive.dig", 3),
        ("Xor2.dig", 2),
    ] {
        let circuit = import::load(&folder.join(file)).unwrap();
        let restored = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(restored, circuit, "{file} round trip");
        let table = TruthTable::analyze(&restored).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert_eq!(table.inputs.len(), expected_inputs, "{file}");
        for (input, output) in &table.rows {
            let sum: u64 = input.iter().map(|s| u64::from(*s == bit(1))).sum();
            for (name, value) in table.outputs.iter().zip(output) {
                let expected = if name.starts_with('C') {
                    u64::from(sum >= 2)
                } else {
                    sum % 2
                };
                assert_eq!(*value, bit(expected), "{file} {name} with {input:?}");
            }
        }
    }
}

#[test]
fn single_bit_clicks_follow_the_original_high_impedance_cycles() {
    let mut node = Node::new(Kind::Input, Point(0, 0), "A");
    assert_eq!(node.next_single_bit_value(bit(0)), bit(1));
    assert_eq!(node.next_single_bit_value(bit(1)), bit(0));
    node.three_state = true;
    assert_eq!(node.next_single_bit_value(bit(0)), bit(1));
    assert_eq!(node.next_single_bit_value(bit(1)), Signal::Z);
    assert_eq!(node.next_single_bit_value(Signal::Z), bit(0));
    node.avoid_active_low = true;
    assert_eq!(node.next_single_bit_value(Signal::Z), bit(1));

    node.high_z = true;
    let circuit = empty_with(vec![node], vec![]);
    let restored = Circuit::from_json(&circuit.to_json()).unwrap();
    assert_eq!(restored.nodes, circuit.nodes);
    assert_eq!(Simulator::new(&restored).source_value(0), Signal::Z);
}

#[test]
fn arithmetic_wraps_at_the_bus_width_and_reports_carry_or_borrow() {
    for kind in [Kind::Add, Kind::Subtract] {
        for width in [1, 4, 64] {
            let mut arithmetic = Node::new(kind, Point(0, 0), "");
            arithmetic.bits = width;
            let sources = arithmetic.pins().into_iter().take(3).map(|pin| {
                let mut source = Node::new(Kind::Input, pin.offset, "");
                source.bits = pin.bits.unwrap();
                source
            });
            let nodes = sources.chain([arithmetic.clone()]).collect();
            let circuit = empty_with(nodes, vec![]);
            let mut sim = Simulator::new(&circuit);
            let max = circuit::mask(width);
            for (a, b, input) in [
                (0, max, 1),
                (max, 0, 1),
                (max, max, 1),
                (0, 0, 0),
                (1, 0, 0),
            ] {
                sim.set_source(0, Signal::Bits(a, width));
                sim.set_source(1, Signal::Bits(b, width));
                sim.set_source(2, bit(input));
                sim.settle();
                let full = if kind == Kind::Add {
                    i128::from(a) + i128::from(b) + i128::from(input)
                } else {
                    i128::from(a) - i128::from(b) - i128::from(input)
                };
                let overflow = full < 0 || full > i128::from(max);
                assert_eq!(sim.at(Point(60, 0)), Signal::Bits(full as u64 & max, width));
                assert_eq!(sim.at(Point(60, 20)), bit(u64::from(overflow)));
            }
        }
    }
}

#[test]
fn demultiplexer_restores_outputs_after_the_selector_moves() {
    let mut demux = Node::new(Kind::Demux, Point(0, 0), "");
    demux.bits = 8;
    demux.selector_bits = 8;
    demux.flip_selector = true;
    demux.initial = 42;
    let make_source = |i| {
        let pin: circuit::Pin = demux.pins()[i];
        let mut node = Node::new(Kind::Input, pin.offset, "");
        node.bits = pin.bits.unwrap();
        node
    };
    let circuit = empty_with(vec![make_source(0), make_source(1), demux], vec![]);
    assert_eq!(
        Circuit::from_json(&circuit.to_json()).unwrap().nodes,
        circuit.nodes
    );
    let mut sim = Simulator::new(&circuit);
    sim.set_source(0, Signal::Bits(255, 8));
    sim.set_source(1, Signal::Bits(198, 8));
    sim.settle();
    assert_eq!(sim.at(Point(40, 255 * 20)), Signal::Bits(198, 8));
    sim.set_source(0, Signal::Bits(0, 8));
    sim.settle();
    assert_eq!(sim.at(Point(40, 0)), Signal::Bits(198, 8));
    assert_eq!(sim.at(Point(40, 255 * 20)), Signal::Bits(42, 8));
}

#[test]
fn selector_layout_changes_keep_connected_wires_on_their_pins() {
    let mut mux = Node::new(Kind::Mux, Point(0, 0), "");
    let mut circuit = empty_with(
        vec![mux.clone()],
        vec![
            Wire(Point(0, 40), Point(-100, 40)),
            Wire(Point(20, 40), Point(20, 100)),
            Wire(Point(40, 20), Point(100, 20)),
        ],
    );
    mux.selector_bits = 2;
    mux.flip_selector = true;
    circuit.set_node(0, mux);
    assert_eq!(
        circuit.wires,
        [
            Wire(Point(0, 20), Point(-100, 40)),
            Wire(Point(20, 0), Point(20, 100)),
            Wire(Point(40, 40), Point(100, 20)),
        ]
    );
}

#[test]
fn shipped_register_bank_selects_writes_and_keeps_other_registers() {
    let Some(folder) = std::env::var_os("DIGITAL_EXAMPLES") else {
        return;
    };
    for file in [
        "processor/core/Register.dig",
        "processor/core/RegisterOpt.dig",
    ] {
        let path = std::path::Path::new(&folder).join(file);
        let loaded = import::load(&path).unwrap();
        let circuit = Circuit::from_json(&loaded.to_json()).unwrap();
        assert_eq!(circuit.unsupported(), 0);
        let index = |name: &str| circuit.nodes.iter().position(|n| n.label == name).unwrap();
        let (clock, dest, src, data, enable) = (
            index("C"),
            index("dest"),
            index("src"),
            index("WD"),
            index("WE"),
        );
        let (dest_out, src_out) = (index("Rdest"), index("Rsrc"));
        let read = |sim: &Simulator, i| sim.read_node(i, &circuit.nodes[i]);
        let mut sim = Simulator::new(&circuit);

        for (address, word) in [(3, 0x1234), (15, 0xABCD)] {
            sim.set_source(clock, bit(0));
            sim.set_source(enable, bit(1));
            sim.set_source(dest, Signal::Bits(address, 4));
            sim.set_source(data, Signal::Bits(word, 16));
            sim.settle();
            assert_eq!(read(&sim, dest_out), Signal::Bits(0, 16));
            sim.set_source(clock, bit(1));
            sim.settle();
            assert_eq!(read(&sim, dest_out), Signal::Bits(word, 16));
        }

        sim.set_source(src, Signal::Bits(3, 4));
        sim.set_source(enable, bit(0));
        sim.set_source(data, Signal::Bits(0, 16));
        sim.set_source(clock, bit(0));
        sim.settle();
        sim.set_source(clock, bit(1));
        sim.settle();
        assert_eq!(read(&sim, dest_out), Signal::Bits(0xABCD, 16));
        assert_eq!(read(&sim, src_out), Signal::Bits(0x1234, 16));
    }
}

#[test]
fn delayed_buffer_keeps_pending_samples_until_reconfigured() {
    let mut before = Example::ClockedDelay.circuit();
    before.nodes[0].delay_cycles = 1;
    let mut sim = Simulator::new(&before);
    let clock = before
        .nodes
        .iter()
        .position(|node| node.kind == Kind::Clock)
        .unwrap();
    let output = before
        .nodes
        .iter()
        .find(|node| node.kind == Kind::Output)
        .unwrap()
        .pos;
    let set_clock = |sim: &mut Simulator, value| {
        sim.set_source(clock, bit(value));
        sim.settle();
    };

    set_clock(&mut sim, 1);
    assert_eq!(sim.at(output), Signal::Bits(0, 4));
    let mut after = before.clone();
    after.nodes[0].label = "Pipeline".into();
    let mut sim = sim.after_edit(&before, &after);
    set_clock(&mut sim, 0);
    set_clock(&mut sim, 1);
    assert_eq!(sim.at(output), Signal::Bits(9, 4));

    let mut reconfigured = after.clone();
    reconfigured.nodes[0].delay_cycles = 2;
    let mut sim = sim.after_edit(&after, &reconfigured);
    assert_eq!(sim.at(output), Signal::Bits(0, 4));
    for expected in [0, 0, 9] {
        set_clock(&mut sim, 0);
        set_clock(&mut sim, 1);
        assert_eq!(sim.at(output), Signal::Bits(expected, 4));
    }
}

#[test]
fn built_in_examples_round_trip_and_react_to_inputs() {
    for &example in Example::GROUPS.iter().flat_map(|(_, examples)| *examples) {
        let original = example.circuit();
        let circuit = Circuit::from_json(&original.to_json()).unwrap();
        assert_eq!(circuit.nodes, original.nodes, "{example:?}");
        assert_eq!(circuit.wires, original.wires, "{example:?}");
        assert_eq!(circuit.unsupported(), 0);

        let index = |name| {
            circuit
                .nodes
                .iter()
                .position(|node| node.label == name)
                .unwrap()
        };
        let put = |sim: &mut Simulator, name, value| {
            let i = index(name);
            sim.set_source(i, Signal::Bits(value, circuit.nodes[i].bits));
            sim.settle();
        };
        let read = |sim: &Simulator, name| {
            let i = index(name);
            sim.read_node(i, &circuit.nodes[i])
        };
        let mut sim = Simulator::new(&circuit);
        let bus = |n| Signal::Bits(n, 4);

        match example {
            Example::HalfAdder => {
                assert_eq!(read(&sim, "SUM"), bit(1));
                put(&mut sim, "B", 1);
                assert_eq!(read(&sim, "SUM"), bit(0));
                assert_eq!(read(&sim, "CARRY"), bit(1));
            }
            Example::BusAdder => {
                assert_eq!(read(&sim, "SUM"), bus(0));
                assert_eq!(read(&sim, "CARRY"), bit(1));
                put(&mut sim, "B", 3);
                put(&mut sim, "CIN", 1);
                assert_eq!(read(&sim, "SUM"), bus(13));
                assert_eq!(read(&sim, "CARRY"), bit(0));
            }
            Example::Router => {
                assert_eq!(read(&sim, "LEFT"), bus(12));
                assert_eq!(read(&sim, "RIGHT"), bus(0));
                put(&mut sim, "PICK", 0);
                put(&mut sim, "SEND", 1);
                assert_eq!(read(&sim, "LEFT"), bus(0));
                assert_eq!(read(&sim, "RIGHT"), bus(3));
            }
            Example::Register => {
                assert_eq!(read(&sim, "Q"), bus(0));
                put(&mut sim, "CLK", 1);
                assert_eq!(read(&sim, "Q"), bus(5));
                put(&mut sim, "DATA", 8);
                put(&mut sim, "EN", 0);
                put(&mut sim, "CLK", 0);
                put(&mut sim, "CLK", 1);
                assert_eq!(read(&sim, "Q"), bus(5));
            }
            Example::BusSwap => {
                assert_eq!(read(&sim, "OUT"), Signal::Bits(0x3A, 8));
                for data in 0..=u8::MAX {
                    put(&mut sim, "DATA", u64::from(data));
                    assert_eq!(
                        read(&sim, "OUT"),
                        Signal::Bits(u64::from(data.rotate_left(4)), 8)
                    );
                }
            }
            Example::TunnelDisplay => {
                let display = circuit
                    .nodes
                    .iter()
                    .find(|node| node.kind == Kind::HexDisplay)
                    .unwrap();
                let pins = display.pins();
                let lit = |sim: &Simulator| {
                    display
                        .display
                        .lit(display.kind, |i| sim.at(display.transform(pins[i].offset)))
                };
                assert_eq!(lit(&sim), (0x77, true));
                put(&mut sim, "HEX", 2);
                put(&mut sim, "DOT", 0);
                assert_eq!(lit(&sim), (0x5B, false));
            }
            Example::ClockedRom => {
                let digit = |sim: &Simulator| sim.at(Point(540, 20));
                assert_eq!(digit(&sim), bus(12));
                for value in [10, 15, 14, 12] {
                    put(&mut sim, "CLK", 1);
                    assert_eq!(digit(&sim), bus(value));
                    put(&mut sim, "CLK", 0);
                    assert_eq!(digit(&sim), bus(value));
                }
                put(&mut sim, "READ", 0);
                assert_eq!(digit(&sim), Signal::Z);
            }
            Example::Nand | Example::Equality | Example::Inverter => {
                assert_eq!(read(&sim, "OUT"), bit(u64::from(example == Example::Nand)));
                if example == Example::Inverter {
                    put(&mut sim, "IN", 0);
                    assert_eq!(read(&sim, "OUT"), bit(1));
                } else {
                    put(&mut sim, "B", 1);
                    assert_eq!(
                        read(&sim, "OUT"),
                        bit(u64::from(example == Example::Equality))
                    );
                }
            }
            Example::Subtractor => {
                assert_eq!(read(&sim, "DIFF"), bus(14));
                assert_eq!(read(&sim, "BOUT"), bit(1));
                put(&mut sim, "A", 8);
                assert_eq!(read(&sim, "DIFF"), bus(3));
            }
            Example::Multiplier => {
                assert_eq!(read(&sim, "PRODUCT"), Signal::Bits(63, 8));
                put(&mut sim, "A", 15);
                assert_eq!(read(&sim, "PRODUCT"), Signal::Bits(105, 8));
            }
            Example::SignedCompare => {
                assert_eq!(read(&sim, "LESS"), bit(1));
                put(&mut sim, "A", 2);
                assert_eq!(read(&sim, "EQUAL"), bit(1));
            }
            Example::Negate => {
                assert_eq!(read(&sim, "OUT"), Signal::Bits(251, 8));
                put(&mut sim, "IN", 128);
                assert_eq!(read(&sim, "OUT"), Signal::Bits(128, 8));
            }
            Example::CountOnes => {
                assert_eq!(read(&sim, "ONES"), bus(5));
                put(&mut sim, "DATA", 255);
                assert_eq!(read(&sim, "ONES"), bus(8));
            }
            Example::SignExtend => {
                assert_eq!(read(&sim, "OUT"), Signal::Bits(249, 8));
                put(&mut sim, "DATA", 7);
                assert_eq!(read(&sim, "OUT"), Signal::Bits(7, 8));
            }
            Example::LogicalShift | Example::ArithmeticShift | Example::RotateBits => {
                let result = match example {
                    Example::LogicalShift => 0x44,
                    Example::ArithmeticShift => 0xE4,
                    _ => 0x64,
                };
                assert_eq!(read(&sim, "OUT"), Signal::Bits(result, 8));
                put(&mut sim, "AMOUNT", 8);
                let overshift = match example {
                    Example::LogicalShift => 0,
                    Example::ArithmeticShift => 0xff,
                    _ => 0x91,
                };
                assert_eq!(read(&sim, "OUT"), Signal::Bits(overshift, 8));
            }
            Example::BitSelector => {
                assert_eq!(read(&sim, "BIT"), bit(1));
                put(&mut sim, "INDEX", 0);
                assert_eq!(read(&sim, "BIT"), bit(0));
            }
            Example::Decoder => {
                assert_eq!(read(&sim, "Y2"), bit(1));
                put(&mut sim, "INDEX", 3);
                assert_eq!(read(&sim, "Y2"), bit(0));
                assert_eq!(read(&sim, "Y3"), bit(1));
            }
            Example::TriState => {
                assert_eq!(read(&sim, "BUS"), bus(10));
                put(&mut sim, "EN", 0);
                assert_eq!(read(&sim, "BUS"), Signal::Z);
            }
            Example::PulledBus => {
                assert_eq!(read(&sim, "OUT"), bus(15));
                put(&mut sim, "EN", 1);
                assert_eq!(read(&sim, "OUT"), bus(5));
                put(&mut sim, "EN", 0);
                assert_eq!(read(&sim, "OUT"), bus(15));
            }
            Example::LiveRegisterBank => {
                let word = |value| Signal::Bits(value, 8);
                assert_eq!(read(&sim, "OUT A"), word(0));
                put(&mut sim, "CLK", 1);
                assert_eq!(read(&sim, "OUT A"), word(0x25));
                assert_eq!(read(&sim, "OUT B"), word(0));
                put(&mut sim, "READ B", 1);
                assert_eq!(read(&sim, "OUT B"), word(0x25));
                put(&mut sim, "DATA", 0xa5);
                assert_eq!(read(&sim, "OUT A"), word(0x25));
                put(&mut sim, "CLK", 0);
                put(&mut sim, "CLK", 1);
                assert_eq!(read(&sim, "OUT A"), word(0xa5));
                let words = sim.register_words(0, 0).unwrap();
                assert_eq!(words.len(), 4);
                assert_eq!(words.last_write, Some(1));
                assert_eq!(words.get(1), word(0xa5));
            }
            Example::PwmTone => {
                assert_eq!(circuit.nodes[index("PWM")].duty, 35);
                assert_eq!(circuit.nodes[index("SPEAKER")].volume, 25);
                assert_eq!(circuit.nodes[index("SPEAKER")].speaker_buffer_ms, 80);
                assert_eq!(read(&sim, "SPEAKER"), bit(0));
                put(&mut sim, "PWM", 1);
                assert_eq!(read(&sim, "SPEAKER"), bit(1));
            }
            Example::TelephoneKeypad => {
                assert_eq!(circuit.nodes[0].keypad_mode, keypad::KeypadMode::Tone);
                assert_eq!(sim.speaker_taps().len(), 1);
                assert_eq!(sim.at(Point(240, 0)), bit(0));
            }
            Example::PixelPainter => {
                assert!(sim.matrix_pixels(0, 0).is_none());
                put(&mut sim, "CLK", 1);
                assert_eq!(sim.matrix_pixels(0, 0).unwrap()[2 * 8 + 3], 0x00ff00);
                put(&mut sim, "COLOR", 0xe0);
                assert_eq!(sim.matrix_pixels(0, 0).unwrap()[2 * 8 + 3], 0x00ff00);
                put(&mut sim, "X", 4);
                put(&mut sim, "CLK", 0);
                put(&mut sim, "CLK", 1);
                assert_eq!(sim.matrix_pixels(0, 0).unwrap()[2 * 8 + 4], 0xff0000);
            }
            Example::TerminalKeyboard => {
                assert_eq!(sim.at(Point(280, 0)), bit(1));
                assert_eq!(
                    circuit.nodes[0].terminal.baud,
                    circuit.nodes[1].terminal.baud
                );
            }
            Example::ClockedDelay => {
                assert_eq!(read(&sim, "OUT"), bus(0));
                put(&mut sim, "CLK", 1); // Sample 9.
                put(&mut sim, "DATA", 5);
                assert_eq!(read(&sim, "OUT"), bus(0));
                put(&mut sim, "CLK", 0);
                put(&mut sim, "CLK", 1); // Sample 5.
                assert_eq!(read(&sim, "OUT"), bus(0));
                put(&mut sim, "DATA", 7);
                put(&mut sim, "CLK", 0);
                assert_eq!(read(&sim, "OUT"), bus(0));
                put(&mut sim, "CLK", 1);
                assert_eq!(read(&sim, "OUT"), bus(9));
                put(&mut sim, "CLK", 0);
                assert_eq!(read(&sim, "OUT"), bus(9));
                put(&mut sim, "CLK", 1);
                assert_eq!(read(&sim, "OUT"), bus(5));
            }
            Example::SwitchLights => {
                for label in ["LIGHTS", "DEC", "BIN", "HEX", "OCT"] {
                    assert_eq!(read(&sim, label), Signal::Bits(0x259, 10));
                }
                put(&mut sim, "SWITCHES", 9);
                assert_eq!(read(&sim, "LIGHTS"), Signal::Bits(9, 10));
                assert_eq!(
                    circuit.nodes[index("DEC")].format_signal(read(&sim, "DEC")),
                    "9"
                );
                assert_eq!(
                    circuit.nodes[index("BIN")].format_signal(read(&sim, "BIN")),
                    "0b0000001001"
                );
                assert_eq!(
                    circuit.nodes[index("HEX")].format_signal(read(&sim, "HEX")),
                    "0x009"
                );
                assert_eq!(
                    circuit.nodes[index("OCT")].format_signal(read(&sim, "OCT")),
                    "0o0011"
                );
            }
            Example::InverterChip => {
                assert_eq!(read(&sim, "OUT"), bit(1));
                put(&mut sim, "IN", 1);
                assert_eq!(read(&sim, "OUT"), bit(0));
            }
            Example::FlipFlop | Example::SetClear => {
                assert_eq!(read(&sim, "Q"), bit(0), "{example:?}");
                if example == Example::SetClear {
                    put(&mut sim, "CLEAR", 0);
                }
                put(&mut sim, "CLK", 1);
                assert_eq!(read(&sim, "Q"), bit(1));
                if example == Example::SetClear {
                    put(&mut sim, "CLEAR", 1);
                    assert_eq!(read(&sim, "Q"), bit(0));
                }
            }
            Example::PresetCounter => {
                put(&mut sim, "CLK", 1);
                assert_eq!(read(&sim, "COUNT"), bus(5));
                put(&mut sim, "LOAD", 0);
                put(&mut sim, "DOWN", 1);
                put(&mut sim, "CLK", 0);
                put(&mut sim, "CLK", 1);
                assert_eq!(read(&sim, "COUNT"), bus(4));
            }
            Example::Counter | Example::AutomaticCounter => {
                assert_eq!(read(&sim, "Q"), bus(0));
                for count in 1..=17 {
                    put(&mut sim, "CLK", 1);
                    assert_eq!(read(&sim, "Q"), bus(count % 16));
                    put(&mut sim, "CLK", 0);
                    assert_eq!(read(&sim, "Q"), bus(count % 16));
                }
            }
            Example::Mos6502System => {
                for kernel in [
                    sim::Kernel::FullScan,
                    sim::Kernel::Dirty,
                    sim::Kernel::Planned,
                ] {
                    let mut sim = Simulator::with_kernel(&circuit, kernel);
                    let counter = |sim: &Simulator| {
                        sim.register_words(0, index("32 KiB RAM"))
                            .unwrap()
                            .get(0x0200)
                    };
                    assert_eq!(counter(&sim), Signal::Bits(0, 8));
                    for cycle in 1..=48 {
                        put(&mut sim, "CLK", 1);
                        put(&mut sim, "CLK", 0);
                        if cycle == 23 || cycle == 48 {
                            let expected = if cycle == 23 { 1 } else { 2 };
                            assert_eq!(counter(&sim), Signal::Bits(expected, 8), "{kernel:?}");
                        }
                        assert!(!sim.oscillating);
                    }
                    let ram = sim.register_words(0, index("32 KiB RAM")).unwrap();
                    assert_eq!(ram.get(0x01ff), Signal::Bits(0x80, 8));
                    assert_eq!(ram.get(0x01fe), Signal::Bits(0x05, 8));
                }
            }
            Example::PriorityEncoder => {
                assert_eq!(read(&sim, "INDEX"), Signal::Bits(6, 3));
                assert_eq!(read(&sim, "VALID"), bit(1));
                put(&mut sim, "DATA", 0);
                assert_eq!(read(&sim, "VALID"), bit(0));
                put(&mut sim, "DATA", 0x80);
                assert_eq!(read(&sim, "INDEX"), Signal::Bits(7, 3));
                put(&mut sim, "EN", 0);
                assert_eq!(read(&sim, "INDEX"), Signal::Bits(0, 3));
                assert_eq!(read(&sim, "VALID"), bit(0));
            }
            Example::Divider => {
                assert_eq!(read(&sim, "QUOTIENT"), Signal::Bits(5, 8));
                assert_eq!(read(&sim, "REMAINDER"), Signal::Bits(5, 8));
                put(&mut sim, "DIVISOR", 0);
                assert_eq!(read(&sim, "DIV 0"), bit(1));
                assert_eq!(read(&sim, "QUOTIENT"), Signal::Unknown);
                assert_eq!(read(&sim, "REMAINDER"), Signal::Unknown);
            }
            Example::SerialLatch => {
                assert_eq!(read(&sim, "QA"), bit(0));
                put(&mut sim, "SRCLK", 1);
                assert_eq!(read(&sim, "QA"), bit(0));
                put(&mut sim, "RCLK", 1);
                assert_eq!(read(&sim, "QA"), bit(1));
                put(&mut sim, "OE#", 1);
                assert_eq!(read(&sim, "QA"), Signal::Z);
            }
        }
    }
}

#[test]
fn splitter_accepts_repeats_ranges_and_full_width_buses() {
    let splitter = bus::Splitter::new("8*8".into(), "63-60,0-3,0-63,0-3".into(), 2);
    let ports = splitter.ports.unwrap();
    assert_eq!(ports.inputs.len(), 8);
    assert_eq!(
        ports.inputs[7],
        bus::BitRange {
            start: 56,
            width: 8
        }
    );
    assert_eq!(
        ports.outputs[0],
        bus::BitRange {
            start: 60,
            width: 4
        }
    );
    assert_eq!(
        ports.outputs[2],
        bus::BitRange {
            start: 0,
            width: 64
        }
    );
    for (a, b) in [
        ("64,1", "1"),
        ("0-2,2-3", "4"),
        ("2-3", "2"),
        ("4", "7-4"),
        ("0", "1"),
    ] {
        assert!(
            bus::Splitter::new(a.into(), b.into(), 1).ports.is_err(),
            "{a} → {b}"
        );
    }
}

#[test]
fn splitting_a_bus_isolates_floating_inputs_to_their_bit_ranges() {
    let mut splitter = Node::new(Kind::Splitter, Point(0, 0), "");
    splitter.splitter = Some(Box::new(bus::Splitter::new(
        "4,4".into(),
        "4,4,0-7".into(),
        1,
    )));
    let mut drive = Node::new(Kind::Input, Point(0, 0), "A");
    drive.bits = 4;
    drive.initial = 6;
    let circuit = empty_with(vec![drive, splitter], vec![]);
    let sim = Simulator::new(&circuit);
    assert_eq!(sim.at(Point(20, 0)), Signal::Bits(6, 4));
    assert_eq!(sim.at(Point(20, 20)), Signal::Z);
    assert_eq!(sim.at(Point(20, 40)), Signal::Unknown);
}

#[test]
fn shipped_branch_circuit_selects_and_inverts_the_requested_flag() {
    let Some(folder) = std::env::var_os("DIGITAL_EXAMPLES") else {
        return;
    };
    let path = std::path::PathBuf::from(folder).join("processor/core/Branch.dig");
    let original = import::load(&path).unwrap();
    let circuit = Circuit::from_json(&original.to_json()).unwrap();
    assert_eq!(circuit.nodes, original.nodes);
    assert_eq!(circuit.unsupported(), 0);
    let index = |label| {
        circuit
            .nodes
            .iter()
            .position(|node| node.label == label)
            .unwrap()
    };
    let mut sim = Simulator::new(&circuit);
    for flags in 0..8 {
        let c = flags & 1;
        let z = flags >> 1 & 1;
        let n = flags >> 2 & 1;
        sim.set_source(index("C"), bit(c));
        sim.set_source(index("Z"), bit(z));
        sim.set_source(index("N"), bit(n));
        for control in 0..8u64 {
            sim.set_source(index("ctrl"), Signal::Bits(control, 3));
            sim.settle();
            let selected = [0, c, z, n][(control & 3) as usize];
            assert_eq!(
                sim.read_node(index("jmp"), &circuit.nodes[index("jmp")]),
                bit(selected ^ (control >> 2))
            );
        }
    }
}

#[test]
fn displays_accept_hex_bits_segment_masks_and_common_pins() {
    let mut display = Node::new(Kind::SevenSegment, Point(0, 0), "");
    let read = |i| if i == 0 || i == 7 { bit(1) } else { bit(0) };
    assert_eq!(display.display.lit(display.kind, read), (1, true));
    display.display.common = true;
    assert_eq!(display.display.lit(display.kind, read), (1, true));
    display.display.anode = true;
    assert_eq!(display.display.lit(display.kind, read), (0, false));
    let read_anode = |i| if i == 8 { bit(1) } else { bit(0) };
    assert_eq!(display.display.lit(display.kind, read_anode), (0x7F, true));
    assert_eq!(display.pins().last().unwrap().offset, Point(80, 140));
    display.display.color = Some([120, 140, 200]);
    let circuit = empty_with(vec![display], vec![]);
    assert_eq!(
        Circuit::from_json(&circuit.to_json()).unwrap().nodes,
        circuit.nodes
    );

    let display = Node::new(Kind::SixteenSegment, Point(0, 0), "");
    assert_eq!(
        display.display.lit(display.kind, |i| if i == 0 {
            Signal::Bits(0xA581, 16)
        } else {
            bit(1)
        }),
        (0xA581, true)
    );
}

#[test]
fn tunnels_are_named_case_sensitive_nets_and_can_carry_a_bus() {
    let mut data = Node::new(Kind::Input, Point(0, 0), "");
    data.bits = 16;
    data.initial = 0x8123;
    let circuit = empty_with(
        vec![
            data,
            Node::new(Kind::Tunnel, Point(0, 0), " DATA "),
            Node::new(Kind::Tunnel, Point(60, 0), "DATA"),
            Node::new(Kind::Tunnel, Point(80, 0), "data"),
            Node::new(Kind::Tunnel, Point(100, 0), ""),
        ],
        vec![],
    );
    let circuit = Circuit::from_json(&circuit.to_json()).unwrap();
    let sim = Simulator::new(&circuit);
    assert_eq!(sim.at(Point(60, 0)), Signal::Bits(0x8123, 16));
    assert_eq!(sim.at(Point(80, 0)), Signal::Z);
    assert_eq!(sim.at(Point(100, 0)), Signal::Z);
}

#[test]
fn nested_register_instances_keep_separate_state_and_round_trip_relative_paths() {
    let dir = tempfile::tempdir().unwrap();
    let child_path = dir.path().join("Cell.logicraft");
    let child = Example::Register.circuit();
    child.save(&child_path).unwrap();
    let module = import::module(&child_path).unwrap();
    let mut parent = Circuit::default();
    for (index, at) in [Point(0, 0), Point(300, 0)].into_iter().enumerate() {
        let instance = subcircuit::component(module.clone(), at);
        for pin in instance.pins().into_iter().filter(|p| !p.output) {
            let mut input = Node::new(
                Kind::Input,
                instance.transform(pin.offset),
                format!("{}_{index}", instance.pin_name(&pin)),
            );
            input.bits = pin.bits.unwrap();
            parent.nodes.push(input);
        }
        parent.nodes.push(instance);
    }
    let parent_dir = dir.path().join("parents");
    std::fs::create_dir(&parent_dir).unwrap();
    let parent_path = parent_dir.join("Parent.logicraft");
    parent.save(&parent_path).unwrap();
    assert!(
        std::fs::read_to_string(&parent_path)
            .unwrap()
            .contains("../Cell.logicraft")
    );
    let parent = import::load(&parent_path).unwrap();
    assert_eq!(parent.unsupported(), 0);
    let mut sim = Simulator::new(&parent);
    for (data, clk, enable, value) in [(0, 1, 2, 9), (4, 5, 6, 3)] {
        sim.set_source(data, Signal::Bits(value, 4));
        sim.set_source(enable, bit(1));
        sim.settle();
        sim.set_source(clk, bit(1));
        sim.settle();
    }
    assert_eq!(sim.read_node(3, &parent.nodes[3]), Signal::Bits(9, 4));
    assert_eq!(sim.read_node(7, &parent.nodes[7]), Signal::Bits(3, 4));
    let mut edited = parent.clone();
    edited
        .nodes
        .push(Node::new(Kind::Note, Point(100, 120), "Independent edit"));
    let sim = sim.after_edit(&parent, &edited);
    assert_eq!(sim.read_node(3, &edited.nodes[3]), Signal::Bits(9, 4));
    assert_eq!(sim.read_node(7, &edited.nodes[7]), Signal::Bits(3, 4));
    let mut shifted = edited.clone();
    shifted.nodes.insert(
        0,
        Node::new(Kind::Note, Point(100, 160), "Edit before both instances"),
    );
    let sim = sim.after_edit(&edited, &shifted);
    assert_eq!(sim.read_node(4, &shifted.nodes[4]), Signal::Bits(9, 4));
    assert_eq!(sim.read_node(8, &shifted.nodes[8]), Signal::Bits(3, 4));
    assert!(parent.save(&child_path).unwrap_err().contains("itself"));
}

#[test]
fn shipped_eight_bit_adder_runs_its_linked_subcircuits() {
    let Some(folder) = std::env::var_os("DIGITAL_EXAMPLES") else {
        return;
    };
    let path = std::path::PathBuf::from(folder).join("combinatorial/Adder8bit.dig");
    let circuit = import::load(&path).unwrap();
    assert_eq!(circuit.unsupported(), 0);
    let index = |kind, name| {
        circuit
            .nodes
            .iter()
            .position(|n| n.kind == kind && n.label == name)
            .unwrap()
    };
    let (a, b, carry) = (
        index(Kind::Input, "A"),
        index(Kind::Input, "B"),
        index(Kind::Input, "C_{i-1}"),
    );
    let (sum, overflow) = (index(Kind::Output, "S"), index(Kind::Output, "C"));
    let mut sim = Simulator::new(&circuit);
    for x in [0, 1, 15, 90, 128, 255] {
        for y in [0, 1, 15, 81, 128, 255] {
            for c in [0, 1] {
                sim.set_source(a, Signal::Bits(x, 8));
                sim.set_source(b, Signal::Bits(y, 8));
                sim.set_source(carry, bit(c));
                sim.settle();
                let answer = x + y + c;
                assert_eq!(
                    sim.read_node(sum, &circuit.nodes[sum]),
                    Signal::Bits(answer & 255, 8),
                    "{x}+{y}+{c}"
                );
                assert_eq!(
                    sim.read_node(overflow, &circuit.nodes[overflow]),
                    bit(answer >> 8),
                    "{x}+{y}+{c}"
                );
            }
        }
    }
}

#[test]
fn subcircuit_instances_keep_tunnels_local_to_each_definition() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("TunnelCell.logicraft");
    let cell = empty_with(
        vec![
            Node::new(Kind::Input, Point(0, 0), "I"),
            Node::new(Kind::Tunnel, Point(0, 0), "shared"),
            Node::new(Kind::Tunnel, Point(40, 0), "shared"),
            Node::new(Kind::Output, Point(40, 0), "O"),
        ],
        vec![],
    );
    cell.save(&path).unwrap();
    let module = import::module(&path).unwrap();
    let circuit = empty_with(
        vec![
            Node::new(Kind::Input, Point(0, 0), "A"),
            subcircuit::component(module.clone(), Point(0, 0)),
            Node::new(Kind::Power, Point(100, 0), "B"),
            subcircuit::component(module, Point(100, 0)),
            Node::new(Kind::Tunnel, Point(200, 0), "shared"),
        ],
        vec![],
    );
    let sim = Simulator::new(&circuit);
    assert_eq!(sim.at(Point(60, 0)), bit(0));
    assert_eq!(sim.at(Point(160, 0)), bit(1));
    assert_eq!(sim.at(Point(200, 0)), Signal::Z);
}

#[test]
fn a_missing_or_circular_subcircuit_keeps_the_reference_visible() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Self.dig");
    std::fs::write(
        &path,
        r#"<circuit><visualElements>
        <visualElement><elementName>Self.dig</elementName><pos x="0" y="0"/></visualElement>
        <visualElement><elementName>Missing.dig</elementName><pos x="40" y="0"/></visualElement>
        </visualElements><wires/></circuit>"#,
    )
    .unwrap();
    let circuit = import::load(&path).unwrap();
    assert_eq!(circuit.unsupported(), 2);
    assert!(
        circuit.nodes[0]
            .module_error
            .as_ref()
            .unwrap()
            .contains("Circular")
    );
    assert!(
        circuit.nodes[1]
            .module_error
            .as_ref()
            .unwrap()
            .contains("Missing.dig")
    );
    assert!(circuit.to_json().contains("Missing.dig"));
}

#[test]
fn original_custom_subcircuit_retains_its_pin_positions() {
    let Some(folder) = std::env::var_os("DIGITAL_EXAMPLES") else {
        return;
    };
    let path = std::path::PathBuf::from(folder).join("combinatorial/FullAdder.dig");
    let module = import::module(&path).unwrap();
    let instance = subcircuit::component(module, Point(0, 0));
    assert!(instance.module_usable());
    let pins: std::collections::HashMap<_, _> = instance
        .pins()
        .into_iter()
        .map(|p| (instance.pin_name(&p), p.offset))
        .collect();
    assert_eq!(pins["A_i"], Point(20, 0));
    assert_eq!(pins["C_{i-1}"], Point(0, 40));
    assert_eq!(pins["S_i"], Point(40, 80));
    let mut a = Node::new(Kind::Input, pins["A_i"], "A");
    a.initial = 1;
    let b = Node::new(Kind::Power, pins["B_i"], "B");
    let carry = Node::new(Kind::Ground, pins["C_{i-1}"], "Cin");
    let circuit = empty_with(vec![a, b, carry, instance], vec![]);
    let sim = Simulator::new(&circuit);
    assert_eq!(sim.at(pins["S_i"]), bit(0));
    assert_eq!(sim.at(pins["C_i"]), bit(1));
}

#[test]
fn led_monitors_a_full_bus_without_creating_a_width_conflict() {
    let mut source = Node::new(Kind::Input, Point(0, 0), "DATA");
    source.bits = 16;
    source.initial = 0x8000;
    let mut led = Node::new(Kind::Led, Point(60, 0), "Activity");
    led.display.color = Some([31, 207, 136]);
    let circuit = empty_with(vec![source, led], vec![Wire(Point(0, 0), Point(60, 0))]);
    let restored = Circuit::from_json(&circuit.to_json()).unwrap();
    assert_eq!(restored.nodes, circuit.nodes);
    let mut sim = Simulator::new(&restored);
    assert_eq!(sim.conflicts(), 0);
    assert_eq!(sim.width_at(Point(60, 0)), Some(16));
    assert_eq!(
        sim.read_node(1, &restored.nodes[1]),
        Signal::Bits(0x8000, 16)
    );
    sim.set_source(0, Signal::Bits(0, 16));
    sim.settle();
    assert_eq!(sim.read_node(1, &restored.nodes[1]), Signal::Bits(0, 16));

    let mut mismatch = restored.clone();
    mismatch
        .nodes
        .push(Node::new(Kind::Output, Point(60, 0), "Single bit"));
    let sim = Simulator::new(&mismatch);
    assert_eq!(sim.at(Point(60, 0)), Signal::Conflict);
    assert_eq!(
        sim.issue_at(Point(60, 0)),
        Some("Pins with different bit widths share this wire.")
    );
}

fn circuit_with_sources(node: Node) -> Circuit {
    let mut nodes = node
        .pins()
        .iter()
        .filter(|pin| !pin.output)
        .map(|pin| {
            let mut source = Node::new(Kind::Input, node.transform(pin.offset), pin.name);
            source.bits = pin.bits.unwrap();
            source
        })
        .collect::<Vec<_>>();
    nodes.push(node);
    empty_with(nodes, Vec::new())
}

#[test]
fn preset_counter_edge_priority_and_terminal_count() {
    let mut counter = Node::new(Kind::CounterPreset, Point(0, 0), "");
    counter.bits = 4;
    counter.count_max = 5;
    let circuit = circuit_with_sources(counter);
    let circuit = Circuit::from_json(&circuit.to_json()).unwrap();
    let mut sim = Simulator::new(&circuit);
    let q = |sim: &Simulator| sim.at(Point(60, 0));
    let overflow = |sim: &Simulator| sim.at(Point(60, 20));
    let set = |sim: &mut Simulator, index, value| {
        sim.set_source(index, Signal::Bits(value, circuit.nodes[index].bits));
        sim.settle();
    };
    let pulse = |sim: &mut Simulator| {
        set(sim, 1, 0);
        set(sim, 1, 1);
    };

    set(&mut sim, 0, 1);
    set(&mut sim, 2, 1);
    assert_eq!(overflow(&sim), bit(1));
    pulse(&mut sim);
    assert_eq!(q(&sim), Signal::Bits(5, 4));
    assert_eq!(overflow(&sim), bit(0));
    set(&mut sim, 2, 0);
    assert_eq!(overflow(&sim), bit(1));
    pulse(&mut sim);
    assert_eq!(q(&sim), Signal::Bits(0, 4));

    set(&mut sim, 0, 0);
    set(&mut sim, 3, 9);
    set(&mut sim, 4, 1);
    assert_eq!(q(&sim), Signal::Bits(0, 4));
    pulse(&mut sim);
    assert_eq!(q(&sim), Signal::Bits(9, 4));
    set(&mut sim, 5, 1);
    assert_eq!(q(&sim), Signal::Bits(9, 4));
    pulse(&mut sim);
    assert_eq!(q(&sim), Signal::Bits(0, 4));
}

#[test]
fn signed_arithmetic_covers_double_width_products_and_one_hot_outputs() {
    for signed in [false, true] {
        for kind in [Kind::Multiply, Kind::Compare] {
            let mut node = Node::new(kind, Point(0, 0), "");
            node.bits = 32;
            node.signed = signed;
            let circuit = circuit_with_sources(node);
            let circuit = Circuit::from_json(&circuit.to_json()).unwrap();
            assert_eq!(circuit.nodes[2].signed, signed);
            let mut sim = Simulator::new(&circuit);
            sim.set_source(0, Signal::Bits(0x8000_0000, 32));
            sim.set_source(1, Signal::Bits(2, 32));
            sim.settle();
            if kind == Kind::Multiply {
                let value = if signed {
                    0xFFFF_FFFF_0000_0000
                } else {
                    0x1_0000_0000
                };
                assert_eq!(sim.at(Point(60, 20)), Signal::Bits(value, 64));
            } else {
                assert_eq!(sim.at(Point(60, 0)), bit(u64::from(!signed)));
                assert_eq!(sim.at(Point(60, 20)), bit(0));
                assert_eq!(sim.at(Point(60, 40)), bit(u64::from(signed)));
                sim.set_source(1, Signal::Bits(0x8000_0000, 32));
                sim.settle();
                assert_eq!(sim.at(Point(60, 0)), bit(0));
                assert_eq!(sim.at(Point(60, 20)), bit(1));
                assert_eq!(sim.at(Point(60, 40)), bit(0));
            }
        }
    }
}

#[test]
fn rom_preserves_large_compressed_images_and_tristates_when_deselected() {
    let image = rom::RomImage::from_text("16777215*0, 0xFFFF").unwrap();
    assert_eq!(image.len(), 1 << 24);
    assert_eq!(image.to_text(), "16777215*0,ffff");
    assert_eq!(image.word((1 << 24) - 2), 0);
    assert_eq!(image.word((1 << 24) - 1), 0xffff);
    assert!(rom::RomImage::from_text("16777216*0,1").is_err());

    let mut node = Node::new(Kind::Rom, Point(0, 0), "");
    node.address_bits = 24;
    node.bits = 8;
    node.rom = Some(std::sync::Arc::new(image));
    let circuit = circuit_with_sources(node);
    let restored = Circuit::from_json(&circuit.to_json()).unwrap();
    assert_eq!(restored.nodes, circuit.nodes);
    assert_eq!(restored.wires, circuit.wires);
    let mut sim = Simulator::new(&restored);
    sim.set_source(0, Signal::Bits((1 << 24) - 1, 24));
    sim.settle();
    assert_eq!(sim.at(Point(60, 20)), Signal::Z);
    sim.set_source(1, bit(1));
    sim.settle();
    assert_eq!(sim.at(Point(60, 20)), Signal::Bits(0xff, 8));
}

#[test]
fn tri_state_buffers_can_share_a_bus_and_detect_contention() {
    let mut first = Node::new(Kind::Driver, Point(0, 0), "");
    first.bits = 4;
    let mut second = Node::new(Kind::Driver, Point(0, 80), "");
    second.bits = 4;
    second.select_active_low = true;
    second.invert_output = true;
    second.flip_selector = true;
    let mut nodes = circuit_with_sources(first).nodes;
    nodes.extend(circuit_with_sources(second).nodes);
    let bus = Point(100, 0);
    let circuit = empty_with(
        nodes,
        vec![
            Wire(Point(20, 0), bus),
            Wire(Point(40, 80), Point(100, 80)),
            Wire(Point(100, 80), bus),
        ],
    );
    let restored = Circuit::from_json(&circuit.to_json()).unwrap();
    assert_eq!(restored.nodes, circuit.nodes);
    assert_eq!(restored.wires, circuit.wires);
    let mut sim = Simulator::new(&restored);
    assert_eq!(sim.at(bus), Signal::Bits(15, 4));
    sim.set_source(1, bit(1));
    sim.settle();
    assert_eq!(sim.at(bus), Signal::Conflict);
    sim.set_source(4, bit(1));
    sim.settle();
    assert_eq!(sim.at(bus), Signal::Bits(0, 4));
    sim.set_source(1, bit(0));
    sim.settle();
    assert_eq!(sim.at(bus), Signal::Z);
}

#[test]
fn shipped_rom_bus_matches_all_original_test_vectors() {
    let Some(folder) = std::env::var_os("DIGITAL_EXAMPLES") else {
        return;
    };
    let circuit =
        import::load(&std::path::PathBuf::from(folder).join("combinatorial/Bus.dig")).unwrap();
    let circuit = Circuit::from_json(&circuit.to_json()).unwrap();
    assert_eq!(circuit.unsupported(), 0);
    let address_input = circuit
        .nodes
        .iter()
        .position(|node| node.label == "Addr")
        .unwrap();
    let output = circuit
        .nodes
        .iter()
        .find(|node| node.label == "Data")
        .unwrap()
        .pos;
    let vectors = circuit
        .nodes
        .iter()
        .find_map(|node| node.test_data.clone())
        .unwrap();
    let mut sim = Simulator::new(&circuit);
    let mut checked = 0;
    for row in vectors.lines().skip(1) {
        let fields: Vec<_> = row.split_whitespace().collect();
        if fields.is_empty() {
            continue;
        }
        sim.set_source(
            address_input,
            Signal::Bits(circuit::number(fields[0]).unwrap(), 5),
        );
        sim.settle();
        assert_eq!(
            sim.at(output),
            Signal::Bits(circuit::number(fields[1]).unwrap(), 8)
        );
        checked += 1;
    }
    assert_eq!(checked, 32);
}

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

#[test]
fn digital_number_formats_and_legacy_dip_switch_round_trip() {
    use circuit::NumberFormat;
    let xml = r#"<circuit><version>1</version><visualElements>
        <visualElement><elementName>DipSwitch</elementName><elementAttributes>
            <entry><string>dipDefault</string><boolean>true</boolean></entry>
        </elementAttributes><pos x="0" y="0"/></visualElement>
        <visualElement><elementName>Out</elementName><elementAttributes>
            <entry><string>intFormat</string><intFormat>oct</intFormat></entry>
        </elementAttributes><pos x="120" y="0"/></visualElement>
        <visualElement><elementName>In</elementName><elementAttributes>
            <entry><string>intFormat</string><intFormat>decSigned</intFormat></entry>
        </elementAttributes><pos x="0" y="80"/></visualElement>
    </visualElements><wires><wire><p1 x="0" y="0"/><p2 x="120" y="0"/></wire></wires></circuit>"#;
    let circuit = import::digital::from_xml(xml).unwrap();
    let sim = Simulator::new(&circuit);
    let signal = sim.read_node(1, &circuit.nodes[1]);
    assert_eq!(circuit.nodes[0].bits, 1);
    assert_eq!(signal, Signal::Bits(1, 1));
    assert_eq!(circuit.nodes[1].format_signal(signal), "0o1");
    let (_, report) = import::digital::parse(xml).unwrap();
    assert!(report.lines().iter().any(|line| line.contains("intFormat")));
    assert_eq!(
        Circuit::from_json(&circuit.to_json()).unwrap().nodes,
        circuit.nodes
    );
    for format in NumberFormat::ALL {
        let value = Signal::Bits(u64::MAX, 64).display_as(format);
        assert_eq!(circuit::number(&value), Some(u64::MAX));
        assert_eq!(Signal::Conflict.display_as(format), "!");
    }
}

#[test]
fn weak_pulls_preserve_strong_values_and_report_opposing_bias() {
    let mut input = Node::new(Kind::Input, Point(0, 0), "BUS");
    input.bits = 8;
    input.high_z = true;
    let mut down = Node::new(Kind::PullDown, Point(40, 0), "");
    down.bits = 8;
    let mut out = Node::new(Kind::Output, Point(80, 0), "OUT");
    out.bits = 8;
    let net = Point(80, 0);
    let mut circuit = empty_with(
        vec![input, down, out],
        vec![Wire(Point(0, 0), Point(40, 0)), Wire(Point(40, 0), net)],
    );
    let kernels = [
        sim::Kernel::FullScan,
        sim::Kernel::Dirty,
        sim::Kernel::Planned,
    ];
    for kernel in kernels {
        let mut simulator = Simulator::with_kernel(&circuit, kernel);
        assert_eq!(simulator.at(net), Signal::Bits(0, 8));
        simulator.set_source(0, Signal::Bits(0xa5, 8));
        simulator.settle();
        assert_eq!(simulator.at(net), Signal::Bits(0xa5, 8));
        simulator.set_source(
            0,
            Signal::PartialBus {
                value: 0xa0,
                driven: 0xf0,
                width: 8,
            },
        );
        simulator.settle();
        assert_eq!(simulator.at(net), Signal::Bits(0xa0, 8));
        simulator.set_source(0, Signal::Unknown);
        simulator.settle();
        assert_eq!(simulator.at(net), Signal::Unknown);
    }
    let mut up = Node::new(Kind::PullUp, Point(40, 0), "");
    up.bits = 8;
    circuit.nodes.push(up);
    for kernel in kernels {
        let simulator = Simulator::with_kernel(&circuit, kernel);
        assert_eq!(simulator.at(net), Signal::Conflict);
        assert_eq!(
            simulator.issue_at(net),
            Some("Pull-up and pull-down resistors share this bus.")
        );
    }

    circuit.nodes[2].bits = 4;
    for kernel in kernels {
        let simulator = Simulator::with_kernel(&circuit, kernel);
        assert_eq!(simulator.at(net), Signal::Conflict);
        assert_eq!(
            simulator.issue_at(net),
            Some("Pins with different bit widths share this wire.")
        );
    }
}

#[test]
fn latches_flip_flops_and_shift_register_capture_their_expected_transitions() {
    let fixture = |kind: Kind, width, enable| {
        let mut node = Node::new(kind, Point(0, 0), "");
        node.bits = width;
        node.with_enable = enable;
        let mut circuit = Circuit::default();
        for pin in node.pins().into_iter().filter(|pin| !pin.output) {
            let mut input = Node::new(Kind::Input, pin.offset, pin.name);
            input.bits = pin.bits.unwrap();
            circuit.nodes.push(input);
        }
        let output = node
            .pins()
            .into_iter()
            .find(|pin| pin.output)
            .unwrap()
            .offset;
        circuit.nodes.push(node);
        let sim = Simulator::new(&circuit);
        (sim, output)
    };
    let put = |sim: &mut Simulator, pin, value| {
        sim.set_source(pin, value);
        sim.settle();
    };
    let (mut sim, out) = fixture(Kind::DLatch, 4, true);
    put(&mut sim, 0, Signal::Bits(6, 4));
    assert_eq!(sim.at(out), Signal::Bits(0, 4));
    put(&mut sim, 1, bit(1));
    assert_eq!(sim.at(out), Signal::Bits(6, 4));
    put(&mut sim, 0, Signal::Bits(9, 4));
    assert_eq!(sim.at(out), Signal::Bits(9, 4));
    put(&mut sim, 1, bit(0));
    put(&mut sim, 0, Signal::Bits(6, 4));
    assert_eq!(sim.at(out), Signal::Bits(9, 4));

    let (mut sim, out) = fixture(Kind::SrLatch, 1, true);
    put(&mut sim, 0, bit(1));
    assert_eq!(sim.at(out), bit(1));
    put(&mut sim, 1, bit(1));
    assert_eq!(sim.at(out), bit(0));
    sim.set_source(0, bit(0));
    sim.set_source(1, bit(0));
    sim.settle();
    assert_eq!(sim.at(out), Signal::Unknown);
    put(&mut sim, 1, bit(1));
    assert_eq!(sim.at(out), bit(0));

    let (mut sim, out) = fixture(Kind::JkFlipFlop, 1, true);
    put(&mut sim, 0, bit(1));
    put(&mut sim, 2, bit(1));
    put(&mut sim, 1, bit(1));
    assert_eq!(sim.at(out), bit(1));
    put(&mut sim, 1, bit(0));
    assert_eq!(sim.at(out), bit(1));
    put(&mut sim, 1, bit(1));
    assert_eq!(sim.at(out), bit(0));

    let (mut sim, out) = fixture(Kind::TFlipFlop, 1, false);
    put(&mut sim, 0, bit(1));
    assert_eq!(sim.at(out), bit(1));
    put(&mut sim, 0, bit(0));
    put(&mut sim, 0, bit(1));
    assert_eq!(sim.at(out), bit(0));

    let (mut sim, out) = fixture(Kind::ShiftRegister, 4, true);
    put(&mut sim, 2, bit(1));
    for (serial, expected) in [(1, 1), (0, 2), (1, 5)] {
        put(&mut sim, 0, bit(serial));
        put(&mut sim, 1, bit(1));
        assert_eq!(sim.at(out), Signal::Bits(expected, 4));
        put(&mut sim, 1, bit(0));
    }
    put(&mut sim, 3, bit(1));
    put(&mut sim, 1, bit(1));
    assert_eq!(sim.at(out), Signal::Bits(0, 4));
}

#[test]
fn bank_snapshots_keep_older_values_and_rewiring_preserves_live_words() {
    let circuit = Example::LiveRegisterBank.circuit();
    let index = |name| {
        circuit
            .nodes
            .iter()
            .position(|node| node.label == name)
            .unwrap()
    };
    let mut sim = Simulator::new(&circuit);
    let before = sim.signal_view();
    sim.set_source(index("CLK"), bit(1));
    sim.settle();
    assert_eq!(
        before.register_words(0, 0).unwrap().get(1),
        Signal::Bits(0, 8)
    );
    assert_eq!(
        sim.register_words(0, 0).unwrap().get(1),
        Signal::Bits(0x25, 8)
    );
    let mut changed = circuit.clone();
    changed.nodes[0].label = "Renamed".to_owned();
    let edited = sim.after_edit(&circuit, &changed);
    assert_eq!(
        edited.register_words(0, 0).unwrap().get(1),
        Signal::Bits(0x25, 8)
    );
}

#[test]
fn mos6502_executes_a_rom_program_on_the_circuit_bus_under_every_kernel() {
    use sim::Kernel;

    let cpu = Node::new(Kind::Mos6502, Point(0, 0), "");
    let pins = cpu.pins();
    let cpu_pin = |index: usize| cpu.transform(pins[index].offset);
    let mut rom = Node::new(Kind::Rom, Point(240, 0), "");
    rom.bits = 8;
    rom.address_bits = 16;
    let firmware = [0xa9, 0x42, 0x8d, 0x00, 0x20, 0x4c, 0x05, 0x80];
    let image = rom::RomImage::default()
        .patched(0x8000, &rom::RomImage::from_bytes(&firmware).unwrap())
        .unwrap()
        .patched(0xfffc, &rom::RomImage::from_bytes(&[0, 0x80]).unwrap())
        .unwrap();
    let mut exported = Vec::new();
    rom::export_words(&mut exported, 8, 0x8000..0x8008, |address| {
        Some(image.word(address as u32))
    })
    .unwrap();
    assert_eq!(exported, firmware);
    rom.rom = Some(std::sync::Arc::new(image));
    let rom_pins = rom.pins();
    let rom_pin = |index: usize| rom.transform(rom_pins[index].offset);
    let [address, rw, sync, data] = [cpu_pin(7), cpu_pin(8), cpu_pin(9), cpu_pin(6)];
    let bus = Point(320, 140);
    let data_out_junction = Point(cpu_pin(10).0, bus.1);
    let mut nodes = vec![cpu.clone(), rom.clone()];
    for (index, name) in ["Clock", "Reset", "Ready"].into_iter().enumerate() {
        let mut input = Node::new(Kind::Input, cpu_pin(index), name);
        input.initial = u64::from(index != 0);
        nodes.push(input);
    }
    let circuit = empty_with(
        nodes,
        vec![
            Wire(address, rom_pin(0)),
            Wire(rw, rom_pin(1)),
            Wire(rom_pin(2), Point(bus.0, rom_pin(2).1)),
            Wire(Point(bus.0, rom_pin(2).1), bus),
            Wire(bus, data_out_junction),
            Wire(data_out_junction, Point(data.0, bus.1)),
            Wire(data, Point(data.0, bus.1)),
            Wire(cpu_pin(10), data_out_junction),
        ],
    );
    let restored = Circuit::from_json(&circuit.to_json()).unwrap();
    assert_eq!(restored.nodes, circuit.nodes);
    assert_eq!(restored.wires, circuit.wires);

    let drive = |sim: &mut Simulator, pin, value| {
        sim.set_source(pin, bit(value));
        sim.settle();
    };
    let cycle = |sim: &mut Simulator| {
        let previous = [sim.at(address), sim.at(rw), sim.at(sync), sim.at(data)];
        drive(sim, 2, 1);
        assert_eq!(
            [sim.at(address), sim.at(rw), sim.at(sync), sim.at(data)],
            previous
        );
        drive(sim, 2, 0);
    };
    for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
        let mut sim = Simulator::with_kernel(&restored, kernel);
        sim.settle();
        for _ in 0..5 {
            cycle(&mut sim);
        }
        assert_eq!(sim.at(address), Signal::Bits(0xfffc, 16));
        assert_eq!(sim.at(rw), bit(1));
        drive(&mut sim, 4, 0);
        cycle(&mut sim);
        assert_eq!(sim.at(address), Signal::Bits(0xfffc, 16));
        drive(&mut sim, 4, 1);
        cycle(&mut sim);
        assert_eq!(sim.at(address), Signal::Bits(0xfffd, 16));
        assert_eq!(sim.at(data), Signal::Bits(0x80, 8));
        cycle(&mut sim);
        assert_eq!(sim.at(address), Signal::Bits(0x8000, 16));
        assert_eq!(sim.at(sync), bit(1));
        assert_eq!(sim.at(data), Signal::Bits(0xa9, 8));

        drive(&mut sim, 2, 1);
        let mut edited = restored.clone();
        edited.nodes[0].label = "Processor".into();
        let mut sim = sim.after_edit(&restored, &edited);
        assert_eq!(sim.at(address), Signal::Bits(0x8000, 16));
        drive(&mut sim, 2, 0);
        assert_eq!(sim.at(address), Signal::Bits(0x8001, 16));
        for _ in 0..4 {
            cycle(&mut sim);
        }
        assert_eq!(sim.at(address), Signal::Bits(0x2000, 16));
        assert_eq!(sim.at(rw), bit(0));
        assert_eq!(sim.at(sync), bit(0));
        assert_eq!(sim.at(data), Signal::Bits(0x42, 8));
        drive(&mut sim, 4, 0);
        cycle(&mut sim);
        assert_eq!(sim.at(address), Signal::Bits(0x8005, 16));
        assert_eq!(sim.at(rw), bit(1));
        assert_eq!(sim.at(data), Signal::Bits(0x4c, 8));

        drive(&mut sim, 4, 1);
        drive(&mut sim, 3, 0);
        let held = sim.at(address);
        for _ in 0..8 {
            cycle(&mut sim);
            assert_eq!(sim.at(address), held);
            assert_eq!(sim.at(rw), bit(1));
            assert_eq!(sim.at(sync), bit(0));
        }
        drive(&mut sim, 3, 1);
        for _ in 0..7 {
            cycle(&mut sim);
        }
        assert_eq!(sim.at(address), Signal::Bits(0x8000, 16));
        assert_eq!(sim.at(sync), bit(1));
    }
}

#[test]
fn mos6502_trace_records_accepted_bus_reads_and_skips_rdy_stalls() {
    use rom::RomImage;
    use sim::Kernel;
    let mut circuit = Example::Mos6502System.circuit();
    let find = |circuit: &Circuit, kind| {
        circuit
            .nodes
            .iter()
            .position(|node| node.kind == kind)
            .unwrap()
    };
    let cpu = find(&circuit, Kind::Mos6502);
    let clock = find(&circuit, Kind::Clock);
    let reset = find(&circuit, Kind::ResetButton);
    let rom = find(&circuit, Kind::Rom);
    let image = circuit.nodes[rom]
        .rom
        .as_ref()
        .unwrap()
        .patched(0x10, &RomImage::from_bytes(&[0x40]).unwrap())
        .unwrap()
        .patched(0x7ffa, &RomImage::from_bytes(&[0x10, 0x80]).unwrap())
        .unwrap();
    circuit.nodes[rom].rom = Some(std::sync::Arc::new(image));
    let pins = circuit.nodes[cpu].pins();
    let ready = circuit.nodes.len();
    for pin in [2, 4] {
        let mut source = Node::new(
            Kind::Input,
            circuit.nodes[cpu].transform(pins[pin].offset),
            pins[pin].name,
        );
        source.initial = 1;
        circuit.nodes.push(source);
    }
    let drive = |sim: &mut Simulator, index, state| {
        sim.set_source(index, bit(state));
        sim.settle();
    };
    let cycles = |sim: &mut Simulator, count| {
        for _ in 0..count {
            drive(sim, clock, 1);
            drive(sim, clock, 0);
        }
    };
    for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
        let mut sim = Simulator::with_kernel(&circuit, kernel);
        sim.trace_cpu(Some((Vec::new(), cpu)));
        cycles(&mut sim, 7);
        drive(&mut sim, ready, 0);
        cycles(&mut sim, 4);
        assert!(sim.instructions().unwrap().is_empty());
        drive(&mut sim, ready, 1);
        cycles(&mut sim, 22);
        let trace = sim.instructions().unwrap();
        assert_eq!(
            trace
                .iter()
                .take(4)
                .map(|row| row.disassemble())
                .collect::<Vec<_>>(),
            ["LDX #$FF", "TXS", "JSR $8009", "INC $0200"]
        );
        sim.set_kernel(if kernel == Kernel::Planned {
            Kernel::Dirty
        } else {
            Kernel::Planned
        });
        drive(&mut sim, ready + 1, 0);
        cycles(&mut sim, 20);
        drive(&mut sim, ready + 1, 1);
        assert!(
            sim.instructions()
                .unwrap()
                .iter()
                .any(|row| row.address == 0x8010 && row.disassemble() == "RTI")
        );
        let before = sim.instructions().unwrap().len();
        sim.press_button(reset, true);
        sim.settle();
        cycles(&mut sim, 10);
        assert_eq!(sim.instructions().unwrap().len(), before);
        sim.press_button(reset, false);
        sim.settle();
        cycles(&mut sim, 8);
        assert_eq!(sim.instructions().unwrap().back().unwrap().address, 0x8000);
        sim.trace_cpu(None);
        assert!(sim.instructions().is_none());
    }
}

#[test]
fn asynchronous_sram_releases_the_bus_and_commits_qualified_writes() {
    let mut chip = Node::new(Kind::Sram, Point(0, 0), "");
    chip.bits = 8;
    let output = chip.pins()[5].offset;
    let mut circuit = circuit_with_sources(chip);
    circuit.wire_path(&[Point(0, 20), output]);
    for kernel in [
        sim::Kernel::FullScan,
        sim::Kernel::Dirty,
        sim::Kernel::Planned,
    ] {
        let mut sim = Simulator::with_kernel(&circuit, kernel);
        let drive = |sim: &mut Simulator, pin, value| {
            sim.set_source(pin, value);
            sim.settle();
        };
        let words = |sim: &Simulator| sim.register_words(0, 5).unwrap().get(0);
        drive(&mut sim, 1, Signal::Bits(0xa5, 8));
        assert_eq!(sim.at(output), Signal::Bits(0xa5, 8));
        assert_eq!(words(&sim), Signal::Bits(0, 8));
        drive(&mut sim, 4, bit(1));
        drive(&mut sim, 1, Signal::Z);
        assert_eq!(sim.at(output), Signal::Bits(0xa5, 8));
        drive(&mut sim, 1, Signal::Bits(0x5a, 8));
        assert_eq!(sim.at(output), Signal::Conflict);
        drive(&mut sim, 3, bit(1));
        assert_eq!(sim.at(output), Signal::Bits(0x5a, 8));
        drive(&mut sim, 4, bit(0));
        drive(&mut sim, 2, bit(1));
        assert_eq!(words(&sim), Signal::Bits(0x5a, 8));
        drive(&mut sim, 1, Signal::Z);
        assert_eq!(sim.at(output), Signal::Z);
    }
}

#[test]
fn memory_images_patch_ranges_and_update_live_banks_across_kernels() {
    use rom::RomImage;
    let bytes = RomImage::from_bytes(&[0x12, 0x34, 0x56]).unwrap();
    let patched = RomImage::from_text("16777216*0")
        .unwrap()
        .patched(0x123400, &bytes)
        .unwrap();
    assert_eq!(patched.to_text(), "1192960*0,12,34,56,15584253*0");
    assert!(!bytes.fits(2, 4, 0xff));
    assert!(!RomImage::from_text("12,100").unwrap().fits(0, 4, 0xff));

    let mut circuit = Example::LiveRegisterBank.circuit();
    circuit.nodes[0].ram_image = Some(std::sync::Arc::new(RomImage::from_text("0,21").unwrap()));
    let restored = Circuit::from_json(&circuit.to_json()).unwrap();
    assert_eq!(restored.nodes, circuit.nodes);
    for kernel in [
        sim::Kernel::FullScan,
        sim::Kernel::Dirty,
        sim::Kernel::Planned,
    ] {
        let mut sim = Simulator::with_kernel(&restored, kernel);
        let output = circuit.nodes[0].transform(circuit.nodes[0].pins()[6].offset);
        assert_eq!(sim.at(output), Signal::Bits(0x21, 8));
        let snapshot = sim.signal_view();
        sim.patch_ram(0, 0, 1, &bytes);
        sim.settle();
        assert_eq!(sim.at(output), Signal::Bits(0x12, 8));
        assert_eq!(
            snapshot.register_words(0, 0).unwrap().get(1),
            Signal::Bits(0x21, 8)
        );
        sim.patch_ram(0, 0, 3, &bytes);
        assert_eq!(
            sim.register_words(0, 0).unwrap().get(3),
            Signal::Bits(0x56, 8)
        );
    }
}

#[test]
fn ram_and_cpu_commands_respect_subcircuit_scope_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Storage.logicraft");
    let mut ram = Node::new(Kind::Sram, Point(0, 0), "RAM");
    ram.address_bits = 4;
    ram.bits = 8;
    let mut child = Circuit::default();
    child.nodes.extend([
        ram,
        Node::new(Kind::Mos6502, Point(200, 0), "CPU"),
        Node::new(Kind::Input, Point(0, 200), "Input"),
    ]);
    child.save(&path).unwrap();
    let module = import::module(&path).unwrap();
    let mut parent = Circuit::default();
    parent.nodes.extend([
        subcircuit::component(module.clone(), Point(0, 0)),
        subcircuit::component(module, Point(300, 0)),
    ]);
    let mut sim = Simulator::new(&parent);
    let first = sim.scope(&[0]).unwrap();
    let second = sim.scope(&[1]).unwrap();
    let bytes = rom::RomImage::from_bytes(&[0x6d]).unwrap();
    sim.patch_ram(first, 0, 1, &bytes);
    sim.patch_ram(first, child.nodes.len(), 1, &bytes);
    sim.patch_ram(second, usize::MAX, 1, &bytes);
    assert_eq!(
        sim.register_words(first, 0).unwrap().get(1),
        Signal::Bits(0x6d, 8)
    );
    assert_eq!(
        sim.register_words(second, 0).unwrap().get(1),
        Signal::Bits(0, 8)
    );

    sim.trace_cpu(Some((vec![1], 1)));
    assert!(sim.instructions().is_some());
    sim.trace_cpu(Some((vec![0], child.nodes.len() + 1)));
    assert!(sim.instructions().is_none());
}

#[test]
fn boxed_pin_layouts_preserve_pin_identity_and_keep_chip_and_symbol_geometry() {
    use circuit::{GRID, PinLayout};

    let mut rom = Node::new(Kind::Rom, Point(200, 0), "");
    rom.bits = 8;
    rom.rom = Some(std::sync::Arc::new(
        rom::RomImage::from_text("00,42").unwrap(),
    ));
    let mut address = Node::new(Kind::Input, Point(0, 0), "");
    address.bits = 2;
    address.initial = 1;
    let select = Node::new(Kind::Power, Point(0, 2 * GRID), "");
    let out = Point(420, GRID);
    let mut circuit = empty_with(
        vec![rom.clone(), address, select],
        vec![
            Wire(Point(0, 0), Point(200, 0)),
            Wire(Point(0, 2 * GRID), Point(200, 2 * GRID)),
            Wire(Point(260, GRID), out),
        ],
    );
    for layout in [
        PinLayout::AllRight,
        PinLayout::AllLeft,
        PinLayout::Split,
        PinLayout::Default,
    ] {
        rom.pin_layout = layout;
        circuit.set_node(0, rom.clone());
        circuit = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(circuit.nodes[0].pin_layout, layout);
        assert_eq!(Simulator::new(&circuit).at(out), Signal::Bits(0x42, 8));
        let pins = circuit.nodes[0].pins();
        let input_x = if layout == PinLayout::AllRight {
            5 * GRID
        } else {
            0
        };
        assert_eq!(pins[0].offset.0, input_x);
        assert_eq!(pins[1].offset.0, input_x);
        assert_eq!(
            pins[2].offset.0,
            match layout {
                PinLayout::AllLeft => 0,
                PinLayout::Default => 3 * GRID,
                _ => 5 * GRID,
            }
        );
    }

    let mut nand = Node::new(Kind::Nand, Point(0, 0), "");
    let native = nand.pins()[0].offset;
    nand.pin_layout = PinLayout::AllRight;
    assert!(!nand.supports_pin_layout());
    assert_eq!(nand.pins()[0].offset, native);
    rom.chip_view = true;
    rom.pin_layout = PinLayout::AllRight;
    assert!(!rom.supports_pin_layout());
    assert_eq!(rom.pins()[0].offset, rom.package().unwrap().offset(1));
}

#[test]
fn spi_sd_card_persists_sectors_and_runs_under_every_kernel() {
    use circuit::{GRID, PinLayout};
    use sim::Kernel;
    use std::io::{Read, Seek, SeekFrom};

    struct Master {
        sim: Simulator,
        miso: Point,
    }

    impl Master {
        fn drive(&mut self, pin: usize, level: bool) {
            self.sim.set_source(pin, bit(u64::from(level)));
            self.sim.settle();
        }

        fn byte(&mut self, byte: u8) -> u8 {
            let mut incoming = 0;
            for shift in (0..8).rev() {
                self.drive(2, byte & (1 << shift) != 0);
                self.drive(1, true);
                let read = self.sim.at(self.miso);
                assert!(matches!(read, Signal::Bits(0 | 1, 1)));
                incoming = (incoming << 1) | u8::from(read == bit(1));
                self.drive(1, false);
            }
            incoming
        }

        fn wait_for_byte(&mut self) -> u8 {
            for _ in 0..16 {
                let value = self.byte(0xff);
                if value != 0xff {
                    return value;
                }
            }
            panic!("SD card did not respond");
        }

        fn command(&mut self, number: u8, argument: u32, crc: u8) -> u8 {
            self.byte(0x40 | number);
            for byte in argument.to_be_bytes() {
                self.byte(byte);
            }
            self.byte(crc);
            self.wait_for_byte()
        }

        fn read_sector(&mut self) -> Vec<u8> {
            assert_eq!(self.wait_for_byte(), 0xfe);
            let data = (0..512).map(|_| self.byte(0xff)).collect();
            self.byte(0xff);
            self.byte(0xff);
            data
        }

        fn write_sector(&mut self, token: u8, pattern: &[u8]) {
            self.byte(token);
            for &byte in pattern {
                self.byte(byte);
            }
            self.byte(0xff);
            self.byte(0xff);
            assert_eq!(self.wait_for_byte(), 0x05);
            assert_eq!(self.byte(0xff), 0);
            assert_eq!(self.byte(0xff), 0xff);
        }
    }

    for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("card & image.img");
        let mut card = Node::new(Kind::SdCard, Point(200, 0), "Storage");
        card.sd_card.image = image.to_str().unwrap().into();
        card.sd_card.size_mib = 1;
        let pins = card.pins();
        let miso = Point(460, GRID);
        let mut circuit = Circuit::default();
        circuit.nodes.push(card.clone());
        for (index, pin) in pins[..3].iter().enumerate() {
            let mut node = Node::new(Kind::Input, Point(0, pin.offset.1), pin.name);
            node.initial = u64::from(index == 2);
            circuit.wire_path(&[node.pos, card.transform(pin.offset)]);
            circuit.nodes.push(node);
        }
        circuit.wire_path(&[card.transform(pins[3].offset), miso]);
        let options = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(options.nodes, circuit.nodes);

        let mut master = Master {
            sim: Simulator::with_kernel(&circuit, kernel),
            miso,
        };
        master.drive(3, false);
        assert_eq!(master.sim.at(miso), Signal::Z);
        assert!(!image.exists());
        logic_workbench::sdcard::mount(&mut master.sim, card.sd_card.image.clone());
        master.sim.settle();
        assert_eq!(master.sim.at(miso), bit(1));
        assert_eq!(master.command(0, 0, 0x01), 0x09);
        assert!(!image.exists());
        assert_eq!(master.command(0, 0, 0x95), 1);
        assert_eq!(image.metadata().unwrap().len(), 1_048_576);
        master.drive(3, true);
        assert_eq!(master.sim.at(miso), Signal::Z);
        master.drive(3, false);
        assert_eq!(master.command(8, 0x1aa, 0x87), 1);
        assert_eq!(
            (0..4).map(|_| master.byte(0xff)).collect::<Vec<_>>(),
            [0, 0, 1, 0xaa]
        );
        assert_eq!(master.command(55, 0, 1), 1);
        master.drive(3, true);
        master.drive(3, false);
        assert_eq!(master.command(41, 1 << 30, 1), 0);
        for layout in PinLayout::ALL {
            master.drive(3, true);
            let mut changed = circuit.clone();
            card.pin_layout = layout;
            changed.set_node(0, card.clone());
            let saved = Circuit::from_json(&changed.to_json()).unwrap();
            assert_eq!(saved.nodes, changed.nodes);
            assert_eq!(saved.wires, changed.wires);
            master.sim = master.sim.after_edit(&circuit, &saved);
            circuit = saved;
            assert_eq!(master.sim.at(miso), Signal::Z);
            master.drive(3, false);
            assert_eq!(master.command(58, 0, 1), 0, "{kernel:?} {layout:?}");
            assert_eq!(
                (0..4).map(|_| master.byte(0xff)).collect::<Vec<_>>(),
                [0xc0, 0xff, 0x80, 0]
            );
        }
        assert_eq!(master.command(17, 2048, 1), 0x20);

        assert_eq!(master.command(17, 1, 1), 0);
        assert_eq!(master.read_sector(), vec![0; 512]);
        let pattern: Vec<_> = (0..512).map(|i| (i * 43) as u8).collect();
        let other = vec![0x69; 512];
        let last = vec![0x17; 512];

        assert_eq!(master.command(24, 1, 1), 0);
        master.byte(0xfe);
        for &byte in &pattern[..100] {
            master.byte(byte);
        }
        master.drive(3, true);
        master.drive(3, false);
        assert_eq!(master.command(17, 1, 1), 0);
        assert_eq!(master.read_sector(), vec![0; 512]);

        assert_eq!(master.command(24, 1, 1), 0);
        master.write_sector(0xfe, &pattern);
        assert_eq!(master.command(25, 2, 1), 0);
        master.write_sector(0xfc, &other);
        master.write_sector(0xfc, &last);
        master.byte(0xfd);
        assert_eq!(master.byte(0xff), 0);
        assert_eq!(master.byte(0xff), 0xff);

        let mut edited = circuit.clone();
        edited
            .nodes
            .push(Node::new(Kind::Note, Point(0, 500), "Unrelated edit"));
        master.sim = master.sim.after_edit(&circuit, &edited);
        assert_eq!(master.command(18, 1, 1), 0);
        assert_eq!(master.read_sector(), pattern);
        assert_eq!(master.read_sector(), other);
        assert_eq!(master.read_sector(), last);
        assert_eq!(master.command(12, 0, 1), 0);
        assert_eq!(master.byte(0xff), 0);
        assert_eq!(master.byte(0xff), 0xff);
        assert!(master.sim.sd_card_error(0, 0).is_none());
        drop(master);

        let mut file = std::fs::File::open(image).unwrap();
        file.seek(SeekFrom::Start(512)).unwrap();
        let mut disk = vec![0; 1536];
        file.read_exact(&mut disk).unwrap();
        assert_eq!(&disk[..512], pattern);
        assert_eq!(&disk[512..1024], other);
        assert_eq!(&disk[1024..], last);
    }
}
