use logicraft_circuit::circuit::{Circuit, Signal};
use logicraft_digital::sim::{Kernel, Simulator};
use std::{hint::black_box, time::Instant};

const INPUT_PATTERNS: u64 = 4;
const REPETITIONS: u64 = 65_536;

fn main() {
    let circuit = Circuit::half_adder();
    let terminal = |label| {
        circuit
            .nodes
            .iter()
            .find(|node| node.label == label)
            .unwrap()
            .pos
    };
    let sum = terminal("SUM");
    let carry = terminal("CARRY");
    let drive = |sim: &mut Simulator, pattern: u64| {
        sim.set_source(0, Signal::Bits(pattern & 1, 1));
        sim.set_source(1, Signal::Bits(pattern >> 1, 1));
        sim.settle();
        (sim.at(sum), sim.at(carry))
    };

    for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
        let started = Instant::now();
        let mut sim = Simulator::with_kernel(black_box(&circuit), kernel);
        let setup = started.elapsed();
        for pattern in 0..INPUT_PATTERNS {
            let a = pattern & 1;
            let b = pattern >> 1;
            assert_eq!(
                drive(&mut sim, pattern),
                (Signal::Bits(a ^ b, 1), Signal::Bits(a & b, 1))
            );
        }

        let started = Instant::now();
        for update in 0..REPETITIONS {
            black_box(drive(&mut sim, black_box(update % INPUT_PATTERNS)));
        }
        let nanos = started.elapsed().as_secs_f64() * 1e9 / REPETITIONS as f64;
        println!("{kernel:?}  {setup:?} setup  {nanos:.1} ns/update");
    }
}
