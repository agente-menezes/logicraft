//! Resolve analog wire geometry into electrical nets and current-flow edges.
use super::{PORTS, Part, wire_flow};
use crate::circuit::connections::{NetGroups, NetPoints};
use crate::circuit::{Circuit, Kind, Point, Wire};
use std::collections::{HashMap, HashSet};

const GROUND: usize = 0;

pub(super) struct Topology {
    pub(super) points: HashMap<Point, Option<usize>>,
    pub(super) pins: Vec<[Option<usize>; PORTS]>,
    pub(super) flow: wire_flow::Topology,
    /// One physical vertex per electrical unknown, in matrix order.
    pub(super) flow_vertices: Vec<usize>,
}

impl Topology {
    pub(super) fn new(circuit: &Circuit) -> Result<Self, &'static str> {
        let mut points = NetPoints::new(1); // Reserve vertex zero for ground.
        for wire in &circuit.wires {
            points.intern(wire.0);
            points.intern(wire.1);
        }
        let raw_pins: Vec<[usize; PORTS]> = circuit
            .nodes
            .iter()
            .map(|node| {
                let mut ids = [GROUND; PORTS];
                for (id, (_, point)) in ids.iter_mut().zip(node.positioned_pins()) {
                    *id = points.intern(point);
                }
                ids
            })
            .collect();
        let (points, mut groups) = points.finish();
        let mut ordered: Vec<_> = points.into_iter().collect();
        ordered.sort_unstable_by_key(|&(point, _)| point);

        let mut segments = join_wires(&circuit.wires, &ordered, &mut groups);
        join_tunnels(circuit, &raw_pins, &mut groups, &mut segments);
        validate_supplies(circuit, &raw_pins, &mut groups)?;
        let grounds = join_grounds(circuit, &raw_pins, &mut groups);

        let mut physical_points = vec![Point(0, 0); groups.len()];
        let mut index_by_root = vec![None; groups.len()];
        let mut flow_vertices = Vec::new();
        let points = ordered
            .into_iter()
            .map(|(point, id)| {
                physical_points[id] = point;
                let root = groups.root(id);
                let index = (root != GROUND).then(|| {
                    *index_by_root[root].get_or_insert_with(|| {
                        let index = flow_vertices.len();
                        flow_vertices.push(id);
                        index
                    })
                });
                (point, index)
            })
            .collect();
        let pins = raw_pins
            .iter()
            .map(|row| row.map(|id| index_by_root[groups.root(id)]))
            .collect();
        Ok(Self {
            points,
            pins,
            flow: wire_flow::Topology::new(physical_points, raw_pins, segments, grounds),
            flow_vertices,
        })
    }
}

fn join_wires(
    wires: &[Wire],
    ordered: &[(Point, usize)],
    groups: &mut NetGroups,
) -> HashSet<(usize, usize)> {
    let mut segments = HashSet::new();
    for wire in wires {
        let (start, end) = (wire.0.min(wire.1), wire.0.max(wire.1));
        let low = ordered.partition_point(|&(point, _)| point < start);
        let high = ordered.partition_point(|&(point, _)| point <= end);
        let mut previous: Option<usize> = None;
        // Sorted points follow the segment in order, including vertical wires.
        for &(point, id) in &ordered[low..high] {
            if wire.contains(point) {
                if let Some(a) = previous {
                    groups.join_lowest(a, id);
                    segments.insert((a.min(id), a.max(id)));
                }
                previous = Some(id);
            }
        }
    }
    segments
}

/// Tunnels with the same name share a net. Each link carries current like a
/// wire between the two tunnels.
fn join_tunnels(
    circuit: &Circuit,
    pins: &[[usize; PORTS]],
    groups: &mut NetGroups,
    segments: &mut HashSet<(usize, usize)>,
) {
    let mut named = HashMap::new();
    for (node, pins) in circuit.nodes.iter().zip(pins) {
        let name = node.label.trim();
        if node.kind != Kind::Tunnel || name.is_empty() {
            continue;
        }
        let id = pins[0];
        if let Some(previous) = named.insert(name, id)
            && previous != id
        {
            groups.join_lowest(previous, id);
            segments.insert((previous.min(id), previous.max(id)));
        }
    }
}

fn validate_supplies(
    circuit: &Circuit,
    pins: &[[usize; PORTS]],
    groups: &mut NetGroups,
) -> Result<(), &'static str> {
    let mut powered_op_amps = circuit.nodes.iter().zip(pins).filter_map(|(node, ids)| {
        (node.kind == Kind::Analog(Part::ConfigurableOpAmp)
            && node.analog.op_amp().requires_supplies())
        .then_some(ids)
    });
    let Some(first) = powered_op_amps.next() else {
        return Ok(());
    };
    let mut contacts = vec![0_u32; groups.len()];
    for &id in pins.iter().flatten().filter(|&&id| id != GROUND) {
        contacts[groups.root(id)] += 1;
    }
    for ids in std::iter::once(first).chain(powered_op_amps) {
        for (index, diagnostic) in [
            (
                3,
                "Configurable op-amp requires a positive supply connection for the enabled effects.",
            ),
            (
                4,
                "Configurable op-amp requires a negative supply connection for the enabled effects.",
            ),
        ] {
            if contacts[groups.root(ids[index])] == 1 {
                return Err(diagnostic);
            }
        }
    }
    Ok(())
}

fn join_grounds(
    circuit: &Circuit,
    pins: &[[usize; PORTS]],
    groups: &mut NetGroups,
) -> Vec<(usize, usize)> {
    let mut grounds = Vec::new();
    let mut rail = false;
    let mut fallback = None;
    for (index, (node, pins)) in circuit.nodes.iter().zip(pins).enumerate() {
        let Kind::Analog(kind) = node.kind else {
            continue;
        };
        rail |= kind.is_voltage_source() && kind.terminals() == 1;
        if kind == Part::Ground {
            grounds.push((index, pins[0]));
            groups.join_lowest(GROUND, pins[0]);
        } else if kind.is_voltage_source() && kind.terminals() == 2 {
            fallback.get_or_insert(pins[1]);
        }
    }
    if grounds.is_empty()
        && !rail
        && let Some(id) = fallback
    {
        groups.join_lowest(GROUND, id);
    }
    grounds
}
