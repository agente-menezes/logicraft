use logic_workbench::circuit::{Circuit, Point, Signal, Wire};
use logic_workbench::format::{CircuitDocument as _, VERSION};

const OFFSET_INVERTED_INPUT: &str = r#""components":[
        {"kind":"input","at":[0,0],"label":"A"},
        {"kind":"input","at":[0,40],"label":"B","initial":1},
        {"kind":"and","at":[200,0],"invertedPins":1},
        {"kind":"output","at":[300,20],"label":"Y"}],
    "wires":[[0,0,180,0],[0,40,200,40],[260,20,300,20]]"#;

#[test]
fn a_version_1_document_keeps_its_inverted_inputs_connected() {
    let text = format!(
        r#"{{"format":"logicraft","version":1,"domain":"digital",
            "definitions":{{"Inner":{{{OFFSET_INVERTED_INPUT}}}}},
            {}}}"#,
        OFFSET_INVERTED_INPUT.replacen(
            '[',
            r#"[{"kind":"subcircuit","at":[400,0],"definition":"Inner"},"#,
            1
        )
    );
    let circuit = Circuit::from_json(&text).unwrap();
    let bridge = Wire(Point(180, 0), Point(200, 0));
    assert_eq!(circuit.wires.len(), 4);
    assert!(circuit.wires.contains(&bridge));
    let inner = circuit.nodes[0].module.as_ref().unwrap();
    assert!(inner.circuit.wires.contains(&bridge));
    let mut sim = logic_workbench::sim::Simulator::new(&circuit);
    assert_eq!(sim.at(Point(260, 20)), Signal::Bits(1, 1));
    sim.set_source(1, Signal::Bits(1, 1));
    sim.settle();
    assert_eq!(sim.at(Point(260, 20)), Signal::Bits(0, 1));

    // The saved copy is a current document that reads back unchanged.
    let saved = circuit.to_json();
    assert!(saved.contains(&format!("\"version\": {VERSION},")));
    assert_eq!(Circuit::from_json(&saved).unwrap(), circuit);
}

#[test]
fn a_current_document_gets_no_wires_for_inverted_inputs() {
    let circuit = Circuit::from_json(&format!(
        r#"{{"format":"logicraft","version":{VERSION},"domain":"digital",{OFFSET_INVERTED_INPUT}}}"#
    ))
    .unwrap();
    assert_eq!(circuit.wires.len(), 3);
    assert_eq!(
        logic_workbench::sim::Simulator::new(&circuit).at(Point(200, 0)),
        Signal::Z
    );
}
