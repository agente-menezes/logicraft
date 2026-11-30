use super::support::{bit, circuit_with_sources, empty_with};
use logic_workbench::circuit::{Circuit, Kind, Node, Point, Signal, Wire};
use logic_workbench::format::CircuitDocument as _;
use logic_workbench::sim::{Simulator, TruthTable};
use logic_workbench::{bus, circuit, import, matrix, sim};
use rstest::rstest;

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
}

#[rstest]
#[case::input_overflow("64,1", "1", "Bus positions and widths must fit within 64 bits.")]
#[case::overlapping_inputs(
    "0-2,2-3",
    "4",
    "Input ranges must cover each bit once, starting at bit 0."
)]
#[case::missing_low_bits(
    "2-3",
    "2",
    "Input ranges must cover each bit once, starting at bit 0."
)]
#[case::output_outside_input("4", "7-4", "An output refers to a bit outside the input bus.")]
#[case::zero_width("0", "1", "Bus positions and widths must fit within 64 bits.")]
fn splitter_reports_why_a_port_specification_is_invalid(
    #[case] inputs: &str,
    #[case] outputs: &str,
    #[case] reason: &str,
) {
    assert_eq!(
        bus::Splitter::new(inputs.into(), outputs.into(), 1).ports,
        Err(reason)
    );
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
    let partial = Signal::PartialBus {
        value: 6,
        driven: 15,
        width: 8,
    };
    assert_eq!(sim.at(Point(20, 40)), partial);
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
