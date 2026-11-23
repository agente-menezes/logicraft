use super::{OSCILLATION_LIMIT, Simulator, dirty::Net, find_root, gate};
use crate::circuit::{Kind, OSCILLATION_GRACE};

struct Operation {
    node: usize,
    inputs: [usize; 2],
    output: usize,
    kind: Kind,
    width: u8,
}

impl Operation {
    fn inputs(&self) -> &[usize] {
        &self.inputs[..if self.kind == Kind::Not { 1 } else { 2 }]
    }

    fn run(&self, sim: &mut Simulator) {
        let left = sim.view.nets[self.inputs[0]];
        let value = match self.kind {
            Kind::Not => gate(Kind::Not, self.width, std::iter::once(left)),
            kind => gate(
                kind,
                self.width,
                [left, sim.view.nets[self.inputs[1]]].into_iter(),
            ),
        };
        sim.view.nets[self.output] = value;
        sim.outputs[self.node][0] = value;
    }
}

#[derive(Default)]
pub(super) struct Plan {
    regions: Vec<Vec<Operation>>,
    readers: Vec<Vec<usize>>,
    pending: Vec<usize>,
    queued: Vec<bool>,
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
                if !Kind::GATES.contains(&node.kind) || node.library_options_unsupported() {
                    return None;
                }
                let (inputs, outputs) =
                    connections.pins[index].split_at(connections.input_counts[index]);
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
        let mut parents: Vec<_> = (0..count).collect();
        for &index in ordered.iter().filter(|&&index| compiled[index]) {
            for &input in operations[index].as_ref().unwrap().inputs() {
                if let [(driver, _)] = nets[input].drivers.as_slice()
                    && compiled[*driver]
                {
                    let left = find_root(&mut parents, index);
                    let right = find_root(&mut parents, *driver);
                    parents[left] = right;
                }
            }
        }

        let mut regions = Vec::new();
        let mut readers = vec![Vec::new(); nets.len()];
        let mut region_for_root = vec![None; count];
        for index in ordered.into_iter().filter(|&index| compiled[index]) {
            let root = find_root(&mut parents, index);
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
        Self {
            pending: (0..regions.len()).collect(),
            queued: vec![true; regions.len()],
            regions,
            readers,
        }
    }

    pub(super) fn net_changed(&mut self, net: usize) {
        if let Some(readers) = self.readers.get(net) {
            for &region in readers {
                if !std::mem::replace(&mut self.queued[region], true) {
                    self.pending.push(region);
                }
            }
        }
    }

    pub(super) fn run(&mut self, sim: &mut Simulator) {
        for region in self.pending.drain(..) {
            self.queued[region] = false;
            for operation in &self.regions[region] {
                operation.run(sim);
            }
        }
    }
}

fn direct_source(kind: Kind) -> bool {
    kind.live_source() || matches!(kind, Kind::Constant | Kind::Ground | Kind::Power)
}
