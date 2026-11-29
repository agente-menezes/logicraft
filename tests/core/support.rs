use logic_workbench::circuit::{Circuit, Kind, Node, Signal, Wire};

pub(super) fn bit(value: u64) -> Signal {
    Signal::Bits(value, 1)
}

pub(super) fn empty_with(nodes: Vec<Node>, wires: Vec<Wire>) -> Circuit {
    Circuit {
        nodes,
        wires,
        ..Circuit::default()
    }
}

pub(super) fn circuit_with_sources(node: Node) -> Circuit {
    let mut nodes = node
        .pins()
        .iter()
        .filter(|pin| !pin.output)
        .map(|pin| {
            let mut source = Node::new(Kind::Input, node.transform(pin.offset), pin.name);
            source.bits = pin.bits.unwrap();
            source
        })
        .collect::<Vec<_>>();
    nodes.push(node);
    empty_with(nodes, Vec::new())
}
