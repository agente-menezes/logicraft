//! Reconstruct current through ideal wires from device terminal currents.
use super::{Branch, PORTS, Part, difference};
use crate::circuit::Point;
use std::collections::HashSet;

const MIN_VISIBLE_CURRENT: f64 = 1e-8;

pub fn moving(current: f64) -> bool {
    current.is_finite() && current.abs() >= MIN_VISIBLE_CURRENT
}

#[derive(Clone, Copy)]
pub struct Segment {
    pub start: Point,
    pub end: Point,
    /// Conventional current from start to end in amperes.
    pub current: f64,
}

#[derive(Default)]
pub(super) struct Topology {
    points: Vec<Point>,
    pins: Vec<[usize; PORTS]>,
    // Only bridge edges have a uniquely determined current. For each bridge,
    // record the child node and its orientation relative to the drawn segment.
    bridges: Vec<(usize, usize)>,
    postorder: Vec<(usize, usize)>,
    ground_returns: Vec<(usize, usize)>,
}

impl Topology {
    pub(super) fn new(
        points: Vec<Point>,
        pins: Vec<[usize; PORTS]>,
        segments: HashSet<(usize, usize)>,
        grounds: Vec<(usize, usize)>,
    ) -> Self {
        let ground_points: HashSet<_> = grounds.iter().map(|&(_, point)| point).collect();
        let mut adjacency = vec![Vec::new(); points.len()];
        for (a, b) in segments
            .into_iter()
            .chain(ground_points.into_iter().map(|id| (0, id)))
        {
            adjacency[a].push(b);
            adjacency[b].push(a);
        }
        let mut result = Self {
            points,
            pins,
            ..Self::default()
        };
        let mut order = vec![0; adjacency.len()];
        let mut low = order.clone();
        let mut time = 0;
        let mut stack = Vec::new();
        let mut ground_returns = HashSet::new();
        // The virtual ground is visited first so grounded subtrees drain through
        // it. An explicit stack also handles long routes without stack growth.
        for root in 0..adjacency.len() {
            if order[root] != 0 {
                continue;
            }
            time += 1;
            order[root] = time;
            low[root] = time;
            stack.push((root, root, 0));
            while let Some((node, parent, next)) = stack.last_mut() {
                let (a, p) = (*node, *parent);
                if let Some(&b) = adjacency[a].get(*next) {
                    *next += 1;
                    if b == p {
                        continue;
                    }
                    if order[b] != 0 {
                        low[a] = low[a].min(order[b]);
                    } else {
                        time += 1;
                        order[b] = time;
                        low[b] = time;
                        stack.push((b, a, 0));
                    }
                } else {
                    stack.pop();
                    if a == p {
                        continue;
                    }
                    if low[a] > order[p] {
                        if p == 0 {
                            ground_returns.insert(a);
                        } else {
                            result.bridges.push((p, a));
                        }
                    }
                    low[p] = low[p].min(low[a]);
                    result.postorder.push((a, p));
                }
            }
        }
        result.ground_returns = grounds
            .into_iter()
            .filter(|&(_, point)| ground_returns.contains(&point))
            .collect();
        result
    }

    pub(super) fn measure(
        &self,
        currents: impl Iterator<Item = [f64; PORTS]>,
        solution: &[f64],
        shunts: &[(usize, usize)],
        shunt_conductance: f64,
    ) -> (Vec<Segment>, Vec<[f64; PORTS]>) {
        let mut loads = vec![0.0; self.points.len()];
        let mut terminals = Vec::with_capacity(self.pins.len());
        for (values, pins) in currents.zip(&self.pins) {
            for (&id, &current) in pins.iter().zip(&values) {
                loads[id] += current;
            }
            terminals.push(values);
        }
        for &(id, node) in shunts {
            loads[id] += solution[node] * shunt_conductance;
        }
        for &(child, parent) in &self.postorder {
            loads[parent] += loads[child];
        }
        for &(index, point) in &self.ground_returns {
            terminals[index][0] = -loads[point];
        }
        let segments = self
            .bridges
            .iter()
            .filter_map(|&(start, end)| {
                let current = loads[end];
                if !current.is_finite() {
                    return None;
                }
                let start = self.points[start];
                let end = self.points[end];
                // Canonical geometry keeps phase stable across repeated snapshots.
                Some(if start <= end {
                    Segment {
                        start,
                        end,
                        current,
                    }
                } else {
                    Segment {
                        start: end,
                        end: start,
                        current: -current,
                    }
                })
            })
            .collect();
        (segments, terminals)
    }
}

impl Branch {
    pub(super) fn pin_currents(&self, solution: &[f64]) -> [f64; PORTS] {
        let i = self.last_current;
        if self.kind == Part::TappedTransformer {
            let [upper, _, lower, _] = self.state;
            return padded_currents([i, -i, upper, lower - upper, -lower]);
        }
        if self.kind == Part::Relay {
            let pairs = self.relay_pairs();
            let [a, b] = self.relay_conductance();
            let first = difference(pairs[0], solution) * a;
            let second = difference(pairs[1], solution) * b;
            let return_current =
                |index: usize| difference([pairs[index][1], None], solution) * 1e-6;
            return padded_currents([
                i,
                -i,
                first + second,
                return_current(0) - first,
                return_current(1) - second,
            ]);
        }
        if self.kind.is_gate() {
            let mut currents = [0.0; PORTS];
            currents[usize::from(self.output_pin)] = i;
            return currents;
        }
        if self.kind == Part::Spdt {
            let mut currents = [0.0; PORTS];
            if self.closed {
                currents[0] = i;
                currents[self.position.unwrap() as usize + 1] = -i;
            }
            return currents;
        }
        let first = match self.kind {
            Part::Potentiometer => {
                let (pins, conductance) = self.secondary.unwrap();
                let b = difference(pins, solution) * conductance;
                [i, b, -i - b, 0.0]
            }
            Part::OpAmp | Part::Comparator => [0.0, 0.0, i, 0.0],
            Part::ConfigurableOpAmp => [0.0, 0.0, -i, 0.0],
            Part::Schmitt
            | Part::InvertingSchmitt
            | Part::DelayBuffer
            | Part::TriStateBuffer => [0.0, i, 0.0, 0.0],
            Part::Vcvs | Part::Vccs => [0.0, 0.0, i, -i],
            Part::Ccvs | Part::Cccs => {
                let sense = self.sense_source.map_or(0.0, |index| solution[index]);
                [sense, -sense, i, -i]
            }
            Part::CciiPlus | Part::CciiMinus => [i, 0.0, i * self.conveyor_gain(), 0.0],
            Part::Transformer | Part::TransmissionLine => [i, -i, self.state[0], -self.state[0]],
            Part::Gyrator => {
                let secondary = -self.voltage(solution) / self.value;
                [i, -i, secondary, -secondary]
            }
            Part::AnalogSwitchSpdt => {
                let mut currents = [i, -self.state[1], -self.state[2], 0.0];
                if self.extra[3] != 0.0 {
                    for (index, pin) in [self.terminals[1], self.controls[0]]
                        .into_iter()
                        .enumerate()
                    {
                        currents[index + 1] += difference([pin, None], solution) / self.extra[0];
                    }
                }
                currents
            }
            Part::AnalogSwitch if self.extra[3] != 0.0 => {
                let [a, b] = self.terminals.map(|pin| pin.map_or(0.0, |id| solution[id]));
                [i + a / self.extra[0], -i + b / self.extra[0], 0.0, 0.0]
            }
            part if part.transistor() => {
                let [a, b, c] = self
                    .transistor_model(self.transistor_voltages(solution))
                    .terminal_currents();
                [a, b, c, 0.0]
            }
            part if part.terminals() == 1 => [i, 0.0, 0.0, 0.0],
            _ => [i, -i, 0.0, 0.0],
        };
        padded_currents(first)
    }
}

fn padded_currents<const N: usize>(values: [f64; N]) -> [f64; PORTS] {
    let mut currents = [0.0; PORTS];
    currents[..N].copy_from_slice(&values);
    currents
}
