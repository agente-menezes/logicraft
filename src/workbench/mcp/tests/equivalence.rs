//! A tool leaves the circuit and its history as the matching window action does.
use super::Session;
use crate::circuit::{Circuit, Kind, Node, Point, Signal};
use crate::render::paint::View;
use crate::subcircuit::{Module, component};
use crate::workbench::canvas::region::Region;
use crate::workbench::{Selected, Tool};
use eframe::egui::pos2;
use rstest::rstest;
use serde_json::json;
use std::sync::Arc;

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

#[test]
fn removing_an_unused_definition_matches_the_library_action() {
    let (mut person, mut agent) = pair();
    let leaf = embedded_definition("Leaf", Vec::new());
    let holder = embedded_definition("Holder", vec![component(leaf.clone(), Point(0, 100))]);
    let placed = embedded_definition("Placed", Vec::new());
    let document = Circuit {
        nodes: vec![component(placed.clone(), Point(0, 0))],
        subcircuits: vec![leaf, holder.clone()],
        ..Default::default()
    };
    for session in [&mut person, &mut agent] {
        session.editor.load(document.clone(), "Top".into(), None);
    }

    let remove = |name: &str| json!({"action":"remove_definition","definition":name});
    agent.call("set_view", json!({"open_subcircuit":0}));
    assert!(
        agent
            .error("subcircuit", remove("Holder"))
            .contains("read-only")
    );
    agent.call("set_view", json!({"tab":0}));
    assert_same(&person, &agent);

    for (name, error) in [
        ("Placed", "still in use"),
        ("Leaf", "Another definition"),
        ("Missing", "No embedded subcircuit"),
    ] {
        assert!(agent.error("subcircuit", remove(name)).contains(error));
        assert_same(&person, &agent);
    }

    let definitions = agent.call("subcircuit", json!({}));
    for (name, instances, removable) in [
        ("Placed", 1, false),
        ("Leaf", 0, false),
        ("Holder", 0, true),
    ] {
        let definition = definitions["definitions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|definition| definition["definition"] == name)
            .unwrap();
        assert_eq!(definition["instances"], instances);
        assert_eq!(definition["removable"], removable);
    }

    for session in [&mut person, &mut agent] {
        session.editor.change_tool(Tool::Place(Kind::Subcircuit));
        session.editor.placing_module = Some(holder.clone());
    }
    person.editor.remove_unused_definition(&holder).unwrap();
    assert_eq!(
        agent.call("subcircuit", remove("Holder")),
        json!({"removed":"Holder"})
    );
    assert_same(&person, &agent);
    assert_eq!(agent.editor.history.undo_len(), 1);
    assert!(matches!(agent.editor.tool, Tool::Select));
    assert!(agent.editor.placing_module.is_none());
    assert!(agent.editor.dirty());
    agent.call("undo", json!({}));
    assert_eq!(agent.editor.circuit, document);
    agent.call("redo", json!({}));
    assert_same(&person, &agent);

    let folder = tempfile::tempdir().unwrap();
    let saved = agent.call(
        "save_circuit",
        json!({"path":folder.path().join("test.logicraft")}),
    );
    let mut reopened = Session::new();
    reopened.call("open_circuit", json!({"path":saved["saved"]}));
    let definitions = reopened.call("subcircuit", json!({}));
    let names: Vec<_> = definitions["definitions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|definition| definition["definition"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Leaf", "Placed"]);
    assert_eq!(definitions["definitions"][0]["removable"], true);
}

fn embedded_definition(name: &str, mut nodes: Vec<Node>) -> Arc<Module> {
    nodes.push(Node::new(Kind::Output, Point(80, 0), "Q"));
    let mut module = Module::from_circuit(
        name.into(),
        Circuit {
            nodes,
            ..Default::default()
        },
    )
    .unwrap();
    module.embedded = true;
    Arc::new(module)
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
