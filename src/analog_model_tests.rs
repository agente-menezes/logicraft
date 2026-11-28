use super::{Integration, Part, Solver};
use crate::circuit::{Circuit, Kind, Node, Point};
use std::f64::consts::TAU;

const GND: Point = Point(0, 120);
const INPUT: Point = Point(0, 0);
const OUTPUT: Point = Point(120, 0);

fn component(part: Part, pins: &[Point]) -> Node {
    let mut node = Node::new(Kind::Analog(part), INPUT, "");
    node.analog.set_geometry(part, pins);
    node
}

fn valued(part: Part, pins: &[Point], value: f64) -> Node {
    let mut node = component(part, pins);
    node.analog.set_value(part, value);
    node
}

fn rail(point: Point, value: f64) -> Node {
    valued(Part::DcRail, &[point], value)
}

fn circuit(parts: Vec<Node>) -> Circuit {
    let mut circuit = Circuit::analog_circuit();
    circuit.nodes = parts;
    circuit.nodes.push(component(Part::Ground, &[GND]));
    circuit
}

fn solve(circuit: &Circuit) -> Solver {
    Solver::new(circuit, circuit.analog.unwrap())
}

fn step(solver: &mut Solver) -> super::Sample {
    assert!(solver.advance(), "{:?}", solver.sample().error);
    solver.sample_with_flow(true)
}

fn near(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() < tolerance,
        "{actual} vs {expected}"
    );
}

#[test]
fn additional_sources_generate_their_reference_waveforms() {
    let mut solver = solve(&circuit(vec![
        component(Part::Clock, &[INPUT]),
        component(Part::Am, &[Point(80, 0)]),
        component(Part::Fm, &[Point(160, 0)]),
        component(Part::Antenna, &[Point(240, 0)]),
        component(Part::Noise, &[Point(320, 0)]),
        component(Part::Noise, &[Point(400, 0)]),
        component(Part::AnalogOutput, &[INPUT]),
    ]));
    let initial = step(&mut solver);
    near(initial.voltage(INPUT).unwrap(), 5.0, 1e-12);
    near(initial.voltage(Point(80, 0)).unwrap(), 0.0, 1e-12);
    near(initial.voltage(Point(160, 0)).unwrap(), 0.0, 1e-12);
    near(initial.voltage(Point(240, 0)).unwrap(), 0.0, 1e-12);
    let dt = initial.time;
    let next = step(&mut solver);
    let t = TAU * dt;
    near(
        next.voltage(Point(80, 0)).unwrap(),
        2.5 * (1.0 + (t * 40.0).sin()) * (t * 1000.0).sin(),
        1e-13,
    );
    near(
        next.voltage(Point(160, 0)).unwrap(),
        5.0 * (t * (800.0 + 200.0 * (t * 40.0).sin())).sin(),
        1e-13,
    );
    let stations = [(3000.0, 12.0), (2710.0, 13.0), (2433.0, 14.0)];
    let antenna = stations
        .into_iter()
        .map(|(f, m)| (t * f).sin() * (1.3 + (t * m).sin()))
        .sum::<f64>()
        + (t * 2200.0).sin();
    near(next.voltage(Point(240, 0)).unwrap(), 3.0 * antenna, 1e-13);
    let noise = next.voltage(Point(320, 0)).unwrap();
    assert!((-5.0..=5.0).contains(&noise));
    assert_ne!(noise, initial.voltage(Point(320, 0)).unwrap());
    assert_ne!(noise, next.voltage(Point(400, 0)).unwrap());
    for _ in 0..1000 {
        assert!(solver.advance());
    }
    near(solver.sample().voltage(INPUT).unwrap(), 0.0, 1e-12);
}

#[test]
fn battery_discharge_includes_terminal_resistance_and_charge() {
    let mut battery = valued(Part::Battery, &[INPUT, GND], 1e-6);
    battery.analog.set_extra(Part::Battery, 2, 1e-7);
    let circuit = circuit(vec![battery, valued(Part::Resistor, &[INPUT, GND], 1.0)]);
    let mut solver = solve(&circuit);
    let start = step(&mut solver);
    assert!((4.0..4.2).contains(&start.voltage(INPUT).unwrap()));
    near(
        start.currents[0].unwrap(),
        -start.voltage(INPUT).unwrap(),
        1e-12,
    );
    for _ in 0..100 {
        assert!(solver.advance());
    }
    assert!(solver.sample().voltage(INPUT).unwrap() < start.voltage(INPUT).unwrap());
}

#[test]
fn protective_and_thermal_devices_follow_time_and_thresholds() {
    let mut polar = solve(&circuit(vec![
        rail(INPUT, -2.0),
        component(Part::PolarCapacitor, &[INPUT, GND]),
    ]));
    assert!(!polar.advance());
    assert!(polar.sample().error.unwrap().contains("reverse voltage"));
    let mut fuse = valued(Part::Fuse, &[INPUT, GND], 1.0);
    fuse.analog.set_extra(Part::Fuse, 0, 1e-5);
    let mut gap = valued(Part::SparkGap, &[INPUT, GND], 1.0);
    gap.analog.set_extra(Part::SparkGap, 0, 200.0);
    let mut solver = solve(&circuit(vec![
        rail(INPUT, 5.0),
        fuse,
        gap,
        component(Part::Lamp, &[INPUT, GND]),
        component(Part::Memristor, &[INPUT, GND]),
    ]));
    let before = step(&mut solver);
    near(before.currents[1].unwrap(), 5.0, 1e-12);
    near(before.currents[2].unwrap(), 5e-9, 1e-12);
    near(before.currents[4].unwrap(), 5.0 / 16000.0, 1e-12);
    let triggered = step(&mut solver);
    near(triggered.currents[1].unwrap(), 5e-9, 1e-12);
    near(triggered.currents[2].unwrap(), 0.025, 1e-12);
    assert_eq!(triggered.switches[1], Some(1));
    assert_eq!(triggered.switches[2], Some(1));
    for _ in 0..500 {
        assert!(solver.advance());
    }
    let after = solver.sample();
    assert!(after.currents[3].unwrap() < before.currents[3].unwrap());
    assert!(after.currents[4].unwrap() > before.currents[4].unwrap());
}

#[test]
fn coupled_ports_conserve_current_and_set_output_signs() {
    for (part, expected) in [(Part::Gyrator, 5.0), (Part::Transformer, 9.99)] {
        let mut device = component(part, &[INPUT, GND, OUTPUT, GND]);
        if part == Part::Transformer {
            device.analog.set_extra(part, 0, 2.0);
        }
        let mut nodes = vec![rail(INPUT, 5.0), device];
        if part == Part::Gyrator {
            nodes.push(valued(Part::Resistor, &[OUTPUT, GND], 1000.0));
        }
        let mut solver = solve(&circuit(nodes));
        let sample = step(&mut solver);
        near(sample.voltage(OUTPUT).unwrap(), expected, 1e-11);
        let current = sample.pin_currents[1];
        near(current[0] + current[1], 0.0, 1e-12);
        near(current[2] + current[3], 0.0, 1e-12);
    }
}

#[test]
fn current_sense_sources_and_conveyors_match_their_gain() {
    let sense = Point(0, 60);
    for (part, expected) in [(Part::Ccvs, 0.01), (Part::Cccs, 10.0)] {
        let mut solver = solve(&circuit(vec![
            rail(INPUT, 5.0),
            valued(Part::Resistor, &[INPUT, sense], 1000.0),
            component(part, &[sense, GND, OUTPUT, GND]),
            valued(Part::Resistor, &[OUTPUT, GND], 1000.0),
        ]));
        let sample = step(&mut solver);
        near(sample.voltage(OUTPUT).unwrap(), expected, 1e-12);
        near(sample.pin_currents[2][0], 0.005, 1e-12);
        near(sample.pin_currents[2][1], -0.005, 1e-12);
    }
    for (part, expected) in [(Part::CciiPlus, 2.0), (Part::CciiMinus, -2.0)] {
        let mut solver = solve(&circuit(vec![
            rail(sense, 2.0),
            component(part, &[INPUT, sense, OUTPUT]),
            valued(Part::Resistor, &[INPUT, GND], 1000.0),
            valued(Part::Resistor, &[OUTPUT, GND], 1000.0),
        ]));
        let sample = step(&mut solver);
        near(sample.voltage(INPUT).unwrap(), 2.0, 1e-12);
        near(sample.voltage(OUTPUT).unwrap(), expected, 1e-12);
    }
}

#[test]
fn threshold_blocks_switch_throws_and_hold_schmitt_history() {
    let other = Point(120, 80);
    let ctl = Point(60, 80);
    for control in [0.0, 5.0] {
        let mut solver = solve(&circuit(vec![
            rail(INPUT, 5.0),
            rail(ctl, control),
            component(Part::AnalogSwitchSpdt, &[INPUT, OUTPUT, other, ctl]),
            valued(Part::Resistor, &[OUTPUT, GND], 1000.0),
            valued(Part::Resistor, &[other, GND], 1000.0),
            component(Part::Comparator, &[ctl, INPUT, Point(220, 0)]),
            valued(Part::Resistor, &[INPUT, Point(220, 0)], 1000.0),
        ]));
        let sample = step(&mut solver);
        let (on, off) = if control > 2.5 {
            (OUTPUT, other)
        } else {
            (other, OUTPUT)
        };
        near(
            sample.voltage(on).unwrap(),
            5.0 / (1.0 + 20.0 * (0.001 + 1e-10)),
            1e-11,
        );
        near(sample.voltage(off).unwrap(), 0.0, 1e-12);
        if control > 2.5 {
            assert!(sample.voltage(Point(220, 0)).unwrap() > 4.99);
        } else {
            assert!(sample.voltage(Point(220, 0)).unwrap() < 0.1);
        }
    }
    for part in [Part::Schmitt, Part::InvertingSchmitt] {
        let mut input = valued(Part::TriangleVoltage, &[INPUT, GND], 2.5);
        input.analog.set_extra(Part::TriangleVoltage, 0, 2.5);
        input.analog.set_frequency(10000.0);
        let mut solver = solve(&circuit(vec![input, component(part, &[INPUT, OUTPUT])]));
        let inverse = part == Part::InvertingSchmitt;
        for tick in 0..20 {
            let sample = step(&mut solver);
            if [4, 9, 15, 19].contains(&tick) {
                let high = (8..=16).contains(&tick) ^ inverse;
                near(
                    sample.voltage(OUTPUT).unwrap(),
                    if high { 5.0 } else { 0.0 },
                    1e-12,
                );
            }
        }
    }
}

#[test]
fn junction_variants_and_ohmmeter_report_physical_currents() {
    for (part, sign) in [(Part::Njfet, 1.0), (Part::Pjfet, -1.0)] {
        let mut solver = solve(&circuit(vec![
            rail(INPUT, sign),
            component(part, &[GND, INPUT, GND]),
        ]));
        near(
            step(&mut solver).currents[1].unwrap(),
            sign * 0.00125 * 3.5,
            1e-12,
        );
    }
    let mut solver = solve(&circuit(vec![
        rail(INPUT, 0.1),
        component(Part::TunnelDiode, &[INPUT, GND]),
    ]));
    assert!((0.0047..0.0048).contains(&step(&mut solver).currents[1].unwrap()));
    let mut solver = solve(&circuit(vec![
        rail(INPUT, -1.0),
        component(Part::Varactor, &[INPUT, GND]),
    ]));
    let sample = step(&mut solver);
    let expected = -2.0 * 4e-12 / sample.time
        + 1.7143528192808883e-7 * (-1.0_f64 / (2.0 * super::THERMAL_VOLTAGE)).exp_m1();
    near(sample.currents[1].unwrap(), expected, 1e-13);
    let circuit = circuit(vec![
        component(Part::Ohmmeter, &[INPUT, GND]),
        valued(Part::Resistor, &[INPUT, GND], 2200.0),
    ]);
    let mut solver = solve(&circuit);
    near(
        step(&mut solver)
            .part_reading(0, &circuit.nodes[0])
            .unwrap()
            .1,
        2200.0,
        1e-9,
    );
}

#[test]
fn crystal_companion_matches_its_discrete_rlc_network() {
    let a = Point(40, 50);
    let b = Point(80, 50);
    for integration in [Integration::BackwardEuler, Integration::Trapezoidal] {
        let mut crystal = component(Part::Crystal, &[INPUT, GND]);
        crystal.analog.set_extra(Part::Crystal, 1, 3.0);
        let mut source = component(Part::AcRail, &[INPUT]);
        source.analog.set_frequency(8000.0);
        let mut quartz = circuit(vec![source.clone(), crystal]);
        quartz.analog.as_mut().unwrap().integration = integration;
        let mut inductor = valued(Part::Inductor, &[a, b], 2.5e-3);
        inductor.analog.set_series_resistance(0.0);
        let mut discrete = circuit(vec![
            source,
            valued(Part::Capacitor, &[INPUT, GND], 28.7e-6),
            valued(Part::Capacitor, &[INPUT, a], 3e-6),
            inductor,
            valued(Part::Resistor, &[b, GND], 6.4),
        ]);
        discrete.analog.as_mut().unwrap().integration = integration;
        let mut actual = solve(&quartz);
        let mut expected = solve(&discrete);
        for _ in 0..128 {
            let a = step(&mut actual);
            let e = step(&mut expected);
            near(a.currents[1].unwrap(), -e.currents[0].unwrap(), 1e-12);
        }
    }
}

#[test]
fn packaged_transistors_preserve_gain_and_input_isolation() {
    let collector = Point(120, 80);
    for (part, sign) in [(Part::Ndarlington, 1.0), (Part::Pdarlington, -1.0)] {
        let mut solver = solve(&circuit(vec![
            rail(collector, sign * 5.0),
            valued(Part::Current, &[GND, INPUT], sign * 0.01),
            component(part, &[INPUT, collector, GND]),
        ]));
        let frame = step(&mut solver);
        let power = frame.currents[2].unwrap() * sign;
        assert!((0.05..0.2).contains(&power), "{}: {power}", part.name());
        near(frame.pin_currents[2][0], sign * 1e-5, 1e-12);
        near(frame.pin_currents[2].iter().sum(), 0.0, 1e-10);
        assert_eq!(frame.currents.len(), 4);
    }
    let isolated_return = Point(240, 80);
    for input in [0.0, 5.0] {
        let mut solver = solve(&circuit(vec![
            valued(Part::Current, &[isolated_return, INPUT], input),
            rail(collector, 5.0),
            valued(Part::Resistor, &[collector, OUTPUT], 1000.0),
            component(Part::Optocoupler, &[INPUT, isolated_return, OUTPUT, GND]),
        ]));
        let frame = step(&mut solver);
        let pins = frame.pin_currents[3];
        near(pins[0] + pins[1], 0.0, 1e-10);
        near(pins[2] + pins[3], 0.0, 1e-10);
        if input > 0.0 {
            assert!(frame.voltage(OUTPUT).unwrap() < 4.0);
        } else {
            near(frame.voltage(OUTPUT).unwrap(), 5.0, 1e-5);
        }
    }
}

#[test]
fn amplifier_packages_use_transistor_and_current_mirror_networks() {
    let negative = Point(80, 80);
    let positive = Point(80, 120);
    for (resistance, expected_high) in [(5000.0, true), (20000.0, false)] {
        let mut solver = solve(&circuit(vec![
            rail(INPUT, 5.0),
            valued(Part::Resistor, &[INPUT, positive], resistance),
            valued(Part::Resistor, &[INPUT, negative], 10000.0),
            component(Part::Norton, &[positive, negative, OUTPUT]),
            valued(Part::Resistor, &[OUTPUT, GND], 1000.0),
        ]));
        let frame = step(&mut solver);
        assert_eq!(frame.voltage(OUTPUT).unwrap() > 6.0, expected_high);
    }
    let supply_positive = Point(320, 0);
    let supply_negative = Point(320, 80);
    let mut solver = solve(&circuit(vec![
        rail(INPUT, 1.0),
        rail(supply_positive, 15.0),
        rail(supply_negative, -15.0),
        component(
            Part::OpAmp741,
            &[OUTPUT, INPUT, OUTPUT, supply_positive, supply_negative],
        ),
        valued(Part::Resistor, &[OUTPUT, GND], 10000.0),
    ]));
    for _ in 0..40 {
        step(&mut solver);
    }
    near(solver.sample().voltage(OUTPUT).unwrap(), 1.0, 0.1);
    let bias = Point(260, 80);
    let reference = Point(240, 60);
    let ota = component(Part::Ota, &[GND, INPUT, reference, bias, OUTPUT]);
    let mut solver = solve(&circuit(vec![
        rail(INPUT, 0.02),
        valued(Part::Current, &[GND, bias], 0.5),
        ota,
        valued(Part::Resistor, &[OUTPUT, GND], 1000.0),
    ]));
    let output = step(&mut solver).voltage(OUTPUT).unwrap();
    assert!(output.abs() > 0.02 && output.abs() < 2.0, "{output}");
}

#[test]
fn triode_uses_plate_and_grid_bias() {
    let plate = Point(120, 80);
    let mut solver = solve(&circuit(vec![
        rail(plate, 93.0),
        rail(INPUT, -0.5),
        component(Part::Triode, &[INPUT, plate, GND]),
    ]));
    let sample = step(&mut solver);
    near(
        sample.currents[2].unwrap(),
        0.5_f64.powf(1.5) / 680.0,
        1e-12,
    );
    near(sample.pin_currents[2].iter().sum(), 0.0, 1e-12);
}

#[test]
fn mechanical_switches_change_all_contacts_together() {
    let high = Point(60, -80);
    let low = Point(60, 80);
    let a = Point(120, -80);
    let b = Point(120, 80);
    let a2 = Point(200, -80);
    let b2 = Point(200, 80);
    for (part, pins, states) in [
        (
            Part::Dpdt,
            vec![high, a, a2, low, b, b2],
            vec![[5., 2., 0., 0.], [0., 0., 5., 2.]],
        ),
        (
            Part::CrossSwitch,
            vec![high, a, low, b],
            vec![[5., 2., 0., 0.], [2., 5., 0., 0.]],
        ),
        (
            Part::MakeBeforeBreak,
            vec![high, a, b],
            vec![
                [5., 0., 0., 0.],
                [5., 5., 0., 0.],
                [0., 5., 0., 0.],
                [5., 5., 0., 0.],
            ],
        ),
    ] {
        let mut circuit = circuit(vec![
            component(part, &pins),
            rail(high, 5.0),
            rail(low, 2.0),
        ]);
        circuit
            .nodes
            .extend([a, b, a2, b2].map(|pin| valued(Part::Resistor, &[pin, GND], 1000.0)));
        let mut solver = solve(&circuit);
        for (position, voltages) in states.into_iter().enumerate() {
            circuit.nodes[0].initial = position as u64;
            solver = solver.after_switch(&circuit);
            let sample = step(&mut solver);
            assert_eq!(sample.switches[0], Some(position as u64));
            for (pin, expected) in [a, b, a2, b2].into_iter().zip(voltages) {
                near(sample.voltage(pin).unwrap(), expected, 1e-12);
            }
            near(sample.pin_currents[0].iter().sum(), 0.0, 1e-12);
        }
    }
}

#[test]
fn terminated_transmission_line_delays_a_wave_without_reflection() {
    let mut line = component(Part::TransmissionLine, &[INPUT, GND, OUTPUT, GND]);
    line.analog.set_extra(Part::TransmissionLine, 0, 100.0);
    let mut solver = solve(&circuit(vec![
        rail(INPUT, 2.0),
        line,
        valued(Part::Resistor, &[OUTPUT, GND], 75.0),
    ]));
    for _ in 0..20 {
        let sample = step(&mut solver);
        near(sample.voltage(OUTPUT).unwrap(), 0.0, 1e-12);
    }
    for _ in 0..40 {
        let sample = step(&mut solver);
        near(sample.voltage(OUTPUT).unwrap(), 2.0, 1e-12);
        near(sample.pin_currents[1][0], 2.0 / 75.0, 1e-12);
        near(sample.pin_currents[1][2], -2.0 / 75.0, 1e-12);
    }
}

#[test]
fn tapped_transformer_has_two_secondary_voltages_and_one_return() {
    let tap = Point(150, 80);
    let low = Point(220, 80);
    let mut transformer = component(Part::TappedTransformer, &[INPUT, GND, OUTPUT, tap, low]);
    transformer
        .analog
        .set_extra(Part::TappedTransformer, 0, 2.0);
    let mut solver = solve(&circuit(vec![
        rail(INPUT, 5.0),
        transformer,
        component(Part::Ground, &[tap]),
    ]));
    let frame = step(&mut solver);
    near(frame.voltage(OUTPUT).unwrap(), 4.95, 1e-11);
    near(frame.voltage(low).unwrap(), -4.95, 1e-11);
}

#[test]
fn relay_waits_for_coil_current_then_travels_between_contacts() {
    let coil = Point(60, -80);
    let nc = Point(220, 0);
    let no = Point(220, 80);
    let mut relay = valued(Part::Relay, &[coil, GND, INPUT, nc, no], 1e-6);
    relay.analog.set_extra(Part::Relay, 3, 0.02);
    let mut solver = solve(&circuit(vec![
        rail(INPUT, 5.0),
        rail(coil, 1.0),
        relay,
        valued(Part::Resistor, &[nc, GND], 1000.0),
        valued(Part::Resistor, &[no, GND], 1000.0),
    ]));
    let initial = step(&mut solver);
    assert_eq!(initial.switches[2], Some(0));
    assert!(initial.voltage(nc).unwrap() > 4.99);
    let moving = step(&mut solver);
    assert_eq!(moving.switches[2], Some(2));
    assert!(moving.voltage(nc).unwrap() < 0.01 && moving.voltage(no).unwrap() < 0.01);
    for _ in 0..5 {
        step(&mut solver);
    }
    let final_state = solver.sample();
    assert_eq!(final_state.switches[2], Some(1));
    assert!(final_state.voltage(no).unwrap() > 4.99);
}

#[test]
fn analog_buffers_respect_delay_enable_and_output_loading() {
    let enable = Point(120, 80);
    let tri = Point(220, 80);
    for control in [0.0, 5.0] {
        let mut solver = solve(&circuit(vec![
            rail(INPUT, 5.0),
            rail(enable, control),
            valued(Part::DelayBuffer, &[INPUT, OUTPUT], 20.0),
            component(Part::TriStateBuffer, &[OUTPUT, tri, enable]),
            valued(Part::Resistor, &[tri, GND], 1000.0),
        ]));
        for _ in 0..4 {
            let sample = step(&mut solver);
            near(sample.voltage(OUTPUT).unwrap(), 0.0, 1e-12);
        }
        let sample = step(&mut solver);
        near(sample.voltage(OUTPUT).unwrap(), 5.0, 1e-12);
        let resistance: f64 = if control == 0.0 { 1e10 } else { 0.1 };
        let expected = 5.0 / (1.0 + resistance * (1e-3 + 1e-8));
        near(sample.voltage(tri).unwrap(), expected, 1e-12);
    }
}

#[test]
fn multi_throw_switch_routes_only_the_selected_contact() {
    let common = Point(200, 0);
    let outputs: Vec<_> = (0..10).map(|i| Point(300, i * 20)).collect();
    let mut switch = Node::new(Kind::Analog(Part::Spdt), INPUT, "");
    switch.analog.set_throw_count(10);
    let pins: Vec<_> = std::iter::once(common)
        .chain(outputs.iter().copied())
        .collect();
    switch.analog.set_geometry(Part::Spdt, &pins);

    for resistance in [0.0, 100.0] {
        switch.analog.set_value(Part::Spdt, resistance);
        switch.initial = 9;
        let mut parts = vec![switch.clone(), rail(common, 5.0)];
        parts.extend(
            outputs
                .iter()
                .map(|&out| valued(Part::Resistor, &[out, GND], 1000.0)),
        );
        let original = circuit(parts);
        let mut reopened = Circuit::from_json(&original.to_json()).unwrap();
        assert_eq!(reopened.nodes[0].analog, switch.analog);
        assert_eq!(reopened.nodes[0].initial, 9);
        assert_eq!(reopened.nodes[0].pins().len(), 11);
        let mut solver = solve(&reopened);
        for selected in (0..10).rev() {
            reopened.nodes[0].initial = selected as u64;
            solver = solver.after_switch(&reopened);
            let sample = step(&mut solver);
            assert_eq!(sample.switches[0], Some(selected as u64));
            let expected_current = 5.0 / (1000.0 + resistance);
            near(sample.currents[0].unwrap(), expected_current, 1e-12);
            near(sample.pin_currents[0][0], expected_current, 1e-12);
            for (i, &out) in outputs.iter().enumerate() {
                let current = if i == selected { expected_current } else { 0.0 };
                near(sample.voltage(out).unwrap(), 1000.0 * current, 1e-9);
                near(sample.pin_currents[0][i + 1], -current, 1e-12);
            }
        }
    }
}

#[test]
fn analog_catalog_settings_and_pin_positions_survive_save_and_reload() {
    let mut circuit = Circuit::analog_circuit();
    for (index, &part) in Part::ALL.iter().enumerate() {
        let mut component = Node::new(Kind::Analog(part), Point(index as i32 * 160, 40), "Model");
        component.rotation = (index % 4) as u8;
        for (slot, field) in part.extras().iter().enumerate() {
            component.analog.set_extra(part, slot, field.max);
        }
        if part.mechanical() {
            component.initial = component.analog.max_switch_position(part);
        }
        if part.has_series_resistance() {
            component.analog.set_series_resistance(12.0);
        }
        circuit.nodes.push(component);
    }
    let reopened = Circuit::from_json(&circuit.to_json()).unwrap();
    assert_eq!(reopened.nodes.len(), circuit.nodes.len());
    for (actual, expected) in reopened.nodes.iter().zip(&circuit.nodes) {
        assert_eq!(actual.kind, expected.kind);
        assert_eq!(actual.initial, expected.initial, "{:?}", actual.kind);
        assert_eq!(actual.analog, expected.analog, "{:?}", actual.kind);
        assert_eq!(
            actual
                .positioned_pins()
                .map(|(pin, point)| (pin.name, point))
                .collect::<Vec<_>>(),
            expected
                .positioned_pins()
                .map(|(pin, point)| (pin.name, point))
                .collect::<Vec<_>>(),
            "{:?}",
            actual.kind
        );
    }
}
