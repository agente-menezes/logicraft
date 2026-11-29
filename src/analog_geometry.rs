//! Converts imported long terminal spans into native-size symbols and wires.
use super::Part;
use crate::circuit::{Circuit, GRID, Kind, Node, Point, Wire};
use std::collections::HashMap;

pub(crate) fn separate_legacy_leads(circuit: &mut Circuit) {
    let mut contacts = HashMap::<Point, usize>::new();
    for node in &circuit.nodes {
        for point in terminals(node) {
            *contacts.entry(point).or_default() += 1;
        }
    }
    for index in 0..circuit.nodes.len() {
        let node = &circuit.nodes[index];
        let Kind::Analog(part) = node.kind else {
            continue;
        };
        if node.analog.geometry().is_none() || part.terminals() < 2 {
            continue;
        }
        // A chip's outline follows its pins, and a relay with several
        // poles spreads its contacts. Neither has a fixed symbol size.
        if part.is_chip() || node.pins().len() > 5 {
            continue;
        }
        let original = terminals(node);
        let mut layouts = [0.5, 0.0, 1.0]
            .into_iter()
            .map(|position| compact_terminals(part, &original, position))
            .filter(|compact| compact != &original)
            .peekable();
        if layouts.peek().is_none() {
            continue;
        }
        for &pin in &original {
            *contacts.get_mut(&pin).unwrap() -= 1;
        }
        let attached = original
            .iter()
            .enumerate()
            .map(|(index, point)| {
                contacts.get(point).is_some_and(|&count| count != 0)
                    || circuit.wires.iter().any(|wire| wire.contains(*point))
                    || original
                        .iter()
                        .enumerate()
                        .any(|(i, other)| i != index && other == point)
            })
            .collect::<Vec<_>>();
        let next = layouts.find(|compact| {
            safe_routes(&original, compact, &attached, &contacts, &circuit.wires)
        });
        if let Some(pins) = next {
            let mut replacement = node.clone();
            place_symbol(&mut replacement, part, &pins);
            circuit.nodes[index] = replacement;
            // Keep the old contacts as junctions. Even a connection made by
            // touching two pins must survive moving the symbol inward.
            for ((&old, &new), attached) in original.iter().zip(&pins).zip(attached) {
                if attached && old != new {
                    circuit.wire_path(&[old, new]);
                }
            }
            for pin in pins {
                *contacts.entry(pin).or_default() += 1;
            }
        } else {
            for pin in original {
                *contacts.entry(pin).or_default() += 1;
            }
        }
    }
}

fn terminals(node: &Node) -> Vec<Point> {
    node.pins()
        .iter()
        .map(|pin| node.transform(pin.offset))
        .collect()
}

fn compact_terminals(part: Part, old: &[Point], position: f64) -> Vec<Point> {
    if old.len() == 2 {
        return shorten_span(old[0], old[1], 4 * GRID, position).to_vec();
    }
    if part == Part::Potentiometer {
        let [a, b] = shorten_span(old[0], old[1], 4 * GRID, position);
        let center = |a: Point, b: Point| Point((a.0 + b.0) / 2, (a.1 + b.1) / 2);
        let old_center = center(old[0], old[1]);
        let new_center = center(a, b);
        let [_, wiper] = shorten_span(old_center, old[2], 2 * GRID, 0.0);
        return vec![a, b, new_center + (wiper - old_center)];
    }

    let limit = if part.has_transistor_layout() {
        3 * GRID
    } else {
        4 * GRID
    };
    let axes = [
        old.iter().map(|p| p.0).collect::<Vec<_>>(),
        old.iter().map(|p| p.1).collect::<Vec<_>>(),
    ];
    let windows = axes.map(|axis| {
        let min = *axis.iter().min().unwrap();
        let max = *axis.iter().max().unwrap();
        if max - min <= limit {
            return (min, max);
        }
        let quantum = if axis.iter().all(|value| value % GRID == 0) {
            GRID
        } else {
            1
        };
        let start = min + round_to(f64::from(max - min - limit) * position, quantum);
        (start, start + limit)
    });
    old.iter()
        .map(|Point(x, y)| {
            Point(
                (*x).clamp(windows[0].0, windows[0].1),
                (*y).clamp(windows[1].0, windows[1].1),
            )
        })
        .collect()
}

fn shorten_span(a: Point, b: Point, limit: i32, position: f64) -> [Point; 2] {
    let Point(dx, dy) = b - a;
    let length = f64::from(dx).hypot(f64::from(dy));
    if length <= f64::from(limit) {
        return [a, b];
    }
    let major = dx.abs().max(dy.abs());
    let snap = [a.0, a.1, b.0, b.1].iter().all(|coord| coord % GRID == 0)
        && (dx == 0 || dy == 0 || dx.abs() == dy.abs());
    let quantum = if snap { GRID } else { 1 };
    let distance = round_to(f64::from(major * limit) / length, quantum).clamp(1, major);
    let start = round_to(f64::from(major - distance) * position, quantum).min(major - distance);
    let along = |at| {
        let fraction = f64::from(at) / f64::from(major);
        a + Point(
            (f64::from(dx) * fraction).round() as i32,
            (f64::from(dy) * fraction).round() as i32,
        )
    };
    [along(start), along(start + distance)]
}

fn round_to(value: f64, quantum: i32) -> i32 {
    (value / f64::from(quantum)).round() as i32 * quantum
}

fn safe_routes(
    original: &[Point],
    compact: &[Point],
    attached: &[bool],
    contacts: &HashMap<Point, usize>,
    wires: &[Wire],
) -> bool {
    for (index, (&old, &new)) in original.iter().zip(compact).enumerate() {
        if new == old {
            continue;
        }
        let lead = if attached[index] {
            Wire(old, new)
        } else {
            Wire(new, new)
        };
        if contacts
            .iter()
            .any(|(&pin, &count)| count > 0 && pin != old && lead.contains(pin))
            || wires.iter().any(|wire| {
                !wire.contains(old)
                    && (wire.contains(new) || lead.contains(wire.0) || lead.contains(wire.1))
            })
        {
            return false;
        }

        // A route touching a new pin or the end of a different route could
        // short two legacy terminals together. Interior crossings are allowed.
        for (other, (&other_old, &other_new)) in original.iter().zip(compact).enumerate() {
            if index != other
                && old != other_old
                && (lead.contains(other_new) || attached[other] && lead.contains(other_old))
            {
                return false;
            }
        }
    }
    true
}

fn place_symbol(node: &mut Node, part: Part, pins: &[Point]) {
    node.rotation = 0;
    node.mirrored = false;
    node.analog.clear_geometry();
    for mirrored in [false, true] {
        for rotation in 0..4 {
            node.rotation = rotation;
            node.mirrored = mirrored;
            node.pos = Point(0, 0);
            let standard = node.analog.pins(part);
            node.pos = pins[0] - node.transform(standard[0].0);
            if standard
                .iter()
                .zip(pins)
                .all(|(&(offset, _), &pin)| node.transform(offset) == pin)
            {
                return;
            }
        }
    }

    // Preserve the pin ordering and angle of a compact legacy symbol.
    node.pos = pins[0];
    node.rotation = 0;
    node.mirrored = false;
    let offsets = pins.iter().map(|&pin| pin - node.pos).collect::<Vec<_>>();
    node.analog.set_geometry(part, &offsets);
}
