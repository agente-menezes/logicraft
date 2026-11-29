use logic_workbench::circuit::{Circuit, Kind, Node, Point, Signal};
use logic_workbench::format::CircuitDocument as _;
use logic_workbench::sim::{Kernel, Simulator};

use logicraft_test_support::driven_component;
use rstest::rstest;

fn bits(value: u64, width: u8) -> Signal {
    Signal::Bits(value, width)
}

#[test]
fn imported_attributes_and_nondefault_pin_geometry_round_trip() {
    let xml = r#"<circuit><visualElements>
        <visualElement><elementName>LookUpTable</elementName><elementAttributes>
          <entry><string>Inputs</string><int>4</int></entry>
          <entry><string>Data</string><data>0,1,0,1</data></entry>
        </elementAttributes><pos x="0" y="0"/></visualElement>
        <visualElement><elementName>Delay</elementName><elementAttributes>
          <entry><string>delayTime</string><int>3</int></entry>
        </elementAttributes><pos x="0" y="0"/></visualElement>
        <visualElement><elementName>RAMSinglePortSel</elementName><elementAttributes>
          <entry><string>AddrBits</string><int>13</int></entry>
          <entry><string>inverterConfig</string><inverterConfig><string>CS</string><string>WE</string></inverterConfig></entry>
        </elementAttributes><pos x="0" y="0"/></visualElement>
        <visualElement><elementName>Reset</elementName><elementAttributes>
          <entry><string>invertOutput</string><boolean>false</boolean></entry>
        </elementAttributes><pos x="0" y="0"/></visualElement>
        </visualElements></circuit>"#;
    let circuit = logic_workbench::import::digital::from_xml(xml).unwrap();
    assert_eq!(circuit.unsupported(), 0);
    let lut: Vec<_> = circuit.nodes[0]
        .pins()
        .iter()
        .map(|pin| pin.offset)
        .collect();
    assert_eq!(
        lut,
        [
            Point(0, 0),
            Point(0, 20),
            Point(0, 60),
            Point(0, 80),
            Point(60, 40)
        ]
    );
    assert_eq!(circuit.nodes[1].delay_cycles, 3);
    assert_eq!(circuit.nodes[2].address_bits, 13);
    let select = circuit.nodes[2].pins()[1];
    assert!(select.inverted);
    assert_eq!(select.offset, Point(0, 20));
    assert!(!circuit.nodes[3].invert_output);
    let reopened = Circuit::from_json(&circuit.to_json()).unwrap();
    assert_eq!(circuit.nodes, reopened.nodes);
}

#[rstest]
fn pin_encoder_priority_and_signed_division_match_digital(
    #[values(Kernel::FullScan, Kernel::Dirty, Kernel::Planned)] kernel: Kernel,
) {
    let mut encoder = Node::new(Kind::PinPriorityEncoder, Point(0, 0), "");
    encoder.selector_bits = 2;
    let circuit = driven_component(encoder, &[1, 0, 1, 0]);
    let circuit = Circuit::from_json(&circuit.to_json()).unwrap();
    assert_eq!(circuit.nodes[4].selector_bits, 2);
    let mut sim = Simulator::with_kernel(&circuit, kernel);
    assert_eq!(sim.at(Point(80, 0)), bits(2, 2));
    sim.set_source(0, bits(0, 1));
    sim.set_source(2, bits(0, 1));
    sim.settle();
    assert_eq!(sim.at(Point(80, 0)), bits(0, 2));
    assert_eq!(sim.at(Point(80, 20)), bits(0, 1));

    let mut div = Node::new(Kind::DigitalDivide, Point(0, 0), "");
    div.signed = true;
    div.bits = 8;
    let circuit = driven_component(div, &[(-7_i8) as u8 as u64, 3]);
    let mut sim = Simulator::with_kernel(&circuit, kernel);
    assert_eq!(sim.at(Point(60, 0)), bits((-3_i8) as u8 as u64, 8));
    assert_eq!(sim.at(Point(60, 20)), bits(2, 8));
    sim.set_source(1, bits(0, 8));
    sim.settle();
    assert_eq!(sim.at(Point(60, 0)), bits((-7_i8) as u8 as u64, 8));
    assert_eq!(sim.at(Point(60, 20)), bits(0, 8));
}

#[test]
fn installed_digital_lookup_table_import_settles() {
    let Some(examples) = std::env::var_os("DIGITAL_EXAMPLES") else {
        return;
    };
    let original = logic_workbench::import::load(
        &std::path::Path::new(&examples).join("sequential/conway/cellLUT.dig"),
    )
    .unwrap();
    assert_eq!(original.unsupported(), 0);
    let table = original
        .nodes
        .iter()
        .find(|node| node.kind == Kind::LookupTable)
        .unwrap();
    assert_eq!(table.address_bits, 11);
    assert_eq!(table.rom.as_ref().unwrap().len(), 2048);
    // Exercise the original table and circuit wiring with both input extremes.
    let mut sim = Simulator::with_kernel(&original, Kernel::Dirty);
    let (index, out) = original
        .nodes
        .iter()
        .enumerate()
        .find(|(_, node)| node.kind == Kind::Output)
        .unwrap();
    let input_indices: Vec<_> = original
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(index, node)| (node.kind == Kind::Input).then_some(index))
        .collect();
    assert!(!input_indices.is_empty());
    for value in 0..=1 {
        for &i in &input_indices {
            sim.set_source(i, bits(value, original.nodes[i].bits));
        }
        sim.settle();
        assert!(matches!(sim.read_node(index, out), Signal::Bits(..)));
    }
}
