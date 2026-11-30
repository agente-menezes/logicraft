use super::{
    GateFold, Lanes, NO_ROUTE, OSCILLATION_LIMIT, Signal, Simulator, add_or_subtract,
    dirty::Pending, inverting_gate, level, mux,
};
use crate::circuit::{Kind, OSCILLATION_GRACE, mask};

#[derive(Clone, Copy)]
enum Step {
    Alias(usize),
    Slice {
        root: u32,
        net: u32,
        from: u8,
        mask: u64,
    },
    Source {
        node: usize,
        output: Output,
    },
    Unary {
        input: u32,
        output: Output,
        invert: bool,
    },
    UnarySlice {
        input: u32,
        output: Output,
        from: u8,
        invert: bool,
    },
    Scalar {
        inputs: [u32; 2],
        slot: u32,
        net: u32,
        gate: ScalarGate,
    },
    ScalarSlice {
        inputs: [u32; 2],
        slot: u32,
        net: u32,
        gate: ScalarGate,
        from: [u8; 2],
    },
    Binary {
        inputs: [u32; 2],
        output: Output,
        fold: GateFold,
        inverted: bool,
    },
    Device(usize),
}

/// A binary gate over scalar lanes. Input codes 0 and 1 are known and
/// codes 2 and 3 are indeterminate. The lower half gives the output value
/// and the upper half marks unknown results.
#[derive(Clone, Copy)]
struct ScalarGate(u32);

impl ScalarGate {
    fn new(kind: Kind, inverted_inputs: u64) -> Self {
        let fold = GateFold::of(kind);
        let input = |state: u32, pin: u32| {
            (state < 2).then(|| u64::from(state) ^ (inverted_inputs >> pin & 1))
        };
        let mut table = 0;
        for index in 0..16 {
            table |= match fold.binary(input(index & 3, 0), input(index >> 2, 1), 1) {
                Some(value) => ((value as u32) ^ u32::from(kind.inverted())) << index,
                None => 1 << (16 + index),
            };
        }
        Self(table)
    }

    #[inline(always)]
    fn evaluate<const KNOWN: bool>(self, left: Lanes, right: Lanes) -> Lanes {
        let input = |lanes: Lanes| {
            if KNOWN {
                lanes.value
            } else {
                lanes.value | ((lanes.floating | lanes.fault) << 1)
            }
        };
        let result = self.0 >> (input(left) | input(right) << 2);
        Lanes {
            value: u64::from(result & 1),
            floating: 0,
            fault: u64::from(result >> 16 & 1),
        }
    }
}

#[derive(Clone, Copy)]
struct Output {
    slot: u32,
    net: u32,
    width: u8,
}

impl Output {
    #[inline(always)]
    fn store<const CHECK: bool>(self, sim: &mut Simulator, lanes: Lanes) -> bool {
        let slot = self.slot as usize;
        let net = self.net as usize;
        let changed = CHECK && sim.view.nets[net] != lanes;
        sim.driven[slot] = lanes;
        sim.view.nets[net] = lanes;
        changed
    }
}

#[derive(Clone, Copy)]
struct Source {
    output: Output,
    readers: (usize, usize),
}

#[derive(Clone, Copy)]
struct SourceReader {
    step: usize,
    // Gates read the whole input. An alias reads only its pieces.
    lanes: u64,
}

/// A dependency-ordered plan for stateless, acyclic, single-driver circuits.
pub(super) struct FeedForward {
    steps: Vec<Step>,
    source_indices: Vec<Option<usize>>,
    live_sources: Vec<Source>,
    source_readers: Vec<SourceReader>,
    // A mask and a bound on the work reachable from each lane in that mask.
    source_weights: Vec<(u64, usize)>,
    source_weight_starts: Vec<usize>,
    // Live inputs to check before a sweep that only computes value lanes.
    known_sources: Option<Vec<usize>>,
    readers: Vec<usize>,
    reader_starts: Vec<usize>,
    sources: Pending,
    pending: Vec<u64>,
    initial: bool,
}

impl FeedForward {
    pub(super) fn build(sim: &Simulator) -> Option<Self> {
        let connections = &sim.view.connections;
        let pins = &connections.topology.pins;
        let wiring = &sim.view.wiring;
        // The region plan already specializes circuits without splitter wiring.
        if wiring.routes.is_empty() || wiring.routes.iter().any(|route| !route.alias) {
            return None;
        }
        let mut active = Vec::new();
        for (node, entry) in sim.nodes.iter().enumerate() {
            let kind = entry.node.kind;
            if wiring.free(node)
                || (pins[node].outputs().is_empty()
                    && !matches!(kind, Kind::MatrixDisplay | Kind::ParallelTerminal))
            {
                continue;
            }
            if entry.node.library_options_unsupported()
                || !(Kind::GATES.contains(&kind)
                    || matches!(
                        kind,
                        Kind::Add
                            | Kind::Subtract
                            | Kind::Mux
                            | Kind::Input
                            | Kind::Clock
                            | Kind::DipSwitch
                            | Kind::Constant
                            | Kind::Ground
                            | Kind::Power
                    ))
            {
                return None;
            }
            active.push(node);
        }
        // The existing region plan can use small truth tables on these circuits.
        if active.len() < 32 || connections.biases.iter().any(|(_, bias)| !bias.direct()) {
            return None;
        }
        let mut drivers = vec![None; connections.widths.len()];
        for (node, pins) in pins.iter().enumerate() {
            for &net in pins.outputs() {
                if drivers[net].replace(node).is_some() {
                    return None;
                }
            }
        }

        // Splitters are wire aliases. Follow their roots for device ordering.
        let mut waiting = vec![0; sim.nodes.len()];
        let mut children = vec![Vec::new(); sim.nodes.len()];
        let mut route_uses = vec![0u8; wiring.routes.len()];
        for &node in &active {
            for &input in pins[node].inputs() {
                let mut add_dependency = |net: usize| {
                    if let Some(driver) = drivers[net] {
                        waiting[node] += 1;
                        children[driver].push(node);
                    }
                };
                let route = wiring.alias[input];
                if route == NO_ROUTE {
                    add_dependency(input);
                } else {
                    let uses = &mut route_uses[route as usize];
                    *uses = uses.saturating_add(1);
                    for piece in wiring.pieces(&wiring.routes[route as usize]) {
                        add_dependency(piece.root as usize);
                    }
                }
            }
        }
        let mut ready: Vec<_> = active
            .iter()
            .copied()
            .filter(|&node| waiting[node] == 0)
            .collect();
        let mut depths = vec![1; sim.nodes.len()];
        let mut seen_routes = vec![false; wiring.routes.len()];
        let complete_slice = |route: &super::Route| {
            let [piece] = wiring.pieces(route) else {
                return None;
            };
            (piece.to == 0 && piece.mask >> piece.from == mask(route.width)).then_some(*piece)
        };
        let inline_slice = |net: usize| {
            let route = wiring.alias[net] as usize;
            // Multiple consumers share a stored copy of the alias.
            if route_uses.get(route) == Some(&1) {
                complete_slice(&wiring.routes[route])
            } else {
                None
            }
        };
        let mut steps = Vec::with_capacity(active.len());
        let mut visited = 0;
        while let Some(node) = ready.pop() {
            visited += 1;
            if depths[node] > OSCILLATION_LIMIT + OSCILLATION_GRACE {
                return None;
            }
            let entry = &sim.nodes[node].node;
            let kind = entry.kind;
            let output = |net: usize| Output {
                slot: sim.output_starts[node] as u32,
                net: net as u32,
                width: connections.widths[net],
            };
            let mut fused = 0u8;
            let step = match (kind, pins[node].inputs(), pins[node].outputs()) {
                (Kind::Input | Kind::Clock | Kind::DipSwitch, &[], &[net]) => Step::Source {
                    node,
                    output: output(net),
                },
                (Kind::Input | Kind::Clock | Kind::DipSwitch, _, _) => return None,
                (Kind::Not, &[input], &[net]) if entry.bits == connections.widths[net] => {
                    let invert = entry.async_invert & 1 == 0;
                    if let Some(piece) = inline_slice(input)
                        && connections.widths[input] == entry.bits
                    {
                        fused = 1;
                        Step::UnarySlice {
                            input: piece.root,
                            output: output(net),
                            from: piece.from,
                            invert,
                        }
                    } else {
                        Step::Unary {
                            input: input as u32,
                            output: output(net),
                            invert,
                        }
                    }
                }
                (kind, &[left, right], &[net])
                    if Kind::GATES.contains(&kind)
                        && kind != Kind::Not
                        && entry.bits == 1
                        && connections.widths[net] == 1
                        && connections.widths[left] == 1
                        && connections.widths[right] == 1 =>
                {
                    let mut inputs = [left as u32, right as u32];
                    let mut from = [0; 2];
                    for (pin, input) in inputs.iter_mut().enumerate() {
                        if let Some(piece) = inline_slice(*input as usize) {
                            *input = piece.root;
                            from[pin] = piece.from;
                            fused |= 1 << pin;
                        }
                    }
                    let slot = sim.output_starts[node] as u32;
                    let gate = ScalarGate::new(kind, entry.async_invert);
                    if fused != 0 {
                        Step::ScalarSlice {
                            inputs,
                            slot,
                            net: net as u32,
                            gate,
                            from,
                        }
                    } else {
                        Step::Scalar {
                            inputs,
                            slot,
                            net: net as u32,
                            gate,
                        }
                    }
                }
                (kind, &[left, right], &[net])
                    if Kind::GATES.contains(&kind)
                        && kind != Kind::Not
                        && entry.async_invert == 0
                        && entry.bits == connections.widths[net] =>
                {
                    Step::Binary {
                        inputs: [left as u32, right as u32],
                        output: output(net),
                        fold: GateFold::of(kind),
                        inverted: kind.inverted(),
                    }
                }
                _ => Step::Device(node),
            };
            for (pin, &input) in pins[node].inputs().iter().enumerate() {
                let route = wiring.alias[input] as usize;
                let Some(seen) = seen_routes.get_mut(route) else {
                    continue;
                };
                if (pin >= 2 || fused & (1 << pin) == 0) && !std::mem::replace(seen, true) {
                    let alias = &wiring.routes[route];
                    let step = if let Some(piece) = complete_slice(alias) {
                        Step::Slice {
                            root: piece.root,
                            net: alias.net as u32,
                            from: piece.from,
                            mask: piece.mask >> piece.from,
                        }
                    } else {
                        Step::Alias(route)
                    };
                    steps.push(step);
                }
            }
            steps.push(step);
            for &child in &children[node] {
                waiting[child] -= 1;
                depths[child] = depths[child].max(depths[node] + 1);
                if waiting[child] == 0 {
                    ready.push(child);
                }
            }
        }
        // An alias used only for observation needs no scheduled step.
        if visited != active.len() || !route_uses.iter().any(|&uses| uses != 0) {
            return None;
        }

        // Edges between steps always point forward, including edges through aliases.
        let mut producers: Vec<Option<usize>> = vec![None; drivers.len()];
        let mut source_indices: Vec<Option<usize>> = vec![None; sim.nodes.len()];
        let mut live_sources = Vec::new();
        let mut live_readers: Vec<Vec<SourceReader>> = Vec::new();
        let mut step_readers = vec![Vec::new(); steps.len()];
        // Prove that known live inputs drive every lane read in the sweep.
        let mut known_sweep = true;
        let mut known_sources = Vec::new();
        for (index, &step) in steps.iter().enumerate() {
            let mut reads = |net: usize, lanes: u64| {
                let Some(earlier) = producers[net] else {
                    return false;
                };
                if let Step::Source { node, .. } = steps[earlier] {
                    let readers = &mut live_readers[source_indices[node].unwrap()];
                    if let Some(reader) = readers.last_mut()
                        && reader.step == index
                    {
                        reader.lanes |= lanes;
                    } else {
                        readers.push(SourceReader { step: index, lanes });
                    }
                } else {
                    let readers = &mut step_readers[earlier];
                    if readers.last() != Some(&index) {
                        readers.push(index);
                    }
                }
                true
            };
            match step {
                Step::Slice {
                    root,
                    net,
                    from,
                    mask,
                } => {
                    known_sweep &= reads(root as usize, mask << from);
                    producers[net as usize] = Some(index);
                }
                Step::Alias(route) => {
                    let route = &wiring.routes[route];
                    let mut covered = 0;
                    for piece in wiring.pieces(route) {
                        let lanes = piece.project(piece.mask);
                        known_sweep &=
                            reads(piece.root as usize, piece.mask) && covered & lanes == 0;
                        covered |= lanes;
                    }
                    known_sweep &= covered == mask(route.width);
                    producers[route.net] = Some(index);
                }
                Step::UnarySlice {
                    input,
                    output,
                    from,
                    ..
                } => {
                    known_sweep &= reads(input as usize, mask(output.width) << from);
                    producers[output.net as usize] = Some(index);
                }
                Step::Unary { input, output, .. } => {
                    known_sweep &= reads(input as usize, u64::MAX);
                    producers[output.net as usize] = Some(index);
                }
                Step::ScalarSlice {
                    inputs, net, from, ..
                } => {
                    for (input, bit) in inputs.into_iter().zip(from) {
                        known_sweep &= reads(input as usize, 1 << bit);
                    }
                    producers[net as usize] = Some(index);
                }
                Step::Binary {
                    inputs,
                    output: Output { net, .. },
                    ..
                }
                | Step::Scalar { inputs, net, .. } => {
                    for input in inputs {
                        known_sweep &= reads(input as usize, u64::MAX);
                    }
                    producers[net as usize] = Some(index);
                }
                Step::Source { node, output } => {
                    source_indices[node] = Some(live_sources.len());
                    live_sources.push(Source {
                        output,
                        readers: (0, 0),
                    });
                    live_readers.push(Vec::new());
                    known_sources.push(node);
                    producers[output.net as usize] = Some(index);
                }
                Step::Device(node) => {
                    let kind = sim.nodes[node].node.kind;
                    known_sweep &= Kind::GATES.contains(&kind)
                        || matches!(
                            kind,
                            Kind::Add
                                | Kind::Subtract
                                | Kind::Constant
                                | Kind::Ground
                                | Kind::Power
                        );
                    for &net in pins[node].inputs() {
                        known_sweep &= reads(net, u64::MAX);
                    }
                    for &net in pins[node].outputs() {
                        producers[net] = Some(index);
                    }
                }
            }
        }
        // Each branch includes its own step. Summing branches can count a
        // shared successor more than once, which is safe for the estimate.
        let maximum = steps.len();
        let mut downstream = vec![1usize; maximum];
        for (index, readers) in step_readers.iter().enumerate().rev() {
            downstream[index] = readers.iter().fold(1usize, |steps, &reader| {
                steps.saturating_add(downstream[reader]).min(maximum)
            });
        }
        let mut source_weights: Vec<(u64, usize)> = Vec::new();
        let mut source_weight_starts = Vec::with_capacity(live_sources.len() + 1);
        let mut source_readers = Vec::new();
        for (source, list) in live_sources.iter_mut().zip(live_readers) {
            let weight_start = source_weights.len();
            source_weight_starts.push(weight_start);
            let mut lane_weights = [0usize; 64];
            for reader in &list {
                let mut lanes = reader.lanes & mask(source.output.width);
                while lanes != 0 {
                    let lane = lanes.trailing_zeros() as usize;
                    lanes &= lanes - 1;
                    lane_weights[lane] = lane_weights[lane]
                        .saturating_add(downstream[reader.step])
                        .min(maximum);
                }
            }
            for (lane, &weight) in lane_weights[..usize::from(source.output.width)]
                .iter()
                .enumerate()
            {
                if weight == 0 {
                    continue;
                }
                let lane = 1u64 << lane;
                if let Some((mask, _)) = source_weights[weight_start..]
                    .iter_mut()
                    .find(|(_, previous)| *previous == weight)
                {
                    *mask |= lane;
                } else {
                    source_weights.push((lane, weight));
                }
            }
            let start = source_readers.len();
            source_readers.extend(list);
            source.readers = (start, source_readers.len());
        }
        source_weight_starts.push(source_weights.len());
        let mut readers = Vec::new();
        let mut reader_starts = Vec::with_capacity(steps.len() + 1);
        for list in step_readers {
            reader_starts.push(readers.len());
            readers.extend(list);
        }
        reader_starts.push(readers.len());
        Some(Self {
            sources: Pending::new(sim.nodes.len()),
            pending: vec![0; steps.len().div_ceil(64)],
            initial: true,
            steps,
            source_indices,
            live_sources,
            source_readers,
            source_weights,
            source_weight_starts,
            known_sources: known_sweep.then_some(known_sources),
            readers,
            reader_starts,
        })
    }

    pub(super) fn queue(&mut self, node: usize) {
        if self.source_indices[node].is_some() {
            self.sources.insert(node);
        }
    }

    /// A sweep visits all steps and their pins or alias pieces. A sparse update
    /// scans the work bitset and visits the queued steps and their readers.
    pub(super) fn run(&mut self, sim: &mut Simulator) {
        if self.sources.is_empty() && !self.initial {
            return;
        }
        let sweep = std::mem::take(&mut self.initial)
            || self.sources.as_slice().len() > 1 && self.covers_plan(sim);
        let sources = self.sources.drain();
        let source_indices = &self.source_indices;
        let live_sources = &self.live_sources;
        if sweep {
            if self.known_sources.as_ref().is_some_and(|sources| {
                sources
                    .iter()
                    .all(|&node| matches!(sim.view.sources[node], Signal::Bits(..)))
            }) {
                for &step in &self.steps {
                    Self::step::<false, true>(sim, step);
                }
            } else {
                for &step in &self.steps {
                    Self::step::<false, false>(sim, step);
                }
            }
        } else {
            let mut word = self.pending.len();
            let mut end = 0;
            for node in sources {
                let source = live_sources[source_indices[node].unwrap()];
                let output = source.output;
                let lanes = Lanes::of(sim.view.sources[node], mask(output.width));
                let slot = output.slot as usize;
                let changed = lanes.changed(sim.driven[slot]);
                if changed != 0 {
                    sim.driven[slot] = lanes;
                    sim.view.nets[output.net as usize] = lanes;
                    for reader in &self.source_readers[source.readers.0..source.readers.1] {
                        if changed & reader.lanes != 0 {
                            let slot = reader.step / 64;
                            word = word.min(slot);
                            end = end.max(slot + 1);
                            self.pending[slot] |= 1 << (reader.step % 64);
                        }
                    }
                }
            }
            // Readers are ordered and only point forward. Hold the current
            // word locally, including work queued for it during evaluation.
            while word < end {
                let mut bits = std::mem::take(&mut self.pending[word]);
                while bits != 0 {
                    let index = word * 64 + bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    if Self::step::<true, false>(sim, self.steps[index]) {
                        let range = self.reader_starts[index]..self.reader_starts[index + 1];
                        let readers = &self.readers[range];
                        if let Some(&last) = readers.last() {
                            end = end.max(last / 64 + 1);
                        }
                        for &reader in readers {
                            if reader / 64 == word {
                                bits |= 1 << (reader % 64);
                            } else {
                                self.pending[reader / 64] |= 1 << (reader % 64);
                            }
                        }
                    }
                }
                word += 1;
            }
        }
    }

    #[inline(never)]
    fn covers_plan(&self, sim: &Simulator) -> bool {
        let mut lanes_changed = 0u32;
        let mut reachable = 0usize;
        let threshold = self.steps.len().div_ceil(2);
        self.sources.as_slice().iter().any(|&node| {
            let source = self.source_indices[node].unwrap();
            let output = self.live_sources[source].output;
            let lanes = Lanes::of(sim.view.sources[node], mask(output.width));
            let changed = lanes.changed(sim.driven[output.slot as usize]);
            lanes_changed = lanes_changed.saturating_add(changed.count_ones());
            if changed != 0 && reachable < threshold {
                let range =
                    self.source_weight_starts[source]..self.source_weight_starts[source + 1];
                for &(mask, weight) in &self.source_weights[range] {
                    let lanes = (mask & changed).count_ones() as usize;
                    reachable = reachable.saturating_add(weight.saturating_mul(lanes));
                    if reachable >= threshold {
                        break;
                    }
                }
            }
            lanes_changed >= 4 && reachable >= threshold
        })
    }

    #[inline(always)]
    fn step<const CHECK: bool, const KNOWN: bool>(sim: &mut Simulator, step: Step) -> bool {
        match step {
            Step::Slice {
                root,
                net,
                from,
                mask,
            } => {
                let input = sim.view.nets[root as usize];
                let mut lanes = Lanes::carrying((input.value >> from) & mask);
                if !KNOWN {
                    lanes.floating = (input.floating >> from) & mask;
                    lanes.fault = (input.fault >> from) & mask;
                }
                let output = &mut sim.view.nets[net as usize];
                let changed = CHECK && *output != lanes;
                *output = lanes;
                changed
            }
            Step::Alias(index) => {
                let wiring = &sim.view.wiring;
                let route = &wiring.routes[index];
                let lanes = if KNOWN {
                    let value = wiring.pieces(route).iter().fold(0, |value, piece| {
                        value | piece.project(sim.view.nets[piece.root as usize].value)
                    });
                    Lanes::carrying(value)
                } else {
                    wiring.lanes(route, &sim.view.nets)
                };
                let changed = CHECK && sim.view.nets[route.net] != lanes;
                sim.view.nets[route.net] = lanes;
                changed
            }
            Step::Source { node, output } => {
                let lanes = Lanes::of(sim.view.sources[node], mask(output.width));
                output.store::<CHECK>(sim, lanes)
            }
            Step::UnarySlice {
                input,
                output,
                from,
                invert,
            } => {
                let input = sim.view.nets[input as usize];
                let all = mask(output.width);
                let value = (input.value >> from) ^ if invert { all } else { 0 };
                let uncertain = !KNOWN && ((input.floating | input.fault) >> from) & all != 0;
                let lanes = if uncertain {
                    Lanes::unknown(all)
                } else {
                    Lanes::carrying(value & all)
                };
                output.store::<CHECK>(sim, lanes)
            }
            Step::Unary {
                input,
                output,
                invert,
            } => {
                let input = sim.view.nets[input as usize];
                let all = mask(output.width);
                let value = if KNOWN {
                    Some(input.value)
                } else {
                    input.known()
                };
                let lanes = match value {
                    Some(value) => Lanes::carrying((if invert { !value } else { value }) & all),
                    None => Lanes::unknown(all),
                };
                output.store::<CHECK>(sim, lanes)
            }
            Step::ScalarSlice {
                inputs,
                slot,
                net,
                gate,
                from,
            } => {
                let [left, right] = inputs.map(|net| sim.view.nets[net as usize]);
                let lanes = gate
                    .evaluate::<KNOWN>(left.lane(from[0] as usize), right.lane(from[1] as usize));
                Output {
                    slot,
                    net,
                    width: 1,
                }
                .store::<CHECK>(sim, lanes)
            }
            Step::Scalar {
                inputs,
                slot,
                net,
                gate,
            } => {
                let [left, right] = inputs.map(|net| sim.view.nets[net as usize]);
                let lanes = gate.evaluate::<KNOWN>(left, right);
                Output {
                    slot,
                    net,
                    width: 1,
                }
                .store::<CHECK>(sim, lanes)
            }
            Step::Binary {
                inputs,
                output,
                fold,
                inverted,
            } => {
                let left = sim.view.nets[inputs[0] as usize];
                let right = sim.view.nets[inputs[1] as usize];
                let value = if KNOWN {
                    Some(fold.combine(left.value, right.value))
                } else {
                    fold.binary(left.known(), right.known(), mask(output.width))
                };
                let mask = mask(output.width);
                let lanes = match value {
                    Some(value) => Lanes::carrying((if inverted { !value } else { value }) & mask),
                    None => Lanes::unknown(mask),
                };
                output.store::<CHECK>(sim, lanes)
            }
            Step::Device(node) => Self::evaluate_device(sim, node, CHECK),
        }
    }

    #[inline(never)]
    fn evaluate_device(sim: &mut Simulator, index: usize, check: bool) -> bool {
        let node = &sim.nodes[index].node;
        let connections = &sim.view.connections;
        let pins = &connections.topology.pins[index];
        let nets = &mut sim.view.nets;
        let known = |pin: usize| nets[pins.inputs()[pin]].known();
        let (value, extra) = match node.kind {
            Kind::Add | Kind::Subtract => {
                let result = add_or_subtract(node.kind == Kind::Add, node.bits, known);
                (result.map(|(word, _)| word), result.map(|(_, carry)| carry))
            }
            Kind::Mux => (mux(node.bits, known), None),
            Kind::Constant => (Some(node.initial), None),
            Kind::Ground => (Some(0), None),
            Kind::Power => (Some(u64::MAX), None),
            kind => {
                debug_assert!(Kind::GATES.contains(&kind));
                let inputs = pins.inputs().iter().map(|&net| nets[net].known());
                (
                    inverting_gate(kind, node.bits, node.async_invert, inputs),
                    None,
                )
            }
        };
        let values = [level(value, node.bits), level(extra, 1)];
        let start = sim.output_starts[index];
        let mut changed = false;
        for (offset, (&net, value)) in pins.outputs().iter().zip(values).enumerate() {
            let lanes = Lanes::of(value, connections.masks[net]);
            sim.driven[start + offset] = lanes;
            changed |= check && nets[net] != lanes;
            nets[net] = lanes;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Kernel, Scheduler, Simulator, bits};
    use super::{Lanes, ScalarGate, inverting_gate, level};
    use crate::circuit::{Circuit, Kind, Node, Point, Signal, Wire};
    use logicraft_circuit::bus::Splitter;

    #[test]
    fn scalar_tables_match_the_general_gate_with_inverted_and_indeterminate_inputs() {
        let states = [
            Lanes::carrying(0),
            Lanes::carrying(1),
            Lanes::floating(1),
            Lanes::unknown(1),
            Lanes::conflict(1),
        ];
        for &kind in Kind::GATES {
            if kind == Kind::Not {
                continue;
            }
            for inverted in 0..4 {
                let gate = ScalarGate::new(kind, inverted);
                for left in states {
                    for right in states {
                        let inputs = [left.known(), right.known()];
                        let expected = inverting_gate(kind, 1, inverted, inputs.into_iter());
                        let expected = Lanes::of(level(expected, 1), 1);
                        assert_eq!(
                            gate.evaluate::<false>(left, right),
                            expected,
                            "{kind:?} inverted inputs {inverted:#b}, {left:?}, {right:?}"
                        );
                        if inputs.iter().all(Option::is_some) {
                            assert_eq!(gate.evaluate::<true>(left, right), expected);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn sweep_choice_counts_lanes_reaching_independent_branches() {
        let pin = |node: &Node, index: usize| node.transform(node.pins()[index].offset);
        let mut circuit = Circuit::default();
        let mut sources = Vec::new();
        let mut probes = Vec::new();
        for group in 0..4 {
            let mut splitter = Node::new(Kind::Splitter, Point(group * 600, 0), "");
            splitter.splitter = Some(Box::new(Splitter::new("16".into(), "1*16".into(), 1)));
            let mut input = Node::new(Kind::Input, pin(&splitter, 0), "");
            input.bits = 16;
            sources.push(circuit.nodes.len());
            circuit.nodes.push(input);
            for lane in 1..=16 {
                let port = pin(&splitter, lane);
                let gate = Node::new(Kind::Not, Point(port.0 + 200, port.1), "");
                circuit.wires.push(Wire(port, pin(&gate, 0)));
                probes.push(pin(&gate, 1));
                circuit.nodes.push(gate);
            }
            circuit.nodes.push(splitter);
        }
        let mut full = Simulator::new(&circuit);
        let mut planned = Simulator::with_kernel(&circuit, Kernel::Planned);
        for (words, sweep) in [
            ([3, 0, 0x30, 0], false),
            ([0xff00, 0, 0x0300, 0], false),
            ([0xffff; 4], true),
        ] {
            for (&source, word) in sources.iter().zip(words) {
                full.set_source(source, bits(word, 16));
                planned.set_source(source, bits(word, 16));
            }
            let Scheduler::FeedForward(plan) = &planned.scheduler else {
                panic!("expected a feed-forward plan");
            };
            assert_eq!(plan.covers_plan(&planned), sweep, "{words:?}");
            full.settle();
            planned.settle();
            for &probe in &probes {
                assert_eq!(planned.at(probe), full.at(probe), "{words:?} at {probe:?}");
            }
        }
    }

    #[test]
    fn sparse_inputs_wake_an_alias_using_two_ranges_from_the_same_source() {
        let splitter = |x, inputs: &str, outputs: &str| {
            let mut node = Node::new(Kind::Splitter, Point(x, 0), "");
            node.splitter = Some(Box::new(Splitter::new(inputs.into(), outputs.into(), 1)));
            node
        };
        let pin = |node: &Node, index: usize| node.transform(node.pins()[index].offset);
        let split = splitter(100, "64", "32,32");
        let join = splitter(300, "32,32", "64");
        let lower = pin(&split, 1);
        let upper = pin(&split, 2);
        let output = pin(&join, 2);
        let mut input = Node::new(Kind::Input, pin(&split, 0), "");
        input.bits = 64;
        let mut circuit = Circuit {
            wires: vec![
                Wire(pin(&split, 1), pin(&join, 1)),
                Wire(pin(&split, 2), pin(&join, 0)),
            ],
            nodes: vec![input, split, join],
            ..Circuit::default()
        };
        // Select the feed-forward plan and queue consumers across bitmap words.
        for row in 0..96 {
            let mut gate = Node::new(Kind::Not, Point(600, row * 40), "");
            gate.bits = 64;
            circuit.wires.push(Wire(output, pin(&gate, 0)));
            circuit.nodes.push(gate);
        }
        let mut upper_gate = Node::new(Kind::Not, Point(600, -80), "");
        upper_gate.bits = 32;
        upper_gate.async_invert = 1;
        let upper_probe = pin(&upper_gate, 1);
        circuit.wires.push(Wire(upper, pin(&upper_gate, 0)));
        circuit.nodes.push(upper_gate);
        for y in [-160, -240] {
            let mut gate = Node::new(Kind::Not, Point(600, y), "");
            gate.bits = 32;
            circuit.wires.push(Wire(lower, pin(&gate, 0)));
            circuit.nodes.push(gate);
        }
        let mut full = Simulator::new(&circuit);
        let mut planned = Simulator::with_kernel(&circuit, Kernel::Planned);
        assert!(matches!(planned.scheduler, Scheduler::FeedForward(_)));
        let lower_net = planned.scoped_net(0, lower).unwrap();
        let upper_net = planned.scoped_net(0, upper).unwrap();
        for input in [
            bits(1, 64),
            bits(1 | 1 << 63, 64),
            bits(1 << 63, 64),
            Signal::from_driven_lanes(1 << 63, u64::MAX << 1, 64),
            Signal::Conflict,
            Signal::Z,
            bits(0, 64),
        ] {
            for sim in [&mut full, &mut planned] {
                sim.set_source(0, input);
                sim.settle();
            }
            assert_eq!(planned.at(output), full.at(output), "{input:?}");
            for gate in &circuit.nodes[3..] {
                let probe = pin(gate, 1);
                assert_eq!(planned.at(probe), full.at(probe), "{input:?}");
            }
            if let Signal::Bits(value, _) = input {
                assert_eq!(planned.at(output), bits(value.rotate_left(32), 64));
                assert_eq!(planned.at(upper_probe), bits(value >> 32, 32));
                assert_eq!(
                    planned.view.nets[lower_net].signal(32),
                    bits(value, 32),
                    "shared slice"
                );
            }
        }
        assert_eq!(planned.view.nets[upper_net], Lanes::floating(0xffff_ffff));
        for (kernel, value) in [(Kernel::FullScan, 0xab), (Kernel::Dirty, 0xcd)] {
            let stored = planned.view.nets[upper_net];
            let expected = bits(value, 32);
            planned.set_source(0, bits(value << 32, 64));
            planned.settle();
            assert_eq!(planned.view.nets[upper_net], stored);
            assert_eq!(planned.at(upper), expected);
            assert_eq!(planned.at(upper_probe), expected);

            planned.set_kernel(kernel);
            assert_eq!(planned.view.nets[upper_net].signal(32), expected);
            planned.settle();
            assert_eq!(planned.at(upper_probe), expected);
            planned.set_kernel(Kernel::Planned);
            planned.settle();
        }
    }
}
