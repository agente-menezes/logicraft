use super::{Kernel, NetBias, OSCILLATION_LIMIT, Signal, Simulator, drive, plan::Plan};
use crate::circuit::{Kind, OSCILLATION_GRACE};

/// Duplicate-free work scheduled for the next simulator pass.
#[derive(Default)]
pub(super) struct Pending {
    order: Vec<usize>,
    queued: Vec<u8>,
    generation: u8,
}

impl Pending {
    pub(super) fn new(slots: usize) -> Self {
        Self {
            order: Vec::new(),
            queued: vec![0; slots],
            generation: 1,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    #[inline(always)]
    pub(super) fn insert(&mut self, index: usize) {
        if std::mem::replace(&mut self.queued[index], self.generation) != self.generation {
            self.order.push(index);
        }
    }

    pub(super) fn reset(&mut self, indices: impl IntoIterator<Item = usize>) {
        drop(self.drain());
        for index in indices {
            self.insert(index);
        }
    }

    #[inline(always)]
    pub(super) fn drain(&mut self) -> std::vec::Drain<'_, usize> {
        // All entries belong to the old pass, even when its drain is dropped early.
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.queued.fill(0);
            self.generation = 1;
        }
        self.order.drain(..)
    }
}

pub(super) struct Net {
    pub(super) readers: Vec<usize>,
    pub(super) drivers: Vec<(usize, usize)>,
    bias: NetBias,
    // With no pull or width conflict, the sole driver's value is already resolved.
    single_driver: Option<(usize, usize)>,
}

impl Net {
    pub(super) fn direct(&self) -> bool {
        self.bias.direct()
    }

    #[inline(never)]
    fn resolve_shared(&self, outputs: &[Vec<Signal>]) -> Signal {
        if self.bias.width_conflict {
            return Signal::Conflict;
        }
        let Some((&(node, output), remaining)) = self.drivers.split_first() else {
            return self.bias.pull;
        };
        let mut value = outputs[node][output];
        for &(node, output) in remaining {
            drive(&mut value, outputs[node][output]);
        }
        self.bias.finish(&mut value);
        value
    }
}

pub(super) struct DirtyScheduler {
    nets: Vec<Net>,
    active_nodes: Vec<usize>,
    pending: Pending,
    resolve: Pending,
    plan: Option<Plan>,
}

impl DirtyScheduler {
    pub(super) fn new(sim: &Simulator, kernel: Kernel) -> Self {
        let connections = &sim.view.connections;
        let mut nets: Vec<_> = (0..connections.topology.width_masks.len())
            .map(|_| Net {
                readers: Vec::new(),
                drivers: Vec::new(),
                bias: NetBias::NONE,
                single_driver: None,
            })
            .collect();
        for &(net, bias) in &connections.biases {
            nets[net].bias = bias;
        }
        let mut active_nodes = Vec::new();
        for (index, pins) in connections.topology.pins.iter().enumerate() {
            let inputs = pins.inputs();
            let outputs = pins.outputs();
            if !outputs.is_empty()
                || matches!(
                    sim.nodes[index].node.kind,
                    Kind::MatrixDisplay | Kind::ParallelTerminal
                )
            {
                active_nodes.push(index);
                for &net in inputs {
                    nets[net].readers.push(index);
                }
            }
            // Conflict and Unknown make the existing driver fold order-sensitive.
            for (output, &net) in outputs.iter().enumerate() {
                nets[net].drivers.push((index, output));
            }
        }
        for net in &mut nets {
            if let [driver] = net.drivers.as_slice()
                && net.direct()
            {
                net.single_driver = Some(*driver);
            }
        }
        let plan =
            (kernel == Kernel::Planned).then(|| Plan::build(sim, &mut nets, &mut active_nodes));
        let mut scheduler = Self {
            pending: Pending::new(sim.nodes.len()),
            resolve: Pending::new(nets.len()),
            nets,
            active_nodes,
            plan,
        };
        scheduler.restart();
        scheduler
    }

    pub(super) fn kernel(&self) -> Kernel {
        if self.plan.is_some() {
            Kernel::Planned
        } else {
            Kernel::Dirty
        }
    }

    fn restart(&mut self) {
        self.pending.reset(self.active_nodes.iter().copied());
        self.resolve.reset(0..self.nets.len());
    }

    pub(super) fn queue(&mut self, node: usize) {
        self.pending.insert(node);
    }

    pub(super) fn settle(&mut self, sim: &mut Simulator) {
        let limit = OSCILLATION_LIMIT + OSCILLATION_GRACE;
        for delta in 0..=limit {
            let (mut evaluator, nodes, outputs) = sim.evaluation();
            for node in self.pending.drain() {
                evaluator.evaluate(node, &nodes[node], &mut outputs[node]);
                let connections = &evaluator.view.connections;
                let output_nets = connections.topology.pins[node].outputs();
                for (&net, &value) in output_nets.iter().zip(&outputs[node]) {
                    if self.nets[net].single_driver.is_none() || evaluator.view.nets[net] != value {
                        self.resolve.insert(net);
                    }
                }
            }
            // All evaluations above sampled the previous delta. Net resolution
            // depends only on driver outputs, so publishing here is safe.
            for index in self.resolve.drain() {
                let net = &self.nets[index];
                let value = if let Some((node, output)) = net.single_driver {
                    sim.outputs[node][output]
                } else {
                    net.resolve_shared(&sim.outputs)
                };
                if sim.view.nets[index] != value {
                    if delta == limit {
                        sim.view.nets[index] = Signal::Unknown;
                        sim.view.oscillating = true;
                    } else {
                        sim.view.nets[index] = value;
                        if let Some(plan) = &mut self.plan {
                            plan.net_changed(index);
                        }
                        for &node in &net.readers {
                            self.pending.insert(node);
                        }
                    }
                }
            }
            if delta < limit {
                for &node in sim.propagation.keys() {
                    self.queue(node);
                }
            }
            if self.pending.is_empty() {
                if sim.view.oscillating {
                    self.restart();
                }
                if let Some(plan) = &mut self.plan {
                    plan.run(sim);
                }
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::{Circuit, Node, Point, Wire};
    use crate::examples::Example;
    use crate::sim::{Scheduler, bits};

    #[test]
    fn dropping_a_partial_drain_allows_skipped_work_to_be_queued_again() {
        let mut pending = Pending::new(4);
        pending.reset([3, 1, 3, 2]);
        assert_eq!(pending.drain().next(), Some(3));
        assert!(pending.is_empty());

        pending.reset([2, 3, 1, 2]);
        assert!(pending.drain().eq([2, 3, 1]));
    }

    #[test]
    fn queue_generations_can_wrap_with_entries_left_over_from_old_passes() {
        let mut pending = Pending::new(2);
        pending.insert(1);
        drop(pending.drain());
        for _ in 2..=u8::MAX {
            pending.insert(0);
            assert!(pending.drain().eq([0]));
        }
        pending.insert(1);
        assert!(pending.drain().eq([1]));
        assert!(pending.is_empty());
    }

    fn assert_same(full: &Simulator, dirty: &Simulator, context: &str) {
        assert_eq!(full.view.nets, dirty.view.nets, "{context}: nets");
        assert_eq!(full.outputs, dirty.outputs, "{context}: drivers");
        assert_eq!(full.view.oscillating, dirty.view.oscillating, "{context}");
        assert_eq!(full.memory, dirty.memory, "{context}: memory");
        assert_eq!(full.last_clock, dirty.last_clock, "{context}: clocks");
        assert_eq!(
            full.pending_delays, dirty.pending_delays,
            "{context}: delays"
        );
        assert_eq!(full.button_pulses, dirty.button_pulses, "{context}: pulses");
        assert_eq!(
            full.view.matrices.len(),
            dirty.view.matrices.len(),
            "{context}"
        );
        for (key, frame) in full.view.matrices.iter() {
            let other = &dirty.view.matrices[key];
            assert_eq!(frame.visible, other.visible, "{context}: matrix visibility");
            assert_eq!(frame.pixels, other.pixels, "{context}: matrix pixels");
        }
        for (key, bank) in full.view.banks.iter() {
            let other = &dirty.view.banks[key];
            assert_eq!(bank.last_write, other.last_write, "{context}: bank write");
            for address in 0..bank.len() {
                assert_eq!(
                    bank.get(address),
                    other.get(address),
                    "{context}: bank data"
                );
            }
        }
    }

    #[test]
    fn kernels_match_full_scan_for_builtin_circuits_and_rewiring() {
        for kernel in [Kernel::Dirty, Kernel::Planned] {
            for &(_, examples) in Example::GROUPS {
                for &example in examples {
                    let circuit = example.circuit();
                    let mut full = Simulator::new(&circuit);
                    let mut candidate = Simulator::with_kernel(&circuit, kernel);
                    assert_same(&full, &candidate, example.title());
                    for step in 0_u64..48 {
                        for (index, node) in circuit.nodes.iter().enumerate() {
                            if node.kind.button() {
                                let pressed = step % 3 == 0;
                                full.press_button(index, pressed);
                                candidate.press_button(index, pressed);
                            } else if node.kind.live_source() {
                                let value = match (node.kind, step % 13) {
                                    (Kind::Clock, _) => bits(step & 1, 1),
                                    (Kind::Input, 0) => Signal::Z,
                                    (Kind::Input, 1) => Signal::Unknown,
                                    (Kind::Input, 2) => Signal::Conflict,
                                    _ => bits(step.wrapping_mul(index as u64 + 3), node.bits),
                                };
                                full.set_source(index, value);
                                candidate.set_source(index, value);
                            } else if node.kind == Kind::DigitKeypad {
                                full.set_keypad_pwm(index, step & 1 != 0);
                                candidate.set_keypad_pwm(index, step & 1 != 0);
                            }
                        }
                        full.settle();
                        candidate.settle();
                        assert_same(&full, &candidate, example.title());
                    }
                    let mut edited = circuit.clone();
                    edited
                        .nodes
                        .push(Node::new(Kind::Note, Point(-1000, -1000), "edit"));
                    let full = full.after_edit(&circuit, &edited);
                    let candidate = candidate.after_edit(&circuit, &edited);
                    assert_eq!(candidate.kernel(), kernel);
                    assert_same(&full, &candidate, example.title());
                }
            }
        }
    }

    #[test]
    fn kernels_preserve_the_oscillation_limit_and_recovers() {
        let mut circuit = Circuit::default();
        let gate = Node::new(Kind::And, Point(100, 0), "");
        let inverter = Node::new(Kind::Not, Point(220, 0), "");
        let pin = |node: &Node, index: usize| node.transform(node.pins()[index].offset);
        let enable = pin(&gate, 1);
        circuit.nodes = vec![Node::new(Kind::Input, enable, "enable"), gate, inverter];
        let gate = &circuit.nodes[1];
        let inverter = &circuit.nodes[2];
        circuit.wires = vec![
            Wire(pin(gate, 2), pin(inverter, 0)),
            Wire(pin(inverter, 1), pin(gate, 0)),
        ];
        for kernel in [Kernel::Dirty, Kernel::Planned] {
            let mut full = Simulator::new(&circuit);
            let mut candidate = Simulator::with_kernel(&circuit, kernel);
            for (level, oscillating) in [(1, true), (0, false), (1, true), (0, false)] {
                for sim in [&mut full, &mut candidate] {
                    sim.set_source(0, bits(level, 1));
                    sim.settle();
                    assert_eq!(sim.view.oscillating, oscillating);
                }
                assert_same(&full, &candidate, "feedback");
            }
        }
    }

    #[test]
    fn plan_keeps_a_derived_clock_pulse_and_accelerates_its_independent_branch() {
        let mut circuit = Circuit::default();
        let source = Point(0, 0);
        let power = Point(0, 100);
        circuit.nodes = vec![
            Node::new(Kind::Input, source, ""),
            Node::new(Kind::Power, power, ""),
            Node::new(Kind::Not, Point(100, 0), ""),
            Node::new(Kind::Not, Point(200, 0), ""),
            Node::new(Kind::Xor, Point(300, 0), ""),
            Node::new(Kind::Dff, Point(400, 0), ""),
            Node::new(Kind::Not, Point(100, 200), ""),
        ];
        let pin = |node: usize, index: usize| {
            let node = &circuit.nodes[node];
            node.transform(node.pins()[index].offset)
        };
        let q = pin(5, 2);
        let display = pin(6, 1);
        circuit.wires = vec![
            Wire(source, pin(2, 0)),
            Wire(pin(2, 1), pin(3, 0)),
            Wire(source, pin(4, 0)),
            Wire(pin(3, 1), pin(4, 1)),
            Wire(power, pin(5, 0)),
            Wire(pin(4, 2), pin(5, 1)),
            Wire(source, pin(6, 0)),
        ];
        let mut full = Simulator::new(&circuit);
        let mut planned = Simulator::with_kernel(&circuit, Kernel::Planned);
        let Scheduler::Dirty(scheduler) = &planned.scheduler else {
            unreachable!();
        };
        assert!(scheduler.active_nodes.contains(&4));
        assert!(!scheduler.active_nodes.contains(&6));
        assert_eq!(planned.at(q), bits(0, 1));

        for sim in [&mut full, &mut planned] {
            sim.set_source(0, bits(1, 1));
            sim.settle();
        }
        assert_same(&full, &planned, "derived clock and independent branch");
        assert_eq!(planned.at(q), bits(1, 1));
        assert_eq!(planned.at(display), bits(0, 1));
    }

    #[test]
    fn dirty_resolves_all_drivers_in_circuit_order() {
        let mut circuit = Circuit::default();
        let bus = Point(0, 0);
        circuit.nodes = (0..3).map(|_| Node::new(Kind::Input, bus, "")).collect();
        let mut sim = Simulator::with_kernel(&circuit, Kernel::Dirty);
        sim.set_source(2, Signal::Unknown);
        sim.settle();
        assert_eq!(sim.at(bus), Signal::Unknown);
        // The changed driver is in the middle of the fold.
        sim.set_source(1, bits(1, 1));
        sim.settle();
        assert_eq!(sim.at(bus), Signal::Conflict);
        sim.set_source(0, Signal::Unknown);
        sim.settle();
        assert_eq!(sim.at(bus), Signal::Unknown);
    }
}
