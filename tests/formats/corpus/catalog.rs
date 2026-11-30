use logicraft_formats::example_catalog::{Catalog, Library};
use std::path::Path;
#[test]
fn curated_examples_have_working_outputs() {
    use logic_workbench::{
        circuit::Signal,
        sim::{Kernel, Simulator},
    };
    let Some(root) = std::env::var_os("DIGITAL_EXAMPLES") else {
        return;
    };
    let catalog = Catalog::choose(Library::Digital, Path::new(&root)).unwrap();
    let mut failed = Vec::new();
    for (index, entry) in catalog.entries.iter().enumerate() {
        let (circuit, _) = catalog.load(index).unwrap();
        if circuit.unsupported() != 0 {
            failed.push(format!(
                "{}: {} unsupported parts",
                entry.title,
                circuit.unsupported()
            ));
            continue;
        }
        let signals: Vec<_> = circuit
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| node.kind == Kind::Output)
            .collect();
        let mut sim = Simulator::with_kernel(&circuit, Kernel::Dirty);
        let inputs: Vec<_> = circuit
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| matches!(node.kind, Kind::Input | Kind::Clock))
            .collect();
        let mut has_value = vec![false; signals.len()];
        for step in 0..12 {
            for (slot, &(index, node)) in inputs.iter().enumerate() {
                let value = if entry.title == "RS" {
                    // Exercise hold, set and reset without asserting both controls.
                    u64::from(step % 3 == slot as u64 + 1)
                } else if node.kind == Kind::Clock {
                    step & 1
                } else if step < 4 {
                    u64::from(step & 1 == 1) * logic_workbench::circuit::mask(node.bits)
                } else {
                    (step + slot as u64) & logic_workbench::circuit::mask(node.bits)
                };
                sim.set_source(index, Signal::Bits(value, node.bits));
            }
            sim.settle();
            assert!(!sim.oscillating, "{} at step {step}", entry.display_title);
            for ((i, node), has_value) in signals.iter().zip(&mut has_value) {
                *has_value |= matches!(sim.read_node(*i, node), Signal::Bits(..));
            }
        }
        if signals.is_empty() || has_value.iter().any(|&seen| !seen) {
            let names: Vec<_> = signals
                .iter()
                .zip(has_value)
                .filter(|(_, seen)| !seen)
                .map(|((_, node), _)| node.label.as_str())
                .collect();
            failed.push(format!("{}: disconnected outputs {names:?}", entry.title));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn curated_comparator_and_subtractor_match_arithmetic_for_every_input() {
    use logic_workbench::{circuit::Signal, sim::Simulator};
    let Some(root) = std::env::var_os("DIGITAL_EXAMPLES") else {
        return;
    };
    let catalog = Catalog::choose(Library::Digital, Path::new(&root)).unwrap();
    let file = |name: &str| {
        catalog
            .entries
            .iter()
            .position(|entry| entry.title == name)
            .unwrap()
    };

    let comparator = catalog.load(file("Comp7485")).unwrap().0;
    let mut sim = Simulator::new(&comparator);
    let pin = |name: &str| {
        comparator
            .nodes
            .iter()
            .position(|node| node.label == name)
            .unwrap_or_else(|| panic!("{name}"))
    };
    let signals = ["P<Q", "P=Q", "P>Q"].map(pin);
    sim.set_source(pin("P=Q_i"), Signal::Bits(1, 1));
    for p in 0_u64..16 {
        for q in 0_u64..16 {
            for shift in 0..4 {
                sim.set_source(
                    pin(&format!("P_{shift}")),
                    Signal::Bits((p >> shift) & 1, 1),
                );
                sim.set_source(
                    pin(&format!("Q_{shift}")),
                    Signal::Bits((q >> shift) & 1, 1),
                );
            }
            sim.settle();
            assert_eq!(
                signals.map(|index| sim.read_node(index, &comparator.nodes[index])),
                [p < q, p == q, p > q].map(|value| Signal::Bits(value.into(), 1)),
                "compare {p} and {q}",
            );
        }
    }

    let subtractor = catalog.load(file("FullSubRC")).unwrap().0;
    let mut sim = Simulator::new(&subtractor);
    let pin = |name: &str| {
        subtractor
            .nodes
            .iter()
            .position(|node| node.label == name)
            .unwrap_or_else(|| panic!("{name}"))
    };
    let outputs = ["S_0", "S_1", "S_2", "S_3", "C"].map(pin);
    for a in 0_u64..16 {
        for b in 0_u64..16 {
            for borrow in [0, 1] {
                for shift in 0..4 {
                    sim.set_source(
                        pin(&format!("A_{shift}")),
                        Signal::Bits((a >> shift) & 1, 1),
                    );
                    sim.set_source(
                        pin(&format!("B_{shift}")),
                        Signal::Bits((b >> shift) & 1, 1),
                    );
                }
                sim.set_source(pin("C_{-1}"), Signal::Bits(borrow, 1));
                sim.settle();
                let expected = a.wrapping_sub(b + borrow) & 31;
                assert_eq!(
                    outputs.map(|index| sim.read_node(index, &subtractor.nodes[index])),
                    std::array::from_fn(|shift| Signal::Bits((expected >> shift) & 1, 1)),
                    "subtract {a} - {b} - {borrow}"
                );
            }
        }
    }
}

use logic_workbench::format::CircuitDocument as _;
use logic_workbench::{
    circuit::{Kind, Signal},
    runtime::Runtime,
    sim::{Kernel, Simulator},
};

#[test]
fn crazy_small_cpu_runs_its_fibonacci_program() {
    use logicraft_circuit::circuit::topology::{Connectivity, ExpandedCircuit};

    let Some(root) = std::env::var_os("DIGITAL_EXAMPLES") else {
        return;
    };
    let root = Path::new(&root);
    let path = root.join("74xx/CrazySmallCPU.dig");
    let original = logic_workbench::import::load(&path).unwrap();
    assert_eq!(original.unsupported(), 0);
    let detached = tempfile::tempdir().unwrap();
    let copied_path = detached.path().join("CrazySmallCPU.dig");
    std::fs::copy(&path, &copied_path).unwrap();
    let copied = logic_workbench::import::load(&copied_path).unwrap();
    assert_eq!(
        copied.unsupported(),
        0,
        "the copy needs Digital's chip library"
    );
    assert_eq!(copied.nodes, original.nodes);
    assert_eq!(copied.wires, original.wires);
    let catalog = Catalog::choose(Library::Digital, root).unwrap();
    let index = catalog
        .entries
        .iter()
        .position(|entry| entry.path() == path)
        .unwrap();
    let circuit = catalog.load(index).unwrap().0;
    assert_eq!(circuit.unsupported(), 0);
    let saved = tempfile::tempdir().unwrap();
    let path = saved.path().join("Fibonacci.logicraft");
    circuit.save(&path).unwrap();
    let circuit = logic_workbench::import::load(&path).unwrap();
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
    let connectivity = Connectivity::new(&ExpandedCircuit::new(&circuit));
    let mut probes = vec![None; connectivity.width_masks.len()];
    for (point, net) in connectivity.points {
        probes[net] = Some(point);
    }
    let kernels = [Kernel::FullScan, Kernel::Dirty, Kernel::Planned];
    let mut simulators = kernels.map(|kernel| Simulator::with_kernel(&circuit, kernel));
    for cycle in 0..729 {
        for level in [1, 0] {
            for (kernel, sim) in kernels.iter().zip(&mut simulators) {
                sim.set_source(clock, Signal::Bits(level, 1));
                sim.settle();
                assert!(!sim.oscillating, "{kernel:?} cycle {cycle} level {level}");
            }
            let [reference, dirty, planned] = &simulators;
            for &(scope, point) in probes.iter().flatten() {
                let expected = reference.scoped_at(scope, point);
                for (kernel, sim) in [(Kernel::Dirty, dirty), (Kernel::Planned, planned)] {
                    assert_eq!(
                        sim.scoped_at(scope, point),
                        expected,
                        "{kernel:?} cycle {cycle} level {level} scope {scope} point {point:?}",
                    );
                }
            }
        }
    }
    for (kernel, sim) in kernels.into_iter().zip(&simulators) {
        let screen = &sim.terminal(0, terminal).unwrap().screen;
        let bytes: Vec<_> = screen.cells.iter().map(|cell| cell.byte).collect();
        let transcript: Vec<_> = bytes
            .chunks(screen.columns)
            .map(|row| String::from_utf8_lossy(row).trim_end().to_owned())
            .filter(|row| !row.is_empty())
            .collect();
        assert!(
            transcript.iter().any(|line| line.contains("6765")),
            "{kernel:?}: {transcript:?}"
        );
    }

    assert!(original.nodes[clock].clock_unpaced());
    let mut runtime = Runtime::manual(copied);
    for edge in 0..(2 * 729) {
        assert_eq!(runtime.advance(f64::from(edge) / 20_000.0), Some(0.0));
    }
    let frame = runtime.sample().unwrap();
    assert_eq!(frame.updates, 2 * 729);
    assert!(!frame.clock_limited);
    let screen = &frame.signals.terminal(0, terminal).unwrap().screen;
    assert!(screen.cells.windows(4).any(|cells| {
        cells
            .iter()
            .map(|cell| cell.byte)
            .eq(b"6765".iter().copied())
    }));
}

#[test]
fn dadda_multiplier_preserves_splitter_lanes_across_kernel_changes() {
    use logicraft_circuit::circuit::topology::{Connectivity, ExpandedCircuit};

    let Some(root) = std::env::var_os("DIGITAL_EXAMPLES") else {
        return;
    };
    let path = Path::new(&root).join("combinatorial/DaddaMultiplier.dig");
    let circuit = logic_workbench::import::load(&path).unwrap();
    assert_eq!(circuit.unsupported(), 0);
    let [a, b, y] = ["A", "B", "Y"].map(|label| {
        circuit
            .nodes
            .iter()
            .position(|node| node.label == label)
            .unwrap()
    });
    let connectivity = Connectivity::new(&ExpandedCircuit::new(&circuit));
    let mut probes = vec![None; connectivity.width_masks.len()];
    for (point, net) in connectivity.points {
        probes[net] = Some(point);
    }
    let mut reference = Simulator::with_kernel(&circuit, Kernel::FullScan);
    let mut planned = Simulator::with_kernel(&circuit, Kernel::Planned);
    for step in 0..256 {
        let (av, bv) = if step % 32 < 16 {
            (0x7e | (step & 1), 0xff)
        } else {
            let word = (step * 32749 + 65535) & 65535;
            (word & 255, word >> 8)
        };
        let a_signal = match step % 17 {
            1 => Signal::Unknown,
            2 => Signal::Z,
            3 => Signal::Conflict,
            4 => Signal::from_driven_lanes(av, 0x7f, 8),
            _ => Signal::Bits(av, 8),
        };
        for sim in [&mut reference, &mut planned] {
            sim.set_source(a, a_signal);
            sim.set_source(b, Signal::Bits(bv, 8));
        }
        match step {
            64 => planned.set_kernel(Kernel::Dirty),
            65 => planned.set_kernel(Kernel::Planned),
            128 => planned.set_kernel(Kernel::FullScan),
            129 => planned.set_kernel(Kernel::Planned),
            _ => {}
        }
        reference.settle();
        planned.settle();
        assert!(!planned.oscillating, "step {step}");
        if let Signal::Bits(..) = a_signal {
            assert_eq!(
                planned.read_node(y, &circuit.nodes[y]),
                Signal::Bits(av * bv, 16)
            );
        }
        for &(scope, point) in probes.iter().flatten() {
            assert_eq!(
                planned.scoped_at(scope, point),
                reference.scoped_at(scope, point),
                "step {step}, scope {scope}, point {point:?}"
            );
        }
    }

    // A missing driver must remain floating even with a known live source.
    let mut disconnected = circuit.clone();
    disconnected.nodes[b].initial = 0xff;
    disconnected.nodes.remove(a);
    let y = y - usize::from(a < y);
    let reference = Simulator::with_kernel(&disconnected, Kernel::FullScan);
    let planned = Simulator::with_kernel(&disconnected, Kernel::Planned);
    let expected = reference.read_node(y, &disconnected.nodes[y]);
    assert_eq!(expected, Signal::Unknown);
    assert_eq!(planned.read_node(y, &disconnected.nodes[y]), expected);
}

#[test]
fn installed_state_machine_outputs_are_driven() {
    let Some(root) = std::env::var_os("DIGITAL_EXAMPLES") else {
        return;
    };
    let Ok(files) = std::fs::read_dir(Path::new(&root).join("fsm")) else {
        return;
    };
    for entry in files {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|extension| extension != "fsm") {
            continue;
        }
        let circuit = logic_workbench::import::digital_fsm::load(&path).unwrap();
        let sim = logic_workbench::sim::Simulator::new(&circuit);
        for (index, node) in circuit
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| node.kind == Kind::Output)
        {
            assert!(
                matches!(sim.read_node(index, node), Signal::Bits(..)),
                "{}",
                path.display()
            );
        }
    }
}
