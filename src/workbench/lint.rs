//! Readability checks over a digital schematic. [Rules](../../docs/diagram-lint.md)
use super::{Circuit, GRID, Kind, Node, Point};
use crate::circuit::Wire;
use crate::circuit::Pin;
use crate::render::paint::local_bounds;
use std::collections::{HashMap, HashSet};

/// A rule of the schematic lint, named by its identifier in the rule list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Rule {
    /// G1: two component bodies intersect.
    BodyOverlap,
    /// G2: a wire runs through a component body or a tunnel label.
    WireThroughBody,
    /// C1: a wire end touches no pin and no other wire end.
    DanglingWire,
    /// P5: a pin lies in the interior of a wire segment.
    PinOnWire,
    /// R5: a wire meets a pin from the side, along the edge of its body.
    PinEnteredSideways,
    /// R6: several wires end on one pin.
    JunctionOnPin,
    /// R7: two wires of one net cross without joining.
    NetCrossesItself,
}

impl Rule {
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::BodyOverlap => "G1",
            Self::WireThroughBody => "G2",
            Self::DanglingWire => "C1",
            Self::PinOnWire => "P5",
            Self::PinEnteredSideways => "R5",
            Self::JunctionOnPin => "R6",
            Self::NetCrossesItself => "R7",
        }
    }

    /// Whether the defect makes part of the schematic unreadable or
    /// ambiguous. The other rules report what makes it harder to read.
    pub(super) fn is_error(self) -> bool {
        !matches!(
            self,
            Self::PinEnteredSideways | Self::JunctionOnPin | Self::NetCrossesItself
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Finding {
    pub(super) rule: Rule,
    /// A point of the schematic that shows the problem.
    pub(super) at: Point,
    pub(super) components: Vec<usize>,
    pub(super) wire: Option<usize>,
    pub(super) message: String,
}

/// An axis-aligned box in circuit units, with `min` at or below `max` on
/// both axes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Bounds {
    pub(super) min: Point,
    pub(super) max: Point,
}

/// A wire may overlap a body by this much where it meets a pin.
const PIN_REACH: i32 = 4;
/// Side of a bucket of the spatial index.
const CELL: i32 = 8 * GRID;

impl Bounds {
    fn of(first: Point, second: Point) -> Self {
        Self {
            min: Point(first.0.min(second.0), first.1.min(second.1)),
            max: Point(first.0.max(second.0), first.1.max(second.1)),
        }
    }

    fn shrink(self, by: i32) -> Self {
        Self {
            min: Point(self.min.0 + by, self.min.1 + by),
            max: Point(self.max.0 - by, self.max.1 - by),
        }
    }

    pub(super) fn grow(self, by: i32) -> Self {
        self.shrink(-by)
    }

    /// Whether a wire from `from` to `to` would run through the box, beyond
    /// the reach of a pin on its edge.
    pub(super) fn blocks(self, from: Point, to: Point) -> bool {
        self.shrink(2).covered(from, to) > PIN_REACH
    }

    pub(super) fn intersects(self, other: Self) -> bool {
        self.min.0 < other.max.0
            && other.min.0 < self.max.0
            && self.min.1 < other.max.1
            && other.min.1 < self.max.1
    }

    /// Length of the part of an axis-aligned segment inside the box. Zero for
    /// a diagonal segment.
    pub(super) fn covered(self, from: Point, to: Point) -> i32 {
        let span = |a: i32, b: i32, low: i32, high: i32| a.max(b).min(high) - a.min(b).max(low);
        if from.1 == to.1 && self.min.1 < from.1 && from.1 < self.max.1 {
            span(from.0, to.0, self.min.0, self.max.0).max(0)
        } else if from.0 == to.0 && self.min.0 < from.0 && from.0 < self.max.0 {
            span(from.1, to.1, self.min.1, self.max.1).max(0)
        } else {
            0
        }
    }

    fn outward_at(self, at: Point) -> Point {
        [
            (at.0 - self.min.0, Point(-1, 0)),
            (self.max.0 - at.0, Point(1, 0)),
            (at.1 - self.min.1, Point(0, -1)),
            (self.max.1 - at.1, Point(0, 1)),
        ]
        .into_iter()
        .min_by_key(|&(depth, _)| depth)
        .unwrap()
        .1
    }

    fn reaches_edge(self, at: Point, exit: Point) -> bool {
        match exit {
            Point(-1, 0) => at.0 <= self.min.0,
            Point(1, 0) => at.0 >= self.max.0,
            Point(0, -1) => at.1 <= self.min.1,
            Point(0, 1) => at.1 >= self.max.1,
            _ => false,
        }
    }

    fn cells(self) -> impl Iterator<Item = (i32, i32)> {
        let [x0, x1] = [self.min.0, self.max.0].map(|x| x.div_euclid(CELL));
        let [y0, y1] = [self.min.1, self.max.1].map(|y| y.div_euclid(CELL));
        (x0..=x1).flat_map(move |x| (y0..=y1).map(move |y| (x, y)))
    }
}

// Diagonal segments cannot match either of the orthogonal intersection checks.
fn orthogonal_cells(wire: Wire) -> impl Iterator<Item = (i32, i32)> {
    (wire.0.0 == wire.1.0 || wire.0.1 == wire.1.1)
        .then(|| Bounds::of(wire.0, wire.1))
        .into_iter()
        .flat_map(Bounds::cells)
}

/// Whether two axis-aligned segments cross at a point inside both.
pub(super) fn crossing(a: Wire, b: Wire) -> bool {
    let inside = |value: i32, from: i32, to: i32| from.min(to) < value && value < from.max(to);
    let (horizontal, vertical) = if a.0.1 == a.1.1 && b.0.0 == b.1.0 {
        (a, b)
    } else if b.0.1 == b.1.1 && a.0.0 == a.1.0 {
        (b, a)
    } else {
        return false;
    };
    inside(vertical.0.0, horizontal.0.0, horizontal.1.0)
        && inside(horizontal.0.1, vertical.0.1, vertical.1.1)
}

/// The box a component is drawn in, with a tunnel's label. `None` for
/// annotations, which may frame or sit under other parts.
pub(super) fn body(node: &Node) -> Option<Bounds> {
    if matches!(node.kind, Kind::Note | Kind::Rectangle) {
        return None;
    }
    let (first, second) = local_bounds(node);
    Some(Bounds::of(node.transform(first), node.transform(second)))
}

fn pin_exit(node: &Node, bounds: Bounds, pin: &Pin, at: Point) -> Point {
    if (node.kind.has_selector() || node.kind == Kind::BitSelect)
        && node.pin_layout_columns().is_none()
        && pin.name == "Select"
        && pin.offset.1 != 0
    {
        // The default selector leads leave vertically in the symbol's own
        // coordinates. A tall rectangle can put a side edge closer to the pin.
        return node.transform(Point(0, pin.offset.1.signum())) - node.pos;
    }
    bounds.outward_at(at)
}

/// The unit step that leads away from the body at each pin: the direction a
/// wire leaves it head-on. A pin inside the bounds takes its nearest edge.
/// Pins of annotations, and a point where pins disagree, are left out.
///
/// Time and space O(P) for P pins.
pub(super) fn pin_exits(circuit: &Circuit) -> HashMap<Point, Point> {
    let mut exits = HashMap::new();
    let mut contested = HashSet::new();
    for node in &circuit.nodes {
        let Some(body) = body(node) else { continue };
        for (pin, at) in node.positioned_pins() {
            let exit = pin_exit(node, body, &pin, at);
            if exits.insert(at, exit).is_some_and(|other| other != exit) {
                contested.insert(at);
            }
        }
    }
    for at in contested {
        exits.remove(&at);
    }
    exits
}

/// The representative of `index` in a union-find forest, halving the path.
fn root(parent: &mut [usize], mut index: usize) -> usize {
    while parent[index] != index {
        parent[index] = parent[parent[index]];
        index = parent[index];
    }
    index
}

fn describe(node: &Node) -> String {
    let name = node.name();
    if node.label.is_empty() || node.label == name {
        name.to_owned()
    } else {
        format!("{name} {}", node.label)
    }
}

/// The findings of every implemented rule, ordered by rule and position.
///
/// For N components, P pins, W wires, C cell visits, K candidate-pair
/// visits, S wire grid steps, U union-find path steps, F findings and B
/// formatted message bytes, expected time is
/// O(N + P + W + C + K + S + U + F log(F + 1) + B). Space is
/// O(N + P + W + C + F + B). Repeated
/// visits count separately in C and K. Runs on request.
pub(super) fn lint(circuit: &Circuit) -> Vec<Finding> {
    let mut findings = Vec::new();
    if circuit.analog.is_some() {
        return findings;
    }
    let bodies: Vec<_> = circuit.nodes.iter().map(body).collect();
    let mut buckets = HashMap::<(i32, i32), Vec<usize>>::new();
    for (index, bounds) in bodies.iter().enumerate() {
        for cell in bounds.iter().flat_map(|bounds| bounds.cells()) {
            buckets.entry(cell).or_default().push(index);
        }
    }

    let mut pairs = HashSet::new();
    for members in buckets.values() {
        for (position, &first) in members.iter().enumerate() {
            for &second in &members[position + 1..] {
                let [a, b] = [first, second].map(|index| bodies[index].unwrap().shrink(1));
                if a.intersects(b) && pairs.insert((first.min(second), first.max(second))) {
                    let [low, high] = [first.min(second), first.max(second)];
                    findings.push(Finding {
                        rule: Rule::BodyOverlap,
                        at: circuit.nodes[high].pos,
                        components: vec![low, high],
                        wire: None,
                        message: format!(
                            "{} overlaps {}",
                            describe(&circuit.nodes[high]),
                            describe(&circuit.nodes[low])
                        ),
                    });
                }
            }
        }
    }

    let mut pins = HashSet::new();
    let mut component_exits = HashMap::new();
    for (index, node) in circuit.nodes.iter().enumerate() {
        for (pin, at) in node.positioned_pins() {
            pins.insert(at);
            if let Some(bounds) = bodies[index] {
                component_exits.insert((index, at), pin_exit(node, bounds, &pin, at));
            }
        }
    }
    let mut ends = HashMap::<Point, u32>::new();
    for wire in &circuit.wires {
        for end in [wire.0, wire.1] {
            *ends.entry(end).or_default() += 1;
        }
    }
    for (index, wire) in circuit.wires.iter().enumerate() {
        let mut through = HashSet::new();
        let Point(dx, dy) = wire.1 - wire.0;
        let direction = Point(dx.signum(), dy.signum());
        let pin_approaches = [
            (wire.0, wire.1, direction),
            (wire.1, wire.0, Point(-direction.0, -direction.1)),
        ];
        for cell in orthogonal_cells(*wire) {
            for &component in buckets.get(&cell).into_iter().flatten() {
                let bounds = bodies[component].unwrap();
                if bounds.blocks(wire.0, wire.1)
                    && !pin_approaches.iter().any(|&(pin, other, exit)| {
                        component_exits.get(&(component, pin)) == Some(&exit)
                            && bounds.reaches_edge(other, exit)
                    })
                    && through.insert(component)
                {
                    findings.push(Finding {
                        rule: Rule::WireThroughBody,
                        at: wire.0,
                        components: vec![component],
                        wire: Some(index),
                        message: format!(
                            "a wire runs through {}",
                            describe(&circuit.nodes[component])
                        ),
                    });
                }
            }
        }
        for end in [wire.0, wire.1] {
            if ends[&end] == 1 && !pins.contains(&end) {
                findings.push(Finding {
                    rule: Rule::DanglingWire,
                    at: end,
                    components: Vec::new(),
                    wire: Some(index),
                    message: "a wire ends without a connection".into(),
                });
            }
        }
        if (dx == 0) != (dy == 0) {
            let step = Point(dx.signum() * GRID, dy.signum() * GRID);
            let mut at = wire.0 + step;
            // Pins are on the grid, so a wire that starts off it passes none.
            while wire.0.0 % GRID == 0 && wire.0.1 % GRID == 0 && wire.contains(at) && at != wire.1
            {
                if pins.contains(&at) {
                    findings.push(Finding {
                        rule: Rule::PinOnWire,
                        at,
                        components: Vec::new(),
                        wire: Some(index),
                        message: "a wire passes over a pin without ending on it".into(),
                    });
                }
                at = at + step;
            }
        }
    }
    // Wires joined end to end are one group. A group that crosses itself took
    // a detour around its own trunk.
    let mut group = HashMap::<Point, usize>::new();
    let mut parent: Vec<usize> = Vec::new();
    let mut wire_cells = HashMap::<(i32, i32), Vec<usize>>::new();
    for (index, wire) in circuit.wires.iter().enumerate() {
        let [a, b] = [wire.0, wire.1].map(|end| {
            *group.entry(end).or_insert_with(|| {
                parent.push(parent.len());
                parent.len() - 1
            })
        });
        let (a, b) = (root(&mut parent, a), root(&mut parent, b));
        parent[a] = b;
        for cell in orthogonal_cells(*wire) {
            wire_cells.entry(cell).or_default().push(index);
        }
    }
    let mut crossed = HashSet::new();
    for members in wire_cells.values() {
        for (position, &first) in members.iter().enumerate() {
            for &second in &members[position + 1..] {
                let (a, b) = (circuit.wires[first], circuit.wires[second]);
                if crossing(a, b)
                    && root(&mut parent, group[&a.0]) == root(&mut parent, group[&b.0])
                    && crossed.insert((first.min(second), first.max(second)))
                {
                    let (horizontal, vertical) = if a.0.1 == a.1.1 { (a, b) } else { (b, a) };
                    findings.push(Finding {
                        rule: Rule::NetCrossesItself,
                        at: Point(vertical.0.0, horizontal.0.1),
                        components: Vec::new(),
                        wire: Some(first.min(second)),
                        message: "a net crosses its own wire without joining it".into(),
                    });
                }
            }
        }
    }

    let exits = pin_exits(circuit);
    for (index, wire) in circuit.wires.iter().enumerate() {
        for (end, other) in [(wire.0, wire.1), (wire.1, wire.0)] {
            let Point(dx, dy) = other - end;
            if exits
                .get(&end)
                .is_some_and(|&exit| Point(dx.signum(), dy.signum()) != exit)
            {
                findings.push(Finding {
                    rule: Rule::PinEnteredSideways,
                    at: end,
                    components: Vec::new(),
                    wire: Some(index),
                    message: "a wire meets a pin from the side".into(),
                });
            }
        }
    }
    for (&at, &count) in &ends {
        if count > 1 && pins.contains(&at) {
            findings.push(Finding {
                rule: Rule::JunctionOnPin,
                at,
                components: Vec::new(),
                wire: None,
                message: format!("{count} wires end on one pin"),
            });
        }
    }
    findings.sort_by(|a, b| {
        (a.rule, a.at.0, a.at.1, a.wire)
            .cmp(&(b.rule, b.at.0, b.at.1, b.wire))
            .then_with(|| a.components.cmp(&b.components))
    });
    findings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wire_along_a_pin_column_and_a_branch_at_a_pin_are_reported() {
        let gate = Node::new(Kind::And, Point(0, 0), "G");
        let pins: Vec<_> = gate.positioned_pins().map(|(_, at)| at).collect();
        let exits = pin_exits(&Circuit {
            nodes: vec![gate.clone()],
            ..Default::default()
        });
        assert_eq!(exits[&pins[0]], Point(-1, 0));
        assert_eq!(exits[&pins[2]], Point(1, 0));

        // The first input is entered from above, and the output branches at
        // the pin.
        let above = pins[0] + Point(0, -GRID);
        let circuit = Circuit {
            wires: vec![
                Wire(Point(-200, above.1), above),
                Wire(above, pins[0]),
                Wire(Point(-200, pins[1].1), pins[1]),
                Wire(pins[2], Point(200, pins[2].1)),
                Wire(pins[2], pins[2] + Point(0, 100)),
                Wire(pins[2] + Point(0, 100), Point(200, pins[2].1 + 100)),
            ],
            nodes: vec![
                Node::new(Kind::Input, Point(-200, above.1), "A"),
                Node::new(Kind::Input, Point(-200, pins[1].1), "B"),
                Node::new(Kind::Output, Point(200, pins[2].1), "Y"),
                Node::new(Kind::Output, Point(200, pins[2].1 + 100), "Z"),
                gate,
            ],
            ..Default::default()
        };
        let findings = lint(&circuit);
        assert!(findings.iter().all(|finding| !finding.rule.is_error()));
        let found: Vec<_> = findings.iter().map(|finding| (finding.rule, finding.at)).collect();
        assert_eq!(
            found,
            [
                (Rule::PinEnteredSideways, pins[0]),
                (Rule::PinEnteredSideways, pins[2]),
                (Rule::JunctionOnPin, pins[2]),
            ]
        );
    }

    #[test]
    fn a_net_that_loops_over_its_own_wire_is_reported() {
        // A branch leaves the trunk backwards and crosses it on the way down.
        let circuit = Circuit {
            nodes: vec![
                Node::new(Kind::Input, Point(-200, 0), "A"),
                Node::new(Kind::Output, Point(200, 0), "Y"),
                Node::new(Kind::Output, Point(200, 100), "Z"),
            ],
            wires: vec![
                Wire(Point(-200, 0), Point(100, 0)),
                Wire(Point(100, 0), Point(200, 0)),
                Wire(Point(100, 0), Point(100, -40)),
                Wire(Point(100, -40), Point(0, -40)),
                Wire(Point(0, -40), Point(0, 100)),
                Wire(Point(0, 100), Point(200, 100)),
            ],
            ..Default::default()
        };
        let found: Vec<_> = lint(&circuit)
            .into_iter()
            .map(|finding| (finding.rule, finding.at))
            .collect();
        assert_eq!(found, [(Rule::NetCrossesItself, Point(0, 0))]);
    }

    fn rules(circuit: &Circuit) -> Vec<Rule> {
        lint(circuit).into_iter().map(|finding| finding.rule).collect()
    }

    #[test]
    fn each_rule_reports_its_defect_and_a_tidy_circuit_reports_none() {
        let gate = Node::new(Kind::And, Point(0, 0), "G");
        let pins: Vec<_> = gate.positioned_pins().map(|(_, at)| at).collect();
        let tidy = Circuit {
            wires: vec![
                Wire(Point(-200, pins[0].1), pins[0]),
                Wire(Point(-200, pins[1].1), pins[1]),
                Wire(pins[2], Point(200, pins[2].1)),
            ],
            nodes: vec![
                Node::new(Kind::Input, Point(-200, pins[0].1), "A"),
                Node::new(Kind::Input, Point(-200, pins[1].1), "B"),
                Node::new(Kind::Output, Point(200, pins[2].1), "Y"),
                gate,
            ],
            ..Default::default()
        };
        assert_eq!(lint(&tidy), []);

        let mut overlapping = tidy.clone();
        overlapping.nodes.push(Node::new(Kind::And, Point(GRID, 0), "H"));
        assert!(rules(&overlapping).contains(&Rule::BodyOverlap));

        let mut crossing = tidy.clone();
        crossing.wires.push(Wire(Point(-200, GRID), Point(200, GRID)));
        assert!(rules(&crossing).contains(&Rule::WireThroughBody));

        let mut dangling = tidy.clone();
        dangling.wires.pop();
        dangling.wires.push(Wire(pins[2], Point(100, pins[2].1)));
        assert_eq!(rules(&dangling), [Rule::DanglingWire]);

        let mut passing = tidy.clone();
        passing.wires[0] = Wire(Point(-200, pins[0].1), Point(-100, pins[0].1));
        passing.wires.push(Wire(Point(-100, pins[0].1), Point(-100, 300)));
        passing.wires.push(Wire(Point(-100, 300), Point(-100, 400)));
        passing.nodes.push(Node::new(Kind::Output, Point(-100, 400), "Tap"));
        passing.nodes.push(Node::new(Kind::Input, Point(-100, 200), "Stray"));
        assert!(rules(&passing).contains(&Rule::PinOnWire));
    }

    #[test]
    fn a_tunnel_label_over_its_own_wire_is_a_wire_through_a_body() {
        let circuit = Circuit {
            nodes: vec![
                Node::new(Kind::Tunnel, Point(0, 0), "net"),
                Node::new(Kind::Output, Point(200, 0), "Y"),
            ],
            wires: vec![Wire(Point(0, 0), Point(200, 0))],
            ..Default::default()
        };
        assert_eq!(
            rules(&circuit),
            [Rule::WireThroughBody, Rule::PinEnteredSideways]
        );
    }

    #[test]
    fn a_head_on_wire_can_reach_an_inset_select_pin() {
        use crate::examples::Example;

        for example in [Example::Router, Example::Decoder] {
            let circuit = example.circuit();
            let through = lint(&circuit)
                .into_iter()
                .filter(|finding| finding.rule == Rule::WireThroughBody)
                .flat_map(|finding| finding.components)
                .map(|index| circuit.nodes[index].kind)
                .collect::<Vec<_>>();
            assert!(
                through
                    .iter()
                    .all(|kind| !matches!(kind, Kind::Mux | Kind::Demux | Kind::Decoder)),
                "{}: {through:?}",
                example.title()
            );
        }
    }

    #[test]
    fn dense_overlaps_produce_one_stable_finding_per_pair() {
        let size = 32;
        let circuit = Circuit {
            nodes: vec![Node::new(Kind::And, Point(0, 0), "G"); size],
            ..Default::default()
        };
        let findings = lint(&circuit);
        assert_eq!(findings.len(), size * (size - 1) / 2);
        assert!(findings.iter().all(|finding| finding.rule == Rule::BodyOverlap));
        assert_eq!(findings, lint(&circuit));
    }

    /// Finding counts for the built-in examples, as a record of how the rules
    /// behave on circuits drawn by hand. Run with `--nocapture` to print them.
    #[test]
    fn built_in_examples_are_linted_without_panicking() {
        for (group, examples) in crate::examples::Example::GROUPS {
            for example in *examples {
                let circuit = example.circuit();
                let mut counts = std::collections::BTreeMap::new();
                for finding in lint(&circuit) {
                    *counts.entry(finding.rule.id()).or_insert(0) += 1;
                }
                println!("{group} / {}: {counts:?}", example.title());
            }
        }
    }
}
