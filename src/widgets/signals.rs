//! Shared signal rows and measurement tables.

use super::focus_outline;
use crate::analog::quantity_parts;
use crate::render::paint::{DIM, MUTED, SURFACE, TEXT, one_line};
use eframe::egui::{Align2, Color32, FontId, Painter, Rect, Response, Sense, Ui, pos2, vec2};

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
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), SIGNAL_ROW_HEIGHT), self.sense);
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
            SignalValue::Level(value, tint) => level_badge(
                &painter,
                value_right,
                center,
                value,
                tint,
                rect.width() * 0.6,
            ),
            SignalValue::Quantity(value, unit) => {
                let reading = value.and_then(|value| quantity_parts(value, unit));
                paint_reading(&painter, unit_left, center, reading.as_ref())
            }
        };
        paint_name(
            &painter,
            left,
            center,
            self.name,
            MUTED,
            value_left - 8.0 - left,
        );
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
    let galley = one_line(
        painter,
        value,
        FontId::monospace(11.5),
        tint,
        max_width - 12.0,
    );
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
    paint_name(
        &painter,
        rect.left(),
        rect.center().y,
        title,
        TEXT,
        rect.width(),
    );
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
        paint_name(
            &painter,
            left,
            rect.center().y,
            name,
            MUTED,
            value_left - 6.0 - left,
        );
    }
}
