//! Circuit fixtures shared by the engine and cross-crate tests.

mod files;

pub use files::{EMPTY_DIGITAL_CIRCUIT, TestFiles};
use logicraft_circuit::circuit::{Circuit, GRID, Kind, Node, Point, Wire};

/// Drives the first inputs of a component with independently wired sources.
/// Sources follow pin order and the component is the last node.
pub fn driven_component(component: Node, initial: &[u64]) -> Circuit {
    const SOURCE_X: i32 = -8 * GRID;
    const SOURCE_SPACING: i32 = 2 * GRID;
    let mut circuit = Circuit::default();
    let pins = component.pins();
    let inputs = pins.iter().take_while(|pin| !pin.output);
    for (index, (pin, &value)) in inputs.zip(initial).enumerate() {
        let pos = Point(SOURCE_X, -(index as i32 + 1) * SOURCE_SPACING);
        let mut source = Node::new(Kind::Input, pos, "");
        source.bits = pin.bits.unwrap_or(1);
        source.initial = value;
        circuit.nodes.push(source);
        circuit
            .wires
            .push(Wire(pos, component.transform(pin.offset)));
    }
    circuit.nodes.push(component);
    circuit
}
