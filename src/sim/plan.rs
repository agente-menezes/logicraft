use super::{
    GateFold, OSCILLATION_LIMIT, Signal, Simulator,
    dirty::{Net, Pending},
    gate,
};
use crate::circuit::connections::NetGroups;
use crate::circuit::{Kind, OSCILLATION_GRACE, mask};

struct Operation {
    node: usize,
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

    fn evaluate(&self, nets: &[Signal]) -> Signal {
        let left = nets[self.inputs[0]];
        let result = if self.kind == Kind::Not {
            let Signal::Bits(value, _) = left else {
                return Signal::Unknown;
            };
            value
        } else {
            let right = nets[self.inputs[1]];
            let (Signal::Bits(left_value, _), Signal::Bits(right_value, _)) = (left, right) else {
                return gate(self.kind, self.width, [left, right].into_iter());
            };
            self.fold.combine(left_value, right_value)
        };
        let result = if self.inverted { !result } else { result };
        Signal::Bits(result & self.mask, self.width)
    }

    fn run(&self, sim: &mut Simulator) {
        let value = self.evaluate(&sim.view.nets);
        sim.view.nets[self.output] = value;
        sim.outputs[self.node][0] = value;
    }
}

#[derive(Default)]
pub(super) struct Plan {
    regions: Vec<Vec<Operation>>,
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
                let pins = &connections.pins[index];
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
            regions,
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
            for operation in &self.regions[region] {
                operation.run(sim);
            }
        }
    }
}

fn direct_source(kind: Kind) -> bool {
    kind.live_source() || matches!(kind, Kind::Constant | Kind::Ground | Kind::Power)
}

#[cfg(test)]
mod tests {
    use super::*;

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
                        let inputs = [left, right];
                        assert_eq!(
                            op.evaluate(&inputs),
                            gate(kind, width, op.inputs().iter().map(|&index| inputs[index])),
                            "{kind:?} with {inputs:?} at width {width}"
                        );
                    }
                }
            }
        }
    }
}
