use logic_workbench::circuit::{Circuit, GRID, Kind, Point};
use logic_workbench::displays::BusSide;
use logic_workbench::format::CircuitDocument as _;
use logic_workbench::import::logisim::parse;

#[cfg(test)]
mod tests {
    use super::*;
    use logic_workbench::circuit::Signal;
    use logic_workbench::sim::Simulator;

    const SCALE: i32 = GRID / 10;

    const LIBRARIES: &str = r##"<lib desc="#Wiring" name="0"/><lib desc="#Gates" name="1"/>
        <lib desc="#Plexers" name="2"/><lib desc="#Memory" name="4"/>
        <lib desc="#I/O" name="5"/><lib desc="#Base" name="8"/>"##;

    fn project(circuits: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="no"?>
            <project source="3.8.0" version="1.0">{LIBRARIES}<main name="main"/>{circuits}</project>"#
        )
    }

    fn pin(label: &str, x: i32, y: i32, extra: &str) -> String {
        format!(
            r#"<comp lib="0" loc="({x},{y})" name="Pin"><a name="label" val="{label}"/>{extra}</comp>"#
        )
    }

    fn output(label: &str, x: i32, y: i32) -> String {
        pin(
            label,
            x,
            y,
            r#"<a name="facing" val="west"/><a name="type" val="output"/>"#,
        )
    }

    fn wire(ax: i32, ay: i32, bx: i32, by: i32) -> String {
        format!(r#"<wire from="({ax},{ay})" to="({bx},{by})"/>"#)
    }

    fn import(circuits: &str) -> (Circuit, Vec<String>) {
        let (circuit, report) = parse(&project(circuits)).unwrap();
        // Every import must survive a save in the native format.
        let reread = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(reread, circuit);
        (circuit, report.lines())
    }

    /// Drives the labelled inputs and reads the labelled outputs.
    struct Bench {
        circuit: Circuit,
        sim: Simulator,
    }

    impl Bench {
        fn new(circuit: Circuit) -> Self {
            assert_eq!(circuit.unsupported(), 0);
            let sim = Simulator::new(&circuit);
            Self { circuit, sim }
        }

        fn index(&self, label: &str) -> usize {
            self.circuit
                .nodes
                .iter()
                .position(|node| {
                    node.label == label && matches!(node.kind, Kind::Input | Kind::Output)
                })
                .unwrap_or_else(|| panic!("no pin {label}"))
        }

        fn set(&mut self, label: &str, value: u64) {
            let index = self.index(label);
            let bits = self.circuit.nodes[index].bits;
            self.sim.set_source(index, Signal::Bits(value, bits));
            self.sim.settle();
        }

        fn get(&self, label: &str) -> Signal {
            let index = self.index(label);
            self.sim.read_node(index, &self.circuit.nodes[index])
        }

        fn bit(&self, label: &str) -> u64 {
            match self.get(label) {
                Signal::Bits(value, _) => value,
                other => panic!("{label} reads {other:?}"),
            }
        }
    }

    #[test]
    fn narrow_gates_land_on_their_original_pins_without_adapters() {
        // Narrow gates: XOR inputs are 40 behind the output, AND inputs 30.
        let body = [
            pin("A", 60, 110, ""),
            pin("B", 60, 130, ""),
            r#"<comp lib="1" loc="(200,120)" name="XOR Gate"><a name="size" val="30"/></comp>"#
                .into(),
            r#"<comp lib="1" loc="(200,180)" name="AND Gate"><a name="size" val="30"/></comp>"#
                .into(),
            output("S", 240, 120),
            output("C", 240, 180),
            wire(60, 110, 100, 110),
            wire(100, 110, 160, 110),
            wire(60, 130, 120, 130),
            wire(120, 130, 160, 130),
            wire(100, 110, 100, 170),
            wire(100, 170, 170, 170),
            wire(120, 130, 120, 190),
            wire(120, 190, 170, 190),
            wire(200, 120, 240, 120),
            wire(200, 180, 240, 180),
        ]
        .concat();
        let (circuit, report) = import(&format!(r#"<circuit name="main">{body}</circuit>"#));
        assert!(report.is_empty(), "{report:?}");
        assert_eq!(circuit.wires.len(), 10, "no adapter wires are needed");
        assert!(circuit.nodes.iter().all(|node| node.kind != Kind::Tunnel));
        let mut bench = Bench::new(circuit);
        for (a, b) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            bench.set("A", a);
            bench.set("B", b);
            assert_eq!((bench.bit("S"), bench.bit("C")), (a ^ b, a & b), "{a} {b}");
        }
    }

    #[test]
    fn gates_of_other_sizes_and_facings_are_joined_by_adapters() {
        // (facing, gate location, input locations for a medium 2-input gate,
        // output pin location). Medium inputs are 50 behind, 20 to each side.
        for (facing, at, inputs, out) in [
            ("east", (200, 200), [(150, 180), (150, 220)], (260, 200)),
            ("west", (200, 200), [(250, 180), (250, 220)], (140, 200)),
            ("north", (200, 200), [(180, 250), (220, 250)], (200, 140)),
            ("south", (200, 200), [(180, 150), (220, 150)], (200, 260)),
        ] {
            let body = [
                pin("A", 20, 20, ""),
                pin("B", 20, 380, ""),
                format!(
                    r#"<comp lib="1" loc="({},{})" name="NAND Gate">
                       <a name="facing" val="{facing}"/><a name="negate1" val="true"/></comp>"#,
                    at.0, at.1
                ),
                output("Y", out.0, out.1),
                wire(at.0, at.1, out.0, out.1),
            ]
            .concat();
            // Input 0 sits 60 behind the output (medium size plus the output
            // bubble); the negated input 1 sits a further 10 back.
            let behind = |(x, y): (i32, i32), extra: i32| match facing {
                "east" => (x - 10 - extra, y),
                "west" => (x + 10 + extra, y),
                "north" => (x, y + 10 + extra),
                _ => (x, y - 10 - extra),
            };
            let (first, second) = (behind(inputs[0], 0), behind(inputs[1], 10));
            // Tunnels stand in for the wiring from each pin to its input.
            let tunnel = |label: &str, (x, y): (i32, i32)| {
                format!(
                    r#"<comp lib="0" loc="({x},{y})" name="Tunnel"><a name="label" val="{label}"/></comp>"#
                )
            };
            let nets = [
                tunnel("a", (20, 20)),
                tunnel("a", first),
                tunnel("b", (20, 380)),
                tunnel("b", second),
            ]
            .concat();
            let (circuit, report) =
                import(&format!(r#"<circuit name="main">{body}{nets}</circuit>"#));
            assert!(report.is_empty(), "{facing}: {report:?}");
            let mut bench = Bench::new(circuit);
            for (a, b) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                bench.set("A", a);
                bench.set("B", b);
                // NAND with its second input negated.
                assert_eq!(bench.bit("Y"), 1 - (a & (1 - b)), "{facing} {a} {b}");
            }
        }
    }

    #[test]
    fn unconnected_gate_inputs_are_ignored() {
        // A five-input narrow OR gate with only inputs 1 and 3 wired. Its
        // inputs sit 30 behind the output at y offsets −20, −10, 0, 10, 20.
        let body = [
            pin("A", 100, 190, ""),
            pin("B", 100, 210, ""),
            r#"<comp lib="1" loc="(200,200)" name="OR Gate">
               <a name="size" val="30"/><a name="inputs" val="5"/></comp>"#
                .into(),
            output("Y", 240, 200),
            wire(100, 190, 170, 190),
            wire(100, 210, 170, 210),
            wire(200, 200, 240, 200),
        ]
        .concat();
        let (circuit, report) = import(&format!(r#"<circuit name="main">{body}</circuit>"#));
        assert!(report.is_empty(), "{report:?}");
        let gate = circuit
            .nodes
            .iter()
            .find(|node| node.kind == Kind::Or)
            .unwrap();
        assert_eq!(gate.inputs, 2);
        let mut bench = Bench::new(circuit);
        for (a, b) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            bench.set("A", a);
            bench.set("B", b);
            assert_eq!(bench.bit("Y"), a | b);
        }
    }

    fn inverter(appearance: &str, extra: &str) -> String {
        format!(
            r#"<circuit name="inv"><a name="appearance" val="{appearance}"/>{extra}{}{}
               <comp lib="1" loc="(150,100)" name="NOT Gate"/>{}{}</circuit>"#,
            pin("A", 100, 100, ""),
            output("Y", 200, 100),
            wire(100, 100, 120, 100),
            wire(150, 100, 200, 100),
        )
    }

    #[test]
    fn subcircuit_pins_follow_each_symbol_style() {
        let custom = r#"<appear><rect height="20" width="40" x="50" y="50"/>
            <circ-anchor facing="east" x="90" y="60"/>
            <circ-port dir="in" pin="100,100" x="50" y="60"/>
            <circ-port dir="out" pin="200,100" x="90" y="60"/></appear>"#;
        // The instance output is at its location. The input is one symbol
        // width to the west: 220 for the fixed-size box, 30 for the classic
        // box, and 40 as drawn in the custom symbol.
        for (style, extra, width) in [
            ("logisim_evolution", "", 220),
            ("classic", "", 30),
            ("custom", custom, 40),
        ] {
            let main = [
                pin("X", 20, 200, ""),
                r#"<comp loc="(300,200)" name="inv"/>"#.into(),
                output("Z", 340, 200),
                wire(20, 200, 300 - width, 200),
                wire(300, 200, 340, 200),
            ]
            .concat();
            let (circuit, report) = import(&format!(
                r#"<circuit name="main">{main}</circuit>{}"#,
                inverter(style, extra)
            ));
            assert!(report.is_empty(), "{style}: {report:?}");
            assert_eq!(circuit.wires.len(), 2, "{style}");
            let mut bench = Bench::new(circuit);
            for x in [0, 1] {
                bench.set("X", x);
                assert_eq!(bench.bit("Z"), 1 - x, "{style}");
            }
        }
    }

    #[test]
    fn nested_and_rotated_subcircuits_keep_their_connections() {
        // `twice` chains two inverters. Facing south turns the instance a
        // quarter turn clockwise: its input moves 220 above its output.
        let twice = format!(
            r#"<circuit name="twice"><a name="appearance" val="logisim_evolution"/>{}{}
               <comp loc="(400,100)" name="inv"/><comp loc="(700,100)" name="inv"/>{}{}{}</circuit>"#,
            pin("I", 100, 100, ""),
            output("O", 800, 100),
            wire(100, 100, 180, 100),
            wire(400, 100, 480, 100),
            wire(700, 100, 800, 100),
        );
        let main = [
            pin("X", 300, 20, r#"<a name="facing" val="south"/>"#),
            r#"<comp loc="(300,300)" name="twice"><a name="facing" val="south"/></comp>"#.into(),
            pin(
                "Z",
                300,
                340,
                r#"<a name="facing" val="north"/><a name="type" val="output"/>"#,
            ),
            wire(300, 20, 300, 80),
            wire(300, 300, 300, 340),
        ]
        .concat();
        let (circuit, report) = import(&format!(
            r#"<circuit name="main">{main}</circuit>{twice}{}"#,
            inverter("logisim_evolution", "")
        ));
        assert!(report.is_empty(), "{report:?}");
        let text = circuit.to_json();
        assert!(
            text.contains("\"twice\": {") && text.contains("\"inv\": {"),
            "{text}"
        );
        let mut bench = Bench::new(circuit);
        for x in [0, 1] {
            bench.set("X", x);
            assert_eq!(bench.bit("Z"), x);
        }
    }

    #[test]
    fn flip_flops_map_their_clock_data_and_asynchronous_inputs() {
        // The current D flip-flop symbol: D at (−10, 10) and clock at
        // (−10, 50) from its location, Q at (50, 10), reset at (20, 60).
        let common = [
            pin("D", 100, 110, ""),
            pin("C", 100, 150, ""),
            output("Q", 300, 110),
            wire(100, 110, 190, 110),
            wire(100, 150, 190, 150),
            wire(250, 110, 300, 110),
        ]
        .concat();
        let plain = format!(
            r#"<circuit name="main">{common}<comp lib="4" loc="(200,100)" name="D Flip-Flop"/></circuit>"#
        );
        let (circuit, report) = import(&plain);
        assert!(report.is_empty(), "{report:?}");
        assert!(circuit.nodes.iter().any(|node| node.kind == Kind::Dff));
        let mut bench = Bench::new(circuit);
        bench.set("C", 0);
        bench.set("D", 1);
        bench.set("C", 1);
        assert_eq!(bench.bit("Q"), 1);
        bench.set("D", 0);
        assert_eq!(bench.bit("Q"), 1);
        bench.set("C", 0);
        bench.set("C", 1);
        assert_eq!(bench.bit("Q"), 0);

        let falling = plain.replace(
            r#"name="D Flip-Flop"/>"#,
            r#"name="D Flip-Flop"><a name="trigger" val="falling"/></comp>"#,
        );
        let mut bench = Bench::new(import(&falling).0);
        bench.set("C", 1);
        bench.set("D", 1);
        bench.set("C", 0);
        assert_eq!(bench.bit("Q"), 1);

        let reset = format!(
            r#"<circuit name="main">{common}<comp lib="4" loc="(200,100)" name="D Flip-Flop"/>{}{}</circuit>"#,
            pin("R", 220, 220, r#"<a name="facing" val="north"/>"#),
            wire(220, 160, 220, 220),
        );
        let (circuit, report) = import(&reset);
        assert!(report.is_empty(), "{report:?}");
        assert!(circuit.nodes.iter().any(|node| node.kind == Kind::DffAsync));
        let mut bench = Bench::new(circuit);
        bench.set("R", 0);
        bench.set("C", 0);
        bench.set("D", 1);
        bench.set("C", 1);
        assert_eq!(bench.bit("Q"), 1);
        bench.set("R", 1);
        assert_eq!(bench.bit("Q"), 0);
    }

    #[test]
    fn constants_buses_and_notes_carry_their_attributes() {
        let body = [
            r#"<comp lib="0" loc="(100,100)" name="Constant"><a name="width" val="8"/><a name="value" val="0xa5"/></comp>"#.into(),
            pin(
                "Y",
                200,
                100,
                r#"<a name="facing" val="west"/><a name="output" val="true"/><a name="width" val="8"/>"#,
            ),
            wire(100, 100, 200, 100),
            r#"<comp lib="8" loc="(150,60)" name="Text"><a name="text" val="A &amp; B"/></comp>"#.into(),
        ]
        .concat();
        let (circuit, report) = import(&format!(r#"<circuit name="main">{body}</circuit>"#));
        assert!(report.is_empty(), "{report:?}");
        let note = circuit
            .nodes
            .iter()
            .find(|node| node.kind == Kind::Note)
            .unwrap();
        assert_eq!(note.label, "A & B");
        let bench = Bench::new(circuit);
        assert_eq!(bench.get("Y"), Signal::Bits(0xa5, 8));
    }

    #[test]
    fn seven_segment_51_imports_all_bus_sides_and_inverted_separate_inputs() {
        for (name, bus_side, (dx, dy)) in [
            ("west", BusSide::Left, (-10, 30)),
            ("east", BusSide::Right, (40, 30)),
            ("north", BusSide::Top, (10, 0)),
            ("south", BusSide::Bottom, (10, 60)),
        ] {
            let (x, y) = (160 + dx, 160 + dy);
            let body = format!(
                r#"<circuit name="main">{}
                <comp lib="0" loc="({}, {y})" name="Constant"><a name="width" val="7"/><a name="value" val="0x3f"/></comp>
                <comp lib="5" loc="(160,160)" name="7-Segment Display">
                  <a name="inputmode" val="bus"/><a name="busside" val="{name}"/>
                  <a name="decimalPoint" val="false"/>
                </comp></circuit>"#,
                wire(x - 100, y, x, y),
                x - 100
            );
            let (circuit, report) = import(&body);
            assert!(report.is_empty(), "{report:?}");
            let display = circuit
                .nodes
                .iter()
                .find(|node| node.kind == Kind::SevenSegment)
                .unwrap();
            assert_eq!(display.display.bus_side, Some(bus_side));
            let (_, pin) = display.positioned_pins().next().unwrap();
            assert_eq!(pin, Point(x * SCALE, y * SCALE));
            let sim = Simulator::new(&circuit);
            assert_eq!(
                display.display.lit(display.kind, |_| sim.at(pin)),
                (0x3f, false)
            );
        }
        let body = format!(
            r#"<circuit name="main">{}
             <comp lib="0" loc="(180,60)" name="Constant"><a name="value" val="0x0"/></comp>
             <comp lib="5" loc="(160,160)" name="7-Segment Display">
               <a name="active" val="false"/>
             </comp></circuit>"#,
            wire(180, 60, 180, 160)
        );
        let (circuit, report) = import(&body);
        assert!(report.is_empty(), "{report:?}");
        let display = circuit
            .nodes
            .iter()
            .find(|node| node.kind == Kind::SevenSegment)
            .unwrap();
        let sim = Simulator::new(&circuit);
        assert_eq!(
            display.display.lit(display.kind, |i| {
                sim.at(display.positioned_pins().nth(i).unwrap().1)
            }),
            (1, false),
        );
    }

    #[test]
    fn unsupported_content_is_reported_and_invalid_files_are_rejected() {
        let body = [
            r#"<comp lib="0" loc="(100,100)" name="Splitter"/>"#,
            r#"<comp lib="2" loc="(100,200)" name="Multiplexer"/>"#,
            r#"<comp lib="2" loc="(100,300)" name="Multiplexer"/>"#,
            r#"<comp lib="9" loc="(100,400)" name="Mystery"/>"#,
            r#"<comp loc="(100,500)" name="absent"/>"#,
            r#"<comp loc="(100,600)" name="main"/>"#,
        ]
        .concat();
        let (circuit, report) = import(&format!(r#"<circuit name="main">{body}</circuit>"#));
        assert!(circuit.nodes.is_empty());
        assert_eq!(
            report,
            [
                "Subcircuit absent was skipped: The project has no circuit named absent.",
                "Subcircuit main was skipped: The circuit main contains itself.",
                "Unsupported component Logisim Plexers component Multiplexer. (×2)",
                "Unsupported component Logisim Wiring component Splitter.",
                "Unsupported component Logisim unknown library component Mystery.",
            ]
        );

        for (text, reason) in [
            ("".to_owned(), ""),
            ("<circuit/>".to_owned(), "not a Logisim-evolution project"),
            (
                r#"<project source="2.7.1" version="1.0"><circuit name="main"/></project>"#
                    .to_owned(),
                "Logisim 2.7.1",
            ),
            (r#"<project source="3.8.0"/>"#.to_owned(), "no circuit"),
            (
                project(r#"<circuit name="other"/>"#),
                "no circuit named main",
            ),
            (
                project(r#"<circuit name="main"><wire from="(0,0)" to="(x,0)"/></circuit>"#),
                "wire has invalid coordinates",
            ),
            (
                project(
                    r#"<circuit name="main"><comp lib="0" loc="(0,99999999)" name="Pin"/></circuit>"#,
                ),
                "component has invalid coordinates",
            ),
        ] {
            let error = parse(&text).err().unwrap_or_else(|| panic!("{text}"));
            assert!(error.contains(reason), "{text} → {error}");
        }
    }
}
#[cfg(test)]
mod corpus {
    #[test]
    fn external_projects_import_without_failing() {
        use logic_workbench::format::CircuitDocument as _;
        let Some(folder) = std::env::var_os("LOGISIM_EXAMPLES") else {
            return;
        };
        let mut files = 0;
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|extension| extension != "circ") {
                continue;
            }
            files += 1;
            let opened = logic_workbench::import::open(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
            let text = opened.circuit.to_json();
            assert_eq!(
                logic_workbench::circuit::Circuit::from_json(&text).unwrap(),
                opened.circuit
            );
            let mut sim = logic_workbench::sim::Simulator::new(&opened.circuit);
            sim.settle();
            if std::env::var_os("LOGICRAFT_IMPORT_AUDIT").is_some() {
                eprintln!("{path:?}: {:?}", opened.report.lines());
            }
        }
        assert!(files > 0);
    }
}
