use crate::circuit::{Circuit, Kind, Pin, Point};
use crate::paint::{self, View};
use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};
use std::collections::HashMap;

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
        let parts = circuit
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
                    .pins()
                    .into_iter()
                    .map(|pin| {
                        let point = node.transform(pin.offset);
                        extent.extend_with(world_pos(point));
                        (pin, point)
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
        let wires = circuit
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
        let junctions = connections
            .into_iter()
            .filter(|&(_, count)| count >= 2)
            .collect();
        Self {
            bounds,
            parts,
            wires,
            junctions,
            signals,
            timing,
        }
    }
}

pub fn world_pos(point: Point) -> Pos2 {
    pos2(point.0 as f32, point.1 as f32)
}
