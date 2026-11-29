use super::support::bit;
use logic_workbench::circuit::{Circuit, Kind, Point, Signal};
use logic_workbench::examples::Example;
use logic_workbench::format::CircuitDocument as _;
use logic_workbench::sim::{Simulator, TruthTable};
use logic_workbench::{circuit, import, keypad, sim};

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
