//! Run with `cargo bench --locked --bench execution` from app/.
//! The timed replay includes input writes, settling and reading the I/O endpoints.
//! The deterministic fixtures and oracle checks are shared by all timing samples.

use circuit::{Circuit, Kind, Node, Point, Signal, Wire};
use examples::Example;
use logic_workbench::{analog, circuit, examples, import, peripherals, rom, runtime, sim};
use peripherals::Peripherals;
use sim::{Kernel, Simulator};
use std::hint::black_box;
use std::sync::Arc;
use std::time::{Duration, Instant};

const UPDATES: usize = 4096;
const SAMPLES: usize = 9;

#[derive(Clone, Copy)]
enum Endpoint {
    Net(Point),
    Pixel { node: usize, index: usize },
}

impl Endpoint {
    fn read(self, sim: &Simulator) -> Signal {
        match self {
            Self::Net(point) => sim.at(point),
            Self::Pixel { node, index } => sim
                .matrix_pixels(0, node)
                .map_or(Signal::Unknown, |pixels| bits(pixels[index].into(), 24)),
        }
    }
}

struct Event {
    writes: Vec<(usize, Signal)>,
    expected: Vec<Signal>,
}

impl Event {
    fn apply(&self, sim: &mut Simulator) {
        for &(source, value) in &self.writes {
            sim.set_source(source, value);
        }
        sim.settle();
    }
}

struct Workload {
    name: &'static str,
    circuit: Circuit,
    endpoints: Vec<Endpoint>,
    events: Vec<Event>,
}

impl Workload {
    fn verify(&self, kernel: Kernel) {
        let mut sim = Simulator::with_kernel(&self.circuit, kernel);
        for (update, event) in self.events.iter().enumerate() {
            event.apply(&mut sim);
            assert!(!sim.oscillating, "{} update {update}", self.name);
            for (index, (endpoint, expected)) in
                self.endpoints.iter().zip(&event.expected).enumerate()
            {
                assert_eq!(
                    endpoint.read(&sim),
                    *expected,
                    "{} update {update} endpoint {index}",
                    self.name
                );
            }
            assert_eq!(event.expected.len(), self.endpoints.len());
        }
    }

    fn replay(&self, sim: &mut Simulator) {
        for event in &self.events {
            black_box(event).apply(sim);
            for endpoint in &self.endpoints {
                black_box(endpoint.read(sim));
            }
        }
    }

    fn measure(&self, kernel: Kernel) {
        self.verify(kernel);
        measure(
            self.name,
            self.circuit.nodes.len(),
            || Simulator::with_kernel(black_box(&self.circuit), kernel),
            |sim| {
                self.replay(sim);
                self.events.len()
            },
        );
    }
}

fn measure<T>(name: &str, nodes: usize, setup: impl Fn() -> T, replay: impl Fn(&mut T) -> usize) {
    let updates = replay(&mut setup());
    let mut startup_us = [0.0; SAMPLES];
    let mut update_ns = [0.0; SAMPLES];
    for (startup, update) in startup_us.iter_mut().zip(&mut update_ns) {
        let start = Instant::now();
        let mut state = setup();
        *startup = start.elapsed().as_secs_f64() * 1e6;

        let start = Instant::now();
        let count = replay(&mut state);
        let elapsed = start.elapsed();
        assert_eq!(count, updates);
        *update = elapsed.as_secs_f64() * 1e9 / count as f64;
    }
    startup_us.sort_by(f64::total_cmp);
    update_ns.sort_by(f64::total_cmp);
    println!(
        "{name:<22} {nodes:>6} {updates:>8} {:>11.1} {:>13.1}  [{:.1}, {:.1}]",
        startup_us[SAMPLES / 2],
        update_ns[SAMPLES / 2],
        update_ns[0],
        update_ns[SAMPLES - 1]
    );
}

fn bits(value: u64, width: u8) -> Signal {
    Signal::Bits(value, width)
}

fn part(kind: Kind, pos: Point, width: u8) -> Node {
    let mut node = Node::new(kind, pos, "");
    node.bits = width;
    node
}

fn pin(node: &Node, index: usize) -> Point {
    node.transform(node.pins()[index].offset)
}

fn inverter_chains(
    name: &'static str,
    lanes: usize,
    depth: usize,
    active_lanes: usize,
) -> Workload {
    let mut circuit = Circuit::default();
    let mut sources = Vec::new();
    let mut endpoints = Vec::new();
    for lane in 0..lanes {
        let y = lane as i32 * 100;
        let mut previous = Point(0, y);
        sources.push(circuit.nodes.len());
        circuit.nodes.push(part(Kind::Input, previous, 1));
        for stage in 1..=depth {
            let node = part(Kind::Not, Point(stage as i32 * 100, y), 1);
            circuit.wires.push(Wire(previous, pin(&node, 0)));
            previous = pin(&node, 1);
            circuit.nodes.push(node);
        }
        let output = Point((depth + 1) as i32 * 100, y);
        circuit.wires.push(Wire(previous, output));
        circuit.nodes.push(part(Kind::Output, output, 1));
        endpoints.push(Endpoint::Net(output));
    }
    let events = (0..UPDATES)
        .map(|update| {
            let level = ((update + 1) & 1) as u64;
            Event {
                writes: sources[..active_lanes]
                    .iter()
                    .map(|&source| (source, bits(level, 1)))
                    .collect(),
                expected: (0..lanes)
                    .map(|lane| {
                        let input = if lane < active_lanes { level } else { 0 };
                        bits(input ^ (depth as u64 & 1), 1)
                    })
                    .collect(),
            }
        })
        .collect();
    Workload {
        name,
        circuit,
        endpoints,
        events,
    }
}

fn clocked_counter() -> Workload {
    let circuit = Example::AutomaticCounter.circuit();
    let clock = circuit
        .nodes
        .iter()
        .position(|n| n.kind == Kind::Clock)
        .unwrap();
    let output = circuit.nodes.iter().find(|n| n.label == "Q").unwrap().pos;
    Workload {
        name: "clocked-counter",
        circuit,
        endpoints: vec![Endpoint::Net(output)],
        events: (0..UPDATES)
            .map(|update| Event {
                writes: vec![(clock, bits(((update + 1) & 1) as u64, 1))],
                expected: vec![bits(((update / 2 + 1) & 15) as u64, 4)],
            })
            .collect(),
    }
}

fn wide_logic() -> Workload {
    const LANES: usize = 32;
    let mut circuit = Circuit::default();
    let mut endpoints = Vec::new();
    for lane in 0..LANES {
        let y = lane as i32 * 160;
        let left = Point(0, y);
        let right = Point(0, y + 100);
        let either = part(Kind::Or, Point(100, y), 8);
        let one = part(Kind::Xor, Point(100, y + 60), 8);
        let output = part(Kind::And, Point(220, y), 8);
        let sink = Point(320, y);
        circuit.wires.extend([
            Wire(left, pin(&either, 0)),
            Wire(left, pin(&one, 0)),
            Wire(right, pin(&either, 1)),
            Wire(right, pin(&one, 1)),
            Wire(pin(&either, 2), pin(&output, 0)),
            Wire(pin(&one, 2), pin(&output, 1)),
            Wire(pin(&output, 2), sink),
        ]);
        circuit.nodes.extend([
            part(Kind::Input, left, 8),
            part(Kind::Input, right, 8),
            either,
            one,
            output,
            part(Kind::Output, sink, 8),
        ]);
        endpoints.push(Endpoint::Net(sink));
    }
    let events = (0..UPDATES)
        .map(|update| {
            let mut writes = Vec::with_capacity(2 * LANES);
            let mut expected = Vec::with_capacity(LANES);
            for lane in 0..LANES {
                let a = ((update + lane) & 255) as u64;
                let b = ((update * 7 + lane * 11) & 255) as u64;
                let left = match update % 13 {
                    0 => Signal::Z,
                    1 => Signal::Conflict,
                    2 => Signal::Unknown,
                    _ => bits(a, 8),
                };
                writes.extend([(lane * 6, left), (lane * 6 + 1, bits(b, 8))]);
                expected.push(match left {
                    Signal::Bits(..) => bits(a ^ b, 8),
                    _ => Signal::Unknown,
                });
            }
            Event { writes, expected }
        })
        .collect();
    Workload {
        name: "wide-logic",
        circuit,
        endpoints,
        events,
    }
}

fn shared_rom_bus() -> Workload {
    let mut circuit = Circuit::default();
    let mut outputs = Vec::new();
    for (row, contents) in ["0,1,2,3", "ff,fe,fd,fc"].into_iter().enumerate() {
        let mut rom = part(Kind::Rom, Point(100, row as i32 * 100), 8);
        rom.address_bits = 2;
        rom.rom = Some(Arc::new(rom::RomImage::from_text(contents).unwrap()));
        circuit.nodes.push(part(Kind::Input, pin(&rom, 0), 2));
        circuit.nodes.push(part(Kind::Input, pin(&rom, 1), 1));
        outputs.push(pin(&rom, 2));
        circuit.nodes.push(rom);
    }
    let bus = Point(240, outputs[0].1);
    let bend = Point(bus.0, outputs[1].1);
    circuit.wires.extend([
        Wire(outputs[0], bus),
        Wire(outputs[1], bend),
        Wire(bend, bus),
    ]);
    circuit.nodes.push(part(Kind::Output, bus, 8));
    Workload {
        name: "shared-rom-bus",
        circuit,
        endpoints: vec![Endpoint::Net(bus)],
        events: (0..UPDATES)
            .map(|update| {
                let select = update & 3;
                let address = ((update / 4) & 3) as u64;
                let unknown = update & 16 != 0;
                let first = if unknown {
                    Signal::Unknown
                } else {
                    bits(address, 2)
                };
                let expected = match select {
                    0 => Signal::Z,
                    1 if unknown => Signal::Unknown,
                    1 => bits(address, 8),
                    2 => bits(255 - address, 8),
                    _ if unknown => Signal::Unknown,
                    _ => Signal::Conflict,
                };
                Event {
                    writes: vec![
                        (0, first),
                        (1, bits((select & 1) as u64, 1)),
                        (3, bits(address, 2)),
                        (4, bits((select >> 1) as u64, 1)),
                    ],
                    expected: vec![expected],
                }
            })
            .collect(),
    }
}

fn clocked_display() -> Workload {
    let mut circuit = Example::PixelPainter.circuit();
    let index = |label| circuit.nodes.iter().position(|n| n.label == label).unwrap();
    let color = index("COLOR");
    let clock = index("CLK");
    let display = circuit
        .nodes
        .iter()
        .position(|n| n.kind == Kind::MatrixDisplay)
        .unwrap();
    // Stage the initial color before the first rising edge.
    circuit.nodes[color].initial = 0xe0;
    Workload {
        name: "clocked-display",
        circuit,
        endpoints: vec![Endpoint::Pixel {
            node: display,
            index: 2 * 8 + 3,
        }],
        events: (0..UPDATES)
            .map(|update| {
                let (latched, rgb) = if update & 2 == 0 {
                    (0xe0, 0xff0000)
                } else {
                    (0x03, 0xff)
                };
                let rising = update & 1 == 0;
                Event {
                    writes: if rising {
                        vec![(clock, bits(1, 1))]
                    } else {
                        vec![(clock, bits(0, 1)), (color, bits(latched ^ 0xe3, 8))]
                    },
                    expected: vec![bits(rgb, 24)],
                }
            })
            .collect(),
    }
}

fn uart_loopback(kernel: Kernel) {
    let circuit = Example::TerminalKeyboard.circuit();
    let keyboard = circuit
        .nodes
        .iter()
        .position(|n| n.kind == Kind::Keyboard)
        .unwrap();
    let terminal = circuit
        .nodes
        .iter()
        .position(|n| n.kind == Kind::Terminal)
        .unwrap();
    let bytes: Vec<_> = (b'!'..=b'~').cycle().take(204).collect();
    let setup = || {
        let mut sim = Simulator::with_kernel(black_box(&circuit), kernel);
        let ports = Peripherals::build(&mut sim, Peripherals::default(), false, false);
        (sim, ports)
    };
    let replay = |(sim, ports): &mut (Simulator, Peripherals)| {
        ports.enqueue(sim, keyboard, &bytes);
        ports.arm(0.0);
        // Ten transmitter and ten receiver deadlines per byte, plus the final idle tick.
        let updates = 20 * bytes.len() + 1;
        for _ in 0..updates {
            let now = ports.deadline().expect("UART ran out of scheduled events");
            ports.tick(sim, now);
            sim.settle();
            ports.observe(sim, now);
        }
        assert!(ports.deadline().is_none());
        black_box(sim.terminal(0, terminal).unwrap().screen.as_ref());
        updates
    };

    let mut state = setup();
    replay(&mut state);
    let screen = &state.0.terminal(0, terminal).unwrap().screen;
    for (cell, &byte) in screen.cells.iter().zip(&bytes) {
        assert_eq!(cell.byte, byte);
    }
    assert!(
        screen.cells[bytes.len()..]
            .iter()
            .all(|cell| cell.byte == b' ')
    );
    measure("uart-loopback", circuit.nodes.len(), setup, replay);
}

fn mos6502_replay(kernel: Kernel, capture: bool) {
    let circuit = Example::Mos6502System.circuit();
    let index = |kind| {
        circuit
            .nodes
            .iter()
            .position(|node| node.kind == kind)
            .unwrap()
    };
    let clock = index(Kind::Clock);
    let cpu = index(Kind::Mos6502);
    let ram = index(Kind::Sram);
    let name = if capture {
        "6502-traced"
    } else {
        "6502-untraced"
    };
    measure(
        name,
        circuit.nodes.len(),
        || {
            let mut sim = Simulator::with_kernel(&circuit, kernel);
            if capture {
                sim.trace_cpu(Some((Vec::new(), cpu)));
            }
            sim
        },
        |sim| {
            for step in 0..UPDATES {
                sim.set_source(clock, bits((step as u64 + 1) & 1, 1));
                sim.settle();
            }
            let counter = sim.register_words(0, ram).unwrap().get(0x200);
            assert_eq!(counter, bits(82, 8));
            if capture {
                assert!(sim.instructions().unwrap().len() > 300);
            }
            UPDATES
        },
    );
}

fn analog_workloads(compare_diode_reduction: bool) {
    use analog::{Part, Solver};

    let example_ids: &[_] = if compare_diode_reduction {
        &["rectify"]
    } else {
        &["amp-sum", "fullrectf", "ceamp"]
    };
    let mut fixtures: Vec<_> = analog::examples::Example::GROUPS
        .iter()
        .flat_map(|(_, examples)| *examples)
        .filter(|example| example_ids.contains(&example.id))
        .map(|example| (example.id, example.circuit().unwrap(), 4096))
        .collect();
    for (name, stages, nonlinear, steps) in [
        ("linear-ladder-24", 24, false, 4096),
        ("linear-ladder-96", 96, false, 4096),
        ("linear-ladder-384", 384, false, 2048),
        ("diode-ladder-24", 24, true, 1024),
        ("diode-ladder-96", 96, true, 512),
        ("diode-ladder-384", 384, true, 96),
    ] {
        if compare_diode_reduction && !nonlinear {
            continue;
        }
        let mut circuit = Circuit::analog_circuit();
        let point = |stage| Point(stage * 80, 0);
        let mut source = Node::new(Kind::Analog(Part::AcRail), point(0), "");
        source.analog.set_frequency(2000.0);
        circuit.nodes.push(source);
        for i in 0..stages {
            let mut resistor = Node::new(Kind::Analog(Part::Resistor), point(i), "");
            resistor.analog.set_value(Part::Resistor, 100.0);
            circuit.nodes.push(resistor);
            let mut capacitor = Node::new(Kind::Analog(Part::Capacitor), point(i + 1), "");
            capacitor.rotation = 3;
            capacitor.analog.set_value(Part::Capacitor, 0.01);
            circuit.nodes.push(capacitor);
            circuit.nodes.push(Node::new(
                Kind::Analog(Part::Ground),
                point(i + 1).add(Point(0, 80)),
                "",
            ));
        }
        if nonlinear {
            let mut diode = Node::new(Kind::Analog(Part::Diode), point(1), "");
            diode.rotation = 3;
            circuit.nodes.push(diode);
        }
        fixtures.push((name, circuit, steps));
    }
    print_columns();
    for (name, circuit, steps) in fixtures {
        let settings = circuit.analog.unwrap();
        let newton = || Solver::new(black_box(&circuit), settings);
        let reduced = || Solver::experimental_diode_reduction(black_box(&circuit), settings);
        let replay = |solver: &mut Solver| {
            for _ in 0..steps {
                assert!(
                    solver.advance(),
                    "{name}: {:?}",
                    solver.sample_with_flow(false).error
                );
            }
            let frame = solver.sample_with_flow(false);
            assert!(frame.time > 0.0 && frame.error.is_none(), "{name}");
            black_box(frame);
            steps
        };
        if compare_diode_reduction {
            check_diode_reduction(name, &circuit, steps, newton(), reduced());
        }
        measure(name, circuit.nodes.len(), newton, replay);
        if compare_diode_reduction {
            measure(
                &format!("{name}-reduced"),
                circuit.nodes.len(),
                reduced,
                replay,
            );
        }
    }
}

fn check_diode_reduction(
    name: &str,
    circuit: &Circuit,
    steps: usize,
    mut newton: analog::Solver,
    mut reduced: analog::Solver,
) {
    let points: Vec<_> = circuit
        .nodes
        .iter()
        .flat_map(|node| node.positioned_pins().map(|(_, point)| point))
        .collect();
    let mut max_voltage_delta = 0.0_f64;
    let mut max_current_delta = 0.0_f64;
    for step in 1..=steps {
        assert!(newton.advance() && reduced.advance(), "{name}, step {step}");
        let expected = newton.sample_with_flow(false);
        let actual = reduced.sample_with_flow(false);
        assert_eq!(expected.time, actual.time);
        for &point in &points {
            let delta = actual.voltage(point).unwrap() - expected.voltage(point).unwrap();
            assert!(
                delta.abs() <= 1e-8,
                "{name}, step {step}, {point:?}: {delta} V"
            );
            max_voltage_delta = max_voltage_delta.max(delta.abs());
        }
        for (index, (actual, expected)) in actual.currents.iter().zip(expected.currents).enumerate()
        {
            if let (Some(actual), Some(expected)) = (actual, expected) {
                let delta = actual - expected;
                assert!(
                    delta.abs() <= 1e-8,
                    "{name}, step {step}, branch {index}: {delta} A"
                );
                max_current_delta = max_current_delta.max(delta.abs());
            } else {
                assert_eq!(*actual, expected, "{name}, step {step}, branch {index}");
            }
        }
    }
    println!(
        "{name} validation: max ΔV={max_voltage_delta:.3e} V, max ΔI={max_current_delta:.3e} A"
    );
}

fn analog_one_pole_workloads() {
    use analog::{Integration, Part, Solver};

    print_columns();
    for part in [Part::Capacitor, Part::Inductor] {
        let capacitor = part == Part::Capacitor;
        for stages in [1, 96, 384] {
            let mut circuit = Circuit::analog_circuit();
            let point = |stage| Point(stage * 80, 0);
            let make = |part, stage| Node::new(Kind::Analog(part), point(stage), "");
            circuit.nodes.push(make(Part::DcRail, 0));
            for stage in 0..stages {
                let mut resistor = make(Part::Resistor, stage);
                resistor.analog.set_value(Part::Resistor, 100.0);
                circuit.nodes.push(resistor);
            }
            let resistance = f64::from(stages) * 100.0;
            let mut storage = make(part, stages);
            let value = if capacitor {
                resistance.recip()
            } else {
                resistance * 1e-6
            };
            storage.analog.set_value(part, value);
            storage.analog.set_series_resistance(0.0);
            circuit.nodes.push(storage);
            circuit.nodes.push(make(Part::Ground, stages + 1));
            let label = if capacitor { "rc" } else { "rl" };
            for (method, suffix) in [
                (Integration::Trapezoidal, "trap"),
                (Integration::BackwardEuler, "be"),
                (Integration::ExactRcRl, "exact"),
            ] {
                let mut settings = circuit.analog.unwrap();
                settings.integration = method;
                let name = format!("{label}-{stages}-{suffix}");
                let setup = || Solver::new(black_box(&circuit), settings);
                let mut solver = setup();
                let mut max_error = 0.0_f64;
                let equilibrium = if capacitor { 5.0 } else { 5.0 / resistance };
                for step in 1..=64 {
                    assert!(
                        solver.advance(),
                        "{name}: {:?}",
                        solver.sample_with_flow(false).error
                    );
                    let sample = solver.sample_with_flow(false);
                    let actual = if capacitor {
                        sample.voltage(point(stages)).unwrap()
                    } else {
                        sample.currents[stages as usize + 1].unwrap()
                    };
                    let expected =
                        -equilibrium * (-f64::from(step) * settings.step() / 1e-6).exp_m1();
                    max_error = max_error.max((actual - expected).abs());
                }
                if method == Integration::ExactRcRl {
                    assert!(max_error <= equilibrium * 1e-10, "{name}: {max_error}");
                }
                let unit = if capacitor { "V" } else { "A" };
                println!("{name} validation: max error {max_error:.3e} {unit}");
                measure(&name, circuit.nodes.len(), setup, |solver| {
                    for _ in 0..1024 {
                        assert!(solver.advance());
                    }
                    black_box(solver.sample_with_flow(false));
                    1024
                });
            }
        }
    }
}

fn analog_speed() {
    use analog::{Part, Solver, TraceChannel, TraceTarget};
    use runtime::Runtime;

    const SNAPSHOT_STRIDE: usize = 128;
    const STEPS: usize = 1_024 * SNAPSHOT_STRIDE;
    const SUPPLY: Point = Point(0, 0);
    const LOAD: Point = Point(80, 0);
    const GROUND: Point = Point(0, 80);

    let example = analog::examples::Example::GROUPS
        .iter()
        .flat_map(|(_, examples)| *examples)
        .find(|example| example.id == "amp-invert")
        .unwrap();
    let amplifier = example.circuit().unwrap();
    let amplifier_traces = example.traces(&amplifier);
    let supply_trace = TraceChannel {
        target: TraceTarget::Voltage(SUPPLY),
        label: "Supply".into(),
    };

    let mut source = Node::new(Kind::Analog(Part::DcVoltage), SUPPLY, "");
    source.rotation = 3;
    let ground = Node::new(Kind::Analog(Part::Ground), GROUND, "");
    let mut dc = Circuit::analog_circuit();
    dc.nodes = vec![source, ground.clone()];
    let mut resistor = dc.clone();
    resistor
        .nodes
        .push(Node::new(Kind::Analog(Part::Resistor), SUPPLY, ""));
    resistor.wires.push(Wire(LOAD, GROUND));
    let mut led = resistor.clone();
    led.wires.clear();
    led.nodes.push(Node::new(Kind::Analog(Part::Led), LOAD, ""));
    led.wires.push(Wire(Point(160, 0), GROUND));
    let mut ac = dc.clone();
    let mut source = Node::new(Kind::Analog(Part::AcVoltage), SUPPLY, "");
    source.rotation = 3;
    ac.nodes[0] = source;

    let verify = |circuit: &Circuit, steps| {
        let mut solver = Solver::new(circuit, circuit.analog.unwrap());
        for _ in 0..steps {
            assert!(
                solver.advance(),
                "{:?}",
                solver.sample_with_flow(false).error
            );
        }
        solver.sample_with_flow(false)
    };
    let dc_sample = verify(&dc, 1);
    assert_eq!(dc_sample.voltage(SUPPLY), Some(5.0));
    assert!(!dc_sample.active);
    let resistor_sample = verify(&resistor, 1);
    assert!((resistor_sample.currents[2].unwrap() - 0.005).abs() < 1e-10);
    let led_sample = verify(&led, 1);
    let led_voltage = led_sample.voltage(LOAD).unwrap();
    let led_current = led_sample.currents[3].unwrap();
    assert!((0.001..0.005).contains(&led_current));
    assert!((led_current - (5.0 - led_voltage) / 1_000.0).abs() < 1e-10);
    assert!(!led_sample.active);
    let peak = verify(&amplifier, 1_250);
    assert!(peak.active);
    assert!(peak.measurement(amplifier_traces[1].target).unwrap() < -14.9);

    println!("Raw release throughput with no worker sleeps or window drawing");
    print_columns();
    for (name, circuit, traces) in [
        ("dc-source", &dc, std::slice::from_ref(&supply_trace)),
        (
            "dc-resistor",
            &resistor,
            std::slice::from_ref(&supply_trace),
        ),
        ("dc-led", &led, std::slice::from_ref(&supply_trace)),
        ("ac-source", &ac, std::slice::from_ref(&supply_trace)),
        ("amp-invert", &amplifier, amplifier_traces.as_slice()),
    ] {
        for (mode, capture, snapshot) in [
            ("solver", false, None),
            ("trace", true, None),
            ("scope", true, Some(false)),
            ("flow", true, Some(true)),
        ] {
            measure(
                &format!("{name}/{mode}"),
                circuit.nodes.len(),
                || {
                    let mut solver = Solver::new(black_box(circuit), circuit.analog.unwrap());
                    assert!(solver.advance());
                    if capture {
                        for channel in traces.iter().cloned() {
                            solver.add_trace(channel);
                        }
                    }
                    solver
                },
                |solver| {
                    for _ in 0..(STEPS / SNAPSHOT_STRIDE) {
                        for _ in 0..SNAPSHOT_STRIDE {
                            assert!(solver.advance());
                        }
                        if let Some(flow) = snapshot {
                            black_box(solver.sample_with_flow(flow));
                        }
                    }
                    black_box(solver.sample_with_flow(false));
                    STEPS
                },
            );
        }
    }

    println!("\nWorker measured steps/s and real-time target");
    for (name, circuit, traces) in [
        ("dc-led", led, std::slice::from_ref(&supply_trace)),
        ("ac-source", ac, std::slice::from_ref(&supply_trace)),
        ("amp-invert", amplifier, amplifier_traces.as_slice()),
    ] {
        let target = if name == "dc-led" {
            0.0
        } else {
            1.0 / circuit.analog.unwrap().step()
        };
        let (notify, frames) = std::sync::mpsc::sync_channel(1);
        let mut runtime = Runtime::spawn(circuit, false, move || {
            let _ = notify.try_send(());
        });
        for channel in traces.iter().cloned() {
            runtime.send(runtime::Command::AddAnalogTrace(channel));
        }
        let read = || loop {
            if let Some(frame) = runtime.sample()
                && runtime.is_current(&frame)
            {
                break frame;
            }
            frames
                .recv_timeout(Duration::from_secs(1))
                .expect("worker should publish");
        };
        let first = read();
        let start = Instant::now();
        std::thread::sleep(Duration::from_millis(1_250));
        let last = read();
        assert!(
            last.analog
                .as_ref()
                .is_some_and(|sample| sample.error.is_none())
        );
        let steps = last.updates - first.updates;
        assert_eq!(steps > 0, name != "dc-led");
        println!(
            "{name:<22} {:>8.0} / {target:.0} steps/s",
            steps as f64 / start.elapsed().as_secs_f64()
        );
    }
}

fn print_columns() {
    println!(
        "{:<22} {:>6} {:>8} {:>11} {:>13}  {}",
        "fixture", "nodes", "updates", "startup µs", "ns/update", "min, max ns/update"
    );
}

fn main() {
    println!("{} · {SAMPLES} samples per fixture", std::env::consts::ARCH);
    if std::env::args().any(|arg| arg == "--crazy-small-cpu") {
        crazy_small_cpu();
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-speed") {
        analog_speed();
        return;
    }
    if std::env::args().any(|arg| arg == "--analog") {
        analog_workloads(false);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-diode-reduction") {
        analog_workloads(true);
        return;
    }
    if std::env::args().any(|arg| arg == "--analog-one-pole") {
        analog_one_pole_workloads();
        return;
    }
    let workloads = [
        inverter_chains("deep-dense", 16, 31, 16),
        inverter_chains("deep-sparse", 16, 31, 1),
        inverter_chains("shallow-dense", 176, 1, 176),
        wide_logic(),
        clocked_counter(),
        shared_rom_bus(),
        clocked_display(),
    ];
    for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
        println!("\n{kernel:?}");
        print_columns();
        for workload in &workloads {
            workload.measure(kernel);
        }
        uart_loopback(kernel);
        mos6502_replay(kernel, false);
        mos6502_replay(kernel, true);
    }
}

fn crazy_small_cpu() {
    let root = std::env::var_os("DIGITAL_EXAMPLES").expect("set DIGITAL_EXAMPLES");
    let path = std::path::PathBuf::from(root).join("74xx/CrazySmallCPU.dig");
    let mut circuit = import::load(&path).expect("load Crazy Small CPU");
    assert_eq!(circuit.unsupported(), 0);
    let clock = circuit
        .nodes
        .iter()
        .position(|node| node.kind == Kind::Clock)
        .unwrap();
    let terminal = circuit
        .nodes
        .iter()
        .position(|node| node.kind == Kind::ParallelTerminal)
        .unwrap();
    if let Ok(value) = std::env::var("CPU_CLOCK_HZ") {
        circuit.nodes[clock].frequency = value.parse().expect("valid CPU_CLOCK_HZ");
    }
    let mode = if circuit.nodes[clock].clock_unpaced() {
        "maximum speed".to_owned()
    } else {
        format!("{} Hz requested", circuit.nodes[clock].frequency)
    };
    for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
        println!("\n{kernel:?}");
        print_columns();
        measure(
            "Crazy Small CPU",
            circuit.nodes.len(),
            || Simulator::with_kernel(&circuit, kernel),
            |sim| {
                for _ in 0..729 {
                    for level in [1, 0] {
                        sim.set_source(clock, Signal::Bits(level, 1));
                        sim.settle();
                    }
                }
                let screen = &sim.terminal(0, terminal).unwrap().screen;
                let bytes: Vec<_> = screen.cells.iter().map(|cell| cell.byte).collect();
                assert!(bytes.windows(4).any(|bytes| bytes == b"6765"));
                729 * 2
            },
        );
        let mut worker = runtime::Runtime::spawn(circuit.clone(), false, || {});
        worker.send(runtime::Command::SetKernel(kernel));
        let started = Instant::now();
        let initial = loop {
            if let Some(frame) = worker.sample().filter(|frame| worker.is_current(frame)) {
                break frame;
            }
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "worker did not publish a sample"
            );
            std::thread::sleep(Duration::from_millis(1));
        };
        let start = Instant::now();
        let mut previous = Arc::clone(&initial);
        let mut limited = 0;
        let mut snapshots = 0;
        let mut saw_fibonacci = false;
        while start.elapsed() < Duration::from_secs(1) {
            std::thread::sleep(runtime::SAMPLE_INTERVAL);
            if let Some(frame) = worker
                .sample()
                .filter(|frame| !Arc::ptr_eq(frame, &previous))
            {
                limited += usize::from(frame.clock_limited);
                snapshots += 1;
                if !saw_fibonacci {
                    let screen = &frame.signals.terminal(0, terminal).unwrap().screen;
                    saw_fibonacci = screen.cells.windows(4).any(|cells| {
                        cells
                            .iter()
                            .map(|cell| cell.byte)
                            .eq(b"6765".iter().copied())
                    });
                }
                previous = frame;
            }
        }
        let hz =
            (previous.updates - initial.updates) as f64 / (2.0 * start.elapsed().as_secs_f64());
        println!(
            "worker: {hz:.0} Hz at {mode}; {limited}/{snapshots} sampled frames flagged; 6765 sampled: {saw_fibonacci}"
        );
    }
}
