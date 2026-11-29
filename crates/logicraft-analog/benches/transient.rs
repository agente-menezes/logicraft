use logicraft_analog::analog::{Integration, Solver};
use logicraft_formats::analog_examples::Example;
use std::{hint::black_box, time::Instant};

const STEPS: usize = 65_536;

fn main() {
    let fixture = Example::GROUPS
        .iter()
        .flat_map(|(_, examples)| *examples)
        .find(|example| example.id == "bandpass")
        .unwrap();
    let circuit = fixture.circuit().unwrap();
    for integration in [Integration::Trapezoidal, Integration::ExactRcRl] {
        let mut settings = circuit.analog.unwrap();
        settings.integration = integration;
        let started = Instant::now();
        let mut solver = Solver::new(black_box(&circuit), settings);
        let setup = started.elapsed();

        let started = Instant::now();
        for _ in 0..STEPS {
            black_box(solver.advance());
        }
        let nanos = started.elapsed().as_secs_f64() * 1e9 / STEPS as f64;
        let sample = solver.sample_with_flow(false);
        assert_eq!(sample.error, None);
        assert!(sample.time >= settings.step() * (STEPS - 1) as f64);
        println!("{integration:?}  {setup:?} setup  {nanos:.1} ns/step");
    }
}
