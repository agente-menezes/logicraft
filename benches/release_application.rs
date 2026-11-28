//! Application workloads that can be built unchanged against the public release.
use eframe::egui::{Rect, pos2};
use logic_workbench::circuit::{Circuit, Kind, Node, Point, Signal, Wire};
use logic_workbench::rom::RomImage;
use logic_workbench::scene::Scene;
use logic_workbench::sim::{Kernel, Simulator};
use std::{hint::black_box, path::Path, time::Instant};

const SAMPLES: usize = 9;

fn measure(name: &str, nodes: usize, updates: usize, mut action: impl FnMut()) {
    action();
    let mut timings = [0.0; SAMPLES];
    for time in &mut timings {
        let started = Instant::now();
        for _ in 0..updates {
            action();
        }
        *time = started.elapsed().as_secs_f64() * 1e9 / updates as f64;
    }
    timings.sort_by(f64::total_cmp);
    println!(
        "{name:<22} {nodes:>6} {updates:>8} {:>11.1} {:>13.1}  [{:.1}, {:.1}]",
        0.0,
        timings[SAMPLES / 2],
        timings[0],
        timings[SAMPLES - 1],
    );
}

fn schematic() -> Circuit {
    let mut circuit = Circuit::default();
    for row in 0..16 {
        for column in 0..16 {
            let start = Point(column * 480, row * 200);
            circuit.nodes.extend([
                Node::new(Kind::Input, start, "Input"),
                Node::new(Kind::Not, start + Point(120, 0), "Inverter"),
                Node::new(Kind::Output, start + Point(280, 0), "Output"),
            ]);
            circuit.wires.extend([
                Wire(start, start + Point(120, 0)),
                Wire(start + Point(200, 0), start + Point(280, 0)),
            ]);
        }
    }
    circuit
}

fn main() {
    println!("{} · {SAMPLES} samples per fixture", std::env::consts::ARCH);
    let circuit = schematic();
    let nodes = circuit.nodes.len();
    let native = circuit.to_json();
    assert_eq!(Circuit::from_json(&native).unwrap(), circuit);
    measure("native-decode", nodes, 192, || {
        black_box(Circuit::from_json(black_box(&native)).unwrap());
    });
    measure("native-encode", nodes, 192, || {
        black_box(black_box(&circuit).to_json());
    });
    let legacy =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/legacy/voltdivide.logicraft");
    let imported = logic_workbench::import::open(&legacy).unwrap();
    assert!(imported.circuit.analog.is_some());
    measure("legacy-import", imported.circuit.nodes.len(), 512, || {
        black_box(logic_workbench::import::open(black_box(&legacy)).unwrap());
    });
    measure("canvas-scene", nodes, 192, || {
        black_box(Scene::new(black_box(&circuit)));
    });
    let scene = Scene::new(&circuit);
    let visible = Rect::from_min_max(pos2(480.0, 200.0), pos2(900.0, 400.0));
    assert!(scene.drawn_parts(visible, 1.0).count() < nodes);
    measure("canvas-candidates", nodes, 8192, || {
        black_box(scene.drawn_parts(black_box(visible), 1.0).count());
    });

    let mut edited = circuit.clone();
    edited
        .nodes
        .push(Node::new(Kind::Note, Point(0, -160), "An annotation"));
    let mut original = Simulator::with_kernel(&circuit, Kernel::Dirty);
    original.set_source(0, Signal::Bits(1, 1));
    original.settle();
    assert_eq!(original.at(Point(280, 0)), Signal::Bits(0, 1));
    measure("edit-rebuild", edited.nodes.len(), 96, || {
        let rebuilt = original.after_edit(black_box(&circuit), black_box(&edited));
        assert_eq!(rebuilt.at(Point(280, 0)), Signal::Bits(0, 1));
        black_box(rebuilt);
    });

    let mut ram = Circuit::default();
    let mut node = Node::new(Kind::Sram, Point(0, 0), "");
    node.address_bits = 16;
    node.bits = 8;
    ram.nodes.push(node);
    let mut sim = Simulator::new(&ram);
    let image = |phase: usize| {
        RomImage::from_bytes(
            &(0..16_384)
                .map(|index| ((index / 7 + phase) % 251) as u8)
                .collect::<Vec<_>>(),
        )
        .unwrap()
    };
    let images = [image(0), image(1)];
    let mut turn = 0;
    measure("ram-patch-16k", 1, 192, || {
        let image = &images[turn];
        sim.patch_ram(0, 0, 123, black_box(image));
        let bank = sim.register_words(0, 0).unwrap();
        assert_eq!(bank.get(123), Signal::Bits(turn as u64, 8));
        assert_eq!(bank.get(123 + 16_383), Signal::Bits(image.word(16_383), 8));
        turn ^= 1;
    });
}
