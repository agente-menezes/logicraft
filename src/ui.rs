//! Shared editor widgets and layouts.
use crate::analog::{SI_PREFIXES, format_quantity, quantity_parts};
use crate::paint::{
    BG, BORDER, DIM, Icon, MINT, MINT_BG, MUTED, PANEL, SURFACE, TEXT, icon, label, one_line,
};
use eframe::egui::emath::GuiRounding;
use eframe::egui::{
    self, Align, Align2, Color32, Context, FontId, Frame, Id, Layout, Margin, Painter, Pos2, Rect,
    Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};

pub(crate) fn visible_rows(
    ui: &mut Ui,
    height: f32,
    count: usize,
    mut draw: impl FnMut(&mut Ui, usize),
) {
    let top = ui.cursor().top();
    let spacing = ui.spacing().item_spacing.y;
    let stride = height + spacing;
    let visible = clipped_rows(ui.clip_rect(), top, stride, count);
    let skip = |ui: &mut Ui, rows| {
        if rows > 0 {
            ui.allocate_space(vec2(0.0, stride * rows as f32 - spacing));
            ui.skip_ahead_auto_ids(rows - 1);
        }
    };
    skip(ui, visible.start);
    let after = count - visible.end;
    for row in visible {
        draw(ui, row);
    }
    skip(ui, after);
}

/// Render clipped rows inside an already scrolling panel.
pub(crate) fn panel_rows(
    ui: &mut Ui,
    id: &'static str,
    count: usize,
    height: f32,
    mut draw: impl FnMut(&mut Ui, usize),
) {
    let spacing = ui.spacing().item_spacing.y;
    let step = height + spacing;
    let total = (count as f32 * step - spacing).max(0.0);
    let (block, _) = ui.allocate_exact_size(vec2(ui.available_width(), total), Sense::hover());
    let clip = ui.clip_rect().intersect(block);
    if clip.is_negative() || count == 0 {
        return;
    }
    let visible = clipped_rows(clip, block.top(), step, count);
    let bounds = Rect::from_min_max(
        pos2(block.left(), block.top() + visible.start as f32 * step),
        pos2(block.right(), block.bottom()),
    );
    let mut rows = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(bounds));
    for index in visible {
        rows.push_id(index, |ui| draw(ui, index));
    }
}

fn clipped_rows(clip: Rect, top: f32, stride: f32, count: usize) -> std::ops::Range<usize> {
    let first = (((clip.top() - top) / stride).floor() as usize).min(count);
    let end = (((clip.bottom() - top) / stride).ceil() as usize).clamp(first, count);
    first..end
}

/// Fit equally sized tabs before moving the excess into the menu.
/// Inspired by Craft UI's tab fitting policy for keeping the selected tab visible.
pub(crate) struct TabStrip {
    pub width: f32,
    pub visible: usize,
    pub hidden: usize,
    promoted: Option<usize>,
}

impl TabStrip {
    pub fn fit(count: usize, active: usize, available: f32, overflow_space: f32) -> Self {
        const PREFERRED_WIDTH: f32 = 126.0;
        const MIN_WIDTH: f32 = 92.0;
        let available = available.max(0.0);
        if count == 0 {
            return Self {
                width: 0.0,
                visible: 0,
                hidden: 0,
                promoted: None,
            };
        }
        let overflow = count > 1 && available < count as f32 * MIN_WIDTH;
        let budget = if overflow {
            (available - overflow_space).max(0.0)
        } else {
            available
        };
        let visible = if overflow {
            ((budget / MIN_WIDTH) as usize).clamp(1, count)
        } else {
            count
        };
        Self {
            width: (budget / visible as f32).min(PREFERRED_WIDTH),
            visible,
            hidden: count - visible,
            promoted: (active >= visible && active < count).then_some(active),
        }
    }

    pub fn visible_index(&self, slot: usize) -> usize {
        if slot + 1 == self.visible {
            self.promoted.unwrap_or(slot)
        } else {
            slot
        }
    }

    pub fn hidden_index(&self, row: usize) -> usize {
        if let Some(active) = self.promoted {
            let index = self.visible - 1 + row;
            index + usize::from(index >= active)
        } else {
            self.visible + row
        }
    }
}

pub(crate) fn panel_frame(fill: Color32, x: i8, y: i8) -> Frame {
    Frame::NONE
        .fill(fill)
        .inner_margin(Margin::symmetric(x, y))
        .stroke(Stroke::NONE)
}

pub(crate) fn text(ui: &mut Ui, value: impl Into<String>, size: f32, color: Color32) {
    ui.label(RichText::new(value).size(size).color(color));
}

pub(crate) fn section(ui: &mut Ui, value: &str) {
    ui.label(
        RichText::new(value)
            .size(10.5)
            .monospace()
            .strong()
            .color(MUTED),
    );
}

/// Height of one row in every signal list and measurement table.
pub(crate) const SIGNAL_ROW_HEIGHT: f32 = 25.0;
/// Vertical gap between the sections of a signal list.
pub(crate) const SIGNAL_SECTION_GAP: f32 = 8.0;
const SIGNAL_ROW_GAP: f32 = 2.0;
const SIGNAL_MARKER_WIDTH: f32 = 16.0;
const SIGNAL_ACTION_WIDTH: f32 = 24.0;
const SIGNAL_NAME_SIZE: f32 = 12.5;
const SIGNAL_VALUE_SIZE: f32 = 12.0;
/// Width of the unit column. Fits a prefixed unit such as `kHz`.
const UNIT_WIDTH: f32 = 24.0;
const UNIT_GAP: f32 = 5.0;

/// Lay out signal rows, section headers and measurement tables with the
/// shared row spacing.
pub(crate) fn signal_list<T>(ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> T) -> T {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = SIGNAL_ROW_GAP;
        contents(ui)
    })
    .inner
}

/// The leading state slot of a signal row.
#[derive(Clone, Copy)]
pub(crate) enum SignalMarker {
    None,
    /// Dot in the colour of a digital level.
    Level(Color32),
    /// Swatch in the colour of a plotted trace.
    Trace(Color32),
}

/// The value column of a signal row.
pub(crate) enum SignalValue<'a> {
    /// A digital value in a tinted badge.
    Level(&'a str, Color32),
    /// An analog reading in the given base unit. `None` shows a dash.
    Quantity(Option<f64>, &'a str),
}

/// One live signal: state marker, name, value and a trailing action slot.
/// Every signal list uses this row, so columns line up between lists.
pub(crate) struct SignalRow<'a> {
    pub name: &'a str,
    pub marker: SignalMarker,
    pub value: SignalValue<'a>,
    /// `Sense::click()` makes the row a button with a hover fill and a focus
    /// outline.
    pub sense: Sense,
}

pub(crate) struct SignalRowResponse {
    pub response: Response,
    /// The trailing action slot. Rows without an action leave it empty.
    pub action: Rect,
}

/// Column positions of a signal row.
pub(crate) struct SignalColumns {
    /// Left edge of the name.
    pub name_left: f32,
    /// Left edge of the unit column. Numbers end `UNIT_GAP` before it.
    pub unit_left: f32,
    /// Right edge of the unit column and of a digital badge.
    pub value_right: f32,
    /// The trailing action slot.
    pub action: Rect,
}

impl SignalColumns {
    pub(crate) fn of(row: Rect) -> Self {
        let action = Rect::from_min_max(
            pos2(row.right() - SIGNAL_ACTION_WIDTH, row.top() + 1.0),
            pos2(row.right(), row.bottom() - 1.0),
        );
        let value_right = action.left() - 6.0;
        Self {
            name_left: row.left() + SIGNAL_MARKER_WIDTH,
            unit_left: value_right - UNIT_WIDTH,
            value_right,
            action,
        }
    }
}

impl SignalRow<'_> {
    pub(crate) fn show(self, ui: &mut Ui) -> SignalRowResponse {
        let (rect, response) = ui.allocate_exact_size(
            vec2(ui.available_width(), SIGNAL_ROW_HEIGHT),
            self.sense,
        );
        let SignalColumns {
            name_left: left,
            unit_left,
            value_right,
            action,
        } = SignalColumns::of(rect);
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        let center = rect.center().y;
        if self.sense.senses_click() && response.hovered() {
            painter.rect_filled(rect, 4.0, SURFACE);
        }
        let marker = pos2(rect.left() + 6.0, center);
        match self.marker {
            SignalMarker::None => {}
            SignalMarker::Level(tint) => {
                painter.circle_filled(marker, 3.0, tint);
            }
            SignalMarker::Trace(tint) => {
                painter.rect_filled(Rect::from_center_size(marker, vec2(3.0, 11.0)), 1.0, tint);
            }
        }
        let value_left = match self.value {
            SignalValue::Level(value, tint) => {
                level_badge(&painter, value_right, center, value, tint, rect.width() * 0.6)
            }
            SignalValue::Quantity(value, unit) => {
                let reading = value.and_then(|value| quantity_parts(value, unit));
                paint_reading(&painter, unit_left, center, reading.as_ref())
            }
        };
        paint_name(&painter, left, center, self.name, MUTED, value_left - 8.0 - left);
        focus_outline(&painter, rect, &response);
        SignalRowResponse { response, action }
    }
}

fn paint_name(painter: &Painter, left: f32, center: f32, name: &str, color: Color32, width: f32) {
    let galley = one_line(
        painter,
        name,
        FontId::proportional(SIGNAL_NAME_SIZE),
        color,
        width,
    );
    painter.galley(pos2(left, center - galley.size().y / 2.0), galley, color);
}

/// Paint a digital value badge ending at `right` and return its left edge.
fn level_badge(
    painter: &Painter,
    right: f32,
    center: f32,
    value: &str,
    tint: Color32,
    max_width: f32,
) -> f32 {
    let galley = one_line(painter, value, FontId::monospace(11.5), tint, max_width - 12.0);
    let width = (galley.size().x + 12.0).max(21.0);
    let rect = Rect::from_min_max(pos2(right - width, center - 9.5), pos2(right, center + 9.5));
    painter.rect_filled(rect, 4.0, tint.gamma_multiply(0.16));
    painter.galley(rect.center() - galley.size() / 2.0, galley, tint);
    rect.left()
}

/// Paint a number ending `UNIT_GAP` before `unit_left` and its unit starting
/// at `unit_left`. Returns the left edge of the painted text.
fn paint_reading(
    painter: &Painter,
    unit_left: f32,
    center: f32,
    reading: Option<&(String, String)>,
) -> f32 {
    let font = FontId::monospace(SIGNAL_VALUE_SIZE);
    let edge = pos2(unit_left - UNIT_GAP, center);
    let Some((number, unit)) = reading else {
        return painter
            .text(edge, Align2::RIGHT_CENTER, "—", font, DIM)
            .left();
    };
    painter.text(
        pos2(unit_left, center),
        Align2::LEFT_CENTER,
        unit,
        font.clone(),
        MUTED,
    );
    painter
        .text(edge, Align2::RIGHT_CENTER, number, font, TEXT)
        .left()
}

/// Title of one signal's block in a measurement table.
pub(crate) fn reading_title(ui: &mut Ui, title: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), SIGNAL_ROW_HEIGHT),
        Sense::hover(),
    );
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    paint_name(&painter, rect.left(), rect.center().y, title, TEXT, rect.width());
    response
}

/// One measurement table row holding two named readings. Each reading is a
/// number and a unit, or `None` for a dash. Names, numbers and units follow
/// the column rules of [`SignalRow`].
pub(crate) fn reading_row(ui: &mut Ui, readings: [(&str, Option<(String, String)>); 2]) {
    const GAP: f32 = 12.0;
    let (rect, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), SIGNAL_ROW_HEIGHT),
        Sense::hover(),
    );
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let width = (rect.width() - GAP) / 2.0;
    for (index, (name, reading)) in readings.iter().enumerate() {
        let left = rect.left() + (width + GAP) * index as f32;
        let unit_left = left + width - UNIT_WIDTH;
        let value_left = paint_reading(&painter, unit_left, rect.center().y, reading.as_ref());
        paint_name(&painter, left, rect.center().y, name, MUTED, value_left - 6.0 - left);
    }
}

pub(crate) fn divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(9.0, 24.0), Sense::hover());
    ui.painter()
        .vline(rect.center().x, rect.y_range(), Stroke::new(1.0, BORDER));
}

pub(crate) fn property_row(ui: &mut Ui, title: &str, edit: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        text(ui, title, 12.0, MUTED);
        ui.with_layout(Layout::right_to_left(Align::Center), edit);
    });
}

pub(crate) fn focus_outline(painter: &Painter, rect: Rect, response: &Response) {
    if response.enabled() && response.has_focus() && rect.width() > 4.0 && rect.height() > 4.0 {
        painter.rect_stroke(
            rect.shrink(1.0),
            5.0,
            Stroke::new(1.0, MINT),
            StrokeKind::Inside,
        );
    }
}

pub(crate) fn bar_button(
    ui: &mut Ui,
    symbol: Icon,
    title: &str,
    width: f32,
    selected: bool,
    enabled: bool,
    tip: &str,
) -> Response {
    bar_button_sized(ui, symbol, title, vec2(width, 33.0), selected, enabled, tip)
}

pub(crate) fn bar_button_sized(
    ui: &mut Ui,
    symbol: Icon,
    title: &str,
    size: Vec2,
    selected: bool,
    enabled: bool,
    tip: &str,
) -> Response {
    let enabled = enabled && ui.is_enabled();
    let (rect, response) = ui.allocate_exact_size(
        size,
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let p = ui.painter();
    let color = if !enabled {
        DIM.gamma_multiply(0.62)
    } else if selected {
        MINT
    } else {
        MUTED
    };
    let fill = if selected {
        MINT_BG
    } else if response.hovered() && enabled {
        SURFACE
    } else {
        Color32::TRANSPARENT
    };
    p.rect_filled(rect, 6, fill);
    if selected {
        p.rect_stroke(
            rect,
            6,
            Stroke::new(1.0, MINT.gamma_multiply(0.32)),
            StrokeKind::Inside,
        );
    }
    let pos = if title.is_empty() {
        rect.center()
    } else {
        pos2(rect.left() + 16.0, rect.center().y)
    };
    icon(p, pos, 16.0, color, symbol);
    if !title.is_empty() {
        label(
            p,
            pos + vec2(13.0, 0.0),
            Align2::LEFT_CENTER,
            title,
            13.0,
            if selected { MINT } else { TEXT },
        );
    }
    focus_outline(p, rect, &response);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, enabled, selected, tip)
    });
    response.on_hover_text(tip)
}

fn si_unit(unit: &str) -> Option<(f64, &str)> {
    Some(match unit {
        "mA" => (1e-3, "A"),
        "µF" => (1e-6, "F"),
        "pF" => (1e-12, "F"),
        "mH" => (1e-3, "H"),
        "ms" => (1e-3, "s"),
        "µs" => (1e-6, "s"),
        "nm" => (1e-9, "m"),
        "V/µs" => (1e6, "V/s"),
        "V/ns" => (1e9, "V/s"),
        "lux" => (1.0, "lx"),
        "A" | "V" | "Ω" | "F" | "H" | "Hz" | "W" | "s" | "Ah" | "A/V" | "A/V²" | "V/V" => {
            (1.0, unit)
        }
        _ => return None,
    })
}

fn property_value(value: f64, unit: &str, editing: bool) -> String {
    if editing {
        // Editing uses the field's original unit and round-trippable precision.
        let number = if value != 0.0 && !(0.0001..1e6).contains(&value.abs()) {
            format!("{value:e}")
        } else {
            value.to_string()
        };
        return if unit.is_empty() {
            number
        } else {
            format!("{number} {unit}")
        };
    }
    if let Some((scale, base)) = si_unit(unit) {
        return format_quantity(value * scale, base);
    }
    let value = if value == 0.0 { 0.0 } else { value };
    let formatted = if value != 0.0 && value.abs() < 0.005 {
        format!("{value:.2e}")
    } else {
        format!("{value:.2}")
    };
    if unit.is_empty() {
        formatted
    } else {
        format!("{formatted} {unit}")
    }
}

fn parse_property_value(text: &str, unit: &str) -> Option<f64> {
    let text: String = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| if c == '−' { '-' } else { c })
        .collect();
    let parse = |number: &str| number.parse::<f64>().ok().filter(|value| value.is_finite());
    if let Some(value) = parse(text.strip_suffix(unit).unwrap_or(&text)) {
        return Some(value);
    }
    let (scale, base) = si_unit(unit)?;
    let number = text.strip_suffix(base)?;
    SI_PREFIXES.into_iter().find_map(|(factor, prefix)| {
        let value = parse(number.strip_suffix(prefix)?)? * (factor / scale);
        value.is_finite().then_some(value)
    })
}

pub(crate) fn quantity_drag<'a>(
    ui: &mut Ui,
    caption: &str,
    value: &'a mut f64,
    unit: &'a str,
    range: std::ops::RangeInclusive<f64>,
    speed: f64,
) -> Response {
    let editing = ui.memory(|memory| memory.has_focus(ui.next_auto_id()));
    let response = ui.add(
        egui::DragValue::new(value)
            .range(range)
            .speed(speed)
            .custom_formatter(move |value, _| property_value(value, unit, editing))
            .custom_parser(move |text| parse_property_value(text, unit)),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::DragValue, true, caption));
    let hint = if unit.is_empty() {
        "Drag to adjust or click to type a value.".into()
    } else {
        format!("Drag to adjust or click to type a value. With no unit, uses {unit}.")
    };
    response.on_hover_text(format!("{caption}\n{hint}"))
}

pub(crate) fn segments<T: Copy + PartialEq>(
    ui: &mut Ui,
    value: &mut T,
    options: &[(T, &str, &str)],
) {
    const GAP: f32 = 4.0;
    let (strip, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let width = (strip.width() + GAP) / options.len() as f32;
    for (index, &(option, title, hint)) in options.iter().enumerate() {
        let left = strip.left() + width * index as f32;
        let rect = Rect::from_min_max(
            pos2(left, strip.top()),
            pos2(left + (width - GAP).max(0.0), strip.bottom()),
        )
        .round_ui();
        let segment = ui.interact(rect, response.id.with(index), Sense::click());
        if segment.clicked() {
            *value = option;
        }
        let selected = *value == option;
        let fill = if selected {
            MINT_BG
        } else if segment.hovered() {
            BORDER
        } else {
            SURFACE
        };
        let outline = if selected || segment.has_focus() {
            MINT.gamma_multiply(0.45)
        } else {
            BORDER
        };
        ui.painter().rect(
            rect,
            5.0,
            fill,
            Stroke::new(1.0, outline),
            StrokeKind::Inside,
        );
        label(
            ui.painter(),
            rect.center(),
            Align2::CENTER_CENTER,
            title,
            11.5,
            if selected { MINT } else { TEXT },
        );
        segment.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::RadioButton,
                ui.is_enabled(),
                selected,
                title,
            )
        });
        segment.on_hover_text(hint);
    }
}

pub(crate) fn card_frame(fill: Color32, radius: u8, margin: Margin) -> Frame {
    Frame::NONE
        .fill(fill)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(radius)
        .inner_margin(margin)
}

pub(crate) fn inspector_card(ui: &mut Ui, rows: impl FnOnce(&mut Ui)) {
    card_frame(BG, 6, Margin::symmetric(9, 4)).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        rows(ui);
    });
}

pub(crate) fn settings_group(ui: &mut Ui, title: &str, contents: impl FnOnce(&mut Ui)) {
    settings_card(ui, |ui| settings_group_title(ui, title), contents);
}

pub(crate) fn settings_card<T>(
    ui: &mut Ui,
    header: impl FnOnce(&mut Ui),
    contents: impl FnOnce(&mut Ui) -> T,
) -> T {
    let width = ui.available_width();
    card_frame(BG, 7, Margin::symmetric(9, 6))
        .show(ui, |ui| {
            ui.set_min_width((width - 20.0).max(0.0));
            ui.spacing_mut().item_spacing.y = 3.0;
            header(ui);
            contents(ui)
        })
        .inner
}

pub(crate) fn settings_group_title(ui: &mut Ui, title: &str) {
    ui.label(RichText::new(title).size(11.0).strong().color(MUTED));
}

pub(crate) fn inspector_row<T>(ui: &mut Ui, title: &str, contents: impl FnOnce(&mut Ui) -> T) -> T {
    form_row(ui, title, Form::Inspector, contents)
}

pub(crate) fn settings_row<T>(ui: &mut Ui, title: &str, contents: impl FnOnce(&mut Ui) -> T) -> T {
    form_row(ui, title, Form::Settings, contents)
}

enum Form {
    Inspector,
    Settings,
}

fn form_row<T>(ui: &mut Ui, title: &str, form: Form, contents: impl FnOnce(&mut Ui) -> T) -> T {
    let width = ui.available_width();
    let (field_width, height, gap, font, layout, padding) = match form {
        Form::Inspector => (
            (width * 0.45).clamp(76.0, 110.0),
            26.0_f32,
            9.0,
            12.5,
            Layout::right_to_left(Align::Center),
            6.0,
        ),
        Form::Settings => (
            (width - 98.0).max(1.0),
            24.0,
            7.0,
            12.0,
            Layout::left_to_right(Align::Center),
            5.0,
        ),
    };
    let title_width = (width - field_width - gap).max(1.0);
    let caption = ui
        .painter()
        .layout(title.into(), FontId::proportional(font), MUTED, title_width);
    let (row, _) = ui.allocate_exact_size(
        vec2(width, height.max(caption.size().y + 5.0)),
        Sense::hover(),
    );
    ui.painter().galley(
        pos2(row.left(), row.center().y - caption.size().y / 2.0),
        caption,
        MUTED,
    );
    let field = Rect::from_min_size(
        pos2(row.right() - field_width, row.center().y - height * 0.5),
        vec2(field_width, height),
    );
    let mut builder = egui::UiBuilder::new().max_rect(field).layout(layout);
    if matches!(form, Form::Settings) {
        builder = builder.id_salt(title);
    }
    let mut child = ui.new_child(builder);
    child.set_clip_rect(child.clip_rect().intersect(row));
    child.spacing_mut().interact_size = field.size();
    child.spacing_mut().button_padding = vec2(padding, 2.0);
    if matches!(form, Form::Inspector) {
        child.style_mut().drag_value_text_style = egui::TextStyle::Monospace;
        child
            .style_mut()
            .text_styles
            .insert(egui::TextStyle::Monospace, FontId::monospace(12.0));
    }
    contents(&mut child)
}

pub(crate) fn icon_button(
    ui: &mut Ui,
    symbol: Icon,
    selected: bool,
    enabled: bool,
    tooltip: &str,
) -> Response {
    bar_button_sized(ui, symbol, "", vec2(25.0, 24.0), selected, enabled, tooltip)
}

#[expect(
    clippy::too_many_arguments,
    reason = "Window layout and the two independent widget callbacks are passed directly by a small set of callers"
)]
pub(crate) fn settings_window<T, A>(
    ctx: &Context,
    id: Id,
    title: &str,
    default_pos: Pos2,
    width: f32,
    open: &mut bool,
    actions: impl FnOnce(&mut Ui) -> A,
    contents: impl FnOnce(&mut Ui) -> T,
) -> Option<(A, T)> {
    let style = ctx.style_of(egui::Theme::Dark);
    let (actions, value, close) = egui::Window::new(title)
        .id(id)
        .open(open)
        .default_pos(default_pos)
        .default_width(width)
        .min_width(width)
        .max_width(width)
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .frame(
            Frame::window(&style)
                .fill(PANEL)
                .stroke(Stroke::new(1.0, BORDER))
                .inner_margin(Margin::same(12)),
        )
        .show(ctx, |ui| {
            ui.set_width(width);
            let (actions, close) = ui
                .horizontal(|ui| {
                    ui.label(RichText::new(title).size(15.0).strong().color(TEXT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let close = icon_button(
                            ui,
                            Icon::Close,
                            false,
                            true,
                            &format!("Close {}", title.to_lowercase()),
                        )
                        .clicked();
                        (actions(ui), close)
                    })
                    .inner
                })
                .inner;
            ui.spacing_mut().item_spacing.y = 6.0;
            let inactive = &mut ui.visuals_mut().widgets.inactive;
            inactive.bg_fill = SURFACE;
            inactive.weak_bg_fill = SURFACE;
            inactive.bg_stroke = Stroke::new(1.0, BORDER);
            (actions, contents(ui), close)
        })
        .and_then(|response| response.inner)?;
    if close {
        *open = false;
        ctx.request_repaint();
    }
    Some((actions, value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantity_fields_keep_si_display_and_exact_edit_values() {
        assert_eq!(property_value(0.0, "mA", false), "0.00 A");
        assert_eq!(property_value(0.35, "mA", false), "350.00 µA");
        assert_eq!(property_value(200_000.0, "V/V", false), "200.00 kV/V");
        assert_eq!(parse_property_value("200.00 kV/V", "V/V"), Some(200_000.0));
        assert_eq!(parse_property_value("500.00 kV/s", "V/µs"), Some(0.5));
        assert_eq!(parse_property_value("0.50 V/µs", "V/µs"), Some(0.5));
        assert_eq!(parse_property_value("500.00 kW", "V/µs"), None);
        let saturation = 1.7143528192808883e-7;
        assert_eq!(property_value(saturation, "A", false), "171.44 nA");
        assert_eq!(
            parse_property_value(&property_value(saturation, "A", true), "A"),
            Some(saturation)
        );
    }
}
