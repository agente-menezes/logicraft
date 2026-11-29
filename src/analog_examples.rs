use crate::format::CircuitDocument as _;
use super::{Part, TraceChannel, TraceTarget};
use crate::circuit::{Circuit, Kind};

#[derive(Clone, Copy)]
pub struct Example {
    pub id: &'static str,
    pub title: &'static str,
    json: &'static str,
}

macro_rules! example {
    ($id:literal, $title:literal) => {
        Example {
            id: $id,
            title: $title,
            json: include_str!(concat!("../examples/analog/", $id, ".logicraft")),
        }
    };
}

impl Example {
    pub const GROUPS: &[(&str, &[Self])] = &[
        (
            "Fundamentals",
            &[
                example!("ohms", "Ohm’s law"),
                example!("resistors", "Series and parallel resistors"),
                example!("voltdivide", "Voltage dividers"),
                example!("potdivide", "Potentiometer divider"),
            ],
        ),
        (
            "Passive filters",
            &[
                example!("filt-hipass", "RC high-pass filter"),
                example!("filt-lopass", "RC low-pass sweep"),
                example!("filt-hipass-l", "RL high-pass filter"),
                example!("bandpass", "RLC band-pass filter"),
            ],
        ),
        (
            "Diodes and rectifiers",
            &[
                example!("rectify", "Half-wave rectifier"),
                example!("fullrect", "Bridge rectifier"),
                example!("fullrectf", "Bridge rectifier with filter"),
                example!("zenerref", "Zener voltage reference"),
            ],
        ),
        (
            "Amplifiers",
            &[
                example!("amp-invert", "Inverting amplifier"),
                example!("amp-noninvert", "Noninverting amplifier"),
                example!("amp-follower", "Voltage follower"),
                example!("amp-sum", "Summing amplifier"),
            ],
        ),
        (
            "Switches and power",
            &[
                example!("cap", "Capacitor charge and discharge"),
                example!("3way", "Two-location switch circuit"),
                example!("powerfactor1", "Inductive load"),
                example!("powerfactor2", "Power-factor correction"),
            ],
        ),
        (
            "Bipolar transistors",
            &[
                example!("npn", "NPN characteristics"),
                example!("pnp", "PNP characteristics"),
                example!("transswitch", "Bipolar transistor switch"),
                example!("follower", "Emitter follower"),
                example!("ceamp", "Common-emitter amplifier"),
            ],
        ),
        (
            "MOSFETs",
            &[
                example!("nmosfet", "N-channel characteristics"),
                example!("pmosfet", "P-channel characteristics"),
                example!("mosswitch", "MOSFET switch"),
            ],
        ),
    ];

    pub fn traces(self, circuit: &Circuit) -> Vec<TraceChannel> {
        let voltage = |index: usize, label: &str| {
            let node = &circuit.nodes[index];
            let pins = node.pins();
            let pin = |i: usize| node.transform(pins[i].offset);
            let target = if pins.len() == 1 {
                TraceTarget::Voltage(pin(0))
            } else {
                TraceTarget::VoltageBetween(pin(0), pin(1))
            };
            TraceChannel {
                target,
                label: label.into(),
            }
        };
        let current = |index, label: &str| TraceChannel {
            target: TraceTarget::Current(index),
            label: label.into(),
        };
        match self.id {
            "ohms" => vec![
                voltage(1, "Supply"),
                current(0, "100 Ω"),
                current(3, "1 kΩ"),
            ],
            "resistors" => vec![
                voltage(0, "Supply"),
                current(0, "Source branch"),
                current(4, "100 Ω branch"),
            ],
            "filt-hipass" => vec![voltage(4, "Input"), voltage(2, "Output")],
            "filt-lopass" | "filt-hipass-l" => vec![voltage(4, "Input"), voltage(0, "Output")],
            "bandpass" => vec![voltage(5, "Input"), voltage(3, "Output")],
            "rectify" | "3way" => vec![voltage(0, "Supply"), voltage(1, "Load")],
            "fullrect" => vec![voltage(0, "Input"), voltage(5, "Rectified output")],
            "fullrectf" => vec![voltage(0, "Input"), voltage(6, "Filtered output")],
            "zenerref" => vec![
                voltage(0, "Input"),
                voltage(3, "Reference"),
                current(1, "Zener"),
            ],
            "amp-invert" | "amp-noninvert" => vec![voltage(0, "Input"), voltage(5, "Output")],
            "amp-follower" => vec![voltage(0, "Input"), voltage(3, "Output")],
            "amp-sum" => vec![
                voltage(5, "Sine input"),
                voltage(6, "Square input"),
                voltage(7, "Output"),
            ],
            "cap" => vec![voltage(2, "Capacitor"), current(2, "Capacitor")],
            "powerfactor1" | "powerfactor2" => vec![
                voltage(0, "Supply"),
                current(0, "Source branch"),
                current(2, "Inductor"),
            ],
            "npn" => vec![voltage(0, "Base bias"), current(3, "Collector")],
            "pnp" => vec![voltage(0, "Base bias"), current(1, "Collector")],
            "transswitch" => vec![voltage(4, "Load"), current(1, "Collector")],
            "follower" => vec![voltage(5, "Input"), voltage(8, "Output")],
            "ceamp" => vec![voltage(8, "Input"), voltage(10, "Output")],
            "nmosfet" => vec![voltage(1, "Gate"), current(0, "Drain")],
            "pmosfet" => vec![voltage(0, "Gate"), current(1, "Drain")],
            "mosswitch" => vec![voltage(1, "Load"), current(2, "Drain")],
            _ => circuit
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, node)| node.kind == Kind::Analog(Part::Probe))
                .map(|(index, node)| voltage(index, node.display_label()))
                .collect(),
        }
    }

    pub fn circuit(self) -> Result<Circuit, String> {
        Circuit::from_json(self.json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analog::Solver;

    #[test]
    fn examples_load_compact_and_keep_their_wiring_after_saving() {
        for example in Example::GROUPS.iter().flat_map(|(_, group)| *group) {
            let circuit = example.circuit().unwrap();
            for node in &circuit.nodes {
                let pins = node.pins();
                for a in &pins {
                    for b in &pins {
                        let delta = b.offset - a.offset;
                        assert!(
                            delta.0.abs() <= 80 && delta.1.abs() <= 80,
                            "{} still has a long lead on {}",
                            example.id,
                            node.name()
                        );
                    }
                }
            }
            assert_eq!(
                circuit.to_json(),
                example.json,
                "{} is not canonical",
                example.id
            );
            let reopened = Circuit::from_json(&circuit.to_json()).unwrap();
            assert_eq!(circuit.nodes, reopened.nodes, "{}", example.id);
            assert_eq!(circuit.wires, reopened.wires, "{}", example.id);
        }
    }

    #[test]
    fn voltage_follower_carries_voltage_without_current_on_its_inputs() {
        use crate::circuit::{Point, Wire};

        let circuit = Example::GROUPS
            .iter()
            .flat_map(|(_, group)| *group)
            .find(|example| example.id == "amp-follower")
            .unwrap()
            .circuit()
            .unwrap();
        let mut solver = Solver::new(&circuit, circuit.analog.unwrap());
        for _ in 0..1000 {
            assert!(solver.advance());
        }
        let sample = solver.sample_with_flow(true);
        let input = Wire(Point(120, 100), Point(240, 100));
        let feedback = Wire(Point(240, 280), Point(400, 280));
        let load = Wire(Point(400, 200), Point(480, 200));
        assert!(sample.voltage(input.0).unwrap() > 4.0);
        assert!(sample.voltage(feedback.0).unwrap() > 4.0);
        assert!(sample.wire_current(input, 180.0).unwrap().abs() < 1e-15);
        assert!(sample.wire_current(feedback, 300.0).unwrap().abs() < 1e-15);
        let current = sample.wire_current(load, 440.0).unwrap();
        assert!((current - sample.voltage(load.1).unwrap() / 1000.0).abs() < 1e-10);
        assert!(current > 0.004);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn larger_circuits_keep_reference_waveforms_with_the_native_kernel() {
        use crate::circuit::{Kind, Node, Point};

        for example in Example::GROUPS
            .iter()
            .flat_map(|(_, group)| *group)
            .filter(|example| ["follower", "fullrectf", "ceamp"].contains(&example.id))
        {
            let circuit = example.circuit().unwrap();
            let mut padded = circuit.clone();
            for offset in 0..32 {
                let start = Point(-2000 + offset * 100, -2000);
                padded
                    .nodes
                    .push(Node::new(Kind::Analog(Part::Resistor), start, ""));
            }
            let mut original = Solver::new(&circuit, circuit.analog.unwrap());
            let mut expanded = Solver::new(&padded, padded.analog.unwrap());
            assert!(expanded.base.size() >= crate::analog::matrix::DENSE_KERNEL_MIN_SIZE);
            for tick in 0..256 {
                assert!(original.advance(), "{} at {tick}", example.id);
                assert!(
                    expanded.advance(),
                    "{} at {tick}: {:?}",
                    example.id,
                    expanded.sample().error
                );
                let expected = original.sample();
                let actual = expanded.sample();
                for &point in original.points.keys() {
                    let expected = expected.voltage(point).unwrap();
                    let actual = actual.voltage(point).unwrap();
                    assert!(
                        (actual - expected).abs() < 1e-5,
                        "{} at {tick}, {point:?}: {actual} vs {expected}",
                        example.id
                    );
                }
                for (expected, actual) in expected.currents.iter().zip(&actual.currents) {
                    match (expected, actual) {
                        (Some(expected), Some(actual)) => {
                            assert!(
                                (actual - expected).abs() < 1e-7,
                                "{} at {tick}: {actual} A vs {expected} A",
                                example.id
                            );
                        }
                        _ => assert_eq!(expected, actual, "{} at {tick}", example.id),
                    }
                }
            }
        }
    }

    #[test]
    fn ported_examples_match_circuitjs1_terminal_voltages_and_branch_currents() {
        let mut rows = include_str!("../tests/fixtures/circuitjs/analog-observations.tsv")
            .lines()
            .skip(1)
            .peekable();
        let mut failures = Vec::new();
        let mut compared = 0;
        let mut cases = Vec::new();
        for &example in Example::GROUPS.iter().flat_map(|(_, group)| *group) {
            cases.push((example, example.id.to_owned(), &[][..]));
            let events: &[(usize, usize)] = match example.id {
                "resistors" => &[(50, 1), (500, 2), (2000, 1)],
                "cap" => &[(200, 1), (1000, 1)],
                "3way" => &[(50, 2), (500, 3), (2000, 2)],
                "transswitch" => &[(200, 3), (1000, 3)],
                "mosswitch" => &[(200, 0), (1000, 0)],
                _ => continue,
            };
            cases.push((example, format!("{}-switching", example.id), events));
        }
        'examples: for (example, case, events) in cases {
            let mut circuit = example.circuit().unwrap();
            let pins = circuit
                .nodes
                .iter()
                .flat_map(|node| {
                    node.pins()
                        .into_iter()
                        .map(|pin| node.transform(pin.offset))
                })
                .collect::<Vec<_>>();
            let mut solver = Solver::new(&circuit, circuit.analog.unwrap());
            let traces = example.traces(&circuit);
            assert!(!traces.is_empty());
            for channel in traces {
                solver.add_trace(channel);
            }
            assert!(solver.sample().trace_channels.iter().any(Option::is_some));
            let mut completed = 0;
            let mut max_voltage = (0.0_f64, String::new());
            let mut max_current = (0.0_f64, String::new());
            let mut samples = 0;
            while let Some(row) =
                rows.next_if(|line| line.split('\t').next() == Some(case.as_str()))
            {
                let [_, step, time, voltages, currents] =
                    row.split('\t').collect::<Vec<_>>().try_into().unwrap();
                let step = step.parse().unwrap();
                let expected_time: f64 = time.parse().unwrap();
                while completed < step {
                    if let Some(&(_, index)) = events.iter().find(|&&(when, _)| when == completed) {
                        circuit.nodes[index].initial ^= 1;
                        solver = solver.after_switch(&circuit);
                    }

                    if !solver.advance() {
                        failures.push(format!(
                            "{} step {}: {:?}",
                            case,
                            completed + 1,
                            solver.sample().error
                        ));
                        while rows
                            .next_if(|line| line.split('\t').next() == Some(case.as_str()))
                            .is_some()
                        {}
                        continue 'examples;
                    }
                    completed += 1;
                }
                let sample = solver.sample();
                assert!(
                    (sample.time - expected_time).abs() < 1e-10,
                    "{} step {step}: {} != {expected_time}",
                    case,
                    sample.time
                );
                let expected_voltages = voltages
                    .split_whitespace()
                    .map(|v| v.parse::<f64>().unwrap())
                    .collect::<Vec<_>>();
                assert_eq!(expected_voltages.len(), pins.len());
                for (index, (&point, expected)) in pins.iter().zip(expected_voltages).enumerate() {
                    let actual = sample.voltage(point).unwrap();
                    let error = (actual - expected).abs();
                    if error > max_voltage.0 {
                        max_voltage = (
                            error,
                            format!(
                                "step {step}, pin {index} at {point:?}: {actual:.7} V vs {expected:.7} V"
                            ),
                        );
                    }
                    compared += 1;
                }
                let expected_currents = currents.split_whitespace().collect::<Vec<_>>();
                assert_eq!(expected_currents.len(), circuit.nodes.len());
                for (index, expected) in expected_currents.iter().enumerate() {
                    if *expected == "_" {
                        continue;
                    }
                    let expected: f64 = expected.parse().unwrap();
                    let actual = sample.currents[index].unwrap();
                    let error = (actual - expected).abs();
                    if error > max_current.0 {
                        max_current = (
                            error,
                            format!(
                                "step {step}, branch {index}: {actual:.7} A vs {expected:.7} A"
                            ),
                        );
                    }
                    compared += 1;
                }
                samples += 1;
            }
            assert_eq!(samples, 8, "{}", case);
            // CircuitJS1's first Newton solve leaves the open switch's base
            // slightly above its settled DC bias. Its leakage is sub-nanoamp.
            let voltage_tolerance = if example.id == "transswitch" {
                0.002
            } else {
                0.001
            };
            if max_voltage.0 > voltage_tolerance || max_current.0 > 0.0001 {
                failures.push(format!(
                    "{}: worst voltage {} ({:.4e}), worst current {} ({:.4e})",
                    case, max_voltage.1, max_voltage.0, max_current.1, max_current.0
                ));
            }
        }
        assert!(rows.next().is_none());
        assert!(failures.is_empty(), "{}", failures.join("\n"));
        assert_eq!(compared, 4104);
    }
}
