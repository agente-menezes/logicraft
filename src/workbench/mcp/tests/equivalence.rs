//! A tool leaves the circuit and its history as the matching window action does.
use super::Session;
use crate::circuit::{Kind, Point, Signal};
use crate::render::paint::View;
use crate::workbench::canvas::region::Region;
use crate::workbench::{Selected, Tool};
use eframe::egui::pos2;
use rstest::rstest;
use serde_json::json;

const VIEW: View = View {
    origin: pos2(140.0, 60.0),
    zoom: 1.0,
};

/// A session driven as a person would and one driven through the tools,
/// both holding the half adder.
fn pair() -> (Session, Session) {
    (Session::new(), Session::new())
}

fn assert_same(person: &Session, agent: &Session) {
    assert_eq!(person.editor.circuit, agent.editor.circuit);
    assert_eq!(
        person.editor.history.undo_len(),
        agent.editor.history.undo_len()
    );
    assert_eq!(person.editor.dirty(), agent.editor.dirty());
}

#[rstest]
#[case::input(Kind::Input)]
#[case::output(Kind::Output)]
#[case::clock(Kind::Clock)]
#[case::gate(Kind::And)]
#[case::dip_switch(Kind::DipSwitch)]
#[case::led_array(Kind::LedArray)]
#[case::note(Kind::Note)]
#[case::flip_flop(Kind::JkFlipFlop)]
fn placing_a_library_part_matches_a_canvas_click(#[case] kind: Kind) {
    let (mut person, mut agent) = pair();
    let at = Point(120, 320);
    person.editor.change_tool(Tool::Place(kind));
    person.editor.canvas_click(&VIEW, VIEW.at(at), false);

    let added = agent.call(
        "add_components",
        json!({"components": [{"kind": crate::format::kind_id(kind), "at": [at.0, at.1]}]}),
    );
    assert_same(&person, &agent);
    assert_eq!(
        added["added"][0]["label"],
        person.editor.circuit.nodes[6].label
    );
    assert!(matches!(agent.editor.selected, Some(Selected::Node(6))));
}

#[test]
fn rejected_simulation_settings_leave_the_digital_kernel_unchanged() {
    let mut session = Session::new();
    let original = session.call(
        "set_simulation",
        json!({"kernel": "changedSignals", "running": false}),
    );
    let message = session.error(
        "set_simulation",
        json!({"kernel": "fullScan", "step_ns": 250, "running": true, "restart": true}),
    );
    assert!(message.contains("apply to analog circuits"), "{message}");
    assert_eq!(session.call("set_simulation", json!({})), original);
}

#[rstest]
#[case::digital("digital")]
#[case::analog("analog")]
fn display_refresh_uses_the_window_rates_without_editing_the_circuit(#[case] domain: &str) {
    let (mut person, mut agent) = pair();
    person.call("new_circuit", json!({"domain": domain}));
    agent.call("new_circuit", json!({"domain": domain}));
    for hz in crate::runtime::SAMPLE_RATES_HZ {
        person.editor.set_display_refresh_rate(hz);
        let reply = agent.call("set_simulation", json!({"display_refresh_hz": hz}));
        assert_eq!(reply["display_refresh_hz"], person.editor.sample_rate);
        assert_eq!(agent.editor.sample_rate, hz);
        assert_same(&person, &agent);
    }
}

#[test]
fn invalid_display_refresh_leaves_analog_settings_and_run_state_unchanged() {
    let mut session = Session::new();
    session.call("new_circuit", json!({"domain": "analog"}));
    let original = session.call(
        "set_simulation",
        json!({"running": false, "display_refresh_hz": 30}),
    );
    let circuit = session.editor.circuit.clone();
    for hz in [-1, 0, 59, 121] {
        let message = session.error(
            "set_simulation",
            json!({"integration": "backwardEuler", "step_ns": 250, "display_refresh_hz": hz, "running": true, "restart": true}),
        );
        assert!(message.contains("display_refresh_hz"), "{message}");
        let current = session.call("set_simulation", json!({}));
        assert_eq!(current, original);
        assert_eq!(session.editor.circuit, circuit);
        assert_eq!(session.editor.history.undo_len(), 0);
    }

    let updated = session.call(
        "set_simulation",
        json!({"integration": "backwardEuler", "step_ns": 250, "display_refresh_hz": 60}),
    );
    assert_eq!(updated["integration"], "backwardEuler");
    assert_eq!(updated["step_ns"], 250);
    assert_eq!(updated["display_refresh_hz"], 60);
    assert_eq!(session.editor.history.undo_len(), 1);
    session.call("undo", json!({}));
    assert_eq!(session.editor.circuit, circuit);
    assert_eq!(session.editor.sample_rate, 60);
}

#[rstest]
#[case::between_pins(Point(260, 20), Point(380, 140))]
#[case::onto_a_wire(Point(0, 240), Point(60, 60))]
#[case::free_points(Point(-40, 300), Point(100, 380))]
fn connecting_two_points_matches_the_wire_tool(#[case] from: Point, #[case] to: Point) {
    let (mut person, mut agent) = pair();
    person.editor.change_tool(Tool::Wire);
    person.editor.canvas_click(&VIEW, VIEW.at(from), false);
    person.editor.canvas_click(&VIEW, VIEW.at(to), false);

    agent.call(
        "connect",
        json!({"links": [{"from": [from.0, from.1], "to": [to.0, to.1]}]}),
    );
    assert_same(&person, &agent);
}

#[test]
fn the_vertical_first_bend_matches_a_flipped_wire() {
    let (mut person, mut agent) = pair();
    let (from, to) = (Point(-40, 300), Point(100, 380));
    person.editor.change_tool(Tool::Wire);
    person.editor.wire_flip = true;
    person.editor.canvas_click(&VIEW, VIEW.at(from), false);
    person.editor.canvas_click(&VIEW, VIEW.at(to), false);

    agent.call(
        "connect",
        json!({"links": [{"from": [-40, 300], "to": [100, 380], "bend": "verticalFirst"}]}),
    );
    assert_same(&person, &agent);
}

#[rstest]
#[case::a_component(vec![2], vec![])]
#[case::a_wire(vec![], vec![3])]
#[case::a_region(vec![2, 3], vec![0, 8])]
fn removing_items_matches_delete(#[case] nodes: Vec<usize>, #[case] wires: Vec<usize>) {
    let (mut person, mut agent) = pair();
    person.editor.select_region(Region {
        nodes: nodes.clone(),
        wires: wires.clone(),
    });
    person.editor.delete();

    agent.call("remove_items", json!({"components": nodes, "wires": wires}));
    assert_same(&person, &agent);
}

#[rstest]
#[case::one_part_clockwise(vec![2], false)]
#[case::one_part_counterclockwise(vec![3], true)]
#[case::a_group(vec![2, 3], false)]
#[case::a_group_counterclockwise(vec![0, 2, 4], true)]
fn rotating_matches_the_rotate_shortcut(#[case] nodes: Vec<usize>, #[case] reverse: bool) {
    let (mut person, mut agent) = pair();
    person.editor.select_region(Region {
        nodes: nodes.clone(),
        wires: Vec::new(),
    });
    person.editor.rotate(reverse);

    agent.call(
        "move_items",
        json!({
            "components": nodes,
            "rotate": if reverse { "counterclockwise" } else { "clockwise" },
        }),
    );
    assert_same(&person, &agent);
}

#[rstest]
#[case::one_part(vec![2], vec![])]
#[case::parts_and_wires(vec![2, 3], vec![1, 3])]
fn duplicating_matches_the_duplicate_shortcut(
    #[case] nodes: Vec<usize>,
    #[case] wires: Vec<usize>,
) {
    let (mut person, mut agent) = pair();
    person.editor.select_region(Region {
        nodes: nodes.clone(),
        wires: wires.clone(),
    });
    person.editor.duplicate_selection();

    agent.call(
        "duplicate_items",
        json!({"components": nodes, "wires": wires}),
    );
    assert_same(&person, &agent);
}

#[test]
fn pressing_an_input_matches_clicking_it() {
    let (mut person, mut agent) = pair();
    // Input B sits at (0, 160); its body extends to the left of the pin.
    person
        .editor
        .canvas_click(&VIEW, VIEW.at(Point(-40, 160)), false);
    agent.call("press", json!({"component": 1}));

    assert_eq!(person.editor.signal(1), Signal::Bits(1, 1));
    for index in [1, 4, 5] {
        assert_eq!(person.editor.signal(index), agent.editor.signal(index));
    }
    assert_same(&person, &agent);
}
