use super::support::{bit, circuit_with_sources, empty_with};
use logic_workbench::circuit;
use logic_workbench::circuit::{Circuit, Kind, Node, Point, Signal, Wire};
use logic_workbench::examples::Example;
use logic_workbench::format::CircuitDocument as _;
use logic_workbench::sim::Simulator;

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
