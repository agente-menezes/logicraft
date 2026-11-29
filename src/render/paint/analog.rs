//! Analog schematic symbols, their leads and the current animation on them.
use super::bounds::node_rect;
use super::{BG, BLUE, DIM, MINT, RED, SURFACE, TEXT, View, label};
use crate::analog::{Part as AnalogPart, format_quantity};
use crate::circuit::{CaptionSide, Kind, Node, Point};
use eframe::egui::{
    self, Align2, Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2,
};

pub(crate) const ELECTRON_SPACING: f32 = 16.0;

pub(crate) fn electron_dots(painter: &Painter, [start, end]: [Pos2; 2], phase: f32) {
    let length = start.distance(end);
    if length >= 2.0 {
        // Fit a whole animation cycle on a single short lead.
        let spacing = ELECTRON_SPACING.min(length);
        let offset = (phase / ELECTRON_SPACING).rem_euclid(1.0) * spacing;
        spaced_electrons(painter, [start, end], length, offset, spacing);
    }
}

fn spaced_electrons(
    painter: &Painter,
    [start, end]: [Pos2; 2],
    length: f32,
    offset: f32,
    spacing: f32,
) {
    let axis = (end - start) / length;
    let clip = painter.clip_rect().expand(3.0);
    let projection = [
        clip.left_top(),
        clip.left_bottom(),
        clip.right_top(),
        clip.right_bottom(),
    ]
    .map(|corner| (corner - start).dot(axis));
    let min = projection
        .into_iter()
        .fold(f32::INFINITY, f32::min)
        .max(0.0);
    let max = projection
        .into_iter()
        .fold(f32::NEG_INFINITY, f32::max)
        .min(length);
    let mut distance = offset + ((min - offset) / spacing).ceil() * spacing;
    while distance <= max && distance < length {
        let pos = start + axis * distance;
        if clip.contains(pos) {
            painter.circle_filled(pos, 2.1, BLUE);
        }
        distance += spacing;
    }
}

#[derive(Clone, Copy)]
struct AnalogLead {
    stroke: Stroke,
    phase: Option<f32>,
}

impl AnalogLead {
    fn draw(self, painter: &Painter, points: [Pos2; 2]) {
        painter.line_segment(points, self.stroke);
        if let Some(phase) = self.phase {
            electron_dots(painter, points, phase);
        }
    }

    fn draw_route(self, painter: &Painter, route: [Pos2; 4]) {
        let segments = [
            [route[0], route[1]],
            [route[1], route[2]],
            [route[2], route[3]],
        ];
        let lengths = segments.map(|[a, b]| a.distance(b));
        let spacing = ELECTRON_SPACING.min(lengths.iter().sum());
        let mut offset = self
            .phase
            .map(|phase| (phase / ELECTRON_SPACING).rem_euclid(1.0) * spacing);
        for (segment, length) in segments.into_iter().zip(lengths) {
            if length > 0.0 {
                painter.line_segment(segment, self.stroke);
                if let Some(offset) = &mut offset {
                    spaced_electrons(painter, segment, length, *offset, spacing);
                    *offset -= length;
                }
            }
        }
    }
}

/// The line from one point to another, with unit vectors along and across it.
pub(super) struct Span {
    start: Pos2,
    pub(super) delta: Vec2,
    pub(super) length: f32,
    pub(super) along: Vec2,
    pub(super) across: Vec2,
}

impl Span {
    pub(super) fn between(start: Pos2, end: Pos2) -> Self {
        let delta = end - start;
        let along = delta.normalized();
        Self {
            start,
            delta,
            length: delta.length(),
            along,
            across: along.rot90(),
        }
    }

    /// The point a fraction `t` of the way from the start to the end.
    fn point(&self, t: f32) -> Pos2 {
        self.start + self.delta * t
    }
}

fn centroid(points: &[Pos2]) -> Pos2 {
    Pos2::ZERO
        + points
            .iter()
            .fold(Vec2::ZERO, |sum, point| sum + point.to_vec2())
            / points.len() as f32
}

/// A stroke of half-length `half` centred on `centre`.
fn bar(painter: &Painter, centre: Pos2, half: Vec2, stroke: Stroke) {
    painter.line_segment([centre - half, centre + half], stroke);
}

fn analog_symbol(
    painter: &Painter,
    at: impl Fn(f32, f32) -> Pos2,
    zoom: f32,
    stroke: Stroke,
    leads: [AnalogLead; 2],
    part: AnalogPart,
    closed: bool,
) {
    let line = |points: &[(f32, f32)]| {
        painter.add(Shape::line(
            points.iter().map(|&(x, y)| at(x, y)).collect(),
            stroke,
        ));
    };
    // Glyphs inside the body circle keep their screen orientation when the
    // part is rotated. Points are in symbol units around the centre (40, 0).
    let upright = |points: &[(f32, f32)]| {
        let centre = at(40., 0.);
        painter.add(Shape::line(
            points
                .iter()
                .map(|&(x, y)| centre + vec2(x - 40., y) * zoom)
                .collect(),
            stroke,
        ));
    };
    let lead = |index: usize, from, to| {
        let (x0, y0) = from;
        let (x1, y1) = to;
        leads[index].draw(painter, [at(x0, y0), at(x1, y1)]);
    };
    let circle = |x, y, radius| painter.circle_stroke(at(x, y), radius * zoom, stroke);
    if part.terminals() >= 2 {
        lead(0, (0., 0.), (22., 0.));
        lead(1, (80., 0.), (58., 0.));
    }
    match part {
        AnalogPart::PhysicalWire => {
            let body = [(22., -3.), (58., -3.), (58., 3.), (22., 3.), (22., -3.)];
            line(&body);
        }
        AnalogPart::Resistor
        | AnalogPart::Photoresistor
        | AnalogPart::Thermistor
        | AnalogPart::Potentiometer => {
            line(&[
                (22., 0.),
                (25., -7.),
                (31., 7.),
                (37., -7.),
                (43., 7.),
                (49., -7.),
                (55., 7.),
                (58., 0.),
            ]);
            if part == AnalogPart::Photoresistor {
                for x in [26., 39.] {
                    line(&[(x, -19.), (x + 7., -10.), (x + 7., -15.)]);
                    line(&[(x + 2., -11.), (x + 7., -10.)]);
                }
            } else if part == AnalogPart::Thermistor {
                line(&[(27., 14.), (45., -14.), (52., -14.)]);
            }
        }
        AnalogPart::Capacitor | AnalogPart::PolarCapacitor | AnalogPart::Crystal => {
            lead(0, (22., 0.), (35., 0.));
            lead(1, (58., 0.), (45., 0.));
            line(&[(35., -12.), (35., 12.)]);
            line(&[(45., -12.), (45., 12.)]);
            if part == AnalogPart::PolarCapacitor {
                line(&[(25., -13.), (31., -13.)]);
                line(&[(28., -16.), (28., -10.)]);
            } else if part == AnalogPart::Crystal {
                line(&[(38., -8.), (42., -8.), (42., 8.), (38., 8.), (38., -8.)]);
            }
        }
        AnalogPart::Inductor => {
            for i in 0..3 {
                let center = 28. + 12. * i as f32;
                let arc = (0..=8)
                    .map(|step| {
                        let theta = std::f32::consts::PI * (1.0 - step as f32 / 8.0);
                        (center + 6. * theta.cos(), -9. * theta.sin())
                    })
                    .collect::<Vec<_>>();
                line(&arc);
            }
        }
        part if part.is_standalone_source() && part.terminals() == 2 => {
            lead(0, (22., 0.), (26., 0.));
            lead(1, (58., 0.), (54., 0.));
            circle(40., 0., 14.);
            match part {
                AnalogPart::DcVoltage | AnalogPart::Battery => {
                    line(&[(29., 0.), (37., 0.)]);
                    line(&[(33., -4.), (33., 4.)]);
                    bar(painter, at(47.5, 0.), vec2(3.5 * zoom, 0.), stroke);
                }
                AnalogPart::AcVoltage => upright(&[
                    (30., 0.),
                    (33., -4.),
                    (36., -5.),
                    (40., 0.),
                    (44., 5.),
                    (47., 4.),
                    (50., 0.),
                ]),
                AnalogPart::Current => {
                    line(&[(30., 0.), (49., 0.)]);
                    line(&[(44., -5.), (49., 0.), (44., 5.)]);
                }
                AnalogPart::SquareVoltage | AnalogPart::PulseVoltage => upright(&[
                    (30., 4.),
                    (34., 4.),
                    (34., -4.),
                    (44., -4.),
                    (44., 4.),
                    (50., 4.),
                ]),
                AnalogPart::TriangleVoltage => upright(&[(30., 5.), (40., -6.), (50., 5.)]),
                _ => upright(&[(30., 5.), (45., -5.), (45., 5.), (50., 2.)]),
            }
        }
        AnalogPart::Diode
        | AnalogPart::Led
        | AnalogPart::Zener
        | AnalogPart::TunnelDiode
        | AnalogPart::Varactor => {
            lead(0, (22., 0.), (32., 0.));
            line(&[(32., -11.), (50., 0.), (32., 11.), (32., -11.)]);
            line(&[(50., -11.), (50., 11.)]);
            lead(1, (58., 0.), (50., 0.));
            if part == AnalogPart::Led {
                for x in [35., 44.] {
                    line(&[(x, -12.), (x + 5., -19.), (x + 1., -19.)]);
                }
            } else if part == AnalogPart::Zener {
                line(&[(46., -14.), (50., -11.), (50., 11.), (54., 14.)]);
            } else if part == AnalogPart::TunnelDiode {
                line(&[(55., -11.), (50., -11.), (50., 11.), (55., 11.)]);
            } else if part == AnalogPart::Varactor {
                line(&[(54., -11.), (54., 11.)]);
            }
        }
        AnalogPart::Switch
        | AnalogPart::Spdt
        | AnalogPart::PushSwitch
        | AnalogPart::AnalogSwitch => {
            for (x, lead_stroke) in [24.0, 56.0].into_iter().zip(leads) {
                painter.circle_stroke(at(x, 0.0), 2.5 * zoom, lead_stroke.stroke);
            }
            lead(0, (27., 0.), (53., if closed { 0. } else { -12. }));
        }
        AnalogPart::Ground => {
            lead(0, (0., 0.), (0., 14.));
            for (y, width) in [(14., 12.), (19., 7.), (24., 2.)] {
                line(&[(-width, y), (width, y)]);
            }
        }
        AnalogPart::Probe | AnalogPart::AnalogOutput => {
            lead(0, (0., 0.), (0., 5.));
            circle(0., 17., 12.);
            // The V keeps its screen orientation when the probe is rotated.
            let centre = at(0., 17.);
            painter.add(Shape::line(
                [(-5., -4.5), (0., 4.5), (5., -4.5)]
                    .into_iter()
                    .map(|(x, y)| centre + vec2(x, y) * zoom)
                    .collect(),
                stroke,
            ));
        }
        AnalogPart::Speaker => {
            lead(0, (0., 0.), (0., 8.));
            line(&[(-5., 8.), (5., 8.), (5., 16.), (-5., 16.), (-5., 8.)]);
            line(&[(-5., 16.), (-12., 26.), (12., 26.), (5., 16.)]);
        }
        AnalogPart::DcRail
        | AnalogPart::VariableRail
        | AnalogPart::AcRail
        | AnalogPart::SquareRail
        | AnalogPart::Sweep
        | AnalogPart::Clock
        | AnalogPart::Antenna
        | AnalogPart::Am
        | AnalogPart::Fm
        | AnalogPart::Noise
        | AnalogPart::LogicInput => {
            lead(0, (0., 0.), (0., 24.));
            line(&[(-7., 20.), (0., 28.), (7., 20.)]);
        }
        AnalogPart::Ammeter
        | AnalogPart::DifferentialProbe
        | AnalogPart::Ohmmeter
        | AnalogPart::Lamp => {
            lead(0, (22., 0.), (26., 0.));
            lead(1, (58., 0.), (54., 0.));
            circle(40., 0., 14.);
            match part {
                AnalogPart::Ammeter => {
                    upright(&[(34., 6.), (40., -6.), (46., 6.)]);
                    upright(&[(36., 2.), (44., 2.)]);
                }
                AnalogPart::Ohmmeter => {
                    label(
                        painter,
                        at(40., 0.),
                        Align2::CENTER_CENTER,
                        "Ω",
                        (zoom * 13.).clamp(7., 22.),
                        stroke.color,
                    );
                }
                AnalogPart::Lamp => {
                    line(&[(31., -9.), (49., 9.)]);
                    line(&[(49., -9.), (31., 9.)]);
                }
                _ => upright(&[(34., -6.), (40., 6.), (46., -6.)]),
            }
        }
        AnalogPart::Fuse | AnalogPart::Memristor | AnalogPart::SparkGap => {
            line(&[
                (22., 0.),
                (27., 0.),
                (27., -8.),
                (53., -8.),
                (53., 8.),
                (27., 8.),
                (27., 0.),
            ]);
            lead(1, (58., 0.), (53., 0.));
            match part {
                AnalogPart::Fuse if !closed => line(&[(27., 0.), (53., 0.)]),
                AnalogPart::Memristor => {
                    line(&[(31., 0.), (35., -4.), (39., 4.), (45., -4.), (49., 0.)])
                }
                AnalogPart::SparkGap => {
                    line(&[(27., 0.), (36., 0.), (32., -4.)]);
                    line(&[(53., 0.), (44., 0.), (48., 4.)]);
                    if closed {
                        line(&[(36., 0.), (41., -3.), (40., 3.), (44., 0.)]);
                    }
                }
                _ => {}
            }
        }
        AnalogPart::Schmitt | AnalogPart::InvertingSchmitt | AnalogPart::DelayBuffer => {
            line(&[(24., -12.), (55., 0.), (24., 12.), (24., -12.)]);
            if part == AnalogPart::DelayBuffer {
                circle(34.5, 0., 5.);
                line(&[(34.5, -4.), (34.5, 0.), (37., 2.)]);
            } else {
                line(&[(29., 4.), (34., 4.), (40., -4.), (45., -4.)]);
                line(&[(34., -4.), (40., -4.), (34., 4.), (40., 4.)]);
            }
            if part == AnalogPart::InvertingSchmitt {
                // Between the tip at 55 and the output lead at 58.
                circle(56.5, 0., 1.5);
            }
        }
        AnalogPart::NotGate => {
            line(&[(24., -11.), (52., 0.), (24., 11.), (24., -11.)]);
            circle(55., 0., 3.);
        }
        _ => line(&[(24., -11.), (56., 0.), (24., 11.), (24., -11.)]),
    };
}

/// The part whose symbol is drawn. Configurable semiconductors take the
/// symbol of the device their settings describe.
fn drawn_part(node: &Node, part: AnalogPart) -> AnalogPart {
    match part {
        AnalogPart::ConfigurableDiode => {
            use crate::analog::semiconductor::{Effect, Preset};
            let settings = node.semiconductor_settings().unwrap();
            if settings.enabled(Effect::Breakdown)
                && settings.source_preset() == Some(Preset::Zener5V6)
            {
                AnalogPart::Zener
            } else {
                AnalogPart::Diode
            }
        }
        AnalogPart::ConfigurableBjt if node.semiconductor_settings().unwrap().negative() => {
            AnalogPart::Pnp
        }
        AnalogPart::ConfigurableBjt => AnalogPart::Npn,
        AnalogPart::ConfigurableMosfet if node.semiconductor_settings().unwrap().negative() => {
            AnalogPart::Pmos
        }
        AnalogPart::ConfigurableMosfet => AnalogPart::Nmos,
        _ => part,
    }
}

/// Draws an analog part: its symbol, a lead and a dot per terminal, and a
/// caption with its value or reading. `terminal_style` gives each terminal's
/// colour and, while current flows, the phase of its electron animation.
pub(crate) fn analog_node(
    painter: &Painter,
    view: &View,
    node: &Node,
    selected: bool,
    position: u64,
    measurement: Option<f64>,
    terminal_style: impl Fn(usize, Point) -> (Color32, Option<f32>),
) {
    let Kind::Analog(part) = node.kind else {
        return;
    };
    let symbol = drawn_part(node, part);
    let bounds = node_rect(view, node);
    let color = if selected { MINT } else { TEXT };
    if selected {
        painter.rect(
            bounds.expand(4.0),
            5.0,
            MINT.gamma_multiply(0.08),
            Stroke::new(1.0, MINT.gamma_multiply(0.5)),
            StrokeKind::Inside,
        );
    }
    let at = |x: f32, y: f32| view.at(node.transform(Point(x.round() as i32, y.round() as i32)));
    let stroke = Stroke::new((1.5 * view.zoom).clamp(1.0, 2.8), color);
    let (pins, leads): (Vec<_>, Vec<_>) = node
        .pins()
        .iter()
        .enumerate()
        .map(|(index, pin)| {
            let point = node.transform(pin.offset);
            let (color, phase) = terminal_style(index, point);
            (
                view.at(point),
                AnalogLead {
                    stroke: Stroke::new(stroke.width, color),
                    phase,
                },
            )
        })
        .unzip();
    let terminals = Terminals {
        painter,
        zoom: view.zoom,
        stroke,
        pins: &pins,
        leads: &leads,
    };
    match symbol {
        AnalogPart::CrtDisplay => {
            painter.rect(bounds, 7.0, SURFACE, stroke, StrokeKind::Inside);
            painter.rect_filled(
                view.component_rect(node, Point(80, 12), Point(328, 208)),
                4.0,
                Color32::BLACK,
            );
            for (index, (pin, lead)) in pins.iter().zip(&leads).enumerate() {
                let end = bounds.clamp(*pin);
                lead.draw(painter, [*pin, end]);
                if view.zoom >= 0.45 {
                    let caption = ["R", "G", "B", "H", "V", "RET"][index];
                    let anchor = end.lerp(bounds.center(), 0.08);
                    label(painter, anchor, Align2::CENTER_CENTER, caption, (view.zoom * 11.0).clamp(7.0, 15.0), TEXT);
                }
            }
        }
        AnalogPart::TransmissionLine | AnalogPart::Cable | AnalogPart::DistributedCable
            if line_body(&pins).is_some() =>
        {
            terminals.line_symbol(symbol, bounds);
        }
        _ if part.terminals() == 2 => {
            if matches!(part, AnalogPart::Led | AnalogPart::Lamp)
                && let Some(current) = measurement.filter(|current| *current > 0.0001)
            {
                terminals.glow(node, part, current);
            }
            terminals.between(symbol, position != 0);
        }
        _ if part.terminals() == 1 => {
            analog_symbol(painter, at, view.zoom, stroke, [leads[0]; 2], part, false);
        }
        _ if symbol.is_chip() => {
            let names: Vec<&str> = node.pins().iter().map(|pin| pin.name).collect();
            terminals.chip(symbol, &names);
        }
        AnalogPart::Scr => terminals.thyristor(node.analog.structure(symbol, 0) != 0),
        _ if symbol.transistor() => terminals.transistor(symbol),
        AnalogPart::Relay => terminals.relay(position),
        _ if symbol.is_gate() => terminals.gate(symbol),
        AnalogPart::Potentiometer => terminals.potentiometer(),
        AnalogPart::Spdt | AnalogPart::AnalogSwitchSpdt | AnalogPart::MakeBeforeBreak => {
            terminals.throw_switch(symbol, position);
        }
        AnalogPart::OpAmp | AnalogPart::ConfigurableOpAmp | AnalogPart::Comparator => {
            AmplifierSymbol::new([pins[0], pins[1], pins[2]], view.zoom).draw(&terminals);
        }
        _ => terminals.labelled_box(symbol, position),
    }
    for (&pin, lead) in pins.iter().zip(&leads) {
        painter.circle_filled(pin, (2.3 * view.zoom).clamp(1.5, 4.0), lead.stroke.color);
    }
    // A gate's shape and a chip's pin names already show the function.
    let captioned_body = part == AnalogPart::Ground || part.is_gate() || part.is_chip();
    if view.zoom < 0.55
        || node.caption == CaptionSide::Hidden
        || captioned_body && node.label.is_empty()
    {
        return;
    }
    let throws = node.analog.throw_count();
    let name = if !node.label.is_empty() {
        std::borrow::Cow::Borrowed(node.label.as_str())
    } else if part == AnalogPart::Spdt && throws > 2 {
        std::borrow::Cow::Owned(format!("SP{throws}T"))
    } else if part == AnalogPart::OpAmp {
        std::borrow::Cow::Borrowed("Op amp")
    } else {
        std::borrow::Cow::Borrowed(part.symbol())
    };
    let value = caption_value(node, part, position, measurement).filter(|_| node.caption_value);
    let caption = match value {
        Some(value) => format!("{name}  {value}"),
        None => name.into_owned(),
    };
    let label_at_side = part == AnalogPart::Ground
        || part.terminals() == 2 && (pins[0].y - pins[1].y).abs() > (pins[0].x - pins[1].x).abs();
    let (position, align) = if node.caption == CaptionSide::Above {
        (bounds.center_top() - vec2(0.0, 3.0), Align2::CENTER_BOTTOM)
    } else if node.caption == CaptionSide::Below {
        (bounds.center_bottom() + vec2(0.0, 3.0), Align2::CENTER_TOP)
    } else if node.caption == CaptionSide::Left {
        (bounds.left_center() - vec2(6.0, 0.0), Align2::RIGHT_CENTER)
    } else if node.caption == CaptionSide::Right {
        (bounds.right_center() + vec2(4.0, 0.0), Align2::LEFT_CENTER)
    } else if part.terminals() == 1 && part.is_voltage_source() && !node.rotation.is_multiple_of(2)
    {
            let tip = at(0.0, 28.0);
            if tip.x < pins[0].x {
                (tip - vec2(5.0, 0.0), Align2::RIGHT_CENTER)
            } else {
                (tip + vec2(5.0, 0.0), Align2::LEFT_CENTER)
            }
        } else if label_at_side || part.terminals() == 1 && part.is_voltage_source() {
            (bounds.right_center() + vec2(4.0, 0.0), Align2::LEFT_CENTER)
        } else {
            (bounds.center_top() - vec2(0.0, 3.0), Align2::CENTER_BOTTOM)
        };
    label(
        painter,
        position,
        align,
        &caption,
        (10.5 * view.zoom).clamp(8.0, 18.0),
        DIM,
    );
}

/// The housing of a line with rectangular port geometry, inset along the
/// conductors and extended across them so each lead meets a straight side.
pub(super) fn line_body(pins: &[Pos2]) -> Option<Rect> {
    let &[signal_in, return_in, signal_out, return_out] = pins else {
        return None;
    };
    let along = signal_out - signal_in;
    let across = return_in - signal_in;
    let axis_aligned = if along.x.abs() > along.y.abs() {
        along.y.abs() < 0.01 && across.x.abs() < 0.01 && across.y.abs() >= 0.01
    } else {
        along.x.abs() < 0.01 && across.y.abs() < 0.01 && across.x.abs() >= 0.01
    };
    if !axis_aligned
        || along.length_sq() < 0.0001
        || (return_out - signal_out - across).length_sq() >= 0.0001
    {
        return None;
    }
    Some(Rect::from_two_pos(
        signal_in + along * 0.20 - across * 0.15,
        return_out - along * 0.20 + across * 0.15,
    ))
}

pub(crate) fn crt_screen(
    painter: &Painter,
    view: &View,
    node: &Node,
    texture: egui::TextureId,
    [width, height]: [usize; 2],
) {
    let scale = (248.0 / width as f32).min(196.0 / height as f32);
    let x = (width as f32 * scale * 0.5).round() as i32;
    let y = (height as f32 * scale * 0.5).round() as i32;
    let mut mesh = egui::Mesh::with_texture(texture);
    for (dx, dy, u, v) in [
        (-x, -y, 0.0, 0.0),
        (x, -y, 1.0, 0.0),
        (x, y, 1.0, 1.0),
        (-x, y, 0.0, 1.0),
    ] {
        mesh.vertices.push(egui::epaint::Vertex {
            pos: view.at(node.transform(Point(204 + dx, 110 + dy))),
            uv: pos2(u, v),
            color: Color32::WHITE,
        });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(Shape::mesh(mesh));
}

/// Whether the caption of this part can include a value or reading.
pub(crate) fn captions_value(node: &Node) -> bool {
    let Kind::Analog(part) = node.kind else {
        return false;
    };
    caption_value(node, part, 0, Some(0.0)).is_some()
}

/// The quantity shown after a part's name: a meter's reading, a logic
/// input's level or the part's own value.
fn caption_value(
    node: &Node,
    part: AnalogPart,
    position: u64,
    measurement: Option<f64>,
) -> Option<String> {
    if part == AnalogPart::PhysicalWire {
        return Some(format_quantity(
            node.analog.value() * node.analog.extra(0),
            "Ω",
        ));
    }
    let units = match part {
        AnalogPart::Resistor | AnalogPart::Potentiometer => ("Ω", 1.0),
        AnalogPart::Cable | AnalogPart::DistributedCable => ("m", 1.0),
        AnalogPart::Capacitor | AnalogPart::PolarCapacitor => ("F", 1e-6),
        AnalogPart::Inductor => ("H", 1.0),
        AnalogPart::Battery | AnalogPart::Antenna => ("", 0.0),
        part if part.is_voltage_source() || part == AnalogPart::Zener => ("V", 1.0),
        AnalogPart::Current => ("A", 1e-3),
        _ => ("", 0.0),
    };
    if matches!(
        part,
        AnalogPart::Probe
            | AnalogPart::AnalogOutput
            | AnalogPart::Speaker
            | AnalogPart::DifferentialProbe
            | AnalogPart::Ammeter
            | AnalogPart::Ohmmeter
            | AnalogPart::Battery
            | AnalogPart::Lamp
    ) {
        measurement.map(|value| {
            format_quantity(
                value,
                match part {
                    AnalogPart::Ammeter => "A",
                    AnalogPart::Ohmmeter => "Ω",
                    AnalogPart::Lamp => "W",
                    _ => "V",
                },
            )
        })
    } else if part == AnalogPart::LogicInput {
        let top = if node.analog.extra(1) != 0.0 { 2 } else { 1 };
        Some(
            match position {
                0 => "L",
                position if position >= top => "H",
                _ => "M",
            }
            .to_owned(),
        )
    } else if units.1 > 0.0 {
        Some(format_quantity(node.analog.value() * units.1, units.0))
    } else {
        None
    }
}

fn analog_between(
    painter: &Painter,
    [start, end]: [Pos2; 2],
    zoom: f32,
    stroke: Stroke,
    leads: [AnalogLead; 2],
    part: AnalogPart,
    closed: bool,
) {
    let span = Span::between(start, end);
    let half = span.length * 0.5;
    let scale = zoom.min(half / 40.0);
    let middle = span.point(0.5);
    let at = |x: f32, y: f32| {
        let distance = x - 40.0;
        let base = if distance.abs() <= 18.0 {
            distance * scale
        } else {
            distance.signum() * egui::lerp((18.0 * scale)..=half, (distance.abs() - 18.0) / 22.0)
        };
        middle + span.along * base + span.across * y * scale
    };
    analog_symbol(painter, at, scale, stroke, leads, part, closed);
}

pub(super) fn switch_contacts(
    common: Pos2,
    first: Pos2,
    last: Pos2,
) -> (Pos2, impl Fn(Pos2) -> Pos2) {
    let pivot = common.lerp(first.lerp(last, 0.5), 0.35);
    (pivot, move |pin| pin.lerp(pivot, 0.34))
}

pub(super) struct AmplifierSymbol {
    pub(super) triangle: [Pos2; 3],
    axis: Vec2,
    inputs: [Pos2; 2],
    mark_scale: f32,
}

impl AmplifierSymbol {
    pub(super) fn new([negative, positive, output]: [Pos2; 3], zoom: f32) -> Self {
        let input_center = negative.lerp(positive, 0.5);
        let span = output - input_center;
        let separation = positive - negative;
        let horizontal = span.x.abs() > span.y.abs()
            || span.x.abs() == span.y.abs() && separation.y.abs() >= separation.x.abs();
        let axis = if horizontal {
            vec2(span.x.signum(), 0.0)
        } else {
            vec2(0.0, span.y.signum())
        };
        let distance = span.dot(axis);
        let normal = axis.rot90();
        let scale = (distance / 60.0).clamp(zoom * 0.2, zoom);
        let base = input_center + axis * (distance * 0.5 - 20.0 * scale);
        let side = if separation.dot(normal) < 0.0 {
            -1.0
        } else {
            1.0
        };
        Self {
            triangle: [
                base - normal * (18.0 * scale),
                base + normal * (18.0 * scale),
                base + axis * (38.0 * scale),
            ],
            axis,
            inputs: [
                base - normal * (9.0 * scale * side),
                base + normal * (9.0 * scale * side),
            ],
            mark_scale: scale,
        }
    }

    fn route(&self, terminal: Pos2, contact: Pos2) -> [Pos2; 4] {
        let run = self.axis * ((contact - terminal).dot(self.axis) * 0.5);
        [terminal, terminal + run, contact - run, contact]
    }

    /// Draws the triangle, a routed lead per terminal and the input signs.
    fn draw(&self, terminals: &Terminals) {
        let (painter, stroke, pins, leads) = (
            terminals.painter,
            terminals.stroke,
            terminals.pins,
            terminals.leads,
        );
        let route = |index: usize, contact: Pos2| {
            leads[index].draw_route(painter, self.route(pins[index], contact));
        };
        let tip = self.triangle[2];
        for (i, contact) in [self.inputs[0], self.inputs[1], tip]
            .into_iter()
            .enumerate()
        {
            route(i, contact);
        }
        if pins.len() == 5 {
            let base = self.triangle[0].lerp(self.triangle[1], 0.5);
            let normal = self.axis.rot90();
            let length = (tip - base).dot(self.axis);
            for (index, &pin) in pins.iter().enumerate().skip(3) {
                let distance = ((pin - base).dot(self.axis)).clamp(0.0, length);
                let edge = if (pin - base).dot(normal) < 0.0 {
                    self.triangle[0]
                } else {
                    self.triangle[1]
                };
                route(index, edge.lerp(tip, distance / length));
            }
        }
        painter.add(Shape::convex_polygon(
            self.triangle.to_vec(),
            SURFACE,
            stroke,
        ));

        let mark_stroke = Stroke::new(stroke.width.max(1.2), stroke.color);
        let half = 3.2 * self.mark_scale;
        for (index, contact) in self.inputs.into_iter().enumerate() {
            let center = contact + self.axis * (8.5 * self.mark_scale);
            bar(painter, center, vec2(half, 0.0), mark_stroke);
            if index == 1 {
                bar(painter, center, vec2(0.0, half), mark_stroke);
            }
        }
    }
}

/// The terminals of one analog part on screen, with the pens for its symbol
/// and leads.
struct Terminals<'a> {
    painter: &'a Painter,
    zoom: f32,
    stroke: Stroke,
    pins: &'a [Pos2],
    leads: &'a [AnalogLead],
}

impl Terminals<'_> {
    fn line_symbol(&self, part: AnalogPart, bounds: Rect) {
        self.painter.rect(bounds, 3.0, SURFACE, self.stroke, StrokeKind::Inside);
        for (&pin, lead) in self.pins.iter().zip(self.leads) {
            lead.draw(self.painter, [pin, bounds.clamp(pin)]);
        }
        if self.zoom >= 0.55 {
            label(
                self.painter,
                bounds.center(),
                Align2::CENTER_CENTER,
                part.symbol(),
                (self.zoom * 9.0).clamp(7.0, 16.0),
                self.stroke.color,
            );
        }
    }

    /// Draws the lead from terminal `index` to `contact`.
    fn lead(&self, index: usize, contact: Pos2) {
        self.leads[index].draw(self.painter, [self.pins[index], contact]);
    }

    /// The size of a symbol drawn among three or more terminals.
    fn body_size(&self) -> f32 {
        (self.zoom * 14.0).clamp(4.0, 38.0)
    }

    /// A halo behind a lamp or an LED, brighter with more `current`.
    fn glow(&self, node: &Node, part: AnalogPart, current: f64) {
        let center = Span::between(self.pins[0], self.pins[1]).point(0.5);
        let (glow, color) = if part == AnalogPart::Lamp {
            (
                (current / node.analog.value()).clamp(0.08, 1.0),
                Color32::from_rgb(255, 198, 80),
            )
        } else {
            ((current / 0.01).clamp(0.08, 1.0), RED)
        };
        self.painter.circle_filled(
            center,
            16.0 * self.zoom,
            color.gamma_multiply(glow as f32 * 0.5),
        );
    }

    /// Draws a two-terminal symbol between the first two terminals.
    fn between(&self, part: AnalogPart, closed: bool) {
        analog_between(
            self.painter,
            [self.pins[0], self.pins[1]],
            self.zoom,
            self.stroke,
            [self.leads[0], self.leads[1]],
            part,
            closed,
        );
    }

    /// A resistor between the end terminals with the wiper's arrow at its
    /// middle.
    fn potentiometer(&self) {
        let (painter, pins, leads) = (self.painter, self.pins, self.leads);
        let size = self.body_size();
        self.between(AnalogPart::Potentiometer, false);
        let middle = Span::between(pins[0], pins[1]).point(0.5);
        let axis = (pins[2] - middle).normalized();
        let contact = middle + axis * (size * 0.45);
        self.lead(2, contact);
        for side in [-1.0, 1.0] {
            painter.line_segment(
                [
                    contact,
                    contact + axis * (size * 0.45) + axis.rot90() * (size * 0.30 * side),
                ],
                leads[2].stroke,
            );
        }
    }

    /// A switch with one common terminal and a lever to one of its throws. A
    /// make-before-break switch bridges all throws between positions.
    fn throw_switch(&self, part: AnalogPart, position: u64) {
        let (painter, zoom, pins, leads) = (self.painter, self.zoom, self.pins, self.leads);
        let size = self.body_size();
        let terminal = |at: Pos2, stroke: Stroke| {
            painter.circle(at, zoom.clamp(1.5, 4.0), BG, stroke);
        };
        let last = if part == AnalogPart::AnalogSwitchSpdt {
            3
        } else {
            pins.len()
        };
        let (pivot, contact_at) = switch_contacts(pins[0], pins[1], pins[last - 1]);
        let axis = (pivot - pins[0]).normalized();
        let contact_index = if part == AnalogPart::MakeBeforeBreak {
            position / 2
        } else {
            position
        };
        let mut lever = pivot + axis * size;
        self.lead(0, pivot);
        for i in 1..last {
            let contact = contact_at(pins[i]);
            self.lead(i, contact);
            terminal(contact, leads[i].stroke);
            if part == AnalogPart::MakeBeforeBreak && position % 2 == 1 {
                painter.line_segment([pivot, contact], leads[0].stroke);
            } else if (i - 1) as u64 == contact_index {
                lever = contact;
            }
        }
        if part != AnalogPart::MakeBeforeBreak || position.is_multiple_of(2) {
            painter.line_segment([pivot, lever], leads[0].stroke);
        }
        terminal(pivot, leads[0].stroke);
        if part == AnalogPart::AnalogSwitchSpdt {
            self.lead(3, pivot + axis * (size * 0.4));
        }
    }

    /// A box at the centre of the terminals, labelled with the part's symbol
    /// or switch position.
    fn labelled_box(&self, part: AnalogPart, position: u64) {
        let (painter, zoom, stroke, pins, leads) =
            (self.painter, self.zoom, self.stroke, self.pins, self.leads);
        let center = centroid(pins);
        let size = self.body_size();
        let body = Rect::from_center_size(center, vec2(size * 2.55, size * 1.6));
        for (pin, lead) in pins.iter().zip(leads) {
            let ray = *pin - center;
            let t = ((body.width() * 0.5 / ray.x.abs()).min(body.height() * 0.5 / ray.y.abs()))
                .min(1.0);
            lead.draw(painter, [*pin, center + ray * t]);
        }
        painter.rect(body, 3.0, SURFACE, stroke, StrokeKind::Inside);
        if zoom >= 0.55 {
            let symbol = match (part, position) {
                (AnalogPart::CrossSwitch, 0) => "A→X",
                (AnalogPart::CrossSwitch, _) => "A→Y",
                (AnalogPart::Dpdt, 0) => "1",
                (AnalogPart::Dpdt, _) => "2",
                _ => part.symbol(),
            };
            label(
                painter,
                body.center(),
                Align2::CENTER_CENTER,
                symbol,
                (zoom * 9.0).clamp(7.0, 16.0),
                stroke.color,
            );
        }
    }

    /// An AND, OR or XOR body between the input terminals and the output
    /// terminal, with a bubble on an inverting output.
    fn gate(&self, part: AnalogPart) {
        const STEPS: usize = 20;
        let (painter, zoom, outline, pins, leads) =
            (self.painter, self.zoom, self.stroke, self.pins, self.leads);
        let (inputs, output) = (&pins[..pins.len() - 1], pins[pins.len() - 1]);
        let span = Span::between(centroid(inputs), output);
        if span.length < 1.0 {
            return;
        }
        let (axis, across) = (span.along, span.across);
        let reach = inputs
            .iter()
            .map(|pin| (*pin - span.start).dot(across).abs())
            .fold(0.0, f32::max);
        let half = reach + 7.0 * zoom;
        let width = (span.length * 0.5).min(half * 1.6);
        let centre = span.point(0.5);
        // `x` runs from 0 at the back of the body to 1 at its tip, `y` from −1 to 1.
        let point = |x: f32, y: f32| centre + axis * ((x - 0.5) * width) + across * (y * half);
        let and_shape = matches!(part, AnalogPart::AndGate | AnalogPart::NandGate);
        let exclusive = part == AnalogPart::XorGate;
        let back = |y: f32| if and_shape { 0.0 } else { 0.2 * (1.0 - y * y) };
        let mut body = Vec::with_capacity(3 * STEPS + 4);
        if and_shape {
            let radius = (half / width).min(0.6);
            body.push(point(0.0, -1.0));
            for step in 0..=STEPS {
                let angle = std::f32::consts::PI * (step as f32 / STEPS as f32 - 0.5);
                body.push(point(1.0 - radius + radius * angle.cos(), angle.sin()));
            }
            body.push(point(0.0, 1.0));
        } else {
            for step in 0..=STEPS {
                let t = step as f32 / STEPS as f32;
                body.push(point(t, -1.0 + t.powf(2.25)));
            }
            for step in (0..STEPS).rev() {
                let t = step as f32 / STEPS as f32;
                body.push(point(t, 1.0 - t.powf(2.25)));
            }
            for step in 1..STEPS {
                let y = 1.0 - 2.0 * step as f32 / STEPS as f32;
                body.push(point(back(y), y));
            }
        }
        painter.add(Shape::closed_line(body, outline));
        let wing_gap = 0.16;
        if exclusive {
            let wing = (0..=STEPS)
                .map(|step| {
                    let y = 1.0 - 2.0 * step as f32 / STEPS as f32;
                    point(back(y) - wing_gap, y)
                })
                .collect();
            painter.add(Shape::line(wing, outline));
        }
        for (pin, lead) in inputs.iter().zip(leads) {
            let y = ((*pin - centre).dot(across) / half).clamp(-0.92, 0.92);
            let x = back(y) - if exclusive { wing_gap } else { 0.0 };
            lead.draw(painter, [*pin, point(x, y)]);
        }
        let mut tip = point(1.0, 0.0);
        if matches!(part, AnalogPart::NandGate | AnalogPart::NorGate) {
            let radius = (3.2 * zoom).clamp(1.5, 7.0);
            painter.circle_stroke(tip + axis * radius, radius, outline);
            tip += axis * (2.0 * radius);
        }
        self.lead(pins.len() - 1, tip);
    }

    /// A diode symbol with a gate lead for an SCR, or two opposed diodes for a
    /// triac.
    fn thyristor(&self, triac: bool) {
        let (painter, zoom, stroke, pins, leads) =
            (self.painter, self.zoom, self.stroke, self.pins, self.leads);
        let [first, second, gate] = [pins[0], pins[1], pins[2]];
        let span = Span::between(first, second);
        let along = span.along;
        let size = (9.0 * zoom).min(span.length * 0.25).max(1.0);
        let across = span.across * size;
        let centre = first.lerp(second, 0.5);
        let (near, far) = (centre - along * size, centre + along * size);
        self.lead(0, near);
        leads[1].draw(painter, [far, second]);
        let triangle = |base: Pos2, tip: Pos2, side: Vec2| {
            painter.add(Shape::closed_line(
                vec![base - side, base + side, tip],
                stroke,
            ));
        };
        if triac {
            triangle(near - across * 0.5, far - across * 0.5, across * 0.5);
            triangle(far + across * 0.5, near + across * 0.5, across * 0.5);
            bar(painter, near, across, stroke);
        } else {
            triangle(near, far, across);
        }
        bar(painter, far, across, stroke);
        // The gate joins the end of the bar on its side.
        let side = if (gate - far).dot(across) < 0.0 {
            -1.0
        } else {
            1.0
        };
        self.lead(2, far + across * side);
    }

    /// A coil box between the coil terminals and one moving contact per pole.
    /// A thin line links the coil to each contact it moves.
    fn relay(&self, position: u64) {
        let (painter, zoom, stroke, pins) = (self.painter, self.zoom, self.stroke, self.pins);
        let coil = pins[0].lerp(pins[1], 0.5);
        let span = pins[1] - pins[0];
        let length = span.length().max(1.0);
        let along = span / length;
        let half = (length * 0.5 - 4.0 * zoom).clamp(3.0 * zoom, 14.0 * zoom);
        let width = 7.0 * zoom;
        let across = along.rot90() * width;
        self.lead(0, coil - along * half);
        self.lead(1, coil + along * half);
        painter.add(Shape::convex_polygon(
            vec![
                coil - along * half - across,
                coil + along * half - across,
                coil + along * half + across,
                coil - along * half + across,
            ],
            SURFACE,
            stroke,
        ));
        let link = Stroke::new(
            (stroke.width * 0.5).max(0.5),
            stroke.color.gamma_multiply(0.6),
        );
        let dot = |at: Pos2| {
            painter.circle_filled(at, (1.6 * zoom).clamp(1.0, 4.0), stroke.color);
        };
        for (pole, &[common, closed, open]) in pins[2..].as_chunks::<3>().0.iter().enumerate() {
            let base = 2 + 3 * pole;
            // The arm ends short of the contact it rests on. It hangs between
            // the two while the relay travels.
            let rest = |throw: Pos2| common.lerp(throw, 0.82);
            let tip = match position {
                0 => rest(closed),
                1 => rest(open),
                _ => rest(closed.lerp(open, 0.5)),
            };
            self.lead(base, tip);
            for (index, throw) in [closed, open].into_iter().enumerate() {
                let stub = throw.lerp(common, 0.12);
                self.lead(base + 1 + index, stub);
                dot(stub);
            }
            dot(common);
            painter.extend(Shape::dashed_line(
                &[coil, common.lerp(tip, 0.5)],
                link,
                4.0 * zoom.max(0.5),
                3.0 * zoom.max(0.5),
            ));
        }
    }

    /// A rectangular chip body inside its terminals, with each pin named at
    /// the edge it enters.
    fn chip(&self, part: AnalogPart, names: &[&str]) {
        let (painter, zoom, outline, pins, leads) =
            (self.painter, self.zoom, self.stroke, self.pins, self.leads);
        let bounds = Rect::from_points(pins);
        let near = |a: f32, b: f32| (a - b).abs() < 0.5;
        let on_sides = pins
            .iter()
            .filter(|pin| near(pin.x, bounds.left()) || near(pin.x, bounds.right()))
            .count();
        let on_ends = pins
            .iter()
            .filter(|pin| near(pin.y, bounds.top()) || near(pin.y, bounds.bottom()))
            .count();
        let (inset, margin) = (10.0 * zoom, 8.0 * zoom);
        // An edge moves inward when a pin enters through it and outward otherwise.
        let edge = |entered: bool, toward_centre: f32| {
            if entered {
                inset * toward_centre
            } else {
                -margin * toward_centre
            }
        };
        // The body is laid out with the pin rows on the left and right.
        // `turn` swaps the axes of a chip whose rows are at the top and bottom.
        let upright = on_sides >= on_ends;
        let turn = |point: Pos2| {
            if upright {
                point
            } else {
                pos2(point.y, point.x)
            }
        };
        let (min, max) = (turn(bounds.min), turn(bounds.max));
        let between_rows = |y: f32| {
            pins.iter()
                .map(|&pin| turn(pin))
                .any(|pin| near(pin.y, y) && !near(pin.x, min.x) && !near(pin.x, max.x))
        };
        let mut body = Rect::from_min_max(
            turn(pos2(min.x + inset, min.y + edge(between_rows(min.y), 1.0))),
            turn(pos2(max.x - inset, max.y + edge(between_rows(max.y), -1.0))),
        );
        // Pins less than two insets apart leave no room between them. The body
        // then surrounds them.
        if body.width() < 4.0 * zoom {
            (body.min.x, body.max.x) = (bounds.left() - margin, bounds.right() + margin);
        }
        if body.height() < 4.0 * zoom {
            (body.min.y, body.max.y) = (bounds.top() - margin, bounds.bottom() + margin);
        }
        painter.rect(body, 3.0, SURFACE, outline, StrokeKind::Inside);
        let size = (zoom * 8.5).clamp(6.0, 15.0);
        for (index, (pin, lead)) in pins.iter().zip(leads).enumerate() {
            let entry = body.clamp(*pin);
            lead.draw(painter, [*pin, entry]);
            if zoom < 0.55 {
                continue;
            }
            // Flip-flops and timers have short labels. Other chips show the
            // pin name, with a clock mark and initials for the control pins.
            let name = part
                .chip_pin_label(index)
                .unwrap_or(match names.get(index) {
                    Some(&"Clock") => ">",
                    Some(&"Reset") => "R",
                    Some(&"Up/down") => "U/D",
            Some(&"Reference") => "Ref",
                    Some(name) => name,
                    None => continue,
                });
            let gap = 3.0 * zoom;
            let (offset, align) = if near(entry.x, body.left()) && pin.x < body.left() {
                (vec2(gap, 0.0), Align2::LEFT_CENTER)
            } else if near(entry.x, body.right()) && pin.x > body.right() {
                (vec2(-gap, 0.0), Align2::RIGHT_CENTER)
            } else if pin.y < body.top() {
                (vec2(0.0, gap), Align2::CENTER_TOP)
            } else {
                (vec2(0.0, -gap), Align2::CENTER_BOTTOM)
            };
            label(painter, entry + offset, align, name, size, outline.color);
        }
    }

    /// A bipolar transistor, a field-effect transistor or a triode. The first
    /// terminal controls the channel between the second and third.
    fn transistor(&self, part: AnalogPart) {
        let (painter, zoom, outline, pins, leads) =
            (self.painter, self.zoom, self.stroke, self.pins, self.leads);
        let channel_ends = Span::between(pins[1], pins[2]);
        let reach = Span::between(pins[0], channel_ends.point(0.5));
        let axis = reach.along;
        let mut vertical = reach.across;
        if channel_ends.delta.dot(vertical) < 0.0 {
            vertical = -vertical;
        }
        let body = reach.point(0.52);
        let size = (14.0 * zoom)
            .min(0.32 * reach.length)
            .min(0.55 * channel_ends.length);
        let center = body - axis * size * 0.25;
        // A MOSFET's optional body pin enters between drain and source.
        if pins.len() > 3 {
            self.lead(3, center + axis * size * 0.45);
        }
        if part == AnalogPart::Triode {
            painter.circle_stroke(center, size * 1.1, outline);
            let grid = center - axis * size * 0.45;
            self.lead(0, grid);
            for offset in [-0.4, 0.0, 0.4] {
                let point = grid + vertical * (size * offset);
                bar(painter, point, vertical * size * 0.10, outline);
            }
            let plate = center + axis * size * 0.25 - vertical * size * 0.34;
            let cathode = center + axis * size * 0.25 + vertical * size * 0.34;
            self.lead(1, plate);
            self.lead(2, cathode);
            bar(painter, plate, axis * size * 0.35, outline);
            bar(painter, cathode, axis * size * 0.35, outline);
        } else if part.bipolar() {
            self.lead(0, center);
            bar(painter, center, vertical * size * 0.62, outline);
            for (i, side) in [(1, -1.0), (2, 1.0)] {
                let start = center + vertical * size * side * 0.36;
                let elbow = body + (axis + vertical * side) * size * 0.65;
                painter.line_segment([start, elbow], leads[i].stroke);
                self.lead(i, elbow);
                if i == 2 {
                    let arm = (elbow - start).normalized();
                    let arrow = if part == AnalogPart::Pnp { -arm } else { arm };
                    let tip =
                        start + (elbow - start) * if part == AnalogPart::Pnp { 0.25 } else { 0.75 };
                    let base = tip - arrow * size * 0.36;
                    let width = arrow.rot90() * size * 0.18;
                    painter.add(Shape::convex_polygon(
                        vec![tip, base + width, base - width],
                        leads[i].stroke.color,
                        Stroke::NONE,
                    ));
                }
            }
        } else {
            let gate = center - axis * size * 0.30;
            let end = if matches!(part, AnalogPart::Pmos | AnalogPart::Pjfet) {
                let bubble = gate - axis * size * 0.19;
                painter.circle(bubble, size * 0.18, BG, leads[0].stroke);
                bubble - axis * size * 0.18
            } else {
                gate
            };
            self.lead(0, end);
            bar(painter, gate, vertical * size * 0.68, outline);
            let channel = center + axis * size * 0.23;
            bar(painter, channel, vertical * size * 0.68, outline);
            for (i, side) in [(1, -1.0), (2, 1.0)] {
                let start = channel + vertical * size * side * 0.68;
                let elbow = start + axis * size * 0.47;
                self.lead(i, elbow);
                painter.line_segment([elbow, start], leads[i].stroke);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::ORANGE;
    use super::*;

    #[test]
    fn cable_leads_stay_aligned_with_their_terminal_rows() {
        let ctx = egui::Context::default();
        for part in [
            AnalogPart::TransmissionLine,
            AnalogPart::Cable,
            AnalogPart::DistributedCable,
        ] {
            for rotation in 0..4 {
                let mut node = Node::new(Kind::Analog(part), Point(100, 100), "");
                node.rotation = rotation;
                let body = node_rect(&View::WORLD, &node);
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    analog_node(ui.painter(), &View::WORLD, &node, false, 0, None, |_, _| {
                        (BLUE, None)
                    });
                });
                output.textures_delta.clear();
                for (_, point) in node.positioned_pins() {
                    let pin = View::WORLD.at(point);
                    let end = body.clamp(pin);
                    assert_ne!(pin, end);
                    if rotation % 2 == 0 {
                        assert_eq!(pin.y, end.y);
                    } else {
                        assert_eq!(pin.x, end.x);
                    }
                    assert!(output.shapes.iter().any(|entry| matches!(
                        &entry.shape, Shape::LineSegment { points, stroke }
                        if *points == [pin, end] && stroke.color == BLUE
                    )));
                }
            }
        }
    }

    #[test]
    fn caption_follows_the_chosen_side_and_can_omit_the_value() {
        let ctx = egui::Context::default();
        let caption = |node: &Node| {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                analog_node(ui.painter(), &View::WORLD, node, false, 0, None, |_, _| {
                    (TEXT, None)
                });
            });
            output.textures_delta.clear();
            output.shapes.iter().find_map(|shape| match &shape.shape {
                Shape::Text(text) => Some((
                    text.galley.text().to_owned(),
                    Rect::from_min_size(text.pos, text.galley.size()),
                )),
                _ => None,
            })
        };
        let mut node = Node::new(Kind::Analog(AnalogPart::Resistor), Point(100, 100), "");
        node.rotation = 1;
        let bounds = node_rect(&View::WORLD, &node);
        let (text, rect) = caption(&node).unwrap();
        assert_eq!(text, "R  1.00 kΩ");
        assert!(rect.left() >= bounds.right());

        node.caption = CaptionSide::Left;
        node.caption_value = false;
        let (text, rect) = caption(&node).unwrap();
        assert_eq!(text, "R");
        assert!(rect.right() <= bounds.left());

        node.caption = CaptionSide::Below;
        assert!(caption(&node).unwrap().1.top() >= bounds.bottom());
        node.caption = CaptionSide::Above;
        assert!(caption(&node).unwrap().1.bottom() <= bounds.top());
        node.caption = CaptionSide::Hidden;
        assert!(caption(&node).is_none());
    }

    #[test]
    fn short_current_carrying_leads_keep_a_visible_dot_throughout_the_cycle() {
        let ctx = egui::Context::default();
        let start = pos2(30.0, 30.0);
        let end = start + vec2(6.0, 0.0);
        for phase in [0.0, 4.0, 8.0, 15.0] {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                electron_dots(ui.painter(), [start, end], phase);
            });
            output.textures_delta.clear();
            let dots = output
                .shapes
                .iter()
                .filter(|shape| {
                    matches!(
                        &shape.shape, Shape::Circle(dot)
                        if dot.fill == BLUE && dot.center.y == start.y
                            && (start.x..end.x).contains(&dot.center.x)
                    )
                })
                .count();
            assert_eq!(dots, 1, "phase {phase}");
        }
    }

    #[test]
    fn analog_leads_and_pin_dots_use_each_terminal_color() {
        let ctx = egui::Context::default();
        let view = View {
            origin: pos2(200.0, 200.0),
            zoom: 1.25,
        };
        let colors = [ORANGE, BLUE, MINT, DIM, RED, TEXT];
        for &part in AnalogPart::ALL {
            let mut component = Node::new(Kind::Analog(part), Point(0, 0), "");
            component.rotation = 1;
            let points: Vec<_> = component
                .pins()
                .iter()
                .map(|pin| component.transform(pin.offset))
                .collect();
            let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
                analog_node(
                    ui.painter(),
                    &view,
                    &component,
                    true,
                    component.initial,
                    None,
                    |index, _| (colors[index % colors.len()], None),
                );
            });
            frame.textures_delta.clear();
            for (&point, &color) in points.iter().zip(colors.iter().cycle()) {
                let pin = view.at(point);
                assert!(
                    frame.shapes.iter().any(|shape| matches!(
                        &shape.shape, Shape::LineSegment { points, stroke }
                        if stroke.color == color && points.iter().any(|at| at.distance(pin) < 0.01)
                    )),
                    "{part:?} lead at {point:?}"
                );
                assert!(
                    frame.shapes.iter().any(|shape| matches!(
                        &shape.shape, Shape::Circle(dot) if dot.center == pin && dot.fill == color
                    )),
                    "{part:?} pin at {point:?}"
                );
            }
        }
    }

    #[test]
    fn amplifier_symbol_routes_to_the_original_pins_in_every_orientation() {
        let view = View {
            origin: pos2(170.0, 130.0),
            zoom: 1.5,
        };
        for part in [AnalogPart::OpAmp, AnalogPart::Comparator] {
            let mut node = Node::new(Kind::Analog(part), Point(0, 0), "");
            node.analog
                .set_geometry(part, &[Point(-10, -25), Point(0, 20), Point(90, 8)]);
            for mirrored in [false, true] {
                node.mirrored = mirrored;
                for rotation in 0..4 {
                    node.rotation = rotation;
                    let pins: Vec<_> = node
                        .positioned_pins()
                        .map(|(_, point)| view.at(point))
                        .collect();
                    let symbol = AmplifierSymbol::new([pins[0], pins[1], pins[2]], view.zoom);
                    let bounds = node_rect(&view, &node);
                    assert!(symbol.triangle.iter().all(|point| bounds.contains(*point)));
                    assert!((symbol.inputs[1] - symbol.inputs[0]).dot(pins[1] - pins[0]) > 0.0);
                    let contacts = [symbol.inputs[0], symbol.inputs[1], symbol.triangle[2]];
                    for (&pin, contact) in pins.iter().zip(contacts) {
                        let route = symbol.route(pin, contact);
                        assert_eq!(route[0], pin);
                        assert_eq!(route[3], contact);
                        assert!(route.windows(2).all(|leg| {
                            let delta = leg[1] - leg[0];
                            delta.x.abs() < 0.001 || delta.y.abs() < 0.001
                        }));
                    }
                }
            }
        }
    }
}
