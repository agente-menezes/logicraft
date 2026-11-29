use logic_workbench::circuit::{Point, Wire};
use logic_workbench::import::digital::from_xml;

#[test]
fn an_inverted_input_stays_connected_to_the_wire_that_ends_one_interval_out() {
    let element = |name: &str, attributes: &str, x: i32, y: i32| {
        format!(
            "<visualElement><elementName>{name}</elementName>\
             <elementAttributes>{attributes}</elementAttributes>\
             <pos x=\"{x}\" y=\"{y}\"/></visualElement>"
        )
    };
    let wire = |[ax, ay, bx, by]: [i32; 4]| {
        format!("<wire><p1 x=\"{ax}\" y=\"{ay}\"/><p2 x=\"{bx}\" y=\"{by}\"/></wire>")
    };
    let inverted = "<entry><string>inverterConfig</string>\
                    <inverterConfig><string>In_1</string></inverterConfig></entry>";
    let xml = format!(
        "<circuit><visualElements>{}{}{}{}</visualElements><wires>{}{}{}</wires></circuit>",
        element("In", "", 0, 0),
        element("In", "", 0, 40),
        element("And", inverted, 200, 0),
        element("Out", "", 300, 20),
        wire([0, 0, 180, 0]),
        wire([0, 40, 200, 40]),
        wire([260, 20, 300, 20]),
    );
    let mut circuit = from_xml(&xml).unwrap();
    let gate = &circuit.nodes[2];
    assert_eq!(gate.async_invert, 1);
    assert!(
        gate.pins()
            .iter()
            .all(|pin| pin.output || pin.offset.0 == 0)
    );
    assert!(circuit.wires.contains(&Wire(Point(180, 0), Point(200, 0))));
    circuit.nodes[1].initial = 1;
    let mut sim = logic_workbench::sim::Simulator::new(&circuit);
    assert_eq!(sim.at(Point(260, 20)), logic_workbench::circuit::Signal::Bits(1, 1));
    sim.set_source(0, logic_workbench::circuit::Signal::Bits(1, 1));
    sim.settle();
    assert_eq!(sim.at(Point(260, 20)), logic_workbench::circuit::Signal::Bits(0, 1));
}
