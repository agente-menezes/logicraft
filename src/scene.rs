use crate::circuit::{Circuit, Kind, Pin, Point};
use crate::paint::{self, View};
use eframe::egui::{Mesh, Pos2, Rect, Vec2, pos2, vec2};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

pub struct PartGeometry {
    pub body: Rect,
    pub extent: Rect,
    pub pins: Vec<(Pin, Point)>,
    pub primary_pin: Option<Point>,
    pub label_chars: usize,
}

impl PartGeometry {
    pub fn visible(&self, view: &View, clip: Rect, offset: Vec2, detailed: bool) -> bool {
        let margin = if detailed {
            // Symbols and pin leads use world bounds. Captions use screen-space font sizes.
            let label_width =
                (self.label_chars as f32 * (17.0 * view.zoom).clamp(12.0, 45.0)).max(84.0);
            vec2(label_width, 44.0)
        } else {
            vec2(3.0, 3.0)
        };
        clip.intersects(
            view.project_rect(self.extent.translate(offset))
                .expand2(margin),
        )
    }
}

pub struct Scene {
    pub bounds: Rect,
    pub parts: Vec<PartGeometry>,
    pub wires: Vec<Rect>,
    pub junctions: Vec<(Point, usize)>,
    pub signals: Vec<usize>,
    pub timing: Vec<usize>,
    max_label_chars: usize,
    part_index: BoundsIndex,
    wire_index: BoundsIndex,
    junction_index: BoundsIndex,
    map: RefCell<Option<(Rect, Arc<Mesh>)>>,
}

impl Scene {
    pub fn new(circuit: &Circuit) -> Self {
        let unit = View {
            origin: Pos2::ZERO,
            zoom: 1.0,
        };
        let mut bounds = Rect::NOTHING;
        let mut signals = Vec::new();
        let timing = crate::runtime::timing_indices(circuit).collect();
        let parts: Vec<_> = circuit
            .nodes
            .iter()
            .enumerate()
            .map(|(index, node)| {
                let monitored =
                    node.kind.sink() && node.kind != Kind::MatrixDisplay || node.kind.live_source();
                if monitored {
                    signals.push(index);
                }
                let body = paint::node_rect(&unit, node);
                bounds = bounds.union(body);
                let mut extent = body;
                let pins: Vec<_> = node
                    .positioned_pins()
                    .inspect(|&(_, point)| {
                        extent.extend_with(world_pos(point));
                    })
                    .collect();
                let primary_pin = pins
                    .iter()
                    .find(|(pin, _)| pin.output)
                    .or_else(|| pins.first())
                    .map(|(_, point)| *point);
                PartGeometry {
                    body,
                    extent,
                    pins,
                    primary_pin,
                    label_chars: node.display_label().chars().count(),
                }
            })
            .collect();
        let mut connections = HashMap::new();
        let wires: Vec<_> = circuit
            .wires
            .iter()
            .map(|wire| {
                *connections.entry(wire.0).or_insert(0) += 1;
                *connections.entry(wire.1).or_insert(0) += 1;
                let extent = Rect::from_two_pos(world_pos(wire.0), world_pos(wire.1));
                bounds = bounds.union(extent);
                extent
            })
            .collect();
        let junctions: Vec<_> = connections
            .into_iter()
            .filter(|&(_, count)| count >= 2)
            .collect();
        let part_index = BoundsIndex::new(parts.len(), |index| parts[index].extent);
        let wire_index = BoundsIndex::new(wires.len(), |index| wires[index]);
        let junction_index = BoundsIndex::new(junctions.len(), |index| {
            Rect::from_pos(world_pos(junctions[index].0))
        });
        let max_label_chars = parts.iter().map(|part| part.label_chars).max().unwrap_or(0);
        Self {
            bounds,
            parts,
            wires,
            junctions,
            signals,
            timing,
            max_label_chars,
            part_index,
            wire_index,
            junction_index,
            map: RefCell::default(),
        }
    }

    pub fn parts_in(&self, area: Rect) -> Candidates {
        self.part_index.candidates(area, self.parts.len())
    }

    pub fn drawn_parts(&self, area: Rect, zoom: f32) -> Candidates {
        let margin = vec2(
            (self.max_label_chars as f32 * (17.0 * zoom).clamp(12.0, 45.0)).max(84.0),
            44.0,
        );
        self.parts_in(area.expand2(margin / zoom))
    }

    pub fn wires_in(&self, area: Rect) -> Candidates {
        self.wire_index.candidates(area, self.wires.len())
    }

    pub fn junctions_in(&self, area: Rect) -> Candidates {
        self.junction_index.candidates(area, self.junctions.len())
    }

    pub fn map_mesh(&self, circuit: &Circuit, inner: Rect, view: &View) -> Arc<Mesh> {
        let mut cached = self.map.borrow_mut();
        if let Some((bounds, mesh)) = &*cached
            && *bounds == inner
        {
            return Arc::clone(mesh);
        }
        let mut mesh = Mesh::default();
        let wire_stride = circuit.wires.len().div_ceil(1500).max(1);
        let node_stride = self.parts.len().div_ceil(1000).max(1);
        for wire in circuit.wires.iter().step_by(wire_stride) {
            let from = view.at(wire.0);
            let to = view.at(wire.1);
            let normal = (to - from).normalized().rot90() * 0.5;
            let base = mesh.vertices.len() as u32;
            for point in [from + normal, to + normal, to - normal, from - normal] {
                mesh.colored_vertex(point, paint::DIM);
            }
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base, base + 2, base + 3);
        }
        for part in self.parts.iter().step_by(node_stride) {
            mesh.add_colored_rect(view.project_rect(part.body).expand(0.65), paint::BLUE);
        }
        let mesh = Arc::new(mesh);
        *cached = Some((inner, Arc::clone(&mesh)));
        mesh
    }
}

pub fn world_pos(point: Point) -> Pos2 {
    pos2(point.0 as f32, point.1 as f32)
}

const INDEX_THRESHOLD: usize = 128;
const LEAF_SIZE: usize = 12;

#[derive(Default)]
struct BoundsIndex {
    order: Vec<usize>,
    branches: Vec<BoundsBranch>,
}

struct BoundsBranch {
    bounds: Rect,
    escape: usize,
    leaf: std::ops::Range<usize>,
}

impl BoundsIndex {
    fn new(length: usize, bounds: impl Fn(usize) -> Rect) -> Self {
        if length < INDEX_THRESHOLD {
            return Self::default();
        }
        let mut order: Vec<_> = (0..length).collect();
        let mut branches = Vec::new();
        Self::build(&mut branches, &mut order, 0, &bounds);
        Self { order, branches }
    }

    fn build(
        branches: &mut Vec<BoundsBranch>,
        order: &mut [usize],
        start: usize,
        bounds: &impl Fn(usize) -> Rect,
    ) {
        let extent = order
            .iter()
            .fold(Rect::NOTHING, |extent, &entry| extent.union(bounds(entry)));
        let index = branches.len();
        branches.push(BoundsBranch {
            bounds: extent,
            escape: index + 1,
            leaf: start..start,
        });
        if order.len() <= LEAF_SIZE {
            branches[index].leaf = start..start + order.len();
            return;
        }
        let horizontal = extent.width() >= extent.height();
        let middle = order.len() / 2;
        order.select_nth_unstable_by(middle, |&a, &b| {
            let axis = |entry| {
                let center = bounds(entry).center();
                if horizontal { center.x } else { center.y }
            };
            axis(a).total_cmp(&axis(b)).then_with(|| a.cmp(&b))
        });
        let (left, right) = order.split_at_mut(middle);
        Self::build(branches, left, start, bounds);
        Self::build(branches, right, start + middle, bounds);
        branches[index].escape = branches.len();
    }

    fn candidates(&self, area: Rect, length: usize) -> Candidates {
        if self
            .branches
            .first()
            .is_none_or(|root| area.contains_rect(root.bounds))
        {
            return Candidates::All(0..length);
        }
        let mut found = Vec::new();
        let mut index = 0;
        while let Some(branch) = self.branches.get(index) {
            if branch.bounds.intersects(area) {
                found.extend_from_slice(&self.order[branch.leaf.clone()]);
                index += 1;
            } else {
                index = branch.escape;
            }
        }
        found.sort_unstable();
        Candidates::Indexed(found.into_iter())
    }
}

pub enum Candidates {
    All(std::ops::Range<usize>),
    Indexed(std::vec::IntoIter<usize>),
}

impl Iterator for Candidates {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        match self {
            Self::All(range) => range.next(),
            Self::Indexed(indices) => indices.next(),
        }
    }
}

impl DoubleEndedIterator for Candidates {
    fn next_back(&mut self) -> Option<usize> {
        match self {
            Self::All(range) => range.next_back(),
            Self::Indexed(indices) => indices.next_back(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spatial_candidates_preserve_order_and_include_crossing_geometry() {
        let mut rectangles: Vec<_> = (0..512)
            .map(|index| Rect::from_min_size(pos2(index as f32 * 40.0, 10.0), vec2(16.0, 8.0)))
            .collect();
        rectangles.push(Rect::from_min_max(pos2(0.0, 0.0), pos2(20000.0, 0.0)));
        let query = Rect::from_min_max(pos2(120.0, -5.0), pos2(200.0, 12.0));
        let expected: Vec<_> = (0..rectangles.len())
            .filter(|&index| rectangles[index].intersects(query))
            .collect();
        let index = BoundsIndex::new(rectangles.len(), |index| rectangles[index]);
        let candidates: Vec<_> = index.candidates(query, rectangles.len()).collect();
        assert!(candidates.len() < rectangles.len() / 4);
        assert_eq!(
            candidates
                .into_iter()
                .filter(|&index| rectangles[index].intersects(query))
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(
            index.candidates(Rect::EVERYTHING, rectangles.len()).count(),
            rectangles.len()
        );
    }
}
