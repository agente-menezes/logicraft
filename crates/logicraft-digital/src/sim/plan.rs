use super::{
    Lanes, OSCILLATION_LIMIT, Signal, Simulator,
    dirty::{Net, Pending},
};
use crate::circuit::connections::NetGroups;
use crate::circuit::{Kind, OSCILLATION_GRACE, mask};

#[derive(Clone, Copy)]
enum GateFold {
    And,
    Or,
    Xor,
}

impl GateFold {
    fn of(kind: Kind) -> Self {
        match kind {
            Kind::And | Kind::Nand => Self::And,
            Kind::Or | Kind::Nor => Self::Or,
            _ => Self::Xor,
        }
    }

    fn combine(self, left: u64, right: u64) -> u64 {
        match self {
            Self::And => left & right,
            Self::Or => left | right,
            Self::Xor => left ^ right,
        }
    }

    fn with_indeterminate_input(self, known: u64, mask: u64) -> Option<u64> {
        match self {
            Self::And if known & mask == 0 => Some(0),
            Self::Or if known == mask => Some(mask),
            _ => None,
        }
    }
}

struct Operation {
    node: usize,
    slot: usize,
    inputs: [usize; 2],
    output: usize,
    kind: Kind,
    width: u8,
    fold: GateFold,
    inverted: bool,
    mask: u64,
}

impl Operation {
    fn inputs(&self) -> &[usize] {
        &self.inputs[..if self.kind == Kind::Not { 1 } else { 2 }]
    }

    fn evaluate(&self, nets: &[Lanes]) -> Signal {
        let left = nets[self.inputs[0]].known();
        let result = if self.kind == Kind::Not {
            let Some(value) = left else {
                return Signal::Unknown;
            };
            value
        } else {
            let right = nets[self.inputs[1]].known();
            match (left, right) {
                (Some(a), Some(b)) => self.fold.combine(a, b),
                (Some(value), None) | (None, Some(value)) => {
                    let Some(result) = self.fold.with_indeterminate_input(value, self.mask) else {
                        return Signal::Unknown;
                    };
                    result
                }
                _ => return Signal::Unknown,
            }
        };
        let result = if self.inverted { !result } else { result };
        Signal::Bits(result & self.mask, self.width)
    }

    fn run(&self, sim: &mut Simulator) {
        let value = self.evaluate(&sim.view.nets);
        self.publish(sim, value);
    }

    fn publish(&self, sim: &mut Simulator, value: Signal) {
        let lanes = Lanes::of(value, self.mask);
        sim.view.nets[self.output] = lanes;
        sim.driven[self.slot] = lanes;
        sim.outputs[self.slot] = value;
    }
}

struct Region {
    operations: Vec<Operation>,
    inverter_width: Option<u8>,
}

impl Region {
    fn new(operations: Vec<Operation>) -> Self {
        let inverter_width = operations
            .first()
            .filter(|first| {
                first.kind == Kind::Not
                    && operations.windows(2).all(|pair| {
                        let previous = &pair[0];
                        let next = &pair[1];
                        next.kind == Kind::Not
                            && next.width == first.width
                            && next.inputs[0] == previous.output
                    })
            })
            .map(|first| first.width);
        Self {
            operations,
            inverter_width,
        }
    }

    fn run(&self, sim: &mut Simulator) {
        if let Some(width) = self.inverter_width {
            let input = self.operations[0].inputs[0];
            if let Some(value) = sim.view.nets[input].known() {
                let mask = mask(width);
                let mut value = value & mask;
                for operation in &self.operations {
                    value ^= mask;
                    operation.publish(sim, Signal::Bits(value, width));
                }
            } else {
                for operation in &self.operations {
                    operation.publish(sim, Signal::Unknown);
                }
            }
        } else {
            for operation in &self.operations {
                operation.run(sim);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Plan {
    regions: Vec<Region>,
    readers: Vec<Vec<usize>>,
    pending: Pending,
}

impl Plan {
    pub(super) fn build(sim: &Simulator, nets: &mut [Net], active_nodes: &mut Vec<usize>) -> Self {
        let connections = &sim.view.connections;
        let count = sim.nodes.len();
        let mut operations: Vec<_> = sim
            .nodes
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let node = &entry.node;
                if !Kind::GATES.contains(&node.kind)
                    || node.async_invert != 0
                    || node.library_options_unsupported()
                {
                    return None;
                }
                let pins = &connections.topology.pins[index];
                let inputs = pins.inputs();
                let outputs = pins.outputs();
                let [output] = *outputs else {
                    return None;
                };
                if !nets[output].direct() || nets[output].drivers.len() != 1 {
                    return None;
                }
                let inputs = match (node.kind, inputs) {
                    (Kind::Not, &[input]) => [input, input],
                    (_, &[left, right]) if node.kind != Kind::Not => [left, right],
                    _ => return None,
                };
                Some(Operation {
                    node: index,
                    slot: sim.output_starts[index],
                    inputs,
                    output,
                    kind: node.kind,
                    width: node.bits,
                    fold: GateFold::of(node.kind),
                    inverted: node.kind.inverted(),
                    mask: mask(node.bits),
                })
            })
            .collect();

        // Only admit clean single-driver dependencies and stable boundary sources.
        // Any unsupported dependency keeps this gate and its descendants in delta scheduling.
        let mut waiting = vec![None; count];
        let mut ready = Vec::new();
        for op in operations.iter().flatten() {
            let mut count = 0;
            let mut depth = 0;
            let valid = op.inputs().iter().all(|&input| {
                let net = &nets[input];
                if !net.direct() {
                    return false;
                }
                match net.drivers.as_slice() {
                    [] => true,
                    &[(driver, _)] if operations[driver].is_some() => {
                        count += 1;
                        true
                    }
                    &[(driver, _)] if direct_source(sim.nodes[driver].node.kind) => {
                        depth = 1;
                        true
                    }
                    _ => false,
                }
            });
            if valid {
                waiting[op.node] = Some((count, depth));
                if count == 0 {
                    ready.push(op.node);
                }
            }
        }
        let mut ordered = Vec::new();
        let mut compiled = vec![false; count];
        while let Some(index) = ready.pop() {
            let (_, input_depth) = waiting[index].unwrap();
            let depth = input_depth + 1;
            if depth > OSCILLATION_LIMIT + OSCILLATION_GRACE {
                continue;
            }
            let op = operations[index].as_ref().unwrap();
            compiled[index] = true;
            ordered.push(index);
            for &reader in &nets[op.output].readers {
                if let Some((remaining, input_depth)) = &mut waiting[reader] {
                    *input_depth = (*input_depth).max(depth);
                    *remaining -= 1;
                    if *remaining == 0 {
                        ready.push(reader);
                    }
                }
            }
        }
        // Retain delta timing on every path to an active component outside the plan.
        for &index in ordered.iter().rev() {
            let op = operations[index].as_ref().unwrap();
            compiled[index] = nets[op.output]
                .readers
                .iter()
                .all(|&reader| compiled[reader]);
        }

        if !compiled.contains(&true) {
            return Self::default();
        }
        let mut groups = NetGroups::new(count);
        for &index in ordered.iter().filter(|&&index| compiled[index]) {
            for &input in operations[index].as_ref().unwrap().inputs() {
                if let [(driver, _)] = nets[input].drivers.as_slice()
                    && compiled[*driver]
                {
                    groups.join_into(index, *driver);
                }
            }
        }

        let mut regions = Vec::new();
        let mut readers = vec![Vec::new(); nets.len()];
        let mut region_for_root = vec![None; count];
        for index in ordered.into_iter().filter(|&index| compiled[index]) {
            let root = groups.root(index);
            let region = *region_for_root[root].get_or_insert_with(|| {
                regions.push(Vec::new());
                regions.len() - 1
            });
            let op = operations[index].take().unwrap();
            for &input in op.inputs() {
                if !matches!(nets[input].drivers.as_slice(), [(driver, _)] if compiled[*driver]) {
                    readers[input].push(region);
                }
            }
            regions[region].push(op);
        }
        for net in nets.iter_mut() {
            net.readers.retain(|&node| !compiled[node]);
        }
        for regions in &mut readers {
            regions.sort_unstable();
            regions.dedup();
        }
        active_nodes.retain(|&node| !compiled[node]);
        let mut pending = Pending::new(regions.len());
        pending.reset(0..regions.len());
        Self {
            pending,
            regions: regions.into_iter().map(Region::new).collect(),
            readers,
        }
    }

    pub(super) fn net_changed(&mut self, net: usize) {
        if let Some(readers) = self.readers.get(net) {
            for &region in readers {
                self.pending.insert(region);
            }
        }
    }

    pub(super) fn run(&mut self, sim: &mut Simulator) {
        for region in self.pending.drain() {
            self.regions[region].run(sim);
        }
    }
}

fn direct_source(kind: Kind) -> bool {
    kind.live_source() || matches!(kind, Kind::Constant | Kind::Ground | Kind::Power)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::{Circuit, Node, Point, Wire};
    use crate::sim::gate;

    #[test]
    fn planned_gate_matches_the_reference_for_known_and_indeterminate_inputs() {
        for width in [1, 8, 64] {
            let mask = mask(width);
            let states = [
                Signal::Bits(0, width),
                Signal::Bits(mask, width),
                Signal::Bits(u64::MAX, 64),
                Signal::PartialBus {
                    value: 1,
                    driven: 1,
                    width: 8,
                },
                Signal::Z,
                Signal::Unknown,
                Signal::Conflict,
            ];
            for &kind in Kind::GATES {
                let op = Operation {
                    node: 0,
                    slot: 0,
                    inputs: [0, 1],
                    output: 2,
                    kind,
                    width,
                    fold: GateFold::of(kind),
                    inverted: kind.inverted(),
                    mask,
                };
                for left in states {
                    for right in states {
                        let inputs = [left, right].map(|signal| Lanes::of(signal, mask));
                        let known = op.inputs().iter().map(|&index| inputs[index].known());
                        assert_eq!(
                            op.evaluate(&inputs),
                            crate::sim::level(gate(kind, width, known), width),
                            "{kind:?} with {inputs:?} at width {width}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn planned_inverter_chain_publishes_intermediate_bus_values() {
        let mut circuit = Circuit::default();
        let mut source = Node::new(Kind::Input, Point(0, 0), "");
        source.bits = 8;
        circuit.nodes.push(source);
        let mut previous = Point(0, 0);
        let taps = std::array::from_fn::<_, 3, _>(|index| {
            let mut node = Node::new(Kind::Not, Point(100 * (index as i32 + 1), 0), "");
            node.bits = 8;
            let pins = node.pins();
            circuit
                .wires
                .push(Wire(previous, node.transform(pins[0].offset)));
            previous = node.transform(pins[1].offset);
            circuit.nodes.push(node);
            previous
        });
        let mut full = Simulator::new(&circuit);
        let mut planned = Simulator::with_kernel(&circuit, super::super::Kernel::Planned);
        for input in [Signal::Bits(0xa5, 8), Signal::Z, Signal::Bits(0x3c, 8)] {
            for sim in [&mut full, &mut planned] {
                sim.set_source(0, input);
                sim.settle();
            }
            assert_eq!(
                taps.map(|tap| planned.at(tap)),
                taps.map(|tap| full.at(tap))
            );
        }
    }
}
