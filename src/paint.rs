use crate::analog::{Part as AnalogPart, format_quantity};
use crate::circuit::{ButtonMode, GRID, Kind, Node, NumberFormat, Point, Signal};
use crate::displays::BusSide;
use crate::keypad::{KEY_BITS, KEYS, key_cell};
use eframe::egui::{
    self, Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2,
};

#[path = "library_icons.rs"]
mod library_icons;

pub const BG: Color32 = Color32::from_rgb(13, 19, 29);
pub const PANEL: Color32 = Color32::from_rgb(20, 28, 41);
pub const TOP: Color32 = Color32::from_rgb(18, 25, 37);
pub const SURFACE: Color32 = Color32::from_rgb(24, 35, 50);
pub const BORDER: Color32 = Color32::from_rgb(43, 57, 76);
pub const TEXT: Color32 = Color32::from_rgb(234, 240, 250);
pub const MUTED: Color32 = Color32::from_rgb(155, 173, 198);
pub const DIM: Color32 = Color32::from_rgb(111, 132, 161);
pub const MINT: Color32 = Color32::from_rgb(93, 229, 190);
pub const MINT_BG: Color32 = Color32::from_rgb(24, 59, 56);
pub const BLUE: Color32 = Color32::from_rgb(107, 153, 221);
pub const ORANGE: Color32 = Color32::from_rgb(244, 186, 107);
pub const RED: Color32 = Color32::from_rgb(243, 125, 140);

pub fn signal_color(signal: Signal) -> Color32 {
    match signal {
        Signal::Bits(0, _) => BLUE,
        Signal::Bits(_, _) => MINT,
        Signal::Z => DIM,
        Signal::Conflict => RED,
        Signal::Unknown | Signal::PartialBus { .. } => ORANGE,
    }
}

pub fn to_screen(origin: Pos2, zoom: f32, point: Point) -> Pos2 {
    origin + vec2(point.0 as f32, point.1 as f32) * zoom
}

pub fn label(p: &Painter, pos: Pos2, align: Align2, text: &str, size: f32, color: Color32) {
    p.text(pos, align, text, FontId::proportional(size), color);
}

pub fn mono(p: &Painter, pos: Pos2, align: Align2, text: &str, size: f32, color: Color32) {
    p.text(pos, align, text, FontId::monospace(size), color);
}

pub struct View {
    pub origin: Pos2,
    pub zoom: f32,
}

impl View {
    pub const WORLD: Self = Self {
        origin: Pos2::ZERO,
        zoom: 1.0,
    };

    fn component_rect(&self, node: &Node, first: Point, second: Point) -> Rect {
        Rect::from_two_pos(
            self.at(node.transform(first)),
            self.at(node.transform(second)),
        )
    }

    pub fn at(&self, point: Point) -> Pos2 {
        to_screen(self.origin, self.zoom, point)
    }
    pub fn world(&self, pos: Pos2) -> Pos2 {
        ((pos - self.origin) / self.zoom).to_pos2()
    }

    pub fn project_rect(&self, rect: Rect) -> Rect {
        Rect::from_min_max(
            self.origin + rect.min.to_vec2() * self.zoom,
            self.origin + rect.max.to_vec2() * self.zoom,
        )
    }

    pub fn snap(&self, pos: Pos2) -> Point {
        snap_offset(self.world(pos).to_vec2())
    }
}

pub fn snap_offset(offset: Vec2) -> Point {
    let round = |coordinate: f32| (coordinate / GRID as f32 + 0.5).floor() as i32 * GRID;
    Point(round(offset.x), round(offset.y))
}

pub fn component_color(node: &Node) -> Color32 {
    node.display.color.map_or(
        if node.kind == Kind::SixteenSegment {
            Color32::from_rgb(170, 139, 255)
        } else {
            RED
        },
        |[r, g, b]| Color32::from_rgb(r, g, b),
    )
}

pub(crate) fn one_line(
    painter: &Painter,
    value: &str,
    font: FontId,
    color: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(value.to_owned(), font, color);
    job.wrap.max_width = width.max(1.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    painter.layout_job(job)
}

fn port_display_capacity(node: &Node) -> Option<u8> {
    // Standard sizes keep neighboring ports aligned while leaving room for wide buses.
    matches!(node.kind, Kind::Input | Kind::Output)
        .then(|| node.bits.clamp(8, 64).next_power_of_two())
}

fn signal_card(
    painter: &Painter,
    bbox: Rect,
    node: &Node,
    signal: Signal,
    tint: Color32,
    zoom: f32,
) {
    if bbox.width() < 24.0 || bbox.height() < 14.0 {
        return;
    }
    let horizontal = node.rotation.is_multiple_of(2);
    let margin = (6.0 * zoom).clamp(2.0, 12.0);
    let font = FontId::monospace((11.0 * zoom).clamp(7.0, 28.0));
    let full = node.format_signal(signal);
    let available = (bbox.width() - 2.0 * margin).max(1.0);
    let badge_limit = if horizontal {
        (available - 39.0 * zoom).max(available * 0.60)
    } else {
        available
    };
    let reserved_width = port_display_capacity(node).map_or(0.0, |capacity| {
        let format = match node.number_format {
            NumberFormat::Automatic => NumberFormat::Hexadecimal,
            format => format,
        };
        let digit_width = painter.fonts_mut(|fonts| fonts.glyph_width(&font, '0'));
        digit_width * format.max_digits(capacity) as f32
    });
    let value = one_line(painter, &full, font, tint, badge_limit - margin);
    let badge_width = (reserved_width + margin)
        .min(badge_limit)
        .max(value.size().x + margin);
    let badge_center = if horizontal {
        pos2(bbox.right() - margin - badge_width / 2.0, bbox.center().y)
    } else {
        bbox.center() + vec2(0.0, (bbox.height() * 0.17).min(17.0 * zoom))
    };
    let badge =
        Rect::from_center_size(badge_center, vec2(badge_width, value.size().y + 4.0 * zoom));
    painter.rect_filled(badge, 4.0, tint.gamma_multiply(0.19));
    let value_pos = if horizontal {
        Align2::RIGHT_CENTER
            .anchor_size(badge.right_center() - vec2(margin / 2.0, 0.0), value.size())
    } else {
        Align2::CENTER_CENTER.anchor_size(badge_center, value.size())
    };
    painter.galley(value_pos.min, value, tint);

    let name = one_line(
        painter,
        node.display_label(),
        FontId::proportional((11.5 * zoom).clamp(7.0, 28.0)),
        TEXT,
        if horizontal {
            badge.left() - bbox.left() - 2.0 * margin
        } else {
            available
        },
    );
    let (align, pos) = if horizontal {
        (Align2::LEFT_CENTER, bbox.left_center() + vec2(margin, 0.0))
    } else {
        (
            Align2::CENTER_BOTTOM,
            pos2(bbox.center().x, badge.top() - margin),
        )
    };
    let clip = if horizontal {
        Rect::from_min_max(bbox.min, pos2(badge.left() - margin / 2.0, bbox.bottom()))
    } else {
        Rect::from_min_max(bbox.min, pos2(bbox.right(), badge.top() - margin / 2.0))
    };
    painter
        .with_clip_rect(painter.clip_rect().intersect(clip))
        .galley(align.anchor_size(pos, name.size()).min, name, TEXT);
}

fn outward_label(
    painter: &Painter,
    node: &Node,
    view: &View,
    distance: i32,
    text: &str,
    size: f32,
    color: Color32,
) {
    let anchor = view.at(node.transform(Point(distance, 0)));
    let align = match node.rotation {
        1 => Align2::CENTER_BOTTOM,
        2 => Align2::RIGHT_CENTER,
        3 => Align2::CENTER_TOP,
        _ => Align2::LEFT_CENTER,
    };
    let text = one_line(
        painter,
        text,
        FontId::proportional(size),
        color,
        (120.0 * view.zoom).max(32.0),
    );
    painter.galley(align.anchor_size(anchor, text.size()).min, text, color);
}

fn side_pin_caption(
    painter: &Painter,
    view: &View,
    node: &Node,
    Point(x, y): Point,
    (left, right): (i32, i32),
    caption: &str,
    font: FontId,
) {
    let right_side = x > right;
    let anchor_x = if right_side { right - 4 } else { left + 4 };
    let anchor = view.at(node.transform(Point(anchor_x, y)));
    let align = if (node.rotation >= 2) == right_side {
        Align2::LEFT_CENTER
    } else {
        Align2::RIGHT_CENTER
    };
    let available = ((right - left) as f32 * 0.5 - 5.0) * view.zoom;
    let galley = one_line(painter, caption, font, MUTED, available);
    let pos = align.anchor_size(anchor, galley.size()).min;
    let text = egui::epaint::TextShape::new(pos, galley, MUTED);
    if node.rotation.is_multiple_of(2) {
        painter.add(text);
    } else {
        painter.add(text.with_angle_and_anchor(-std::f32::consts::FRAC_PI_2, align));
    }
}

pub fn local_bounds(node: &Node) -> (Point, Point) {
    let (min, max) = default_local_bounds(node);
    if let Some((left, right)) = node.pin_layout_columns() {
        let last_row = node
            .pins()
            .iter()
            .map(|pin| pin.offset.1)
            .max()
            .unwrap_or(0);
        let pin_margin = if node.kind.register_view() { 32 } else { 14 };
        return (
            Point(left + 8, min.1.min(-12)),
            Point(right - 8, max.1.max(last_row + pin_margin)),
        );
    }
    (min, max)
}

fn default_local_bounds(node: &Node) -> (Point, Point) {
    if let Kind::Analog(part) = node.kind {
        return analog_body_bounds(node, part);
    }
    if let Some(package) = node.package() {
        return package.body();
    }
    if node.kind == Kind::Clock {
        return (Point(-36, -14), Point(-6, 14));
    }
    if node.kind.button() {
        return (
            Point(-52, -17),
            Point(
                -8,
                if node.button.mode == ButtonMode::Clocked {
                    32
                } else {
                    17
                },
            ),
        );
    }
    let span = if node.kind.fan_in() {
        (3 + i32::from(node.wide)) * GRID
    } else if node.kind == Kind::Not {
        (2 + i32::from(node.wide)) * GRID
    } else {
        3 * GRID
    };
    if node.kind.display() {
        return node.display.body();
    }
    if node.kind == Kind::BusTransceiver {
        return (
            Point(4, -8),
            Point(
                16,
                (i32::from(node.bits) - 1) * i32::from(node.bus_spacing) * GRID + GRID,
            ),
        );
    }
    if node.kind == Kind::PowerCheck {
        return (Point(8, -9), Point(47, 29));
    }
    if node.kind == Kind::Tunnel {
        let depth = if node.rotation.is_multiple_of(2) {
            node.label.chars().count().clamp(6, 18) as i32 * 7 + 22
        } else {
            37
        };
        return (Point(0, -10), Point(depth, 10));
    }
    if node.kind == Kind::DipSwitch {
        return (Point(-12 - GRID * i32::from(node.bits), -22), Point(-8, 22));
    }
    if node.kind == Kind::LedArray {
        return (Point(8, -18), Point(12 + GRID * i32::from(node.bits), 18));
    }
    if node.kind == Kind::MatrixDisplay {
        let Point(width, height) = matrix_screen_size(node);
        return (Point(8, -12), Point(60 + width, (height + 4).max(72)));
    }
    if matches!(node.kind, Kind::Terminal | Kind::ParallelTerminal) {
        return (Point(8, -12), node.terminal_box_size());
    }
    if node.kind == Kind::DigitKeypad {
        return (Point(8, -64), Point(132, 64));
    }
    if node.kind == Kind::Keyboard {
        let bottom = if node.terminal.keyboard_mode == crate::terminal::KeyboardMode::Matrix {
            54
        } else {
            44
        };
        return (Point(8, -16), Point(132, bottom));
    }
    if node.kind.pull() {
        return if node.kind == Kind::PullUp {
            (Point(-10, -52), Point(10, -8))
        } else {
            (Point(-10, 8), Point(10, 52))
        };
    }
    if node.kind == Kind::Buffer {
        return (Point(6, -16), Point(31, 16));
    }
    if node.kind == Kind::DelayedBuffer {
        return (Point(8, -12), Point(52, 32));
    }
    if node.kind == Kind::RegisterBank {
        return (Point(8, -12), Point(72, 112));
    }
    if node.kind == Kind::ShiftRegister {
        return (Point(8, -12), Point(52, 72));
    }
    if node.kind == Kind::Speaker {
        return (Point(8, -21), Point(69, 21));
    }
    match node.kind {
        Kind::RgbLed => return (Point(8, -25), Point(43, 25)),
        Kind::LightBulb => return (Point(8, 4), Point(42, 36)),
        Kind::PolarityLed => return (Point(8, 11), Point(43, 69)),
        Kind::DigitalDivide => return (Point(8, -12), Point(52, 32)),
        Kind::PinPriorityEncoder => {
            return (
                Point(8, -12),
                Point(72, (node.channel_count() - 1) * GRID + 12),
            );
        }
        Kind::StartupReset => return (Point(-42, -13), Point(-7, 13)),
        Kind::NoConnect => return (Point(-9, -9), Point(9, 9)),
        Kind::DiodeForward => return (Point(-9, 3), Point(9, 17)),
        Kind::DiodeBackward => return (Point(-9, -17), Point(9, -3)),
        Kind::Fuse => return (Point(3, -6), Point(17, 6)),
        Kind::PropagationDelay => return (Point(7, -13), Point(33, 13)),
        kind if kind.imported_ram()
            || matches!(
                kind,
                Kind::Prng | Kind::JkAsync | Kind::SrFlipFlop | Kind::RomDual | Kind::LookupTable
            ) =>
        {
            let bottom = node
                .schematic_pins()
                .iter()
                .map(|pin| pin.offset.1)
                .max()
                .unwrap_or(0);
            return (Point(8, -12), Point(52, bottom + 12));
        }
        _ => {}
    }
    if node.kind == Kind::Led {
        return (Point(7, -14), Point(41, 14));
    }
    if matches!(node.kind, Kind::Power | Kind::Ground) {
        return (Point(-25, -9), Point(-4, 9));
    }
    if node.kind == Kind::Subcircuit {
        let pins = node.schematic_pins();
        let x = pins
            .iter()
            .map(|pin| pin.offset.0)
            .max()
            .unwrap_or(70)
            .max(55);
        let y = pins.iter().map(|pin| pin.offset.1).max().unwrap_or(24);
        let left = pins.iter().map(|pin| pin.offset.0).min().unwrap_or(0);
        let top = pins.iter().map(|pin| pin.offset.1).min().unwrap_or(0);
        return (
            Point(left + 5, top - 11),
            Point(x - 5, (y + 11).max(top + 34)),
        );
    }
    let port_capacity = port_display_capacity(node);
    let layout_bits = port_capacity.unwrap_or(node.bits);
    let bus_space = match layout_bits {
        2..=12 => 26,
        13.. => 42,
        _ => 0,
    };
    let layout_format = if port_capacity.is_some() {
        NumberFormat::Binary
    } else {
        node.number_format
    };
    // Reserve the widest value so changing the number format cannot resize a port.
    let badge_width = layout_format.max_digits(layout_bits) as i32 * 7;
    let bus_space = bus_space.max((badge_width + 48 - 63).max(0));
    let half_height = if !node.rotation.is_multiple_of(2) && layout_bits > 1 {
        25
    } else {
        17
    };
    let half_height = if !node.rotation.is_multiple_of(2) {
        half_height.max((badge_width + 16) / 2)
    } else {
        half_height
    };
    if node.kind.source() {
        (
            Point(
                if node.rotation.is_multiple_of(2) {
                    -72 - bus_space
                } else {
                    -72
                },
                -half_height,
            ),
            Point(-9, half_height),
        )
    } else if node.kind.sink() {
        (
            Point(9, -half_height),
            Point(
                if node.rotation.is_multiple_of(2) {
                    89 + bus_space
                } else {
                    89
                },
                half_height,
            ),
        )
    } else if node.kind == Kind::Not {
        (Point(5, -18), Point(span - 16, 18))
    } else if node.kind.fan_in() {
        let high = (i32::from(node.inputs) - 1 + i32::from(node.inputs.is_multiple_of(2))) * GRID;
        (Point(8, -10), Point(span - 8, high + 10))
    } else if let Some(splitter) = &node.splitter {
        let rows = splitter
            .ports
            .as_ref()
            .map_or(1, |ports| ports.inputs.len().max(ports.outputs.len()));
        (
            Point(4, -8),
            Point(
                16,
                (rows as i32 - 1) * i32::from(splitter.spacing) * GRID + 8,
            ),
        )
    } else if node.kind == Kind::BitSelect {
        (Point(7, -10), Point(33, 10))
    } else if matches!(node.kind, Kind::Negate | Kind::BitCount | Kind::BitExtend) {
        (Point(8, -12), Point(52, 12))
    } else if node.kind.has_selector() {
        (Point(5, -9), Point(35, node.channel_count() * GRID + 9))
    } else if node.kind == Kind::Driver {
        (Point(-13, -12), Point(15, 12))
    } else if node.kind == Kind::DffAsync {
        (Point(8, -12), Point(52, 71))
    } else if node.kind == Kind::CounterPreset {
        (Point(8, -12), Point(52, 111))
    } else if matches!(node.kind, Kind::PriorityEncoder | Kind::Divide) {
        (Point(8, -12), Point(92, 52))
    } else if node.kind == Kind::Sram {
        (Point(8, -12), Point(92, 114))
    } else if node.kind == Kind::SdCard {
        (Point(8, -22), Point(92, 56))
    } else if node.kind == Kind::Mos6502 {
        (Point(8, -12), Point(152, 132))
    } else if matches!(
        node.kind,
        Kind::Dff
            | Kind::Register
            | Kind::JkFlipFlop
            | Kind::TFlipFlop
            | Kind::SrLatch
            | Kind::DLatch
            | Kind::Add
            | Kind::Subtract
            | Kind::Multiply
            | Kind::Compare
            | Kind::Shift
            | Kind::Counter
            | Kind::Rom
    ) {
        (Point(8, -12), Point(52, 51))
    } else if node.kind == Kind::Rectangle {
        (
            Point(0, 0),
            Point(node.dimensions.0 * GRID, node.dimensions.1 * GRID),
        )
    } else {
        let width = node.display_label().chars().count().clamp(5, 33) as i32 * 8 + 16;
        (Point(0, -14), Point(width, 14))
    }
}

fn analog_body_bounds(node: &Node, part: AnalogPart) -> (Point, Point) {
    if part.terminals() == 1 {
        return (Point(-17, 0), Point(17, 30));
    }
    let pins = node
        .pins()
        .iter()
        .map(|pin| vec2(pin.offset.0 as f32, pin.offset.1 as f32))
        .collect::<Vec<_>>();
    let [a, b] = [pins[0], pins[1]];
    let midpoint = (a + b) * 0.5;
    if matches!(
        part,
        AnalogPart::OpAmp | AnalogPart::ConfigurableOpAmp | AnalogPart::Comparator
    ) {
        let symbol = AmplifierSymbol::new([a.to_pos2(), b.to_pos2(), pins[2].to_pos2()], 1.0);
        let bounds = Rect::from_points(&symbol.triangle).expand(2.0);
        return (
            Point(bounds.min.x.floor() as i32, bounds.min.y.floor() as i32),
            Point(bounds.max.x.ceil() as i32, bounds.max.y.ceil() as i32),
        );
    }
    let (min, max) = if part.terminals() == 2 || part == AnalogPart::Potentiometer {
        let delta = b - a;
        let length = delta.length();
        let scale = (length / 80.0).min(1.0);
        let along = delta.normalized();
        let across = along.rot90();
        let height = if matches!(part, AnalogPart::Led | AnalogPart::Photoresistor) {
            21.0
        } else {
            16.0
        };
        let half = (along.abs() * 18.0 + across.abs() * height) * scale;
        let half = half.max(vec2(8.0, 8.0));
        (midpoint - half, midpoint + half)
    } else if matches!(
        part,
        AnalogPart::Spdt | AnalogPart::AnalogSwitchSpdt | AnalogPart::MakeBeforeBreak
    ) {
        let last = if part == AnalogPart::AnalogSwitchSpdt {
            3
        } else {
            pins.len()
        };
        let (pivot, contact) = switch_contacts(a.to_pos2(), b.to_pos2(), pins[last - 1].to_pos2());
        let (min, max) = pins[1..last]
            .iter()
            .map(|&pin| contact(pin.to_pos2()))
            .fold((pivot, pivot), |(min, max), point| {
                (min.min(point), max.max(point))
            });
        let margin = vec2(4.0, 4.0);
        (min.to_vec2() - margin, max.to_vec2() + margin)
    } else if part.is_chip() {
        let (min, mut max) = pins
            .iter()
            .fold((a, a), |(min, max), pin| (min.min(*pin), max.max(*pin)));
        // A part with one row or column of pins has a body four grid
        // intervals deep.
        let depth = 4.0 * GRID as f32 + 20.0;
        if max.x - min.x < 0.5 {
            max.x += depth;
        } else if max.y - min.y < 0.5 {
            max.y += depth;
        }
        (min, max)
    } else {
        let center = if part.has_transistor_layout() {
            a + ((b + pins[2]) * 0.5 - a) * 0.52
        } else {
            pins.iter().fold(Vec2::ZERO, |sum, pin| sum + *pin) / pins.len() as f32
        };
        let half = Vec2::splat(20.0);
        (center - half, center + half)
    };
    (
        Point(min.x.floor() as i32, min.y.floor() as i32),
        Point(max.x.ceil() as i32, max.y.ceil() as i32),
    )
}

pub fn node_rect(view: &View, node: &Node) -> Rect {
    let (first, second) = local_bounds(node);
    view.component_rect(node, first, second)
}

pub fn button_face(view: &View, node: &Node) -> Rect {
    view.component_rect(node, Point(-46, -11), Point(-14, 11))
}

fn keypad_key(view: &View, node: &Node, digit: usize) -> Rect {
    let (row, column) = key_cell(digit);
    let x = 26 + column as i32 * 28;
    let y = -42 + row as i32 * 28;
    let radius = 12;
    view.component_rect(
        node,
        Point(x - radius, y - radius),
        Point(x + radius, y + radius),
    )
}

pub fn keypad_digit_at(view: &View, node: &Node, pointer: Pos2) -> Option<u8> {
    (0..KEYS.len())
        .find(|&digit| keypad_key(view, node, digit).contains(pointer))
        .map(|digit| digit as u8)
}

fn terminal_rect(view: &View, node: &Node) -> Rect {
    let Point(right, bottom) = node.terminal_box_size();
    view.component_rect(node, Point(38, -5), Point(right - 7, bottom - 7))
}

pub fn terminal_content(
    painter: &Painter,
    view: &View,
    node: &Node,
    screen: &crate::terminal::Screen,
) {
    let rect = terminal_rect(view, node);
    let cell = rect.size() / vec2(screen.columns as f32, screen.rows as f32);
    let font_size = (cell.x / 0.61).min(cell.y * 0.91);
    if font_size < 3.0 {
        return;
    }
    let painter = painter.with_clip_rect(painter.clip_rect().intersect(rect));
    let font = FontId::monospace(font_size);
    for (row, cells) in screen.cells.chunks_exact(screen.columns).enumerate() {
        let mut start = 0;
        while start < cells.len() {
            let style = cells[start];
            let end = start
                + 1
                + cells[start + 1..]
                    .iter()
                    .take_while(|cell| cell.fg == style.fg && cell.bg == style.bg)
                    .count();
            let base = rect.min + vec2(start as f32 * cell.x, row as f32 * cell.y);
            if style.bg != 0 {
                painter.rect_filled(
                    Rect::from_min_size(base, vec2((end - start) as f32 * cell.x, cell.y)),
                    0.0,
                    terminal_color(style.bg, node.terminal.depth),
                );
            }
            for (col, glyph) in cells[start..end]
                .iter()
                .enumerate()
                .filter(|(_, glyph)| glyph.byte != b' ')
            {
                let ch = match glyph.byte {
                    234 => '┘',
                    235 => '┐',
                    236 => '┌',
                    237 => '└',
                    238 => '┼',
                    241 => '─',
                    244 => '├',
                    245 => '┤',
                    246 => '┴',
                    247 => '┬',
                    248 => '│',
                    byte => char::from(byte),
                };
                let mut utf8 = [0; 4];
                painter.text(
                    base + vec2((col as f32 + 0.5) * cell.x, cell.y / 2.0),
                    Align2::CENTER_CENTER,
                    ch.encode_utf8(&mut utf8),
                    font.clone(),
                    terminal_color(style.fg, node.terminal.depth),
                );
            }
            start = end;
        }
    }
    if screen.cursor {
        let position = rect.min
            + vec2(
                screen.column as f32 * cell.x,
                (screen.row + 1) as f32 * cell.y,
            );
        painter.rect_filled(
            Rect::from_min_size(position - vec2(0.0, 1.0), vec2(cell.x, 1.0)),
            0.0,
            MINT,
        );
    }
}

fn terminal_color(index: u8, depth: u8) -> Color32 {
    const PALETTE: [u32; 16] = [
        0x080c11, 0xdb5b63, 0x66d18f, 0xe8cb6a, 0x69a2fa, 0xc98be2, 0x64d8da, 0xc4d3df, 0x606a79,
        0xff7c85, 0x86f6ae, 0xffe783, 0x90bdff, 0xe8a7ff, 0x9bfcff, 0xf5faff,
    ];
    let rgb = if depth == 1 {
        PALETTE[if index == 0 { 0 } else { 7 }]
    } else if depth == 4 || index < 16 {
        PALETTE[usize::from(index % 16)]
    } else if index < 232 {
        let n = index - 16;
        let channel = |v: u8| if v == 0 { 0 } else { u32::from(v) * 40 + 55 };
        (channel(n / 36) << 16) | (channel(n / 6 % 6) << 8) | channel(n % 6)
    } else {
        u32::from((index - 232) * 10 + 8) * 0x010101
    };
    let [_, r, g, b] = rgb.to_be_bytes();
    Color32::from_rgb(r, g, b)
}

fn matrix_screen_size(node: &Node) -> Point {
    let (width, height) = node.matrix.screen_size();
    Point(width, height)
}

pub fn matrix_screen(painter: &Painter, view: &View, node: &Node, texture: egui::TextureId) {
    let Point(width, height) = matrix_screen_size(node);
    let mut mesh = egui::Mesh::with_texture(texture);
    for (x, y, u, v) in [
        (52, -4, 0.0, 0.0),
        (52 + width, -4, 1.0, 0.0),
        (52 + width, height - 4, 1.0, 1.0),
        (52, height - 4, 0.0, 1.0),
    ] {
        mesh.vertices.push(egui::epaint::Vertex {
            pos: view.at(node.transform(Point(x, y))),
            uv: pos2(u, v),
            color: Color32::WHITE,
        });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(Shape::mesh(mesh));
}

fn bank_cell_x(node: &Node, bit: u8) -> i32 {
    if node.kind == Kind::DipSwitch {
        -GRID * (i32::from(bit) + 1)
    } else {
        GRID * i32::from(node.bits - bit)
    }
}

pub fn register_badge(painter: &Painter, view: &View, node: &Node, value: &str) {
    let bbox = node_rect(view, node);
    let z = view.zoom;
    let y = match node.kind {
        Kind::RegisterBank => 51,
        Kind::Sram => 105,
        Kind::ShiftRegister => 28,
        _ => 30,
    };
    let anchor = if node.pin_layout_columns().is_some() {
        let (Point(left, _), Point(right, bottom)) = local_bounds(node);
        view.at(node.transform(Point((left + right) / 2, bottom - 10)))
    } else if node.rotation.is_multiple_of(2) {
        view.at(node.transform(Point(
            if node.kind == Kind::Sram {
                50
            } else if node.kind == Kind::RegisterBank {
                45
            } else {
                30
            },
            y,
        )))
    } else {
        bbox.center()
    };
    let galley = one_line(
        painter,
        value,
        FontId::monospace((8.0 * z).clamp(6.5, 13.0)),
        MINT,
        (bbox.width() - 10.0 * z).max(5.0),
    );
    let background = Rect::from_center_size(anchor, galley.size() + vec2(4.0, 2.0));
    painter.rect_filled(background, 3.0, BG);
    painter.galley(anchor - galley.size() / 2.0, galley, MINT);
}

pub fn dip_bit_at(view: &View, node: &Node, pointer: Pos2) -> Option<u8> {
    (0..node.bits).find(|&bit| {
        let x = bank_cell_x(node, bit);
        view.component_rect(node, Point(x - 10, -18), Point(x + 10, 18))
            .contains(pointer)
    })
}

fn pull_symbol(painter: &Painter, kind: Kind, map: impl Fn(i32, i32) -> Pos2, stroke: Stroke) {
    let side = if kind == Kind::PullUp { -1 } else { 1 };
    let points = [
        (0, 0),
        (0, 10),
        (6, 14),
        (-6, 19),
        (6, 24),
        (-6, 29),
        (6, 34),
        (0, 38),
        (0, if kind == Kind::PullUp { 51 } else { 44 }),
    ];
    painter.add(Shape::line(
        points.map(|(x, y)| map(x, side * y)).to_vec(),
        stroke,
    ));
    if kind == Kind::PullUp {
        painter.add(Shape::line(
            vec![map(-7, -44), map(0, -51), map(7, -44)],
            stroke,
        ));
    } else {
        for (y, width) in [(44, 7), (48, 4), (52, 2)] {
            painter.line_segment([map(-width, y), map(width, y)], stroke);
        }
    }
}

pub fn node(
    painter: &Painter,
    view: &View,
    node: &Node,
    signal: Signal,
    selected: bool,
    ghost: bool,
    pin_signal: impl Fn(Point) -> Signal,
) {
    if matches!(node.kind, Kind::Analog(_)) {
        let lead_color = if selected { MINT } else { TEXT };
        analog_node(painter, view, node, selected, node.initial, None, |_, _| {
            (lead_color, None)
        });
        return;
    }
    let z = view.zoom;
    let color = if ghost {
        MINT.gamma_multiply(0.65)
    } else if selected {
        MINT
    } else {
        MUTED
    };
    let kind = node.kind;
    let map = |x: i32, y: i32| view.at(node.transform(Point(x, y)));
    let bbox = node_rect(view, node);
    let outline = Stroke::new((1.45 * z).clamp(1.0, 2.7), color);
    let gate_fill = if selected { MINT_BG } else { SURFACE };
    let scale_font = |size: f32| (size * z).clamp(8.0, 30.0);

    if selected && kind != Kind::Rectangle {
        painter.rect(
            bbox.expand(7.0),
            7.0,
            MINT.gamma_multiply(0.08),
            Stroke::new(1.0, MINT.gamma_multiply(0.5)),
            StrokeKind::Inside,
        );
    }
    if let Some(package) = node.package() {
        let (Point(left, top), Point(right, _)) = package.body();
        let edge = if selected {
            MINT
        } else {
            BLUE.gamma_multiply(0.81)
        };
        let fill = if selected {
            MINT_BG
        } else {
            Color32::from_rgb(33, 44, 62)
        };
        let chip_outline = Stroke::new((1.35 * z).clamp(1.0, 2.5), edge);
        let pins: std::collections::HashSet<_> =
            node.pins().into_iter().map(|pin| pin.offset).collect();
        for number in 1..=package.count {
            let offset @ Point(x, y) = package.offset(number);
            let connected = pins.contains(&offset);
            let inner = if x == 0 { left + 2 } else { right - 2 };
            let outer = if x == 0 { x + 3 } else { x - 3 };
            let lead = Rect::from_two_pos(map(outer, y - 5), map(inner, y + 5));
            let lead_color = if connected { DIM } else { BORDER };
            painter.rect(
                lead,
                1.2,
                lead_color,
                Stroke::new(1.0, BG),
                StrokeKind::Inside,
            );
        }
        painter.rect(
            bbox,
            (5.0 * z).clamp(2.0, 12.0),
            fill,
            chip_outline,
            StrokeKind::Inside,
        );
        let mid = (left + right) / 2;
        let notch = map(mid, top);
        let radius = 8.0 * z;
        let inward = (map(mid, top + 1) - notch).normalized();
        let tangent = vec2(inward.y, -inward.x);
        painter.circle_filled(notch, radius, BG);
        let arc = (0..=14)
            .map(|i| {
                let angle = std::f32::consts::PI * (i as f32 / 14.0);
                notch + (tangent * angle.cos() + inward * angle.sin()) * radius
            })
            .collect();
        painter.add(Shape::line(arc, chip_outline));
        let title = one_line(
            painter,
            node.name(),
            FontId::monospace(scale_font(13.0)),
            TEXT,
            (bbox.width() - 14.0 * z).max(10.0),
        );
        let title_pos = if node.label.is_empty() {
            bbox.center()
        } else {
            bbox.center() - vec2(0.0, 5.5 * z)
        };
        painter.galley(
            Align2::CENTER_CENTER
                .anchor_size(title_pos, title.size())
                .min,
            title,
            TEXT,
        );
        if !node.label.is_empty() && z >= 0.55 {
            let name = one_line(
                painter,
                &node.label,
                FontId::proportional(scale_font(10.0)),
                MUTED,
                (bbox.width() - 14.0 * z).max(10.0),
            );
            painter.galley(
                Align2::CENTER_CENTER
                    .anchor_size(bbox.center() + vec2(0.0, 8.0 * z), name.size())
                    .min,
                name,
                MUTED,
            );
        }
        if z >= 0.64 && package.count >= 8 {
            let caption = |number: u16| {
                node.module
                    .as_ref()
                    .and_then(|m| m.ports.iter().find(|p| p.number == number))
                    .filter(|p| matches!(p.name.as_str(), "VCC" | "GND"))
                    .map_or_else(|| number.to_string(), |p| p.name.clone())
            };
            let corners = [1, package.count / 2, package.count / 2 + 1, package.count];
            for number in corners {
                side_pin_caption(
                    painter,
                    view,
                    node,
                    package.offset(number),
                    (left, right),
                    &caption(number),
                    FontId::monospace(scale_font(6.6)),
                );
            }
        }
    } else if kind.display() {
        let on_color = node.display.color.map_or(
            if kind == Kind::SixteenSegment {
                Color32::from_rgb(170, 139, 255)
            } else {
                RED
            },
            |[r, g, b]| Color32::from_rgb(r, g, b),
        );
        let pins = node.pins();
        let (bits, dot) = node
            .display
            .lit(kind, |i| pin_signal(node.transform(pins[i].offset)));
        painter.rect(bbox, 4.0, BG, Stroke::new(1.2, BORDER), StrokeKind::Inside);
        segment_art(painter, node, view, bits, dot, on_color);
        let (Point(left, top), Point(right, bottom)) = local_bounds(node);
        for (index, pin) in pins.into_iter().enumerate() {
            let Point(x, y) = pin.offset;
            let side = if index == 0 {
                node.display.bus_side
            } else {
                None
            };
            let target = match side {
                Some(BusSide::Left) => Point(left, y),
                Some(BusSide::Right) => Point(right, y),
                Some(BusSide::Top) => Point(x, top),
                Some(BusSide::Bottom) => Point(x, bottom),
                None => Point(x.clamp(left, right), if y == 0 { top } else { bottom }),
            };
            let other = map(target.0, target.1);
            painter.line_segment([map(x, y), other], outline);
        }
    } else if kind == Kind::PowerCheck {
        let powered = pin_signal(node.pos) == Signal::Bits(1, 1)
            && pin_signal(node.transform(Point(0, GRID))) == Signal::Bits(0, 1);
        let tint = if powered { MINT } else { ORANGE };
        painter.rect(
            bbox,
            4.0,
            gate_fill,
            Stroke::new(outline.width, tint),
            StrokeKind::Inside,
        );
        for y in [0, GRID] {
            painter.line_segment([map(0, y), map(8, y)], outline);
        }
        mono(
            painter,
            bbox.center(),
            Align2::CENTER_CENTER,
            "PWR",
            scale_font(9.0),
            tint,
        );
    } else if kind == Kind::BusTransceiver {
        painter.rect(bbox, 3.0, gate_fill, outline, StrokeKind::Inside);
        for pin in node.pins() {
            let Point(x, y) = pin.offset;
            painter.line_segment([map(x, y), map(x.clamp(4, 16), y)], outline);
        }
    } else if kind == Kind::Tunnel {
        let tint = signal_color(signal);
        painter.line_segment([map(0, 0), map(4, 0)], Stroke::new(1.5, tint));
        painter.add(Shape::convex_polygon(
            vec![map(4, 0), map(15, -7), map(15, 7)],
            tint.gamma_multiply(0.23),
            Stroke::new(1.5, tint),
        ));
        let caption = if node.label.trim().is_empty() {
            "Name tunnel"
        } else {
            &node.label
        };
        outward_label(painter, node, view, 20, caption, scale_font(11.0), TEXT);
    } else if matches!(kind, Kind::DipSwitch | Kind::LedArray) {
        let switches = kind == Kind::DipSwitch;
        let pin_tint = signal_color(signal);
        let lamp = component_color(node);
        let link = if switches { -8 } else { 8 };
        painter.line_segment([map(0, 0), map(link, 0)], Stroke::new(2.0 * z, pin_tint));
        painter.rect(bbox, 5.0, BG, outline, StrokeKind::Inside);
        let cell = |x, y, w, h| Rect::from_two_pos(map(x - w, y - h), map(x + w, y + h));
        for bit in 0..node.bits {
            let x = bank_cell_x(node, bit);
            let high = matches!(signal, Signal::Bits(value, _) if value & (1 << bit) != 0);
            if switches {
                painter.rect_filled(cell(x, 0, 7, 15), 3.0, BORDER);
                let y = if high { -7 } else { 7 };
                painter.rect_filled(cell(x, y, 6, 6), 2.0, if high { MINT } else { MUTED });
            } else {
                let tint = match signal {
                    Signal::Bits(_, _) if high => lamp,
                    Signal::Conflict | Signal::Unknown => pin_tint.gamma_multiply(0.75),
                    _ => BORDER,
                };
                painter.rect(
                    cell(x, 0, 7, 11),
                    2.0,
                    if high { lamp } else { SURFACE },
                    Stroke::new(1.0, tint),
                    StrokeKind::Inside,
                );
            }
        }
        if !node.label.is_empty() {
            let caption = one_line(
                painter,
                &node.label,
                FontId::proportional(scale_font(11.0)),
                TEXT,
                bbox.width().max(25.0),
            );
            painter.galley(
                pos2(
                    bbox.center().x - caption.size().x / 2.0,
                    bbox.top() - caption.size().y - 4.0,
                ),
                caption,
                TEXT,
            );
        }
    } else if kind == Kind::DigitKeypad {
        let active = match signal {
            Signal::Bits(value, KEY_BITS) => value,
            _ => 0,
        };
        painter.rect(bbox, 7.0, gate_fill, outline, StrokeKind::Inside);
        for (digit, name) in KEYS.into_iter().enumerate() {
            let key = keypad_key(view, node, digit);
            let on = active & (1 << digit) != 0;
            if !on {
                painter.rect_filled(key.translate(vec2(0.0, (1.6 * z).min(3.0))), 4.0, BG);
            }
            painter.rect(
                key,
                (4.0 * z).clamp(2.0, 6.0),
                if on {
                    MINT_BG
                } else {
                    Color32::from_rgb(33, 48, 68)
                },
                Stroke::new(
                    (z * 1.1).clamp(0.75, 1.5),
                    if on { MINT } else { DIM.gamma_multiply(0.62) },
                ),
                StrokeKind::Inside,
            );
            if z >= 0.55 {
                mono(
                    painter,
                    key.center(),
                    Align2::CENTER_CENTER,
                    name,
                    scale_font(11.0),
                    if on { MINT } else { TEXT },
                );
            }
        }
        let (Point(left, _), Point(right, _)) = local_bounds(node);
        for pin in node.pins() {
            let Point(x, y) = pin.offset;
            painter.line_segment([map(x, y), map(x.clamp(left, right), y)], outline);
            if z >= 0.55 {
                side_pin_caption(
                    painter,
                    view,
                    node,
                    pin.offset,
                    (left, right),
                    pin.name,
                    FontId::proportional(scale_font(7.5)),
                );
            }
        }
        label(
            painter,
            bbox.center_top() - vec2(0.0, 5.0),
            Align2::CENTER_BOTTOM,
            node.display_label(),
            scale_font(11.0),
            TEXT,
        );
    } else if matches!(
        kind,
        Kind::Terminal | Kind::ParallelTerminal | Kind::Keyboard
    ) {
        painter.rect(bbox, 5.0, gate_fill, outline, StrokeKind::Inside);
        if matches!(kind, Kind::Terminal | Kind::ParallelTerminal) {
            painter.rect_filled(
                terminal_rect(view, node),
                2.0,
                terminal_color(0, node.terminal.depth),
            );
        } else if kind == Kind::Keyboard && z >= 0.55 {
            let area = Rect::from_two_pos(map(14, -10), map(80, 36));
            let mode = node.terminal.keyboard_mode;
            let caption = one_line(
                painter,
                if mode == crate::terminal::KeyboardMode::Matrix {
                    "Matrix"
                } else {
                    mode.name()
                },
                FontId::proportional(scale_font(10.0)),
                TEXT,
                area.width(),
            );
            painter.galley(area.center() - caption.size() / 2.0, caption, TEXT);
        }
        let (Point(left, _), Point(right, _)) = local_bounds(node);
        for pin in node.pins() {
            let Point(x, y) = pin.offset;
            painter.line_segment([map(x, y), map(x.clamp(left, right), y)], outline);
            if z >= 0.55 {
                side_pin_caption(
                    painter,
                    view,
                    node,
                    pin.offset,
                    (left, right),
                    pin.name,
                    FontId::proportional((7.5 * z).clamp(6.0, 14.0)),
                );
            }
        }
        label(
            painter,
            bbox.center_top() - vec2(0.0, 5.0),
            Align2::CENTER_BOTTOM,
            node.display_label(),
            scale_font(11.0),
            TEXT,
        );
    } else if kind == Kind::MatrixDisplay {
        painter.rect(bbox, 5.0, gate_fill, outline, StrokeKind::Inside);
        let Point(width, height) = matrix_screen_size(node);
        painter.rect_filled(
            Rect::from_two_pos(map(52, -4), map(52 + width, height - 4)),
            0.0,
            Color32::BLACK,
        );
        let configured = node.pin_layout_columns().is_some();
        let (Point(left, _), Point(right, _)) = local_bounds(node);
        for pin in node.pins() {
            let Point(x, y) = pin.offset;
            painter.line_segment([map(x, y), map(x.clamp(left, right), y)], outline);
            if z >= 0.55 && configured {
                side_pin_caption(
                    painter,
                    view,
                    node,
                    pin.offset,
                    (left, right),
                    pin.name,
                    FontId::proportional((8.5 * z).clamp(6.0, 15.0)),
                );
            } else if z >= 0.55 {
                label(
                    painter,
                    map(29, y),
                    Align2::CENTER_CENTER,
                    pin.name,
                    (8.5 * z).clamp(6.0, 15.0),
                    MUTED,
                );
            }
        }
        label(
            painter,
            bbox.center_top() - vec2(0.0, 5.0),
            Align2::CENTER_BOTTOM,
            node.display_label(),
            scale_font(11.0),
            TEXT,
        );
    } else if kind == Kind::Speaker {
        painter.rect(bbox, 5.0, gate_fill, outline, StrokeKind::Inside);
        painter.line_segment(
            [map(0, 0), map(8, 0)],
            Stroke::new(1.7, signal_color(signal)),
        );
        icon(
            painter,
            bbox.center(),
            (27.0 * z).clamp(8.0, 35.0),
            if node.volume == 0 { DIM } else { MINT },
            Icon::Speaker,
        );
        if z >= 0.45 {
            label(
                painter,
                bbox.center_top() - vec2(0.0, 3.0),
                Align2::CENTER_BOTTOM,
                node.display_label(),
                scale_font(10.5),
                TEXT,
            );
        }
    } else if matches!(kind, Kind::RgbLed | Kind::LightBulb | Kind::PolarityLed) {
        let bulb = kind == Kind::LightBulb;
        let center_y = match kind {
            Kind::LightBulb => 20,
            Kind::PolarityLed => 40,
            _ => 0,
        };
        let pins = node.pins();
        let value_at = |index: usize| pin_signal(node.transform(pins[index].offset));
        let tint = if kind == Kind::PolarityLed {
            (value_at(0) == Signal::Bits(1, 1) && value_at(1) == Signal::Bits(0, 1))
                .then(|| component_color(node))
        } else if bulb {
            match (value_at(0), value_at(1)) {
                (Signal::Bits(a, 1), Signal::Bits(b, 1)) if a != b => Some(component_color(node)),
                _ => None,
            }
        } else {
            let rgb = [0, 1, 2].map(|index| {
                if value_at(index) == Signal::Bits(1, 1) {
                    255
                } else {
                    0
                }
            });
            (rgb != [0, 0, 0]).then(|| Color32::from_rgb(rgb[0], rgb[1], rgb[2]))
        };
        for (index, pin) in pins.iter().enumerate() {
            let Point(x, y) = pin.offset;
            let stroke = Stroke::new(outline.width, signal_color(value_at(index)));
            painter.line_segment([map(x, y), map(12, y)], stroke);
            painter.line_segment([map(12, y), map(19, center_y)], stroke);
        }
        let center = map(25, center_y);
        let radius = (12.0 * z).max(3.0);
        if let Some(tint) = tint {
            painter.circle_filled(center, radius + 4.0 * z, tint.gamma_multiply(0.18));
        }
        painter.circle(center, radius, tint.unwrap_or(SURFACE), outline);
        if bulb {
            painter.line_segment([map(20, 15), map(30, 25)], outline);
            painter.line_segment([map(20, 25), map(30, 15)], outline);
        }
        if !node.label.is_empty() {
            outward_label(painter, node, view, 45, &node.label, scale_font(11.0), TEXT);
        }
    } else if matches!(kind, Kind::DiodeForward | Kind::DiodeBackward) {
        let y = if kind == Kind::DiodeForward { 1 } else { -1 };
        painter.line_segment([map(0, 0), map(0, 5 * y)], outline);
        painter.add(Shape::convex_polygon(
            vec![map(-6, 5 * y), map(6, 5 * y), map(0, 14 * y)],
            gate_fill,
            outline,
        ));
        painter.line_segment([map(-6, 14 * y), map(6, 14 * y)], outline);
        painter.line_segment([map(0, 14 * y), map(0, GRID * y)], outline);
        if node.initial != 0 {
            painter.line_segment(
                [map(-7, 16 * y), map(7, 3 * y)],
                Stroke::new(outline.width, ORANGE),
            );
        }
    } else if kind == Kind::Fuse {
        painter.line_segment([map(0, 0), map(5, 0)], outline);
        painter.line_segment([map(15, 0), map(GRID, 0)], outline);
        painter.rect(bbox, 2.0, gate_fill, outline, StrokeKind::Inside);
        if node.initial == 0 {
            painter.line_segment([map(4, 0), map(16, 0)], outline);
        } else {
            painter.line_segment([map(6, 3), map(14, -3)], Stroke::new(outline.width, ORANGE));
        }
    } else if kind == Kind::NoConnect {
        painter.line_segment([map(-6, -6), map(6, 6)], outline);
        painter.line_segment([map(-6, 6), map(6, -6)], outline);
    } else if kind == Kind::StartupReset {
        painter.rect(bbox, 4.0, gate_fill, outline, StrokeKind::Inside);
        painter.line_segment([map(-7, 0), map(0, 0)], outline);
        mono(
            painter,
            bbox.center(),
            Align2::CENTER_CENTER,
            "RST",
            scale_font(9.0),
            TEXT,
        );
        if !node.label.is_empty() {
            label(
                painter,
                bbox.center_top() - vec2(0.0, 4.0),
                Align2::CENTER_BOTTOM,
                &node.label,
                scale_font(11.0),
                TEXT,
            );
        }
    } else if kind == Kind::Led {
        let lamp = component_color(node);
        let active = matches!(signal, Signal::Bits(value, _) if value != 0);
        let center = map(24, 0);
        let radius = (12.0 * z).max(3.0);
        let pin_tint = signal_color(signal);
        painter.line_segment([map(0, 0), map(11, 0)], Stroke::new(1.7, pin_tint));
        if active {
            painter.circle_filled(center, radius + 4.0 * z, lamp.gamma_multiply(0.15));
        }
        painter.circle(
            center,
            radius,
            if active { lamp } else { SURFACE },
            Stroke::new(1.4, if active { lamp } else { MUTED }),
        );
        if active {
            painter.circle_filled(
                center - vec2(radius * 0.22, radius * 0.24),
                radius * 0.28,
                Color32::WHITE.gamma_multiply(0.40),
            );
        }
        if !node.label.is_empty() {
            outward_label(painter, node, view, 43, &node.label, scale_font(11.0), TEXT);
        }
    } else if kind == Kind::Subcircuit {
        let tint = if node.module_usable() { BLUE } else { ORANGE };
        painter.rect(
            bbox,
            5.0,
            gate_fill,
            Stroke::new(1.4, tint),
            StrokeKind::Inside,
        );
        label(
            painter,
            bbox.center_top() - vec2(0.0, 5.0),
            Align2::CENTER_BOTTOM,
            node.display_label(),
            scale_font(11.0),
            TEXT,
        );
        let (Point(left, top), Point(right, bottom)) = local_bounds(node);
        for pin in node.pins() {
            let Point(x, y) = pin.offset;
            let center = map(x.clamp(left, right), y.clamp(top, bottom));
            painter.line_segment([map(x, y), center], Stroke::new(1.25, tint));
            if z > 0.75 && (x < left || x > right) {
                side_pin_caption(
                    painter,
                    view,
                    node,
                    pin.offset,
                    (left, right),
                    &node.pin_name(&pin),
                    FontId::proportional(scale_font(8.0)),
                );
            }
        }
    } else if matches!(kind, Kind::Power | Kind::Ground) {
        let tint = if ghost { MINT } else { signal_color(signal) };
        let line = Stroke::new((1.35 * z).clamp(1.0, 2.2), tint);
        painter.line_segment([map(0, 0), map(-12, 0)], line);
        if kind == Kind::Ground {
            for (x, span) in [(-12, 7), (-17, 5), (-22, 2)] {
                painter.line_segment([map(x, -span), map(x, span)], line);
            }
        } else {
            painter.add(Shape::line(
                vec![map(-12, -6), map(-22, 0), map(-12, 6)],
                line,
            ));
        }
        if !node.label.is_empty() {
            label(
                painter,
                bbox.center_top() - vec2(0.0, 5.0),
                Align2::CENTER_BOTTOM,
                &node.label,
                scale_font(10.0),
                TEXT,
            );
        }
    } else if kind.pull() {
        pull_symbol(painter, kind, map, outline);
        if !node.label.is_empty() {
            let (anchor, align) = if node.rotation.is_multiple_of(2) {
                (bbox.right_center() + vec2(5.0, 0.0), Align2::LEFT_CENTER)
            } else {
                (bbox.center_top() - vec2(0.0, 4.0), Align2::CENTER_BOTTOM)
            };
            label(painter, anchor, align, &node.label, scale_font(10.5), TEXT);
        }
    } else if kind == Kind::Clock {
        painter.line_segment(
            [map(-6, 0), map(0, 0)],
            Stroke::new(
                outline.width,
                if ghost { MINT } else { signal_color(signal) },
            ),
        );
        painter.rect(bbox, 4.0, gate_fill, outline, StrokeKind::Inside);
        let wave = [
            (-31, 5),
            (-26, 5),
            (-26, -5),
            (-21, -5),
            (-21, 5),
            (-16, 5),
            (-16, -5),
            (-11, -5),
        ];
        painter.add(Shape::line(wave.map(|(x, y)| map(x, y)).to_vec(), outline));
        label(
            painter,
            bbox.center_top() - vec2(0.0, 4.0),
            Align2::CENTER_BOTTOM,
            node.display_label(),
            scale_font(10.5),
            TEXT,
        );
    } else if kind.button() {
        let active = signal
            .logic_level()
            .is_some_and(|level| level ^ node.button.active_low);
        let face = button_face(view, node);
        painter.rect(bbox, 5.0, gate_fill, outline, StrokeKind::Inside);
        painter.line_segment([map(-8, 0), map(0, 0)], outline);
        painter.rect(
            face,
            4.0,
            if active { MINT_BG } else { TOP },
            Stroke::new(1.3, if active { MINT } else { BORDER }),
            StrokeKind::Inside,
        );
        mono(
            painter,
            face.center(),
            Align2::CENTER_CENTER,
            if active {
                if node.button.active_low { "0" } else { "1" }
            } else if kind == Kind::ResetButton {
                "RST"
            } else {
                "PUSH"
            },
            scale_font(8.0),
            if active { MINT } else { TEXT },
        );
        if node.button.mode == ButtonMode::Clocked {
            painter.line_segment([map(-3 * GRID, GRID), map(-52, GRID)], outline);
            label(
                painter,
                map(-30, 22),
                Align2::CENTER_CENTER,
                "CLK",
                scale_font(8.0),
                MUTED,
            );
        }
        label(
            painter,
            bbox.center_top() - vec2(0.0, 5.0),
            Align2::CENTER_BOTTOM,
            node.display_label(),
            scale_font(11.0),
            TEXT,
        );
    } else if kind.source() || kind.sink() {
        let tint = signal_color(signal);
        let border = if selected {
            MINT
        } else {
            tint.gamma_multiply(0.65)
        };
        painter.rect(
            bbox,
            6.0,
            gate_fill,
            Stroke::new(1.30, border),
            StrokeKind::Inside,
        );
        let link = if kind.source() { -9 } else { 9 };
        painter.line_segment([map(0, 0), map(link, 0)], Stroke::new(2.0 * z, tint));
        signal_card(painter, bbox, node, signal, tint, z);
    } else if kind.fan_in() || kind == Kind::Not {
        let (Point(x1, y1), Point(x2, y2)) = local_bounds(node);
        let w = (x2 - x1) as f32;
        let center_y = (y1 + y2) as f32 / 2.0;
        let half = (y2 - y1) as f32 / 2.0;
        let coords = |x: f32, y: f32| {
            let x = x1 as f32 + x * w;
            let y = (center_y + half * y) * if node.mirrored { -1.0 } else { 1.0 };
            let offset = match node.rotation {
                1 => vec2(y, -x),
                2 => vec2(-x, -y),
                3 => vec2(-y, x),
                _ => vec2(x, y),
            };
            view.at(node.pos) + offset * z
        };
        let and_shape = matches!(kind, Kind::And | Kind::Nand);
        let tip = coords(if and_shape { 0.93 } else { 1.0 }, 0.0);
        let bubble_radius = 4.2 * z;
        let mut bubble = None;
        let mut points = if kind == Kind::Not {
            vec![coords(0.0, -0.85), coords(1.0, 0.0), coords(0.0, 0.85)]
        } else if and_shape {
            let mut path = vec![coords(0.0, -1.0), coords(0.47, -1.0)];
            for i in 1..=20 {
                let a = std::f32::consts::PI * (i as f32 / 20.0 - 0.5);
                path.push(coords(0.47 + 0.46 * a.cos(), a.sin()));
            }
            path.push(coords(0.0, 1.0));
            path
        } else {
            let mut path = Vec::new();
            for i in 0..=20 {
                let t = i as f32 / 20.0;
                path.push(coords(t, -1.0 + t.powf(2.25)));
            }
            for i in (0..20).rev() {
                let t = i as f32 / 20.0;
                path.push(coords(t, 1.0 - t.powf(2.25)));
            }
            for i in 1..20 {
                let t = 1.0 - i as f32 / 10.0;
                path.push(coords(0.23 * (1.0 - t * t), t));
            }
            path
        };
        if matches!(kind, Kind::Xor | Kind::Xnor) {
            let wing = (0..=20)
                .map(|i| {
                    let t = 1.0 - i as f32 / 10.0;
                    coords(0.23 * (1.0 - t * t) - 0.15, t)
                })
                .collect();
            painter.add(Shape::line(wing, outline));
        }
        for pin in node.pins() {
            let Point(x, y) = pin.offset;
            if pin.output {
                let terminal = map(x, y);
                let start = if kind.inverted() {
                    let direction = (terminal - tip).normalized();
                    bubble = Some(tip + direction * bubble_radius);
                    tip + direction * (2.0 * bubble_radius)
                } else {
                    tip
                };
                painter.line_segment([start, terminal], outline);
                continue;
            }
            let end = if and_shape || kind == Kind::Not {
                x1
            } else {
                let normalized = (y as f32 - center_y) / half;
                x1 + ((1.0 - normalized * normalized) * w * 0.23) as i32
            };
            if x < 0 {
                let center = -6;
                painter.line_segment([map(x, y), map(center - 4, y)], outline);
                painter.circle(map(center, y), 4.0 * z, gate_fill, outline);
                painter.line_segment([map(center + 4, y), map(end, y)], outline);
            } else {
                painter.line_segment([map(x, y), map(end, y)], outline);
            }
        }
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(coords(0.43, 0.0), gate_fill);
        for point in &points {
            mesh.colored_vertex(*point, gate_fill);
        }
        for i in 0..points.len() as u32 {
            mesh.add_triangle(0, 1 + i, 1 + (i + 1) % points.len() as u32);
        }
        painter.add(Shape::mesh(mesh));
        points.push(points[0]);
        painter.add(Shape::line(points, outline));
        if let Some(bubble) = bubble {
            painter.circle(
                bubble,
                bubble_radius,
                BG,
                Stroke::new(outline.width.min(1.45 * z), outline.color),
            );
        }
        let name = if node.label.is_empty() {
            kind.name()
        } else {
            &node.label
        };
        label(
            painter,
            pos2(bbox.center().x, bbox.top() - 8.0 * z),
            Align2::CENTER_BOTTOM,
            name,
            scale_font(11.0),
            TEXT,
        );
    } else if let Some(splitter) = &node.splitter {
        let tint = if splitter.ports.is_ok() {
            color
        } else {
            ORANGE
        };
        painter.rect(
            bbox,
            3.0,
            gate_fill,
            Stroke::new(1.5, tint),
            StrokeKind::Inside,
        );
        let caption = if node.label.is_empty() {
            "BUS"
        } else {
            &node.label
        };
        label(
            painter,
            bbox.center_top() - vec2(0.0, 5.0),
            Align2::CENTER_BOTTOM,
            caption,
            scale_font(11.0),
            tint,
        );
        for pin in node.pins() {
            let Point(x, y) = pin.offset;
            painter.line_segment(
                [map(x, y), map(if pin.output { 15 } else { 5 }, y)],
                outline,
            );
        }
    } else if kind == Kind::Buffer {
        painter.line_segment([map(0, 0), map(6, 0)], outline);
        painter.line_segment([map(31, 0), map(40, 0)], outline);
        painter.add(Shape::convex_polygon(
            vec![map(6, -16), map(31, 0), map(6, 16)],
            gate_fill,
            outline,
        ));
        if !node.label.is_empty() {
            label(
                painter,
                bbox.center_top() - vec2(0.0, 4.0),
                Align2::CENTER_BOTTOM,
                &node.label,
                scale_font(11.0),
                TEXT,
            );
        }
    } else if kind == Kind::Driver {
        let pins = node.pins();
        let select_y = pins[1].offset.1;
        painter.line_segment([map(-GRID, 0), map(-12, 0)], outline);
        painter.line_segment([map(12, 0), map(pins[2].offset.0, 0)], outline);
        let stem_end = select_y.signum() * 6;
        painter.line_segment([map(0, select_y), map(0, stem_end)], outline);
        painter.add(egui::Shape::convex_polygon(
            vec![map(-12, -10), map(12, 0), map(-12, 10)],
            gate_fill,
            outline,
        ));
        if node.active_low_driver() {
            painter.circle(map(0, stem_end), 2.6 * z, gate_fill, outline);
        }
        if node.invert_output {
            painter.circle(map(17, 0), 3.2 * z, gate_fill, outline);
        }
        if !node.label.is_empty() {
            label(
                painter,
                bbox.center_top() - vec2(0.0, 5.0),
                Align2::CENTER_BOTTOM,
                &node.label,
                scale_font(11.0),
                TEXT,
            );
        }
    } else if Kind::ADVANCED.contains(&kind) {
        let caption = match kind {
            Kind::Mux => "MUX",
            Kind::Demux => "DEMUX",
            Kind::Decoder => "DECODE",
            Kind::Add => "ADD",
            Kind::Negate => "NEG",
            Kind::BitCount => "BIT COUNT",
            Kind::BitExtend => "SIGN EXTEND",
            Kind::BitSelect => "BIT SELECT",
            Kind::Shift => "SHIFT",
            Kind::Subtract => "SUB",
            Kind::Multiply => {
                if node.signed {
                    "SIGNED ×"
                } else {
                    "MULTIPLY"
                }
            }
            Kind::Compare => {
                if node.signed {
                    "SIGNED CMP"
                } else {
                    "COMPARE"
                }
            }
            Kind::Counter => "COUNTER",
            Kind::CounterPreset => "PRESET COUNTER",
            Kind::Rom => "ROM",
            Kind::RomDual => "DUAL ROM",
            Kind::LookupTable => "LUT",
            Kind::RamBlock => "BLOCK RAM",
            Kind::Eeprom => "EEPROM",
            Kind::RamAsync => "ASYNC RAM",
            Kind::RamDualAccess => "DUAL READ RAM",
            Kind::RamDual | Kind::RamSingle | Kind::RamSelected => "RAM",
            Kind::Prng => "PRNG",
            Kind::PropagationDelay => "DELAY",
            Kind::SrFlipFlop => "SR FF",
            Kind::JkAsync => "JK FF · S/R",
            Kind::PriorityEncoder | Kind::PinPriorityEncoder => "PRIORITY ENCODER",
            Kind::Divide | Kind::DigitalDivide => "DIVIDER",
            Kind::SdCard => "SD CARD",
            Kind::Mos6502 => "MOS 6502",
            Kind::Register => "REG",
            Kind::DelayedBuffer => "DELAY",
            Kind::ShiftRegister => "SHIFT REG",
            Kind::RegisterBank => "REGISTER BANK",
            Kind::Sram => "SRAM",
            Kind::DLatch => "D LATCH",
            Kind::SrLatch => "SR LATCH",
            Kind::JkFlipFlop => "JK FF",
            Kind::TFlipFlop => "T FF",
            _ => "D FF",
        };
        let (Point(left, top), Point(right, bottom)) = local_bounds(node);
        if kind == Kind::SdCard {
            let rim = [
                (left + 3, top),
                (right - 15, top),
                (right, top + 15),
                (right, bottom - 3),
                (right - 3, bottom),
                (left + 3, bottom),
                (left, bottom - 3),
                (left, top + 3),
            ];
            painter.add(Shape::convex_polygon(
                rim.map(|(x, y)| map(x, y)).to_vec(),
                gate_fill,
                outline,
            ));
            if z >= 0.55 {
                let contact =
                    Stroke::new((1.4 * z).clamp(1.0, 3.5), Color32::from_rgb(168, 143, 98));
                for x in [35, 43, 51, 59, 67] {
                    painter.line_segment([map(x, top + 5), map(x, top + 11)], contact);
                }
            }
        } else {
            painter.rect(bbox, 4.0, gate_fill, outline, StrokeKind::Inside);
        }
        let display_name = if node.label.is_empty() {
            caption
        } else {
            &node.label
        };
        let configured = node.pin_layout_columns().is_some();
        let (caption_pos, caption_align) = if kind == Kind::Decoder && !configured {
            let align = match node.rotation {
                1 => Align2::CENTER_TOP,
                2 => Align2::LEFT_CENTER,
                3 => Align2::CENTER_BOTTOM,
                _ => Align2::RIGHT_CENTER,
            };
            (map(0, (node.channel_count() - 1) * GRID / 2), align)
        } else {
            (bbox.center_top() - vec2(0.0, 5.0), Align2::CENTER_BOTTOM)
        };
        label(
            painter,
            caption_pos,
            caption_align,
            display_name,
            scale_font(11.0),
            TEXT,
        );
        let inverted_inputs = if kind.inverted_pin_names().is_empty() {
            Vec::new()
        } else {
            node.schematic_pins()
        };
        for (index, pin) in node.pins().into_iter().enumerate() {
            let Point(x, y) = pin.offset;
            if !configured && kind.has_selector() && pin.name == "Select" {
                continue;
            }
            if !configured && kind == Kind::BitSelect && pin.name == "Select" {
                painter.line_segment([map(x, y), map(x, y.signum() * 10)], outline);
                continue;
            }
            let inner_x = x.clamp(left, right);
            painter.line_segment([map(x, y), map(inner_x, y)], outline);
            if inverted_inputs
                .get(index)
                .is_some_and(|pin| pin.offset.0 < 0)
            {
                let bubble = if configured { (x + inner_x) / 2 } else { -4 };
                painter.circle(map(bubble, y), 3.3 * z, gate_fill, outline);
            }
            let caption = match pin.name {
                "Data in" => "D",
                "Write enable" => "WE",
                "Write address" => "W",
                "Read address A" => "A",
                "Read address B" => "B",
                "Data A" => "DA",
                "Data B" => "DB",
                "Serial in" => "In",
                "Carry in" => "Ci",
                "Carry out" => "Co",
                "Borrow in" => "Bi",
                "Borrow out" => "Bo",
                "Difference" => "D",
                "Sum" => "S",
                "Clock" | "C" => ">",
                "Enable" => "En",
                "Overflow" => "Ov",
                "Clear" => "Clr",
                "Set" => "S",
                "Count" => "Q",
                "Product" => "P",
                "Address" => "A",
                "Select" => "Sel",
                "Data" if pin.output => "D",
                name => name,
            };
            if z >= 0.7 && (configured || !kind.has_selector() || pin.channel.is_some()) {
                let caption = pin
                    .channel
                    .map_or_else(|| caption.to_owned(), |c| c.to_string());
                side_pin_caption(
                    painter,
                    view,
                    node,
                    pin.offset,
                    (left, right),
                    &caption,
                    FontId::monospace(scale_font(7.0)),
                );
            }
        }
    } else if kind == Kind::Rectangle {
        let rgba = |[r, g, b, a]: [u8; 4]| Color32::from_rgba_unmultiplied(r, g, b, a);
        painter.rect(
            bbox,
            5.0,
            rgba(node.rectangle.fill),
            Stroke::new(
                f32::from(node.rectangle.stroke_width) * z,
                node.rectangle.stroke.map_or(BORDER, rgba),
            ),
            StrokeKind::Inside,
        );
        if !node.label.is_empty() && node.label != "-" {
            label(
                painter,
                bbox.left_top() + vec2(9.0, -4.0),
                Align2::LEFT_BOTTOM,
                &node.label,
                scale_font(11.0),
                MUTED,
            );
        }
    } else {
        let tint = if kind == Kind::Other { ORANGE } else { MUTED };
        if kind != Kind::Note {
            painter.rect(
                bbox,
                5.0,
                gate_fill,
                Stroke::new(1.0, tint.gamma_multiply(0.6)),
                StrokeKind::Inside,
            );
        }
        label(
            painter,
            bbox.left_center() + vec2(7.0, 0.0),
            Align2::LEFT_CENTER,
            node.display_label(),
            scale_font(11.0),
            tint,
        );
    }
    for pin in node.pins() {
        let point = node.transform(pin.offset);
        let tint = if ghost {
            MINT
        } else {
            signal_color(pin_signal(point))
        };
        if (kind.has_selector() || kind == Kind::BitSelect) && pin.name == "Select" {
            let r = (3.4 * z).clamp(3.0, 6.5);
            let center = view.at(point);
            painter.add(Shape::convex_polygon(
                vec![
                    center + vec2(0.0, -r),
                    center + vec2(r, 0.0),
                    center + vec2(0.0, r),
                    center + vec2(-r, 0.0),
                ],
                BG,
                Stroke::new(1.45, tint),
            ));
            continue;
        }
        let (radius, stroke_width) = if pin.output && kind.inverted() {
            // Keep the connection marker clear of the inversion bubble when zoomed out.
            ((3.0 * z).min(6.0), (1.45 * z).min(1.45))
        } else {
            ((3.0 * z).clamp(2.5, 6.0), 1.45)
        };
        painter.circle(view.at(point), radius, BG, Stroke::new(stroke_width, tint));
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum CanvasBackground {
    #[default]
    Dotted,
    Grid,
    None,
}

impl CanvasBackground {
    pub const OPTIONS: [(Self, &'static str); 3] = [
        (Self::Dotted, "Dotted"),
        (Self::Grid, "Grid"),
        (Self::None, "None"),
    ];
}

pub fn canvas_background(painter: &Painter, rect: Rect, view: &View, background: CanvasBackground) {
    painter.rect_filled(rect, 0.0, BG);
    if background == CanvasBackground::None {
        return;
    }
    let mut stride = GRID as f32 * view.zoom;
    while stride < 16.0 {
        stride *= 2.0;
    }
    let start = rect.min
        + vec2(
            (view.origin.x - rect.min.x).rem_euclid(stride),
            (view.origin.y - rect.min.y).rem_euclid(stride),
        );
    if background == CanvasBackground::Grid {
        let line = Stroke::new(1.0, Color32::from_rgb(28, 39, 54));
        let mut x = start.x;
        while x < rect.right() {
            painter.vline(x, rect.y_range(), line);
            x += stride;
        }
        let mut y = start.y;
        while y < rect.bottom() {
            painter.hline(rect.x_range(), y, line);
            y += stride;
        }
        return;
    }
    let dot = Color32::from_rgb(42, 55, 74);
    let mut y = start.y;
    while y < rect.bottom() {
        let mut x = start.x;
        while x < rect.right() {
            painter.circle_filled(pos2(x, y), 1.05, dot);
            x += stride;
        }
        y += stride;
    }
}

#[derive(Clone, Copy)]
pub enum Icon {
    New,
    Open,
    Save,
    Arrow,
    Wire,
    Hand,
    Undo,
    Redo,
    Rotate,
    Delete,
    Play,
    Pause,
    Step,
    Reset,
    Table,
    Scope,
    Sliders,
    Clock,
    Search,
    Chip,
    Fit,
    Next,
    Close,
    Ruler,
    Dock,
    Undock,
    Speaker,
    Minus,
    Plus,
    More,
}

pub fn icon(p: &Painter, center: Pos2, size: f32, color: Color32, icon: Icon) {
    let v = |x: f32, y: f32| center + size * vec2(x, y);
    let stroke = Stroke::new((size * 0.085).clamp(1.15, 2.3), color);
    let line = |points: &[(f32, f32)]| {
        p.add(Shape::line(
            points.iter().map(|&(x, y)| v(x, y)).collect(),
            stroke,
        ));
    };
    let rectangle = |a: (f32, f32), b: (f32, f32)| {
        p.rect_stroke(
            Rect::from_two_pos(v(a.0, a.1), v(b.0, b.1)),
            1.6,
            stroke,
            StrokeKind::Middle,
        );
    };
    let dot = |x, y| {
        p.circle(v(x, y), size * 0.10, BG, stroke);
    };
    use Icon::*;
    match icon {
        New => {
            line(&[
                (-0.30, 0.43),
                (-0.30, -0.42),
                (0.11, -0.42),
                (0.34, -0.19),
                (0.34, 0.43),
                (-0.30, 0.43),
            ]);
            line(&[(0.11, -0.42), (0.11, -0.19), (0.34, -0.19)]);
        }
        Open => line(&[
            (-0.43, 0.33),
            (-0.43, -0.31),
            (-0.12, -0.31),
            (0.02, -0.18),
            (0.38, -0.18),
            (0.38, -0.05),
            (0.49, -0.05),
            (0.29, 0.33),
            (-0.43, 0.33),
            (-0.22, -0.05),
            (0.38, -0.05),
        ]),
        Save => {
            line(&[
                (-0.39, -0.39),
                (0.22, -0.39),
                (0.39, -0.23),
                (0.39, 0.39),
                (-0.39, 0.39),
                (-0.39, -0.39),
            ]);
            rectangle((-0.20, 0.07), (0.20, 0.39));
            line(&[(-0.19, -0.39), (-0.19, -0.13), (0.17, -0.13), (0.17, -0.39)]);
        }
        Arrow => line(&[
            (-0.30, -0.42),
            (0.35, 0.10),
            (0.06, 0.12),
            (0.16, 0.41),
            (-0.02, 0.46),
            (-0.14, 0.17),
            (-0.33, 0.33),
            (-0.30, -0.42),
        ]),
        Wire => {
            line(&[(-0.35, 0.28), (-0.08, 0.28), (-0.08, -0.26), (0.35, -0.26)]);
            dot(-0.35, 0.28);
            dot(0.35, -0.26);
        }
        Hand => line(&[
            (-0.17, 0.40),
            (-0.39, 0.02),
            (-0.31, -0.08),
            (-0.12, 0.10),
            (-0.12, -0.40),
            (0.02, -0.40),
            (0.02, -0.12),
            (0.27, -0.12),
            (0.38, -0.01),
            (0.33, 0.25),
            (0.21, 0.40),
            (-0.17, 0.40),
        ]),
        Undo | Redo => {
            let x = if matches!(icon, Undo) { 1.0 } else { -1.0 };
            line(&[
                (-0.40 * x, -0.12),
                (0.10 * x, -0.12),
                (0.29 * x, -0.02),
                (0.35 * x, 0.14),
                (0.28 * x, 0.29),
                (0.12 * x, 0.36),
            ]);
            line(&[(-0.16 * x, -0.36), (-0.40 * x, -0.12), (-0.16 * x, 0.12)]);
        }
        Rotate => {
            line(&[
                (-0.13, -0.02),
                (0.08, -0.23),
                (0.29, -0.02),
                (0.08, 0.19),
                (-0.13, -0.02),
            ]);
            line(&[(-0.47, 0.10), (-0.40, -0.20), (-0.22, -0.36), (0.03, -0.42)]);
            line(&[(-0.45, -0.13), (-0.47, 0.12), (-0.22, 0.05)]);
        }
        Reset => {
            let arc: Vec<_> = (0..=20)
                .map(|i| {
                    let a = -2.55 + i as f32 * 4.9 / 20.0;
                    (a.cos() * 0.35, a.sin() * 0.35)
                })
                .collect();
            line(&arc);
            let (x, y) = arc[0];
            line(&[(x, y - 0.22), (x, y), (x + 0.23, y)]);
        }
        Delete => {
            line(&[(-0.42, -0.28), (0.42, -0.28)]);
            line(&[(-0.15, -0.29), (-0.11, -0.40), (0.11, -0.40), (0.15, -0.29)]);
            line(&[(-0.31, -0.26), (-0.25, 0.40), (0.25, 0.40), (0.31, -0.26)]);
            line(&[(-0.09, -0.10), (-0.07, 0.23)]);
            line(&[(0.09, -0.10), (0.07, 0.23)]);
        }
        Play | Step => {
            let shift = if matches!(icon, Step) { -0.10 } else { 0.0 };
            p.add(Shape::convex_polygon(
                vec![
                    v(-0.26 + shift, -0.37),
                    v(0.34 + shift, 0.0),
                    v(-0.26 + shift, 0.37),
                ],
                color,
                Stroke::NONE,
            ));
            if matches!(icon, Step) {
                line(&[(0.38, -0.34), (0.38, 0.34)]);
            }
        }
        Pause => {
            line(&[(-0.16, -0.33), (-0.16, 0.33)]);
            line(&[(0.16, -0.33), (0.16, 0.33)]);
        }
        Table => {
            rectangle((-0.40, -0.34), (0.40, 0.34));
            line(&[(-0.40, -0.10), (0.40, -0.10)]);
            line(&[(-0.40, 0.12), (0.40, 0.12)]);
            line(&[(-0.13, -0.34), (-0.13, 0.34)]);
            line(&[(0.13, -0.34), (0.13, 0.34)]);
        }
        Sliders => {
            for (y, x) in [(-0.28, -0.13), (0.0, 0.17), (0.28, -0.07)] {
                line(&[(-0.42, y), (0.42, y)]);
                dot(x, y);
            }
        }
        Clock => {
            p.circle_stroke(center, size * 0.41, stroke);
            line(&[(0.0, -0.25), (0.0, 0.0), (0.19, 0.10)]);
        }
        Scope => line(&[
            (-0.43, 0.23),
            (-0.23, 0.23),
            (-0.23, -0.23),
            (0.07, -0.23),
            (0.07, 0.23),
            (0.29, 0.23),
            (0.29, -0.23),
            (0.43, -0.23),
        ]),
        Search => {
            p.circle_stroke(v(-0.08, -0.08), size * 0.25, stroke);
            line(&[(0.10, 0.10), (0.34, 0.34)]);
        }
        Fit => {
            for (x, y) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
                line(&[
                    (x * 0.20, y * 0.39),
                    (x * 0.39, y * 0.39),
                    (x * 0.39, y * 0.20),
                ]);
            }
        }
        Next => line(&[(-0.16, -0.33), (0.16, 0.0), (-0.16, 0.33)]),
        Close => {
            line(&[(-0.30, -0.30), (0.30, 0.30)]);
            line(&[(0.30, -0.30), (-0.30, 0.30)]);
        }
        Speaker => {
            line(&[
                (-0.46, -0.15),
                (-0.28, -0.15),
                (-0.06, -0.35),
                (-0.06, 0.35),
                (-0.28, 0.15),
                (-0.46, 0.15),
                (-0.46, -0.15),
            ]);
            line(&[
                (0.10, -0.18),
                (0.21, -0.10),
                (0.24, 0.0),
                (0.21, 0.10),
                (0.10, 0.18),
            ]);
            line(&[
                (0.22, -0.35),
                (0.38, -0.24),
                (0.46, -0.09),
                (0.46, 0.09),
                (0.38, 0.24),
                (0.22, 0.35),
            ]);
        }
        Chip => {
            rectangle((-0.25, -0.37), (0.25, 0.37));
            for y in [-0.24, 0.0, 0.24] {
                line(&[(-0.45, y), (-0.25, y)]);
                line(&[(0.25, y), (0.45, y)]);
            }
        }
        Ruler => {
            rectangle((-0.43, -0.23), (0.43, 0.23));
            for (x, y) in [(-0.22, -0.03), (0.0, 0.07), (0.22, -0.03)] {
                line(&[(x, -0.23), (x, y)]);
            }
        }
        Dock => {
            rectangle((-0.43, -0.36), (0.43, 0.36));
            line(&[(-0.43, 0.13), (0.43, 0.13)]);
            line(&[(0.0, -0.24), (0.0, 0.02)]);
            line(&[(-0.12, -0.09), (0.0, 0.03), (0.12, -0.09)]);
        }
        Undock => {
            line(&[(0.02, -0.34), (-0.41, -0.34), (-0.41, 0.36), (0.31, 0.36), (0.31, -0.06)]);
            line(&[(0.0, 0.07), (0.39, -0.35)]);
            line(&[(0.14, -0.35), (0.39, -0.35), (0.39, -0.10)]);
        }
        More => {
            for x in [-0.25, 0.0, 0.25] {
                p.circle_filled(v(x, 0.0), size * 0.085, color);
            }
        }
        Minus | Plus => {
            line(&[(-0.35, 0.0), (0.35, 0.0)]);
            if matches!(icon, Plus) {
                line(&[(0.0, -0.35), (0.0, 0.35)]);
            }
        }
    }
}

fn segment_art(painter: &Painter, node: &Node, view: &View, bits: u16, dot: bool, on: Color32) {
    let (Point(left, top), Point(right, bottom)) = local_bounds(node);
    let scale = node.display.scale();
    let off = Color32::from_rgb(29, 35, 49);
    let project = |p: Pos2| {
        view.at(node.transform(Point(
            (left as f32 + p.x * (right - left) as f32).round() as i32,
            (top as f32 + p.y * (bottom - top) as f32).round() as i32,
        )))
    };
    let seven = SEVEN_SEGMENTS;
    let sixteen = [
        ((0.22, 0.10), (0.45, 0.10)),
        ((0.53, 0.10), (0.76, 0.10)),
        ((0.82, 0.14), (0.82, 0.46)),
        ((0.82, 0.54), (0.82, 0.86)),
        ((0.53, 0.90), (0.76, 0.90)),
        ((0.22, 0.90), (0.45, 0.90)),
        ((0.16, 0.54), (0.16, 0.86)),
        ((0.16, 0.14), (0.16, 0.46)),
        ((0.22, 0.50), (0.45, 0.50)),
        ((0.53, 0.50), (0.76, 0.50)),
        ((0.26, 0.17), (0.40, 0.44)),
        ((0.49, 0.14), (0.49, 0.46)),
        ((0.72, 0.17), (0.58, 0.44)),
        ((0.58, 0.56), (0.72, 0.83)),
        ((0.49, 0.54), (0.49, 0.86)),
        ((0.40, 0.56), (0.26, 0.83)),
    ];
    let strips = if node.kind == Kind::SixteenSegment {
        sixteen.as_slice()
    } else {
        seven.as_slice()
    };
    for (i, &((x0, y0), (x1, y1))) in strips.iter().enumerate() {
        let a = project(pos2(x0, y0));
        let b = project(pos2(x1, y1));
        let along = (b - a).normalized() * (3.0 * scale * view.zoom).max(1.0);
        let across = vec2(-along.y, along.x);
        let fill = if bits & (1 << i) != 0 { on } else { off };
        let polygon = vec![
            a,
            a + along + across,
            b - along + across,
            b,
            b - along - across,
            a + along - across,
        ];
        painter.add(Shape::convex_polygon(polygon, fill, Stroke::NONE));
    }
    if node.kind != Kind::SevenSegment || node.display.decimal_point {
        painter.circle_filled(
            project(pos2(0.91, 0.90)),
            (3.1 * scale * view.zoom).max(1.0),
            if dot { on } else { off },
        );
    }
}

pub fn component_icon(p: &Painter, center: Pos2, kind: Kind, color: Color32) {
    let s = Stroke::new(1.2, color);
    let at = |x, y| center + vec2(x, y);
    let line = |points: &[(f32, f32)]| {
        p.add(Shape::line(
            points.iter().map(|&(x, y)| at(x, y)).collect(),
            s,
        ));
    };
    match kind {
        Kind::Analog(part) => library_icons::analog(p, center, part, color),
        Kind::Clock => icon(p, center, 18.0, color, Icon::Scope),
        Kind::ResetButton => icon(p, center, 18.0, color, Icon::Reset),
        Kind::Button => {
            p.rect_stroke(
                Rect::from_center_size(center, vec2(17.0, 12.0)),
                2.0,
                s,
                StrokeKind::Inside,
            );
            p.circle_stroke(center, 3.1, s);
        }
        Kind::Input | Kind::Output => {
            p.rect_stroke(
                Rect::from_center_size(center, vec2(13.0, 10.0)),
                2.0,
                s,
                StrokeKind::Middle,
            );
            let direction = if kind == Kind::Input { 1.0 } else { -1.0 };
            line(&[(6.5 * direction, 0.0), (9.0 * direction, 0.0)]);
            p.circle_filled(center, 1.7, color);
        }
        Kind::PullUp | Kind::PullDown => {
            let pin_y = if kind == Kind::PullUp { 9.0 } else { -9.0 };
            pull_symbol(
                p,
                kind,
                |x, y| at(x as f32 * 0.55, pin_y + y as f32 * 0.34),
                s,
            );
        }
        Kind::Buffer => line(&[(-6., -6.), (6., 0.), (-6., 6.), (-6., -6.)]),
        Kind::DelayedBuffer => {
            line(&[(-5., -7.), (7., -2.), (-5., 3.), (-5., -7.)]);
            line(&[(-8., 7.), (-5., 7.), (-5., 4.), (-2., 4.)]);
        }
        Kind::Ground => {
            line(&[(0., -7.), (0., 0.)]);
            for (y, width) in [(0., 6.), (3., 4.), (6., 2.)] {
                line(&[(-width, y), (width, y)]);
            }
        }
        Kind::Power => {
            line(&[(0., 7.), (0., -6.)]);
            line(&[(-5., -1.), (0., -6.), (5., -1.)]);
        }
        Kind::DipSwitch | Kind::LedArray => {
            p.rect_stroke(
                Rect::from_center_size(center, vec2(18., 13.)),
                2.,
                s,
                StrokeKind::Middle,
            );
            for (i, x) in [-5.2, 0., 5.2].into_iter().enumerate() {
                if kind == Kind::DipSwitch {
                    line(&[(x, -4.), (x, 4.)]);
                    p.rect_filled(
                        Rect::from_center_size(
                            at(x, if i == 1 { -2. } else { 2. }),
                            vec2(3.5, 3.5),
                        ),
                        0.8,
                        color,
                    );
                } else {
                    p.rect_filled(Rect::from_center_size(at(x, 0.), vec2(3., 7.)), 0.9, color);
                }
            }
        }
        Kind::Speaker => icon(p, center, 18.0, color, Icon::Speaker),
        Kind::Terminal | Kind::Keyboard | Kind::DigitKeypad => {
            let size = match kind {
                Kind::Keyboard => vec2(20., 12.),
                Kind::DigitKeypad => vec2(13., 16.),
                _ => vec2(17., 13.),
            };
            p.rect_stroke(
                Rect::from_center_size(center, size),
                2.0,
                s,
                StrokeKind::Inside,
            );
            match kind {
                Kind::Terminal => {
                    line(&[(-5., -3.), (-1., 0.), (-5., 3.)]);
                    line(&[(1., 3.), (5., 3.)]);
                }
                Kind::Keyboard => {
                    for y in [-2.8, 0.] {
                        for x in [-6., -3., 0., 3., 6.] {
                            p.rect_filled(
                                Rect::from_center_size(at(x, y), vec2(1.7, 1.3)),
                                0.3,
                                color,
                            );
                        }
                    }
                    line(&[(-4., 3.), (4., 3.)]);
                }
                _ => {
                    for y in [-4.8, -1.6, 1.6, 4.8] {
                        for x in [-3.4, 0.0, 3.4] {
                            p.circle_filled(at(x, y), 0.8, color);
                        }
                    }
                }
            }
        }
        Kind::MatrixDisplay => {
            p.rect_stroke(
                Rect::from_center_size(center, vec2(17.0, 14.0)),
                2.0,
                s,
                StrokeKind::Inside,
            );
            for (x, y) in [(-4.0, -3.0), (0.0, 0.0), (4.0, 3.0), (4.0, -3.0)] {
                p.rect_filled(
                    Rect::from_center_size(at(x, y), Vec2::splat(2.2)),
                    0.0,
                    color,
                );
            }
        }
        Kind::RgbLed => {
            for (x, tint) in [(-5.0, Color32::LIGHT_RED), (0.0, MINT), (5.0, BLUE)] {
                p.circle_filled(at(x, 0.0), 3.0, tint);
            }
        }
        Kind::LightBulb => {
            p.circle_stroke(at(0., 0.), 6.0, s);
            line(&[(-4., -4.), (4., 4.)]);
            line(&[(-4., 4.), (4., -4.)]);
        }
        Kind::DiodeForward | Kind::DiodeBackward => {
            let dir = if kind == Kind::DiodeForward {
                1.0
            } else {
                -1.0
            };
            line(&[(-8.0 * dir, 0.), (-4.0 * dir, 0.)]);
            line(&[
                (-4.0 * dir, -5.),
                (-4.0 * dir, 5.),
                (4.0 * dir, 0.),
                (-4.0 * dir, -5.),
            ]);
            line(&[(4.0 * dir, -5.), (4.0 * dir, 5.)]);
            line(&[(4.0 * dir, 0.), (8.0 * dir, 0.)]);
        }
        Kind::Fuse => {
            line(&[(-9., 0.), (9., 0.)]);
            p.rect_stroke(
                Rect::from_two_pos(at(-5., -3.), at(5., 3.)),
                1.0,
                s,
                StrokeKind::Middle,
            );
        }
        Kind::NoConnect => {
            line(&[(-5., -5.), (5., 5.)]);
            line(&[(-5., 5.), (5., -5.)]);
        }
        Kind::PolarityLed => {
            line(&[
                (-9., 0.),
                (-5., 0.),
                (-5., -4.),
                (3., 0.),
                (-5., 4.),
                (-5., 0.),
            ]);
            line(&[(3., -4.), (3., 4.)]);
            line(&[(3., 0.), (9., 0.)]);
            line(&[(1., -5.), (4., -8.)]);
            line(&[(5., -4.), (8., -7.)]);
        }
        Kind::Led => {
            p.circle_stroke(at(-1., 1.), 5.0, s);
            p.circle_filled(at(-1., 1.), 2.1, color);
            line(&[(4., -3.), (7., -6.)]);
            line(&[(6., 0.), (9., -2.)]);
        }
        Kind::Probe => {
            line(&[
                (-8., 6.),
                (-4., 2.),
                (-1., 2.),
                (6., -5.),
                (3., -8.),
                (-4., -1.),
                (-4., 2.),
            ]);
            p.circle_filled(at(-8., 6.), 1.3, color);
        }
        Kind::SevenSegment | Kind::HexDisplay | Kind::SixteenSegment => {
            let segments: &[&[(f32, f32)]] = &[
                &[(-3., -6.), (3., -6.)],
                &[(5., -5.), (5., -1.)],
                &[(5., 1.), (5., 5.)],
                &[(-3., 6.), (3., 6.)],
                &[(-5., 1.), (-5., 5.)],
                &[(-5., -5.), (-5., -1.)],
                &[(-3., 0.), (3., 0.)],
            ];
            for (index, points) in segments.iter().enumerate() {
                if kind != Kind::HexDisplay || index != 3 {
                    line(points);
                }
            }
            if kind == Kind::SixteenSegment {
                line(&[(-3., -4.), (3., 4.)]);
                line(&[(3., -4.), (-3., 4.)]);
            }
            if kind == Kind::HexDisplay {
                p.circle_filled(at(8., 6.), 1.1, color);
            }
        }
        Kind::Mux | Kind::Demux => {
            let direction = if kind == Kind::Mux { 1.0 } else { -1.0 };
            line(&[
                (-6. * direction, -7.),
                (6. * direction, -3.),
                (6. * direction, 3.),
                (-6. * direction, 7.),
                (-6. * direction, -7.),
            ]);
            line(&[(-9. * direction, -4.), (-6. * direction, -4.)]);
            line(&[(-9. * direction, 4.), (-6. * direction, 4.)]);
            line(&[(6. * direction, 0.), (9. * direction, 0.)]);
        }
        Kind::Not => {
            line(&[(-6., -6.), (5., 0.), (-6., 6.), (-6., -6.)]);
            p.circle_stroke(at(7., 0.), 1.8, s);
        }
        Kind::And | Kind::Nand => {
            line(&[
                (-6., -6.),
                (-1., -6.),
                (3., -5.),
                (6., -2.),
                (6., 2.),
                (3., 5.),
                (-1., 6.),
                (-6., 6.),
                (-6., -6.),
            ]);
            if kind.inverted() {
                p.circle_stroke(at(8., 0.), 1.8, s);
            }
        }
        Kind::Or | Kind::Xor | Kind::Nor | Kind::Xnor => {
            line(&[
                (-6., -6.),
                (-1., -6.),
                (3., -4.),
                (6., 0.),
                (3., 4.),
                (-1., 6.),
                (-6., 6.),
                (-4., 2.),
                (-4., -2.),
                (-6., -6.),
            ]);
            if matches!(kind, Kind::Xor | Kind::Xnor) {
                line(&[(-8., -6.), (-6., -2.), (-6., 2.), (-8., 6.)]);
            }
            if kind.inverted() {
                p.circle_stroke(at(8., 0.), 1.8, s);
            }
        }
        Kind::SdCard => {
            line(&[
                (-5.0, -8.0),
                (2.0, -8.0),
                (6.0, -4.0),
                (6.0, 7.0),
                (-5.0, 7.0),
                (-5.0, -8.0),
            ]);
            for x in [-2.0, 0.0, 2.0] {
                line(&[(x, -5.0), (x, -2.0)]);
            }
        }
        Kind::Splitter => {
            line(&[(-10., 0.), (-4., 0.), (3., -6.), (9., -6.)]);
            line(&[(-4., 0.), (9., 0.)]);
            line(&[(-4., 0.), (3., 6.), (9., 6.)]);
        }
        Kind::Tunnel => {
            line(&[(-10., 0.), (-5., 0.)]);
            line(&[
                (-5., -5.),
                (2., -5.),
                (8., 0.),
                (2., 5.),
                (-5., 5.),
                (-5., -5.),
            ]);
        }
        Kind::Driver => {
            line(&[(-6., -6.), (7., 0.), (-6., 6.), (-6., -6.)]);
            line(&[(-1., 8.), (-1., 4.)]);
        }
        Kind::Subcircuit => {
            p.rect_stroke(
                Rect::from_center_size(center, vec2(13., 15.)),
                2.,
                s,
                StrokeKind::Inside,
            );
            for y in [-4., 0., 4.] {
                line(&[(-10., y), (-6., y)]);
                line(&[(6., y), (10., y)]);
            }
            line(&[(-2., -6.), (0., -4.), (2., -6.)]);
        }
        Kind::Note => {
            line(&[
                (-6., -7.),
                (1., -7.),
                (6., -2.),
                (6., 7.),
                (-6., 7.),
                (-6., -7.),
            ]);
            line(&[(1., -7.), (1., -2.), (6., -2.)]);
            line(&[(-3., 0.), (3., 0.)]);
            line(&[(-3., 3.), (3., 3.)]);
        }
        Kind::Rectangle => {
            p.rect_stroke(
                Rect::from_center_size(center, vec2(16., 11.)),
                0.,
                s,
                StrokeKind::Inside,
            );
            for (x, y) in [(-8., -5.5), (8., 5.5)] {
                p.rect_filled(
                    Rect::from_center_size(at(x, y), Vec2::splat(2.7)),
                    0.5,
                    color,
                );
            }
        }
        _ => {
            p.rect_stroke(
                Rect::from_center_size(center, vec2(15.0, 13.0)),
                2.0,
                s,
                StrokeKind::Middle,
            );
            let glyph = match kind {
                Kind::Constant => "01",
                Kind::Dff => "D",
                Kind::DffAsync => "DS",
                Kind::Register => "R",
                Kind::ShiftRegister => "R›",
                Kind::RegisterBank => "RF",
                Kind::PriorityEncoder => "PE",
                Kind::PinPriorityEncoder => "Pn",
                Kind::Divide => "÷",
                Kind::DigitalDivide => "q:r",
                Kind::Sram => "RAM",
                Kind::DLatch => "DL",
                Kind::SrLatch => "SR",
                Kind::JkFlipFlop => "JK",
                Kind::TFlipFlop => "T",
                Kind::Eeprom => "EEP",
                Kind::BusTransceiver => "D↔",
                Kind::PowerCheck => "P✓",
                Kind::ParallelTerminal => "TTY",
                Kind::Add => "+",
                Kind::Subtract => "−",
                Kind::Multiply => "×",
                Kind::Compare => "≷",
                Kind::Negate => "±",
                Kind::BitCount => "Σ",
                Kind::BitExtend => "±8",
                Kind::BitSelect => "[i]",
                Kind::Shift => "≫",
                Kind::Counter => "#",
                Kind::CounterPreset => "#↓",
                Kind::Rom => "ROM",
                Kind::RomDual => "2R",
                Kind::LookupTable => "LUT",
                Kind::StartupReset => "RST",
                Kind::PropagationDelay => "Δt",
                Kind::RamBlock => "BR",
                Kind::RamAsync => "AR",
                Kind::RamDualAccess => "2A",
                Kind::RamDual => "RW",
                Kind::RamSingle => "IO",
                Kind::RamSelected => "CS",
                Kind::Prng => "RNG",
                Kind::SrFlipFlop => "SR↑",
                Kind::JkAsync => "JK+",
                Kind::Mos6502 => "65",
                Kind::Decoder => "1:n",
                Kind::Test => "✓",
                _ => "T",
            };
            let size = if glyph.chars().count() > 2 { 7.0 } else { 9.0 };
            mono(p, center, Align2::CENTER_CENTER, glyph, size, color);
        }
    }
}

pub(crate) fn segment_fraction(point: Pos2, start: Pos2, axis: Vec2) -> f32 {
    let length_sq = axis.length_sq();
    if length_sq == 0.0 {
        0.0
    } else {
        ((point - start).dot(axis) / length_sq).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analog_minimap_uses_symbol_body_while_scene_fit_includes_its_wires() {
        let example = crate::analog::examples::Example::GROUPS
            .iter()
            .flat_map(|(_, group)| *group)
            .find(|example| example.id == "powerfactor1")
            .unwrap();
        let circuit = example.circuit().unwrap();
        let scene = crate::scene::Scene::new(&circuit);
        assert_eq!(scene.parts.len(), 4);
        assert!(scene.wires.len() > 2);
        assert!(scene.bounds.width() > 300.0);
        for (index, part) in scene.parts.iter().enumerate() {
            assert!(part.body.width() <= 40.0);
            assert!(part.body.height() <= 40.0);
            assert!(part.extent.contains_rect(part.body));
            assert!(
                scene.pins(index)
                    .iter()
                    .all(|&(_, point)| part.extent.contains(crate::scene::world_pos(point)))
            );
        }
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

    #[test]
    fn canvas_backgrounds_share_grid_alignment_and_none_stays_plain() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(70.0, 70.0));
        let view = View {
            origin: pos2(7.0, 11.0),
            zoom: 1.0,
        };
        let render = |background| {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                canvas_background(ui.painter(), rect, &view, background);
            });
            output.textures_delta.clear();
            output
                .shapes
                .into_iter()
                .map(|shape| shape.shape)
                .collect::<Vec<_>>()
        };
        let plain = render(CanvasBackground::None);
        assert!(
            matches!(plain.as_slice(), [Shape::Rect(fill)] if fill.rect == rect && fill.fill == BG)
        );
        let dotted = render(CanvasBackground::Dotted);
        assert!(
            dotted
                .iter()
                .any(|shape| matches!(shape, Shape::Circle(dot) if dot.center == view.origin))
        );
        let grid = render(CanvasBackground::Grid);
        for points in [
            [pos2(7.0, 0.0), pos2(7.0, 70.0)],
            [pos2(0.0, 11.0), pos2(70.0, 11.0)],
        ] {
            assert!(grid.iter().any(|shape| matches!(shape, Shape::LineSegment { points: actual, .. } if *actual == points)));
        }
    }

    #[test]
    fn keyboard_pin_captions_fit_inside_the_body_without_overlaps() {
        use crate::terminal::KeyboardMode;
        let ctx = egui::Context::default();
        for mode in [KeyboardMode::Matrix, KeyboardMode::Ps2, KeyboardMode::Uart] {
            let mut keyboard = Node::new(Kind::Keyboard, Point(0, 0), "");
            keyboard.terminal.keyboard_mode = mode;
            for rotation in 0..4 {
                keyboard.rotation = rotation;
                for zoom in [0.55, 1.0, 2.5] {
                    let view = View {
                        origin: pos2(250.0, 250.0),
                        zoom,
                    };
                    let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
                        node(
                            ui.painter(),
                            &view,
                            &keyboard,
                            Signal::Bits(255, 8),
                            false,
                            false,
                            |_| Signal::Bits(255, 8),
                        );
                    });
                    frame.textures_delta.clear();
                    let labels: Vec<_> = frame
                        .shapes
                        .iter()
                        .filter_map(|shape| match &shape.shape {
                            Shape::Text(text) if text.galley.text() != "Full keyboard" => {
                                Some(text.visual_bounding_rect())
                            }
                            _ => None,
                        })
                        .collect();
                    assert_eq!(labels.len(), keyboard.pins().len() + 1);
                    let body = node_rect(&view, &keyboard);
                    for (index, rect) in labels.iter().copied().enumerate() {
                        assert!(
                            body.contains_rect(rect),
                            "{mode:?} rotation {rotation} zoom {zoom}"
                        );
                        assert!(
                            labels[..index].iter().all(|label| !rect.intersects(*label)),
                            "{mode:?} rotation {rotation} zoom {zoom} {labels:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn side_pin_captions_stay_inside_the_body_and_follow_their_pin_rows() {
        let ctx = egui::Context::default();
        use crate::circuit::PinLayout;
        for (kind, layout) in [
            (Kind::Mos6502, PinLayout::Default),
            (Kind::Mos6502, PinLayout::AllRight),
            (Kind::SdCard, PinLayout::Default),
            (Kind::SdCard, PinLayout::Split),
            (Kind::SdCard, PinLayout::AllLeft),
            (Kind::SdCard, PinLayout::AllRight),
            (Kind::RegisterBank, PinLayout::Default),
            (Kind::RegisterBank, PinLayout::AllLeft),
            (Kind::CounterPreset, PinLayout::Default),
            (Kind::Mux, PinLayout::AllLeft),
            (Kind::Terminal, PinLayout::AllRight),
            (Kind::MatrixDisplay, PinLayout::AllRight),
        ] {
            let mut component = Node::new(kind, Point(0, 0), "");
            component.pin_layout = layout;
            let pins = component.pins();
            for rotation in 0..4 {
                component.rotation = rotation;
                for zoom in [0.7, 1.0, 6.0] {
                    let view = View {
                        origin: pos2(100.0, 100.0),
                        zoom,
                    };
                    let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
                        node(
                            ui.painter(),
                            &view,
                            &component,
                            Signal::Z,
                            false,
                            false,
                            |_| Signal::Z,
                        );
                    });
                    frame.textures_delta.clear();
                    let captions: Vec<_> = frame
                        .shapes
                        .iter()
                        .filter_map(|shape| match &shape.shape {
                            Shape::Text(text) if text.fallback_color == MUTED => {
                                Some(text.visual_bounding_rect())
                            }
                            _ => None,
                        })
                        .collect();
                    assert_eq!(captions.len(), pins.len(), "{kind:?}");
                    let body = node_rect(&view, &component);
                    for (index, (rect, pin)) in captions.iter().zip(&pins).enumerate() {
                        assert!(
                            body.shrink(1.0).contains_rect(*rect),
                            "{kind:?} rotation {rotation} zoom {zoom} pin {}",
                            pin.name
                        );
                        let pin_pos = view.at(component.transform(pin.offset));
                        let offset = rect.center() - pin_pos;
                        let row_error = if rotation % 2 == 0 {
                            offset.y
                        } else {
                            offset.x
                        };
                        assert!(
                            row_error.abs() < 2.0 * zoom + 1.0,
                            "{kind:?} pin {} offset {offset:?}",
                            pin.name
                        );
                        assert!(
                            captions[..index]
                                .iter()
                                .all(|other| !rect.intersects(*other)),
                            "{kind:?} rotation {rotation} zoom {zoom} pin {}",
                            pin.name
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn inverted_gate_bubbles_clear_the_output_connection_marker() {
        let ctx = egui::Context::default();
        for kind in [Kind::Nand, Kind::Nor, Kind::Xnor, Kind::Not] {
            let mut gate = Node::new(kind, Point(0, 0), "");
            for (rotation, zoom) in [(0, 2.5), (1, 0.2), (2, 1.0), (3, 0.5)] {
                gate.rotation = rotation;
                let view = View {
                    origin: pos2(250.0, 250.0),
                    zoom,
                };
                let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
                    node(
                        ui.painter(),
                        &view,
                        &gate,
                        Signal::Bits(1, 1),
                        false,
                        false,
                        |_| Signal::Bits(1, 1),
                    );
                });
                frame.textures_delta.clear();
                let output = gate.pins().into_iter().find(|pin| pin.output).unwrap();
                let terminal = view.at(gate.transform(output.offset));
                let circles: Vec<_> = frame
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        Shape::Circle(circle) => Some(circle),
                        _ => None,
                    })
                    .collect();
                let bubble = circles[0];
                let pin = circles.last().unwrap();
                assert_eq!(pin.center, terminal);
                assert!(
                    bubble.center.distance(pin.center)
                        > bubble.radius
                            + pin.radius
                            + (bubble.stroke.width + pin.stroke.width) / 2.0,
                    "{kind:?} at {zoom}×",
                );
            }
        }
    }

    #[test]
    fn pull_resistors_draw_their_schematic_instead_of_a_signal_card() {
        let ctx = egui::Context::default();
        let view = View {
            origin: pos2(80.0, 80.0),
            zoom: 1.0,
        };
        for (kind, terminal) in [(Kind::PullUp, -51), (Kind::PullDown, 44)] {
            let mut resistor = Node::new(kind, Point(0, 0), "");
            for rotation in 0..4 {
                resistor.rotation = rotation;
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    node(
                        ui.painter(),
                        &view,
                        &resistor,
                        Signal::Bits(0, 1),
                        false,
                        false,
                        |_| Signal::Bits(0, 1),
                    );
                });
                output.textures_delta.clear();
                let pin = view.at(resistor.pos);
                let end = view.at(resistor.transform(Point(0, terminal)));
                assert!(output.shapes.iter().any(|shape| matches!(
                    &shape.shape, Shape::Path(path)
                    if path.points.len() == 9 && path.points[0] == pin && path.points[8] == end
                )));
                assert!(
                    !output
                        .shapes
                        .iter()
                        .any(|shape| matches!(&shape.shape, Shape::Rect(_)))
                );
            }
        }
    }

    #[test]
    fn signal_cards_keep_their_geometry_and_align_mixed_formats() {
        for kind in [Kind::Input, Kind::Output] {
            let mut node = Node::new(kind, Point(0, 0), "");
            for rotation in 0..4 {
                node.rotation = rotation;
                let mut narrower = None;
                for (min, max) in [(1, 8), (9, 16), (17, 32), (33, 64)] {
                    node.bits = max;
                    let expected = local_bounds(&node);
                    assert_ne!(narrower, Some(expected));
                    narrower = Some(expected);
                    for bits in min..=max {
                        node.bits = bits;
                        for format in NumberFormat::ALL {
                            node.number_format = format;
                            assert_eq!(local_bounds(&node), expected);
                            assert_eq!(node.pins()[0].offset, Point(0, 0));
                        }
                    }
                }
            }
        }

        let rows = [
            ("DEC", NumberFormat::Decimal, 50, 8),
            ("BIN", NumberFormat::Binary, 12, 4),
            ("HEX", NumberFormat::Hexadecimal, 50, 8),
            ("A", NumberFormat::Hexadecimal, 7, 4),
            ("OCT", NumberFormat::Octal, 50, 8),
        ];
        for (width, zoom) in [(940.0, 0.75), (1352.0, 1.17)] {
            let ctx = egui::Context::default();
            let mut frame = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 450.0))),
                    ..Default::default()
                },
                |ui| {
                    let view = View {
                        origin: pos2(100.0, 100.0),
                        zoom,
                    };
                    for (row, (label, format, value, bits)) in rows.into_iter().enumerate() {
                        let signal = Signal::Bits(value, bits);
                        let mut output = Node::new(Kind::Output, Point(0, row as i32 * 60), label);
                        output.bits = bits;
                        output.number_format = format;
                        node(ui.painter(), &view, &output, signal, false, false, |_| {
                            signal
                        });
                    }
                },
            );
            frame.textures_delta.clear();
            let letters = frame
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    Shape::Text(text) => Some(text),
                    _ => None,
                })
                .collect::<Vec<_>>();
            let mut right = None;
            for (_, format, value, bits) in rows {
                let value = Signal::Bits(value, bits).display_as(format);
                let text = letters
                    .iter()
                    .find(|text| text.galley.text() == value)
                    .unwrap();
                let edge = text.pos.x + text.galley.size().x;
                let reference = *right.get_or_insert(edge);
                assert!((edge - reference).abs() < 0.75);
            }
            let badges: Vec<_> = frame
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    Shape::Rect(rect) if rect.fill == MINT.gamma_multiply(0.19) => Some(rect.rect),
                    _ => None,
                })
                .collect();
            assert_eq!(badges.len(), rows.len());
            assert!((badges[2].width() - badges[3].width()).abs() < 0.75);
        }
    }
}

pub const ELECTRON_SPACING: f32 = 16.0;

pub fn electron_dots(painter: &Painter, [start, end]: [Pos2; 2], phase: f32) {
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
                    line(&[(44., 0.), (51., 0.)]);
                }
                AnalogPart::AcVoltage => line(&[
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
                AnalogPart::SquareVoltage | AnalogPart::PulseVoltage => line(&[
                    (30., 4.),
                    (34., 4.),
                    (34., -4.),
                    (44., -4.),
                    (44., 4.),
                    (50., 4.),
                ]),
                AnalogPart::TriangleVoltage => line(&[(30., 5.), (40., -6.), (50., 5.)]),
                _ => line(&[(30., 5.), (45., -5.), (45., 5.), (50., 2.)]),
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
            line(&[(-5., 13.), (0., 22.), (5., 13.)]);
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
                    line(&[(34., 6.), (40., -6.), (46., 6.)]);
                    line(&[(36., 2.), (44., 2.)]);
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
                _ => line(&[(34., -6.), (40., 6.), (46., -6.)]),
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
                circle(56.5, 0., 2.);
            }
        }
        AnalogPart::NotGate => {
            line(&[(24., -11.), (52., 0.), (24., 11.), (24., -11.)]);
            circle(55., 0., 3.);
        }
        _ => line(&[(24., -11.), (56., 0.), (24., 11.), (24., -11.)]),
    };
}

pub fn analog_node(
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
    let symbol = match part {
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
    };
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
    if part.terminals() == 2 {
        if matches!(part, AnalogPart::Led | AnalogPart::Lamp)
            && let Some(current) = measurement.filter(|current| *current > 0.0001)
        {
            let center = pins[0] + (pins[1] - pins[0]) * 0.5;
            let (glow, color) = if part == AnalogPart::Lamp {
                (
                    (current / node.analog.value()).clamp(0.08, 1.0),
                    Color32::from_rgb(255, 198, 80),
                )
            } else {
                ((current / 0.01).clamp(0.08, 1.0), RED)
            };
            painter.circle_filled(
                center,
                16.0 * view.zoom,
                color.gamma_multiply(glow as f32 * 0.5),
            );
        }
        analog_between(
            painter,
            [pins[0], pins[1]],
            view.zoom,
            stroke,
            [leads[0], leads[1]],
            symbol,
            position != 0,
        );
    } else if part.terminals() == 1 {
        analog_symbol(painter, at, view.zoom, stroke, [leads[0]; 2], part, false);
    } else {
        if symbol.is_chip() {
            let names: Vec<&str> = node.pins().iter().map(|pin| pin.name).collect();
            let body =
                analog_chip_symbol(painter, &pins, view.zoom, stroke, &leads, symbol, &names);
            analog_display(painter, body, view.zoom, node, symbol, position);
        } else {
            analog_multiport(painter, &pins, view.zoom, stroke, &leads, symbol, position);
        }
    }
    for (&pin, lead) in pins.iter().zip(&leads) {
        painter.circle_filled(pin, (2.3 * view.zoom).clamp(1.5, 4.0), lead.stroke.color);
    }
    // A gate's shape and a chip's pin names already show the function.
    let captioned_body = part == AnalogPart::Ground || part.is_gate() || part.is_chip();
    if view.zoom < 0.55 || captioned_body && node.label.is_empty() {
        return;
    }
    let units = match part {
        AnalogPart::Resistor | AnalogPart::Potentiometer => ("Ω", 1.0),
        AnalogPart::Capacitor | AnalogPart::PolarCapacitor => ("F", 1e-6),
        AnalogPart::Inductor => ("H", 1.0),
        AnalogPart::Battery | AnalogPart::Antenna => ("", 0.0),
        part if part.is_voltage_source() || part == AnalogPart::Zener => ("V", 1.0),
        AnalogPart::Current => ("A", 1e-3),
        _ => ("", 0.0),
    };
    let value = if matches!(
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
    };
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
    let caption = match value {
        Some(value) => format!("{name}  {value}"),
        None => name.into_owned(),
    };
    let label_at_side = part == AnalogPart::Ground
        || part.terminals() == 2 && (pins[0].y - pins[1].y).abs() > (pins[0].x - pins[1].x).abs();
    let (position, align) =
        if part.terminals() == 1 && part.is_voltage_source() && !node.rotation.is_multiple_of(2) {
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

fn analog_between(
    painter: &Painter,
    [start, end]: [Pos2; 2],
    zoom: f32,
    stroke: Stroke,
    leads: [AnalogLead; 2],
    part: AnalogPart,
    closed: bool,
) {
    let delta = end - start;
    let half = delta.length() * 0.5;
    let axis = delta.normalized();
    let normal = axis.rot90();
    let scale = zoom.min(half / 40.0);
    let middle = start + delta * 0.5;
    let at = |x: f32, y: f32| {
        let distance = x - 40.0;
        let base = if distance.abs() <= 18.0 {
            distance * scale
        } else {
            distance.signum() * egui::lerp((18.0 * scale)..=half, (distance.abs() - 18.0) / 22.0)
        };
        middle + axis * base + normal * y * scale
    };
    analog_symbol(painter, at, scale, stroke, leads, part, closed);
}

fn switch_contacts(common: Pos2, first: Pos2, last: Pos2) -> (Pos2, impl Fn(Pos2) -> Pos2) {
    let pivot = common.lerp(first.lerp(last, 0.5), 0.35);
    (pivot, move |pin| pin.lerp(pivot, 0.34))
}

struct AmplifierSymbol {
    triangle: [Pos2; 3],
    axis: Vec2,
    inputs: [Pos2; 2],
    mark_scale: f32,
}

impl AmplifierSymbol {
    fn new([negative, positive, output]: [Pos2; 3], zoom: f32) -> Self {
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

    fn draw(&self, painter: &Painter, pins: &[Pos2], stroke: Stroke, leads: &[AnalogLead]) {
        let tip = self.triangle[2];
        for (i, contact) in [self.inputs[0], self.inputs[1], tip]
            .into_iter()
            .enumerate()
        {
            leads[i].draw_route(painter, self.route(pins[i], contact));
        }
        if pins.len() == 5 {
            let base = self.triangle[0].lerp(self.triangle[1], 0.5);
            let normal = self.axis.rot90();
            let length = (tip - base).dot(self.axis);
            for index in 3..5 {
                let pin = pins[index];
                let distance = ((pin - base).dot(self.axis)).clamp(0.0, length);
                let edge = if (pin - base).dot(normal) < 0.0 {
                    self.triangle[0]
                } else {
                    self.triangle[1]
                };
                let contact = edge.lerp(tip, distance / length);
                leads[index].draw_route(painter, self.route(pin, contact));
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
            let horizontal = vec2(half, 0.0);
            painter.line_segment([center - horizontal, center + horizontal], mark_stroke);
            if index == 1 {
                let vertical = vec2(0.0, half);
                painter.line_segment([center - vertical, center + vertical], mark_stroke);
            }
        }
    }
}

fn analog_multiport(
    painter: &Painter,
    pins: &[Pos2],
    zoom: f32,
    stroke: Stroke,
    leads: &[AnalogLead],
    part: AnalogPart,
    position: u64,
) {
    let center = Pos2::ZERO
        + pins
            .iter()
            .fold(Vec2::ZERO, |sum, point| sum + point.to_vec2())
            / pins.len() as f32;
    let size = (zoom * 14.0).clamp(4.0, 38.0);
    if part.transistor() {
        analog_transistor_symbol(painter, pins, zoom, stroke, leads, part);
        return;
    }
    if part == AnalogPart::Relay {
        analog_relay_symbol(painter, pins, zoom, stroke, leads, position);
        return;
    }
    if matches!(part, AnalogPart::Scr | AnalogPart::Triac) {
        analog_thyristor_symbol(painter, pins, zoom, stroke, leads, part == AnalogPart::Triac);
        return;
    }
    if part.is_gate() {
        analog_gate_symbol(painter, pins, zoom, stroke, leads, part);
        return;
    }
    if part == AnalogPart::Potentiometer {
        analog_between(
            painter,
            [pins[0], pins[1]],
            zoom,
            stroke,
            [leads[0], leads[1]],
            part,
            false,
        );
        let middle = pins[0] + (pins[1] - pins[0]) * 0.5;
        let axis = (pins[2] - middle).normalized();
        let contact = middle + axis * (size * 0.45);
        leads[2].draw(painter, [pins[2], contact]);
        for side in [-1.0, 1.0] {
            painter.line_segment(
                [
                    contact,
                    contact + axis * (size * 0.45) + axis.rot90() * (size * 0.30 * side),
                ],
                leads[2].stroke,
            );
        }
        return;
    }
    if matches!(
        part,
        AnalogPart::Spdt | AnalogPart::AnalogSwitchSpdt | AnalogPart::MakeBeforeBreak
    ) {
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
        leads[0].draw(painter, [pins[0], pivot]);
        for i in 1..last {
            let contact = contact_at(pins[i]);
            leads[i].draw(painter, [pins[i], contact]);
            painter.circle(contact, zoom.clamp(1.5, 4.0), BG, leads[i].stroke);
            if part == AnalogPart::MakeBeforeBreak && position % 2 == 1 {
                painter.line_segment([pivot, contact], leads[0].stroke);
            } else if (i - 1) as u64 == contact_index {
                lever = contact;
            }
        }
        if part != AnalogPart::MakeBeforeBreak || position.is_multiple_of(2) {
            painter.line_segment([pivot, lever], leads[0].stroke);
        }
        painter.circle(pivot, zoom.clamp(1.5, 4.0), BG, leads[0].stroke);
        if part == AnalogPart::AnalogSwitchSpdt {
            leads[3].draw(painter, [pins[3], pivot + axis * (size * 0.4)]);
        }
        return;
    }
    if matches!(
        part,
        AnalogPart::OpAmp | AnalogPart::ConfigurableOpAmp | AnalogPart::Comparator
    ) {
        AmplifierSymbol::new([pins[0], pins[1], pins[2]], zoom).draw(painter, pins, stroke, leads);
        return;
    }
    let body = Rect::from_center_size(center, vec2(size * 2.55, size * 1.6));
    for (pin, lead) in pins.iter().zip(leads) {
        let ray = *pin - center;
        let t =
            ((body.width() * 0.5 / ray.x.abs()).min(body.height() * 0.5 / ray.y.abs())).min(1.0);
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

/// Draws an AND, OR or XOR body between the input pins and the output pin,
/// with a bubble on an inverting output.
fn analog_gate_symbol(
    painter: &Painter,
    pins: &[Pos2],
    zoom: f32,
    outline: Stroke,
    leads: &[AnalogLead],
    part: AnalogPart,
) {
    let (inputs, output) = (&pins[..pins.len() - 1], pins[pins.len() - 1]);
    let entry = Pos2::ZERO
        + inputs
            .iter()
            .fold(Vec2::ZERO, |sum, pin| sum + pin.to_vec2())
            / inputs.len() as f32;
    let span = output - entry;
    let length = span.length();
    if length < 1.0 {
        return;
    }
    let axis = span / length;
    let across = axis.rot90();
    let reach = inputs
        .iter()
        .map(|pin| (*pin - entry).dot(across).abs())
        .fold(0.0, f32::max);
    let half = reach + 7.0 * zoom;
    let width = (length * 0.5).min(half * 1.6);
    let centre = entry + span * 0.5;
    // `x` runs from 0 at the back of the body to 1 at its tip, `y` from −1 to 1.
    let point = |x: f32, y: f32| centre + axis * ((x - 0.5) * width) + across * (y * half);
    let and_shape = matches!(part, AnalogPart::AndGate | AnalogPart::NandGate);
    let exclusive = part == AnalogPart::XorGate;
    let back = |y: f32| if and_shape { 0.0 } else { 0.2 * (1.0 - y * y) };
    const STEPS: usize = 20;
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
    leads[pins.len() - 1].draw(painter, [output, tip]);
}

/// Draws a rectangular chip body inside its pins, with each pin named at the
/// edge it enters.
/// A diode symbol with a gate lead for an SCR, or two opposed diodes for a
/// triac.
fn analog_thyristor_symbol(
    painter: &Painter,
    pins: &[Pos2],
    zoom: f32,
    stroke: Stroke,
    leads: &[AnalogLead],
    triac: bool,
) {
    let [first, second, gate] = [pins[0], pins[1], pins[2]];
    let span = second - first;
    let along = span.normalized();
    let size = (9.0 * zoom).min(span.length() * 0.25).max(1.0);
    let across = along.rot90() * size;
    let centre = first.lerp(second, 0.5);
    let (near, far) = (centre - along * size, centre + along * size);
    leads[0].draw(painter, [first, near]);
    leads[1].draw(painter, [far, second]);
    let triangle = |base: Pos2, tip: Pos2, side: Vec2| {
        painter.add(Shape::closed_line(vec![base - side, base + side, tip], stroke));
    };
    if triac {
        triangle(near - across * 0.5, far - across * 0.5, across * 0.5);
        triangle(far + across * 0.5, near + across * 0.5, across * 0.5);
        painter.line_segment([near - across, near + across], stroke);
    } else {
        triangle(near, far, across);
    }
    painter.line_segment([far - across, far + across], stroke);
    // The gate joins the end of the bar on its side.
    let side = if (gate - far).dot(across) < 0.0 { -1.0 } else { 1.0 };
    leads[2].draw(painter, [gate, far + across * side]);
}

/// A coil box between the coil pins and one moving contact per pole. A
/// thin line links the coil to each contact it moves.
fn analog_relay_symbol(
    painter: &Painter,
    pins: &[Pos2],
    zoom: f32,
    stroke: Stroke,
    leads: &[AnalogLead],
    position: u64,
) {
    let coil = pins[0].lerp(pins[1], 0.5);
    let span = pins[1] - pins[0];
    let length = span.length().max(1.0);
    let along = span / length;
    let half = (length * 0.5 - 4.0 * zoom).clamp(3.0 * zoom, 14.0 * zoom);
    let width = 7.0 * zoom;
    let across = along.rot90() * width;
    leads[0].draw(painter, [pins[0], coil - along * half]);
    leads[1].draw(painter, [pins[1], coil + along * half]);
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
    let link = Stroke::new((stroke.width * 0.5).max(0.5), stroke.color.gamma_multiply(0.6));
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
        leads[base].draw(painter, [common, tip]);
        for (index, throw) in [closed, open].into_iter().enumerate() {
            let stub = throw.lerp(common, 0.12);
            leads[base + 1 + index].draw(painter, [throw, stub]);
            painter.circle_filled(stub, (1.6 * zoom).clamp(1.0, 4.0), stroke.color);
        }
        painter.circle_filled(common, (1.6 * zoom).clamp(1.0, 4.0), stroke.color);
        painter.extend(Shape::dashed_line(
            &[coil, common.lerp(tip, 0.5)],
            link,
            4.0 * zoom.max(0.5),
            3.0 * zoom.max(0.5),
        ));
    }
}

fn analog_chip_symbol(
    painter: &Painter,
    pins: &[Pos2],
    zoom: f32,
    outline: Stroke,
    leads: &[AnalogLead],
    part: AnalogPart,
    names: &[&str],
) -> Rect {
    let mut bounds = Rect::from_points(pins);
    // A part with one row or column of pins has a body four grid
    // intervals deep.
    let depth = 4.0 * GRID as f32 * zoom + 20.0 * zoom;
    if bounds.width() < 0.5 {
        bounds.max.x += depth;
    } else if bounds.height() < 0.5 {
        bounds.max.y += depth;
    }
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
    let body = if on_sides >= on_ends {
        let inner = |y: f32| {
            pins.iter().any(|pin| {
                near(pin.y, y)
                    && !near(pin.x, bounds.left())
                    && !near(pin.x, bounds.right())
            })
        };
        Rect::from_min_max(
            pos2(
                bounds.left() + inset,
                bounds.top() + edge(inner(bounds.top()), 1.0),
            ),
            pos2(
                bounds.right() - inset,
                bounds.bottom() + edge(inner(bounds.bottom()), -1.0),
            ),
        )
    } else {
        let inner = |x: f32| {
            pins.iter().any(|pin| {
                near(pin.x, x)
                    && !near(pin.y, bounds.top())
                    && !near(pin.y, bounds.bottom())
            })
        };
        Rect::from_min_max(
            pos2(
                bounds.left() + edge(inner(bounds.left()), 1.0),
                bounds.top() + inset,
            ),
            pos2(
                bounds.right() + edge(inner(bounds.right()), -1.0),
                bounds.bottom() - inset,
            ),
        )
    };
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
        let name = part.chip_pin_label(index).unwrap_or(match names.get(index) {
            Some(&"Clock") => ">",
            Some(&"Reset") => "R",
            Some(&"Up/down") => "U/D",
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
    body
}

/// Segment strips of a seven-segment digit in a unit square, from a to g.
const SEVEN_SEGMENTS: [((f32, f32), (f32, f32)); 7] = [
    ((0.23, 0.11), (0.73, 0.11)),
    ((0.79, 0.15), (0.79, 0.46)),
    ((0.79, 0.54), (0.79, 0.86)),
    ((0.23, 0.90), (0.73, 0.90)),
    ((0.17, 0.54), (0.17, 0.86)),
    ((0.17, 0.15), (0.17, 0.46)),
    ((0.23, 0.50), (0.73, 0.50)),
];

/// The value or the lit segments that a display reads from its pins.
fn analog_display(
    painter: &Painter,
    body: Rect,
    zoom: f32,
    node: &Node,
    part: AnalogPart,
    lit: u64,
) {
    const UNLIT: Color32 = Color32::from_rgb(29, 35, 49);
    if part == AnalogPart::NumericDisplay {
        let text = match node.analog.structure(part, 1) {
            1 => format!("{lit:X}"),
            2 => format!("{lit:o}"),
            _ => lit.to_string(),
        };
        // The pin names take the left of the body.
        let centre = body.center() + vec2(body.width() * 0.14, 0.0);
        let size = (zoom * 17.0).clamp(7.0, 30.0);
        label(painter, centre, Align2::CENTER_CENTER, &text, size, RED);
    }
    if part != AnalogPart::SevenSegment {
        return;
    }
    let height = body.height() * 0.84;
    let digit = Rect::from_center_size(body.center(), vec2(height * 0.6, height));
    let project = |(x, y): (f32, f32)| digit.min + vec2(x * digit.width(), y * digit.height());
    for (segment, &(start, end)) in SEVEN_SEGMENTS.iter().enumerate() {
        let (a, b) = (project(start), project(end));
        let along = (b - a).normalized() * (digit.width() * 0.07).max(1.0);
        let across = along.rot90();
        let fill = if lit >> segment & 1 != 0 { RED } else { UNLIT };
        painter.add(Shape::convex_polygon(
            vec![
                a,
                a + along + across,
                b - along + across,
                b,
                b - along - across,
                a + along - across,
            ],
            fill,
            Stroke::NONE,
        ));
    }
    if node.analog.structure(part, 0) != 0 {
        let fill = if lit >> 7 & 1 != 0 { RED } else { UNLIT };
        painter.circle_filled(project((0.95, 0.90)), (digit.width() * 0.07).max(1.0), fill);
    }
}

fn analog_transistor_symbol(
    painter: &Painter,
    pins: &[Pos2],
    zoom: f32,
    outline: Stroke,
    leads: &[AnalogLead],
    part: AnalogPart,
) {
    let outputs = pins[1] + (pins[2] - pins[1]) * 0.5;
    let axis = (outputs - pins[0]).normalized();
    let mut vertical = axis.rot90();
    if (pins[2] - pins[1]).dot(vertical) < 0.0 {
        vertical = -vertical;
    }
    let body = pins[0] + (outputs - pins[0]) * 0.52;
    let size = (14.0 * zoom)
        .min(0.32 * outputs.distance(pins[0]))
        .min(0.55 * pins[1].distance(pins[2]));
    let center = body - axis * size * 0.25;
    // A MOSFET's optional body pin enters between drain and source.
    if let (Some(pin), Some(lead)) = (pins.get(3), leads.get(3)) {
        lead.draw(painter, [*pin, center + axis * size * 0.45]);
    }
    if part == AnalogPart::Triode {
        painter.circle_stroke(center, size * 1.1, outline);
        let grid = center - axis * size * 0.45;
        leads[0].draw(painter, [pins[0], grid]);
        for offset in [-0.4, 0.0, 0.4] {
            let point = grid + vertical * (size * offset);
            painter.line_segment(
                [
                    point - vertical * size * 0.10,
                    point + vertical * size * 0.10,
                ],
                outline,
            );
        }
        let plate = center + axis * size * 0.25 - vertical * size * 0.34;
        let cathode = center + axis * size * 0.25 + vertical * size * 0.34;
        leads[1].draw(painter, [pins[1], plate]);
        leads[2].draw(painter, [pins[2], cathode]);
        painter.line_segment(
            [plate - axis * size * 0.35, plate + axis * size * 0.35],
            outline,
        );
        painter.line_segment(
            [cathode - axis * size * 0.35, cathode + axis * size * 0.35],
            outline,
        );
    } else if part.bipolar() {
        leads[0].draw(painter, [pins[0], center]);
        painter.line_segment(
            [
                center - vertical * size * 0.62,
                center + vertical * size * 0.62,
            ],
            outline,
        );
        for (i, side) in [(1, -1.0), (2, 1.0)] {
            let start = center + vertical * size * side * 0.36;
            let elbow = body + (axis + vertical * side) * size * 0.65;
            painter.line_segment([start, elbow], leads[i].stroke);
            leads[i].draw(painter, [pins[i], elbow]);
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
        leads[0].draw(painter, [pins[0], end]);
        painter.line_segment(
            [gate - vertical * size * 0.68, gate + vertical * size * 0.68],
            outline,
        );
        let channel = center + axis * size * 0.23;
        painter.line_segment(
            [
                channel - vertical * size * 0.68,
                channel + vertical * size * 0.68,
            ],
            outline,
        );
        for (i, side) in [(1, -1.0), (2, 1.0)] {
            let start = channel + vertical * size * side * 0.68;
            let elbow = start + axis * size * 0.47;
            leads[i].draw(painter, [pins[i], elbow]);
            painter.line_segment([elbow, start], leads[i].stroke);
        }
    }
}
