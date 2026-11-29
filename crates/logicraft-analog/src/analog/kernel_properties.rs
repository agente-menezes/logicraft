use super::{Integration, Part, Solver};
use crate::circuit::{Circuit, Kind, Node, Point};
use proptest::prelude::*;

fn component(part: Part, x: i32) -> Node {
    Node::new(Kind::Analog(part), Point(x, 0), "")
}

proptest! {
    #[test]
    fn hybrid_series_rlc_matches_the_underdamped_step_response(
        source_value in -12.0..12.0_f64,
        inductance in 0.5e-6..2e-6_f64,
        capacitance_uf in 0.5..2.0_f64,
        damping_ratio in 0.05..0.95_f64,
        step_ns in 100..=3000u32,
    ) {
        let capacitance = capacitance_uf * 1e-6;
        let omega_0 = (inductance * capacitance).sqrt().recip();
        let alpha = damping_ratio * omega_0;
        let omega = (omega_0 * omega_0 - alpha * alpha).sqrt();
        let resistance = 2.0 * inductance * alpha;
        let mut source = component(Part::DcRail, 0);
        source.analog.set_value(Part::DcRail, source_value);
        let mut resistor = component(Part::Resistor, 0);
        resistor.analog.set_value(Part::Resistor, resistance);
        let mut inductor = component(Part::Inductor, 80);
        inductor.analog.set_value(Part::Inductor, inductance);
        inductor.analog.set_series_resistance(0.0);
        let mut capacitor = component(Part::Capacitor, 160);
        capacitor.analog.set_value(Part::Capacitor, capacitance_uf);
        capacitor.analog.set_series_resistance(0.0);

        let mut circuit = Circuit::analog_circuit();
        circuit.nodes = vec![source, resistor, inductor, capacitor, component(Part::Ground, 240)];
        let settings = circuit.analog.as_mut().unwrap();
        settings.integration = Integration::ExactRcRl;
        settings.step_ns = step_ns;
        let settings = *settings;
        let mut solver = Solver::new(&circuit, settings);
        for _ in 0..24 {
            prop_assert!(solver.advance());
            prop_assert!(solver.exact.is_some());
            let sample = solver.sample();
            let (sine, cosine) = (omega * sample.time).sin_cos();
            let envelope = (-alpha * sample.time).exp();
            // Zero initial charge/current, with C v'' + (R C/L) v' + v/L = V/L.
            let voltage = source_value * (1.0 - envelope * (cosine + alpha / omega * sine));
            let current = source_value / (inductance * omega) * envelope * sine;
            let actual_voltage = sample.voltage(Point(160, 0)).unwrap();
            prop_assert!((actual_voltage - voltage).abs() <= 1e-9, "capacitor voltage {} vs {}", actual_voltage, voltage);
            for measured in &sample.currents[1..=3] {
                let measured = measured.unwrap();
                prop_assert!((measured - current).abs() <= 1e-9, "branch current {} vs {}", measured, current);
            }
        }
    }

    #[test]
    fn numerical_rc_integrators_follow_their_discrete_poles(
        source_value in -12.0..12.0_f64,
        initial_voltage in -10.0..10.0_f64,
        resistance in 0.3..30.0_f64,
        capacitance_uf in 0.5..5.0_f64,
        step_ns in 100..=12000u32,
    ) {
        let mut source = component(Part::DcRail, 0);
        source.analog.set_value(Part::DcRail, source_value);
        let mut resistor = component(Part::Resistor, 0);
        resistor.analog.set_value(Part::Resistor, resistance);
        let mut capacitor = component(Part::Capacitor, 80);
        capacitor.analog.set_value(Part::Capacitor, capacitance_uf);
        capacitor.analog.set_extra(Part::Capacitor, 0, initial_voltage);
        capacitor.analog.set_series_resistance(0.0);
        let mut circuit = Circuit::analog_circuit();
        circuit.nodes = vec![source, resistor, capacitor, component(Part::Ground, 160)];

        for integration in [Integration::BackwardEuler, Integration::Trapezoidal] {
            let settings = super::Settings { integration, step_ns };
            let ratio = settings.step() / (resistance * capacitance_uf * 1e-6);
            let pole = match integration {
                Integration::BackwardEuler => 1.0 / (1.0 + ratio),
                Integration::Trapezoidal => (2.0 - ratio) / (2.0 + ratio),
                Integration::ExactRcRl => unreachable!(),
            };
            let mut solver = Solver::new(&circuit, settings);
            prop_assert!(solver.advance());
            // Test the recurrence after startup, which can specify an initial
            // capacitor current independently of its voltage.
            let first = solver.sample().voltage(Point(80, 0)).unwrap();
            for step in 1..=16 {
                prop_assert!(solver.advance());
                let sample = solver.sample();
                let expected = source_value + (first - source_value) * pole.powi(step);
                let actual = sample.voltage(Point(80, 0)).unwrap();
                prop_assert!((actual - expected).abs() <= 1e-10, "{:?}: {} vs {}", integration, actual, expected);
                let current = (source_value - expected) / resistance;
                prop_assert!((sample.currents[2].unwrap() - current).abs() <= 1e-9);
            }
        }
    }
}
