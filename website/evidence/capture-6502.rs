use logicraft_circuit::{
    circuit::{Kind, Signal},
    examples::Example,
};
use logicraft_digital::sim::Simulator;

fn hex(signal: Signal, width: usize) -> String {
    match signal {
        Signal::Bits(value, _) => format!("{value:0width$X}"),
        _ => String::from(""),
    }
}

fn main() {
    let circuit = Example::Mos6502System.circuit();
    let node = |kind| {
        circuit
            .nodes
            .iter()
            .position(|node| node.kind == kind)
            .unwrap()
    };
    let cpu = node(Kind::Mos6502);
    let clock = node(Kind::Clock);
    let ram = circuit
        .nodes
        .iter()
        .position(|node| node.label == "32 KiB RAM")
        .unwrap();
    let pins = circuit.nodes[cpu].pins();
    let pin = |index: usize| circuit.nodes[cpu].transform(pins[index].offset);
    let mut sim = Simulator::new(&circuit);
    sim.trace_cpu(Some((Vec::new(), cpu)));
    println!("cycle,address,operation,data,ram_before,ram_after,instruction");
    for cycle in 1..=48 {
        sim.set_source(clock, Signal::Bits(1, 1));
        sim.settle();
        let address = hex(sim.at(pin(7)), 4);
        let reading = sim.at(pin(8)) == Signal::Bits(1, 1);
        let data = hex(sim.at(pin(if reading { 6 } else { 10 })), 2);
        let ram_before = hex(sim.register_words(0, ram).unwrap().get(0x0200), 2);
        sim.set_source(clock, Signal::Bits(0, 1));
        sim.settle();
        let ram_after = hex(sim.register_words(0, ram).unwrap().get(0x0200), 2);
        let trace = sim.instructions().unwrap();
        let instruction = trace
            .back()
            .map(|row| row.disassemble())
            .unwrap_or_default();
        let operation = if reading { "Read" } else { "Write" };
        println!("{cycle},{address},{operation},{data},{ram_before},{ram_after},{instruction}");
    }
}
