use logic_workbench::circuit::Circuit;
use logic_workbench::format::CircuitDocument as _;
use logic_workbench::import::{circuitjs, digital, digital_fsm, logisim};
use rstest::rstest;
use std::sync::Arc;

/// Deterministic damage: truncations, single-character replacements and
/// numbers swapped for extreme values.
fn mutations(seed: &str) -> Vec<String> {
    const REPLACEMENTS: &[&str] = &[
        "{", "}", "[", "]", "\"", "<", ">", "/", "=", ",", ":", "-", "0", "9", " ", "\n", "x",
        "\u{0}", "é", "",
    ];
    const NUMBERS: &[&str] = &[
        "0",
        "-1",
        "1",
        "255",
        "65536",
        "4294967296",
        "99999999999999999999",
        "1e309",
        "-0.0",
        "0.5",
        "NaN",
        "18446744073709551615",
    ];

    let mut state = 0x9e37_79b9_7f4a_7c15_u64 ^ seed.len() as u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let boundaries: Vec<usize> = seed.char_indices().map(|(index, _)| index).collect();
    let mut out = Vec::new();
    for step in 0..40 {
        let cut = boundaries[boundaries.len() * step / 40];
        out.push(seed[..cut].to_owned());
    }
    for _ in 0..300 {
        let at = boundaries[next() as usize % boundaries.len()];
        let width = seed[at..].chars().next().map_or(0, char::len_utf8);
        let replacement = REPLACEMENTS[next() as usize % REPLACEMENTS.len()];
        out.push(format!(
            "{}{replacement}{}",
            &seed[..at],
            &seed[at + width..]
        ));
    }
    let digits: Vec<(usize, usize)> = {
        let bytes = seed.as_bytes();
        let mut runs = Vec::new();
        let mut index = 0;
        while index < bytes.len() {
            if bytes[index].is_ascii_digit() {
                let start = index;
                while index < bytes.len() && (bytes[index].is_ascii_digit() || bytes[index] == b'.')
                {
                    index += 1;
                }
                runs.push((start, index));
            } else {
                index += 1;
            }
        }
        runs
    };
    for _ in 0..if digits.is_empty() { 0 } else { 400 } {
        let (start, end) = digits[next() as usize % digits.len()];
        let number = NUMBERS[next() as usize % NUMBERS.len()];
        out.push(format!("{}{number}{}", &seed[..start], &seed[end..]));
    }
    out
}

/// A reader must reject or accept damaged input without panicking, and
/// whatever it accepts must save, reload and simulate.
fn survive(name: &str, seed: &str, read: fn(&str) -> Result<Circuit, String>) {
    assert!(read(seed).is_ok(), "{name}: the seed itself must be valid");
    let mut accepted = 0;
    for text in mutations(seed) {
        let outcome = std::panic::catch_unwind(|| {
            let Ok(circuit) = read(&text) else {
                return false;
            };
            let saved = circuit.to_json();
            let reread = Circuit::from_json(&saved).expect("a saved circuit reloads");
            assert_eq!(reread.to_json(), saved, "saving is stable");
            // Large memories are valid but slow to allocate in a test.
            if circuit.nodes.iter().all(|node| node.address_bits <= 12) {
                if let Some(settings) = circuit.analog {
                    let mut solver = logic_workbench::analog::Solver::new(&circuit, settings);
                    for _ in 0..5 {
                        solver.advance();
                    }
                } else {
                    let mut sim = logic_workbench::sim::Simulator::new(&circuit);
                    sim.settle();
                }
            }
            true
        });
        match outcome {
            Ok(valid) => accepted += usize::from(valid),
            Err(_) => panic!("{name} failed on:\n{text}"),
        }
    }
    assert!(accepted > 0, "{name}: no mutation was accepted");
}

fn native_digital_seed() -> String {
    let mut digital = Circuit::half_adder();
    for (kind, at) in [
        (logic_workbench::circuit::Kind::Splitter, 0),
        (logic_workbench::circuit::Kind::Rom, 1),
        (logic_workbench::circuit::Kind::CounterPreset, 2),
        (logic_workbench::circuit::Kind::Mux, 3),
        (logic_workbench::circuit::Kind::Terminal, 4),
        (logic_workbench::circuit::Kind::MatrixDisplay, 5),
        (logic_workbench::circuit::Kind::Shift, 6),
        (logic_workbench::circuit::Kind::RamDual, 7),
        (logic_workbench::circuit::Kind::Clock, 8),
        (logic_workbench::circuit::Kind::BitExtend, 9),
    ] {
        let mut node = logic_workbench::circuit::Node::new(
            kind,
            logic_workbench::circuit::Point(600, at * 200),
            "",
        );
        node.bits = 8;
        node.inputs = 3;
        node.selector_bits = 2;
        node.address_bits = 4;
        node.frequency = 5;
        node.count_max = 9;
        node.rom = Some(Arc::new(
            logic_workbench::rom::RomImage::from_text("1,2,3*ff").unwrap(),
        ));
        digital.nodes.push(node);
    }
    digital.nodes.push(logic_workbench::subcircuit::component(
        logic_workbench::chips::definition(0),
        logic_workbench::circuit::Point(900, 0),
    ));
    digital.to_json()
}

#[test]
fn damaged_native_digital_documents_never_panic() {
    survive("native digital", &native_digital_seed(), Circuit::from_json);
}

fn read_circuitjs(text: &str) -> Result<Circuit, String> {
    circuitjs::parse(text).map(|(circuit, _)| circuit)
}

fn read_logisim(text: &str) -> Result<Circuit, String> {
    logisim::parse(text).map(|(circuit, _)| circuit)
}

type Reader = fn(&str) -> Result<Circuit, String>;

#[rstest]
#[case::native_analog(
    "native analog",
    include_str!("../../../crates/logicraft-formats/examples/analog/ceamp.logicraft"),
    Circuit::from_json,
)]
#[case::digital_legacy(
    "Digital",
    include_str!("../../fixtures/legacy/voltdivide.logicraft"),
    digital::from_xml,
)]
#[case::digital_logic(
    "Digital logic",
    include_str!("../../fixtures/damaged/logic.dig").trim_end(),
    digital::from_xml,
)]
#[case::circuitjs_amplifier(
    "CircuitJS1",
    include_str!("../../fixtures/circuitjs/circuits/ceamp.txt"),
    read_circuitjs,
)]
#[case::circuitjs_switches(
    "CircuitJS1 switches",
    include_str!("../../fixtures/circuitjs/circuits/potdivide.txt"),
    read_circuitjs,
)]
#[case::logisim_evolution(
    "Logisim-evolution",
    include_str!("../../fixtures/damaged/nested.circ").trim_end(),
    read_logisim,
)]
#[case::digital_state_machine(
    "Digital state machine",
    "<fsm><states><state><values>Y=1</values><position x=\"0\" y=\"0\"/><number>0</number><name>a</name><radius>70</radius><isInitial>true</isInitial></state>\
         <state><values></values><position x=\"200\" y=\"0\"/><number>1</number><name>b</name><radius>70</radius></state></states>\
         <transitions><transition><values></values><position x=\"100\" y=\"0\"/><fromState reference=\"../../../states/state\"/>\
         <toState reference=\"../../../states/state[2]\"/><condition>A</condition></transition></transitions></fsm>",
    digital_fsm::compile
)]
fn damaged_documents_never_panic(#[case] name: &str, #[case] seed: &str, #[case] reader: Reader) {
    survive(name, seed, reader);
}
