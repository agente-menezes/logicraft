mod acquisition;
mod decode;
mod measurements;

use crate::circuit::Signal;
use crate::paint::{self, BG, BLUE, BORDER, DIM, Icon, MUTED, ORANGE, TEXT};
use crate::runtime::{HISTORY_LENGTH, MAX_HISTORY_LENGTH, SimulationFrame, TraceChannel};
pub(crate) use acquisition::Sweep;
use acquisition::{Acquisition, Edge, Mode, Persistence};
use eframe::egui::{self, Align2, FontId, Painter, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};
use std::collections::HashSet;
use std::fmt::Write;
use std::ops::Range;
use std::sync::Arc;

const SIGNAL_GUTTER: f32 = 126.0;
const VALUE_GUTTER: f32 = 53.0;
const MIN_VISIBLE_SAMPLES: usize = 4;
pub const NO_VISIBLE_SIGNALS: &str = "Choose signals under Scope → Signals to show waveforms.";
pub const CURSOR_HELP: &str = "Click to place cursor A. Shift-click to place cursor B.";

pub fn control_button(
    ui: &mut Ui,
    icon: Icon,
    selected: bool,
    enabled: bool,
    tooltip: &str,
) -> egui::Response {
    paint::bar_button_sized(ui, icon, "", vec2(25.0, 24.0), selected, enabled, tooltip)
}

pub trait Capture {
    const TITLE: &'static str;
    const SUPPORTS_VCD: bool;
    const DEFAULT_SWEEP: usize;

    fn event_key(&self, index: usize) -> f64;
    fn event_time(&self, index: usize) -> f64;
    fn trigger_value(&self, index: usize, channel: usize) -> Option<f64>;
    fn trigger_unit(&self, channel: usize) -> Option<&'static str>;
    fn capacity(&self) -> usize;

    fn sample_count(&self) -> usize;
    fn channels(&self) -> impl Iterator<Item = (usize, &str)>;
}

pub enum ScopeAction {
    Close,
    ExportCsv,
    ExportVcd,
    TraceDepth(usize),
}

impl Capture for SimulationFrame {
    const TITLE: &'static str = "Digital scope";
    const SUPPORTS_VCD: bool = true;
    const DEFAULT_SWEEP: usize = 64;

    fn event_key(&self, index: usize) -> f64 {
        (first_update(self) + index as u64) as f64
    }

    fn event_time(&self, index: usize) -> f64 {
        self.trace_times.get(index).copied().unwrap_or(0.0)
    }

    fn trigger_value(&self, index: usize, channel: usize) -> Option<f64> {
        match self.trace.get(index)?.get(channel)? {
            Signal::Bits(value, 1) => Some(*value as f64),
            _ => None,
        }
    }

    fn trigger_unit(&self, channel: usize) -> Option<&'static str> {
        (self.trace_channels.get(channel)?.bits == 1).then_some("")
    }

    fn sample_count(&self) -> usize {
        self.trace.len()
    }

    fn capacity(&self) -> usize {
        self.trace_capacity.max(HISTORY_LENGTH)
    }

    fn channels(&self) -> impl Iterator<Item = (usize, &str)> {
        self.trace_channels
            .iter()
            .enumerate()
            .map(|(i, ch)| (i, ch.label.as_str()))
    }
}

impl Capture for crate::analog::Sample {
    const TITLE: &'static str = "Analog scope";
    const SUPPORTS_VCD: bool = false;
    const DEFAULT_SWEEP: usize = 1024;

    fn event_key(&self, index: usize) -> f64 {
        self.event_time(index)
    }

    fn event_time(&self, index: usize) -> f64 {
        self.trace[index].time
    }

    fn trigger_value(&self, index: usize, channel: usize) -> Option<f64> {
        self.trace
            .get(index)?
            .values
            .get(channel)
            .copied()
            .flatten()
    }

    fn trigger_unit(&self, channel: usize) -> Option<&'static str> {
        Some(self.trace_channels.get(channel)?.as_ref()?.target.unit())
    }

    fn sample_count(&self) -> usize {
        self.trace.len()
    }

    fn capacity(&self) -> usize {
        crate::analog::TRACE_SAMPLES
    }

    fn channels(&self) -> impl Iterator<Item = (usize, &str)> {
        self.trace_channels
            .iter()
            .enumerate()
            .filter_map(|(slot, ch)| Some((slot, ch.as_ref()?.label.as_str())))
    }
}

pub type TimingView = ScopeView<SimulationFrame>;

#[derive(Default)]
pub struct ScopeView<T> {
    frozen: Option<Arc<T>>,
    visible_samples: Option<usize>,
    end: Option<usize>,
    markers: [Option<usize>; 2],
    hidden: HashSet<usize>,
    acquisition: Acquisition<T>,
    decoder: decode::Decoder,
    digital_axis: AxisMode,
}

impl<T: Capture> ScopeView<T> {
    pub fn frame<'a>(&'a self, live: &'a Arc<T>) -> &'a Arc<T> {
        self.frozen
            .as_ref()
            .or_else(|| self.sweep().map(|sweep| &sweep.frame))
            .unwrap_or(live)
    }

    fn sweep(&self) -> Option<&Sweep<T>> {
        self.acquisition
            .latest
            .as_ref()
            .filter(|_| self.acquisition.visible)
    }

    pub(crate) fn export_range(&self, length: usize) -> Range<usize> {
        self.sweep().map_or(0..length, |sweep| sweep.range.clone())
    }

    pub(crate) fn trigger_index(&self) -> Option<usize> {
        self.sweep().map(|sweep| sweep.edge)
    }

    pub(crate) fn waiting_for_trigger(&self) -> bool {
        self.frozen.is_none()
            && self.sweep().is_none()
            && matches!(self.acquisition.trigger.mode, Mode::Normal | Mode::Single)
    }

    pub(crate) fn past_sweeps(&self, now: f64) -> impl Iterator<Item = (&Sweep<T>, f32)> {
        self.acquisition.past_sweeps(now)
    }

    pub(crate) fn channels_changed(&mut self) {
        self.follow();
        self.acquisition.reset(None);
    }

    pub(crate) fn maintain_history_depth(&mut self, capacity: usize) {
        self.acquisition.trigger.samples = self.acquisition.trigger.samples.min(capacity);
        self.channels_changed();
    }

    pub fn visible_range(&self, length: usize) -> Range<usize> {
        let sweep = self.sweep();
        let width = self
            .visible_samples
            .unwrap_or_else(|| sweep.map_or(length, |s| s.range.len()))
            .min(length);
        let end = self
            .end
            .unwrap_or_else(|| {
                sweep.map_or(length, |s| {
                    let before = width * self.acquisition.trigger.pretrigger / 100;
                    s.edge + width - before
                })
            })
            .clamp(width, length);
        end - width..end
    }

    fn freeze(&mut self, frame: &Arc<T>) {
        if self.frozen.is_none() {
            self.frozen = Some(Arc::clone(frame));
        }
    }

    pub fn follow(&mut self) {
        self.frozen = None;
        self.end = None;
        self.markers = [None; 2];
    }

    fn move_window(&mut self, frame: &Arc<T>, by: isize) {
        let length = frame.sample_count();
        let range = self.visible_range(length);
        let end = range
            .end
            .saturating_add_signed(by)
            .clamp(range.len(), length);
        if end != range.end {
            self.freeze(frame);
            self.end = Some(end);
        }
    }

    fn zoom(&mut self, length: usize, inward: bool) {
        let before = self.visible_range(length);
        let width = if inward {
            before.len().div_ceil(2).max(MIN_VISIBLE_SAMPLES)
        } else {
            before.len() * 2
        }
        .min(length);
        if self.frozen.is_some() {
            let anchor = self.markers[0]
                .filter(|marker| before.contains(marker))
                .unwrap_or(before.start + before.len() / 2);
            self.end = Some((anchor + width.div_ceil(2)).clamp(width, length));
        }
        self.visible_samples = (self.sweep().is_some() || width < length).then_some(width);
    }

    pub fn toolbar(
        &mut self,
        ui: &mut Ui,
        live: &Arc<T>,
        expanded: &mut bool,
    ) -> Option<ScopeAction> {
        let mut action = None;
        let now = ui.input(|input| input.time);
        if self.frozen.is_none() {
            self.acquisition.advance(live, now);
            if let Some(delay) = self.acquisition.repaint_after(now) {
                ui.ctx().request_repaint_after(delay);
            }
        }
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.label(egui::RichText::new(T::TITLE).size(13.0).strong());
            ui.add_space(6.0);
            self.capture_controls(ui, live);
            ui.add_space(6.0);
            let (status, color) = if self.frozen.is_some() {
                ("Frozen", ORANGE)
            } else if self.sweep().is_some() {
                ("Triggered", paint::MINT)
            } else if self.waiting_for_trigger() {
                ("Armed", ORANGE)
            } else {
                ("Live", paint::MINT)
            };
            ui.label(egui::RichText::new(status).size(11.5).color(color));
            let capture = Arc::clone(self.frame(live));

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if control_button(ui, Icon::Close, false, true, "Close scope").clicked() {
                    action = Some(ScopeAction::Close);
                }
                let (toggle, tip) = if *expanded {
                    ("Restore", "Restore the previous docked height")
                } else {
                    ("Expand", "Expand the scope. You can also drag its top edge to resize it.")
                };
                if ui.small_button(egui::RichText::new(toggle).size(11.5)).on_hover_text(tip).clicked() {
                    *expanded = !*expanded;
                    ui.ctx().request_repaint();
                }
                let output = control_button(ui, Icon::Download, false, capture.sample_count() > 0 && !self.waiting_for_trigger(), "Export the capture");
                egui::Popup::menu(&output).width(200.0).show(|ui| {
                    if ui.button("Export CSV…").clicked() {
                        action = Some(ScopeAction::ExportCsv);
                        ui.close();
                    }
                    if T::SUPPORTS_VCD
                        && ui.button("Export VCD…")
                            .on_hover_text("Open this capture in a waveform viewer. Time is measured from the start of the capture.")
                            .clicked()
                    {
                        action = Some(ScopeAction::ExportVcd);
                        ui.close();
                    }
                });
                ui.menu_button("Scope", |ui| {
                    ui.menu_button("Signals", |ui| self.signal_picker(ui, capture.channels()));
                    ui.menu_button("Trigger", |ui| self.trigger_settings(ui, live));
                    ui.menu_button("Persistence", |ui| self.persistence_settings(ui));
                    ui.menu_button("Measurements", |ui| {
                        if self.waiting_for_trigger() {
                            ui.label("Waiting for a complete sweep.");
                        } else {
                            measurements::show(ui, &*capture, self.visible_range(capture.sample_count()));
                        }
                    });
                    if T::SUPPORTS_VCD {
                        ui.menu_button("History depth", |ui| {
                            for depth in [HISTORY_LENGTH, 256, 512, 1024, MAX_HISTORY_LENGTH] {
                                if ui.selectable_label(live.capacity() == depth, format!("{depth} updates")).clicked() {
                                    action = Some(ScopeAction::TraceDepth(depth));
                                    ui.close();
                                }
                            }
                        });
                        ui.menu_button("Horizontal axis", |ui| {
                            for (mode, name) in [(AxisMode::Auto, "Automatic"), (AxisMode::Time, "Simulation time"), (AxisMode::Updates, "Updates")] {
                                ui.selectable_value(&mut self.digital_axis, mode, name);
                            }
                        });
                        ui.menu_button("Decode", |ui| decode::settings(ui, &mut self.decoder, live.channels().filter(|(column, _)| live.trigger_unit(*column).is_some())));
                    }
                });
            });
        });
        action
    }

    fn trigger_settings(&mut self, ui: &mut Ui, live: &Arc<T>) {
        let previous = self.acquisition.trigger;
        let trigger = &mut self.acquisition.trigger;
        ui.horizontal(|ui| {
            for mode in [Mode::Live, Mode::Auto, Mode::Normal, Mode::Single] {
                ui.selectable_value(&mut trigger.mode, mode, mode.label());
            }
        });
        ui.label("Live rolls freely; Auto rolls when idle; Normal holds the last sweep.");
        let sources: Vec<_> = live
            .channels()
            .filter(|(channel, _)| live.trigger_unit(*channel).is_some())
            .collect();
        if !sources
            .iter()
            .any(|(channel, _)| *channel == trigger.channel)
            && let Some((channel, _)) = sources.first()
        {
            trigger.channel = *channel;
        }
        egui::ComboBox::from_label("Source")
            .selected_text(
                sources
                    .iter()
                    .find(|(channel, _)| *channel == trigger.channel)
                    .map_or("No eligible signals", |(_, name)| *name),
            )
            .show_ui(ui, |ui| {
                for (channel, name) in sources {
                    let response = ui.selectable_value(&mut trigger.channel, channel, name);
                    if response.changed() {
                        trigger.level = 0.0;
                        trigger.hysteresis = 0.0;
                    }
                }
            });
        ui.horizontal(|ui| {
            for (edge, label) in [
                (Edge::Rising, "Rising"),
                (Edge::Falling, "Falling"),
                (Edge::Either, "Either"),
            ] {
                ui.selectable_value(&mut trigger.edge, edge, label);
            }
        });
        if let Some(unit) = live
            .trigger_unit(trigger.channel)
            .filter(|unit| !unit.is_empty())
        {
            ui.horizontal(|ui| {
                ui.label("Level");
                ui.add(
                    egui::DragValue::new(&mut trigger.level)
                        .speed(0.01)
                        .suffix(format!(" {unit}")),
                );
                ui.label("Hysteresis");
                ui.add(
                    egui::DragValue::new(&mut trigger.hysteresis)
                        .speed(0.01)
                        .range(0.0..=1e6)
                        .suffix(format!(" {unit}")),
                );
            });
        }
        egui::ComboBox::from_label("Record length")
            .selected_text(format!(
                "{} samples",
                if trigger.samples == 0 {
                    T::DEFAULT_SWEEP
                } else {
                    trigger.samples
                }
            ))
            .show_ui(ui, |ui| {
                let choices: &[usize] = if T::SUPPORTS_VCD {
                    &[
                        4,
                        8,
                        16,
                        32,
                        64,
                        96,
                        128,
                        256,
                        512,
                        1024,
                        MAX_HISTORY_LENGTH,
                    ]
                } else {
                    &[64, 128, 256, 512, 1024, 1536]
                };
                for &samples in choices
                    .iter()
                    .filter(|&&samples| samples <= live.capacity())
                {
                    ui.selectable_value(
                        &mut trigger.samples,
                        samples,
                        format!("{samples} samples"),
                    );
                }
            });
        ui.add(
            egui::Slider::new(&mut trigger.pretrigger, 0..=90)
                .text("Pre-trigger")
                .suffix("%"),
        );
        ui.horizontal(|ui| {
            ui.label("Holdoff");
            ui.add(
                egui::DragValue::new(&mut trigger.holdoff_ms)
                    .range(0.0..=60_000.0)
                    .speed(0.1)
                    .suffix(" ms"),
            );
        });
        let single = trigger.mode == Mode::Single;
        let rearm = single && ui.button("Arm single acquisition").clicked();
        if *trigger != previous || rearm {
            self.follow();
            self.visible_samples = None;
            self.acquisition.reset(
                single
                    .then(|| {
                        live.sample_count()
                            .checked_sub(1)
                            .map(|index| live.event_key(index))
                    })
                    .flatten(),
            );
            ui.ctx().request_repaint();
        }
    }

    fn persistence_settings(&mut self, ui: &mut Ui) {
        ui.label("Overlay aligned sweeps in a triggered mode.");
        let persistence = &mut self.acquisition.persistence;
        for (mode, label) in [
            (Persistence::Off, "Off"),
            (Persistence::Fade, "Fade"),
            (Persistence::Hold, "Hold last six"),
        ] {
            ui.selectable_value(persistence, mode, label);
        }
        if *persistence == Persistence::Off || ui.button("Clear persistence").clicked() {
            self.acquisition.past.clear();
        }
    }

    fn capture_controls(&mut self, ui: &mut Ui, live: &Arc<T>) {
        let frame = Arc::clone(self.frame(live));
        let length = frame.sample_count();
        let frozen = self.frozen.is_some();
        let (icon, hint) = if frozen {
            (Icon::Play, "Go live and follow new samples")
        } else {
            (
                Icon::Pause,
                "Freeze this capture while simulation continues",
            )
        };
        if control_button(ui, icon, frozen, length > 0, hint).clicked() {
            if frozen {
                self.follow();
            } else {
                self.freeze(&frame);
            }
        }
        let frame = Arc::clone(self.frame(live));
        let length = frame.sample_count();
        let range = self.visible_range(length);
        if control_button(
            ui,
            Icon::Minus,
            false,
            range.len() < length,
            "Zoom out on the waveform",
        )
        .clicked()
        {
            self.zoom(length, false);
        }
        if control_button(
            ui,
            Icon::Plus,
            false,
            range.len() > MIN_VISIBLE_SAMPLES,
            "Zoom in on the waveform",
        )
        .clicked()
        {
            self.zoom(length, true);
        }
        if control_button(
            ui,
            Icon::Fit,
            false,
            range.len() < length,
            "Fit the full capture",
        )
        .clicked()
        {
            self.visible_samples = None;
            self.end = None;
        }
        let shift = (range.len() / 2).max(1) as isize;
        if control_button(
            ui,
            Icon::Previous,
            false,
            range.start > 0,
            "Pan to earlier samples",
        )
        .clicked()
        {
            self.move_window(&frame, -shift);
        }
        if control_button(
            ui,
            Icon::Next,
            false,
            range.end < length,
            "Pan to later samples",
        )
        .clicked()
        {
            self.move_window(&frame, shift);
        }
    }

    pub fn is_visible(&self, column: usize) -> bool {
        !self.hidden.contains(&column)
    }

    pub fn show_signal(&mut self, column: usize) {
        self.hidden.remove(&column);
    }

    fn signal_picker<'a>(&mut self, ui: &mut Ui, channels: impl Iterator<Item = (usize, &'a str)>) {
        if ui.button("Show all signals").clicked() {
            self.hidden.clear();
        }
        ui.separator();
        let channels: Vec<_> = channels.collect();
        egui::ScrollArea::vertical().max_height(250.0).show_rows(
            ui,
            25.0,
            channels.len(),
            |ui, rows| {
                for row in rows {
                    let (column, label) = channels[row];
                    let mut visible = self.is_visible(column);
                    if ui.checkbox(&mut visible, label).changed() {
                        if visible {
                            self.show_signal(column);
                        } else {
                            self.hidden.insert(column);
                        }
                    }
                }
            },
        );
    }

    pub fn cursor_area(
        &mut self,
        ui: &Ui,
        frame: &Arc<T>,
        rect: Rect,
        id: egui::Id,
        sample_at: impl Fn(Pos2) -> usize,
    ) -> egui::Response {
        let response = ui.interact(rect, id, Sense::click());
        if let Some(pos) = response
            .interact_pointer_pos()
            .filter(|_| response.clicked())
        {
            self.freeze(frame);
            let marker = usize::from(ui.input(|input| input.modifiers.shift));
            self.markers[marker] = Some(sample_at(pos));
            ui.ctx().request_repaint();
        }
        response
    }

    pub fn markers(&self) -> [Option<usize>; 2] {
        self.markers
    }

    pub fn clear_markers(&mut self) {
        self.markers = [None; 2];
    }
}

pub fn paint_cursors(
    painter: &Painter,
    plot: Rect,
    range: &Range<usize>,
    markers: [Option<usize>; 2],
    x: impl Fn(usize) -> f32,
    badges: bool,
) {
    for ((name, color), marker) in [("A", ORANGE), ("B", BLUE)].into_iter().zip(markers) {
        if let Some(marker) = marker.filter(|marker| range.contains(marker)) {
            let x = x(marker);
            if badges {
                let badge = Rect::from_center_size(pos2(x, plot.center().y), vec2(14.0, 15.0));
                painter.rect_filled(badge, 3.0, color);
                paint::mono(
                    painter,
                    badge.center(),
                    Align2::CENTER_CENTER,
                    name,
                    10.0,
                    BG,
                );
            } else {
                painter.vline(x, plot.y_range(), Stroke::new(1.25, color));
            }
        }
    }
}

impl TimingView {
    pub fn show(&mut self, ui: &mut Ui, live: &Arc<SimulationFrame>) {
        if self.waiting_for_trigger() {
            ui.label("Waiting for a trigger and a complete sweep…");
            return;
        }
        let frame = Arc::clone(self.frame(live));
        let range = self.visible_range(frame.trace.len());
        let channels = &frame.trace_channels;
        if range.is_empty() || channels.is_empty() {
            ui.label(if channels.is_empty() {
                "Add a signal source, output, or stateful component to record a waveform."
            } else {
                "Waiting for simulation updates…"
            });
            return;
        }
        let first = first_update(&frame);
        let trigger_index = self.trigger_index();
        let now = ui.input(|input| input.time);
        let trigger_time = trigger_index.map(|index| frame.event_time(index));
        let use_time = match self.digital_axis {
            AxisMode::Auto => trigger_index.is_some() || self.decoder.enabled(),
            AxisMode::Time => true,
            AxisMode::Updates => false,
        };
        let mut axis_scale = DigitalAxis::new(&frame, &range, use_time);
        if axis_scale.time.is_some()
            && self.visible_samples.is_none()
            && self.end.is_none()
            && let (Some(trigger), Some(span)) = (trigger_time, self.acquisition.digital_time_span)
        {
            let fraction = self.acquisition.trigger.pretrigger as f64 * 0.01;
            axis_scale.time =
                Some((trigger - span * fraction)..=(trigger + span * (1.0 - fraction)));
        }
        decode::show(ui, &frame, &axis_scale, trigger_time, self.decoder);

        // Reserve the same scrollbar space on the fixed ruler and waveform rows.
        let width = ui.available_width();
        let (ruler, _) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
        let axis = waveform_rect(ruler);
        self.cursor_area(ui, &frame, axis, ui.id().with("scope ruler"), |pos| {
            axis_scale.index_at(axis, pos)
        })
        .on_hover_text(CURSOR_HELP);
        let cursor_label = |name, index| format!("{name} #{}", first + index as u64);
        let [a, b] = self.markers;
        let measurement = match (a, b) {
            (Some(a), Some(b)) => Some((
                if axis_scale.time.is_some() {
                    format!(
                        "Δ {}",
                        crate::analog::format_quantity(
                            (frame.event_time(a) - frame.event_time(b)).abs(),
                            "s"
                        )
                    )
                } else {
                    format!("Δ {} updates", a.abs_diff(b))
                },
                format!("{} · {}", cursor_label("A", a), cursor_label("B", b)),
            )),
            (Some(a), None) => Some((cursor_label("A", a), CURSOR_HELP.to_owned())),
            (None, Some(b)) => Some((cursor_label("B", b), CURSOR_HELP.to_owned())),
            (None, None) => None,
        };
        if let Some((caption, details)) = measurement {
            let clear_left = axis.left() - 56.0;
            ui.place(
                Rect::from_min_max(ruler.min, pos2(clear_left - 6.0, ruler.bottom())),
                egui::Label::new(egui::RichText::new(caption).color(MUTED).size(11.5))
                    .truncate()
                    .halign(egui::Align::Min),
            )
            .on_hover_text(details);
            let clear = Rect::from_min_max(
                pos2(clear_left, ruler.top()),
                pos2(axis.left() - 8.0, ruler.bottom()),
            );
            if ui
                .place(clear, egui::Button::new("Clear").small())
                .on_hover_text("Clear both cursors")
                .clicked()
            {
                self.clear_markers();
            }
        }
        let ruler_label = |x, label: &str| {
            paint::mono(
                ui.painter(),
                pos2(x + 2.0, axis.center().y),
                Align2::LEFT_CENTER,
                label,
                10.5,
                MUTED,
            )
        };
        if let Some(time) = &axis_scale.time {
            let divisions = (axis.width() / 85.0).floor().max(1.0) as usize;
            for division in 0..divisions {
                let fraction = division as f32 / divisions as f32;
                let tick = egui::lerp(time.clone(), f64::from(fraction));
                let x = egui::lerp(axis.x_range(), fraction);
                ruler_label(
                    x,
                    &crate::analog::format_quantity(tick - trigger_time.unwrap_or(0.0), "s"),
                );
            }
        } else {
            let dx = axis.width() / range.len() as f32;
            let labels_every = (62.0 / dx).ceil().max(1.0) as usize;
            for offset in (0..range.len()).step_by(labels_every) {
                let index = range.start + offset;
                let x = axis_scale.x(axis, index);
                if x + 32.0 <= axis.right() || offset == 0 {
                    let label = trigger_index.map_or_else(
                        || format!("#{}", first + index as u64),
                        |trigger| format!("{:+}", index as isize - trigger as isize),
                    );
                    ruler_label(x, &label);
                }
            }
        }
        if let Some(index) = trigger_index.filter(|index| range.contains(index)) {
            paint_trigger_badge(ui.painter(), axis, axis_scale.x(axis, index));
        }
        paint_cursors(
            ui.painter(),
            axis,
            &range,
            self.markers(),
            |index| axis_scale.cursor_x(axis, index),
            true,
        );
        let columns: Vec<_> = (0..channels.len())
            .filter(|&column| self.is_visible(column))
            .collect();
        if columns.is_empty() {
            ui.label(NO_VISIBLE_SIGNALS);
        }
        egui::ScrollArea::vertical().show_rows(ui, 27.0, columns.len(), |ui, rows| {
            for row in rows {
                let column = columns[row];
                let node = &channels[column];
                let (rect, _) = ui.allocate_exact_size(vec2(width, 27.0), Sense::hover());
                let plot = waveform_rect(rect);
                let response = self.cursor_area(
                    ui,
                    &frame,
                    plot,
                    ui.id().with(("waveform", column)),
                    |pos| axis_scale.index_at(plot, pos),
                );
                let hover = response
                    .hover_pos()
                    .map(|pos| axis_scale.index_at(plot, pos));
                let value_at = self.markers[0]
                    .or(self.markers[1])
                    .or(hover)
                    .unwrap_or(range.end - 1);
                let value = frame.trace[value_at][column];
                let font = FontId::proportional(12.5);
                let title =
                    paint::one_line(ui.painter(), &node.label, font, TEXT, SIGNAL_GUTTER - 8.0);
                ui.painter().galley(
                    pos2(rect.left(), rect.center().y - title.size().y / 2.0),
                    title,
                    TEXT,
                );
                let value = paint::one_line(
                    ui.painter(),
                    &node.value(value),
                    FontId::monospace(10.5),
                    paint::signal_color(value),
                    VALUE_GUTTER - 6.0,
                );
                ui.painter().galley(
                    pos2(
                        plot.left() - value.size().x - 8.0,
                        rect.center().y - value.size().y / 2.0,
                    ),
                    value,
                    TEXT,
                );

                let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(plot));
                painter.rect_filled(plot, 3.0, BG);
                if let Some(trigger) = trigger_index {
                    for (past, opacity) in self.past_sweeps(now) {
                        if let Some(channel) = past.frame.trace_channels.get(column)
                            && channel.label == node.label
                        {
                            draw_trace(
                                &painter,
                                plot,
                                &past.frame,
                                &past.range,
                                column,
                                channel,
                                |index| axis_scale.aligned_x(plot, past, index, trigger),
                                Some(opacity),
                            );
                        }
                    }
                }
                draw_trace(
                    &painter,
                    plot,
                    &frame,
                    &range,
                    column,
                    node,
                    |index| axis_scale.x(plot, index),
                    None,
                );
                if let Some(index) = trigger_index.filter(|index| range.contains(index)) {
                    paint_trigger(&painter, plot, axis_scale.x(plot, index));
                }
                paint_cursors(
                    &painter,
                    plot,
                    &range,
                    self.markers(),
                    |index| axis_scale.cursor_x(plot, index),
                    false,
                );
                if let Some(index) = hover {
                    response.on_hover_text(format!(
                        "{} · Update #{} · {}\n{CURSOR_HELP}",
                        &node.label,
                        first + index as u64,
                        node.value(frame.trace[index][column])
                    ));
                }
            }
        });
    }
}

pub fn first_update(frame: &SimulationFrame) -> u64 {
    frame
        .updates
        .saturating_add(1)
        .saturating_sub(frame.trace.len() as u64)
}

fn waveform_rect(rect: Rect) -> Rect {
    Rect::from_min_max(
        pos2(rect.left() + SIGNAL_GUTTER + VALUE_GUTTER, rect.top()),
        pos2(
            (rect.right() - 14.0).max(rect.left() + SIGNAL_GUTTER + VALUE_GUTTER + 1.0),
            rect.bottom(),
        ),
    )
}

#[derive(Default, PartialEq)]
enum AxisMode {
    #[default]
    Auto,
    Time,
    Updates,
}

struct DigitalAxis<'a> {
    frame: &'a SimulationFrame,
    range: &'a Range<usize>,
    time: Option<std::ops::RangeInclusive<f64>>,
}

impl<'a> DigitalAxis<'a> {
    fn new(frame: &'a SimulationFrame, range: &'a Range<usize>, use_time: bool) -> Self {
        let time = if use_time && frame.trace_times.len() == frame.trace.len() && range.len() > 1 {
            let start = frame.event_time(range.start);
            let last = frame.event_time(range.end - 1);
            (last > start).then(|| start..=Self::end_time(frame, range))
        } else {
            None
        };
        Self { frame, range, time }
    }

    fn end_time(frame: &SimulationFrame, range: &Range<usize>) -> f64 {
        let last = frame.event_time(range.end - 1);
        let tail =
            (last - frame.event_time(range.start)) / range.len().saturating_sub(1).max(1) as f64;
        if let Some(&next) = frame.trace_times.get(range.end)
            && next > last
        {
            next
        } else {
            last + tail
        }
    }

    fn time_x(&self, plot: Rect, at: f64) -> f32 {
        let time = self.time.as_ref().unwrap();
        let fraction = (at - time.start()) / (time.end() - time.start());
        egui::lerp(plot.x_range(), fraction as f32)
    }

    fn x(&self, plot: Rect, index: usize) -> f32 {
        if self.time.is_some() {
            let at = if index == self.range.end {
                Self::end_time(self.frame, self.range)
            } else {
                self.frame.event_time(index)
            };
            self.time_x(plot, at)
        } else {
            egui::lerp(
                plot.x_range(),
                (index - self.range.start) as f32 / self.range.len() as f32,
            )
        }
    }

    fn cursor_x(&self, plot: Rect, index: usize) -> f32 {
        if self.time.is_some() {
            self.x(plot, index)
        } else {
            (self.x(plot, index) + self.x(plot, index + 1)) * 0.5
        }
    }

    fn index_at(&self, plot: Rect, pointer: Pos2) -> usize {
        let ratio = ((pointer.x - plot.left()) / plot.width()).clamp(0.0, 1.0);
        if let Some(time) = &self.time {
            let at = egui::lerp(time.clone(), f64::from(ratio));
            let index = self.frame.trace_times.partition_point(|time| *time <= at);
            index
                .saturating_sub(1)
                .clamp(self.range.start, self.range.end - 1)
        } else {
            self.range.start
                + ((ratio * self.range.len() as f32) as usize).min(self.range.len() - 1)
        }
    }

    fn aligned_x(
        &self,
        plot: Rect,
        past: &Sweep<SimulationFrame>,
        index: usize,
        trigger: usize,
    ) -> f32 {
        if self.time.is_some() && past.frame.trace_times.len() == past.frame.trace.len() {
            let at = if index == past.range.end {
                Self::end_time(&past.frame, &past.range)
            } else {
                past.frame.event_time(index)
            };
            self.time_x(
                plot,
                self.frame.event_time(trigger) + (at - past.frame.event_time(past.edge)),
            )
        } else {
            let offset =
                (trigger as f32 - self.range.start as f32) + (index as f32 - past.edge as f32);
            plot.left() + offset * plot.width() / self.range.len() as f32
        }
    }
}

pub(crate) fn paint_trigger_badge(painter: &Painter, plot: Rect, x: f32) {
    if plot.x_range().contains(x) {
        let badge = Rect::from_center_size(pos2(x, plot.center().y), vec2(14.0, 15.0));
        painter.rect_filled(badge, 3.0, ORANGE);
        paint::mono(
            painter,
            badge.center(),
            Align2::CENTER_CENTER,
            "T",
            10.0,
            BG,
        );
    }
}

pub(crate) fn paint_trigger(painter: &Painter, plot: Rect, x: f32) {
    if plot.x_range().contains(x) {
        painter.vline(
            x,
            plot.y_range(),
            Stroke::new(1.0, ORANGE.gamma_multiply(0.75)),
        );
    }
}

fn draw_trace(
    painter: &Painter,
    plot: Rect,
    frame: &SimulationFrame,
    range: &Range<usize>,
    column: usize,
    node: &TraceChannel,
    x_at: impl Fn(usize) -> f32,
    persistence: Option<f32>,
) {
    let opacity = persistence.unwrap_or(1.0);
    let value = |index: usize| frame.trace[index][column];
    let bus = node.bits > 1
        || range
            .clone()
            .any(|index| matches!(value(index), Signal::Bits(_, 2..)));
    if persistence.is_none() {
        let every = range.len().div_ceil((plot.width() / 8.0).max(1.0) as usize);
        for index in range.clone().step_by(every) {
            painter.vline(
                x_at(index),
                plot.y_range(),
                Stroke::new(1.0, BORDER.gamma_multiply(0.5)),
            );
        }
    }
    if bus {
        let mut start = range.start;
        for end in range.start + 1..=range.end {
            if end < range.end && value(end) == value(start) {
                continue;
            }
            let signal = value(start);
            draw_bus(
                painter,
                plot,
                x_at(start),
                x_at(end),
                signal,
                node,
                persistence,
            );
            start = end;
        }
    } else {
        let mut previous = None;
        let mut start = range.start;
        for end in range.start + 1..=range.end {
            let signal = value(start);
            if end < range.end && value(end) == signal {
                continue;
            }
            let x = x_at(start);
            let y = match signal {
                Signal::Bits(0, _) => plot.bottom() - 6.0,
                Signal::Bits(_, _) => plot.top() + 6.0,
                _ => plot.center().y,
            };
            let stroke = Stroke::new(1.75, paint::signal_color(signal).gamma_multiply(opacity));
            if let Some(old_y) = previous {
                painter.line_segment([pos2(x, old_y), pos2(x, y)], stroke);
            }
            painter.hline(x..=x_at(end), y, stroke);
            previous = Some(y);
            start = end;
        }
    }
}

fn draw_bus(
    painter: &Painter,
    plot: Rect,
    left: f32,
    right: f32,
    signal: Signal,
    node: &TraceChannel,
    persistence: Option<f32>,
) {
    let y = plot.center().y;
    let edge = ((right - left) * 0.3).min(4.0);
    let top = plot.top() + 5.0;
    let bottom = plot.bottom() - 5.0;
    let color = match signal {
        Signal::Bits(_, _) => BLUE,
        Signal::Z => DIM,
        _ => paint::signal_color(signal),
    };
    let color = color.gamma_multiply(persistence.unwrap_or(1.0));
    painter.add(egui::Shape::convex_polygon(
        vec![
            pos2(left, y),
            pos2(left + edge, top),
            pos2(right - edge, top),
            pos2(right, y),
            pos2(right - edge, bottom),
            pos2(left + edge, bottom),
        ],
        color.gamma_multiply(0.13),
        Stroke::new(1.15, color),
    ));
    if persistence.is_some() {
        return;
    }
    let text = node.value(signal);
    if right - left > text.len() as f32 * 6.4 + 10.0 {
        paint::mono(
            painter,
            pos2((left + right) / 2.0, y),
            Align2::CENTER_CENTER,
            &text,
            10.5,
            color,
        );
    }
}

pub fn vcd(frame: &SimulationFrame, range: Range<usize>) -> Option<String> {
    let channels = &frame.trace_channels;
    let first = frame.trace.get(range.start)?;
    if channels.is_empty() || range.is_empty() {
        return None;
    }
    let timed = frame.trace_times.len() == frame.trace.len();
    let origin = frame.trace_times.get(range.start).copied().unwrap_or(0.0);
    let basis = if timed {
        "Elapsed simulation time in nanoseconds."
    } else {
        "One tick per simulation update."
    };
    let mut output = format!(
        "$timescale 1 ns $end\n$comment Capture starts at update {}. {basis} $end\n$scope module circuit $end\n",
        first_update(frame) + range.start as u64
    );
    let widths: Vec<_> = channels
        .iter()
        .enumerate()
        .map(|(column, node)| {
            let width = frame
                .trace
                .range(range.clone())
                .filter_map(|sample| match sample[column] {
                    Signal::Bits(_, width) => Some(width),
                    _ => None,
                })
                .max()
                .unwrap_or(node.bits);
            let mut reference: String = node
                .label
                .chars()
                .map(|ch| {
                    if ch.is_ascii_alphanumeric() || ch == '_' {
                        ch
                    } else {
                        '_'
                    }
                })
                .collect();
            if !reference.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_') {
                reference.insert(0, '_');
            }
            let _ = writeln!(
                output,
                "$var wire {width} s{column} {reference}_{column} $end"
            );
            width
        })
        .collect();
    output.push_str("$upscope $end\n$enddefinitions $end\n#0\n$dumpvars\n");
    for (column, &signal) in first.iter().enumerate() {
        vcd_value(&mut output, widths[column], column, signal);
    }
    output.push_str("$end\n");
    for row in range.start + 1..range.end {
        let tick = if timed {
            ((frame.trace_times[row] - origin).max(0.0) * 1e9).round() as u64
        } else {
            (row - range.start) as u64
        };
        let _ = writeln!(output, "#{tick}");
        for (column, (&before, &after)) in frame.trace[row - 1]
            .iter()
            .zip(&frame.trace[row])
            .enumerate()
        {
            if before != after {
                vcd_value(&mut output, widths[column], column, after);
            }
        }
    }
    Some(output)
}

fn vcd_value(output: &mut String, width: u8, column: usize, signal: Signal) {
    let (prefix, separator) = if width == 1 { ("", "") } else { ("b", " ") };
    match signal {
        Signal::Bits(value, _) => {
            let _ = writeln!(
                output,
                "{prefix}{value:0width$b}{separator}s{column}",
                width = width as usize
            );
        }
        Signal::Z => {
            let _ = writeln!(output, "{prefix}z{separator}s{column}");
        }
        Signal::Unknown | Signal::Conflict => {
            let _ = writeln!(output, "{prefix}x{separator}s{column}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::{Circuit, Kind, Node, Point};

    fn capture(updates: u64, rows: Vec<Vec<Signal>>) -> Arc<SimulationFrame> {
        let mut frame = SimulationFrame::default();
        frame.updates = updates;
        frame.trace = rows.into();
        Arc::new(frame)
    }

    #[test]
    fn zoom_and_pan_keep_the_capture_stable_until_following_live() {
        let live = capture(100, vec![vec![Signal::Bits(0, 1)]; 12]);
        let newer = capture(140, vec![vec![Signal::Bits(1, 1)]; 12]);
        let mut view = TimingView::default();
        assert_eq!(view.visible_range(12), 0..12);
        view.zoom(12, true);
        assert_eq!(view.visible_range(12), 6..12);
        view.move_window(&live, -3);
        assert_eq!(view.visible_range(12), 3..9);
        assert!(Arc::ptr_eq(view.frame(&newer), &live));
        view.markers = [Some(5), Some(7)];
        view.zoom(12, true);
        assert!(view.visible_range(12).contains(&5));
        view.follow();
        assert!(Arc::ptr_eq(view.frame(&newer), &newer));
        assert_eq!(view.markers, [None; 2]);
        assert_eq!(view.visible_range(12).end, 12);
    }

    #[test]
    fn rendered_digital_sweep_shows_the_trigger_and_exports_its_record() {
        let node = Node::new(Kind::Clock, Point(0, 0), "CLK");
        let mut frame = capture(
            10,
            [0, 0, 0, 1, 1, 1, 0, 0]
                .into_iter()
                .map(|bit| vec![Signal::Bits(bit, 1)])
                .collect(),
        );
        let owned = Arc::make_mut(&mut frame);
        owned.trace_channels = Arc::new(vec![TraceChannel::root(0, &node)]);
        owned.trace_times = [0.0, 0.001, 0.002, 0.004, 0.005, 0.007, 0.008, 0.009].into();
        let mut view = TimingView::default();
        view.acquisition.trigger.mode = Mode::Normal;
        view.acquisition.trigger.samples = 4;
        let ctx = egui::Context::default();
        let mut expanded = false;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            view.toolbar(ui, &frame, &mut expanded);
            view.show(ui, &frame);
        });
        output.textures_delta.clear();
        let labels = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(labels.contains(&"T"));
        assert!(labels.contains(&"Triggered"));
        let range = view.export_range(frame.trace.len());
        assert_eq!(range, 2..6);
        let export = vcd(&frame, range).unwrap();
        assert!(export.contains("Capture starts at update 5"));
        assert!(export.contains("#2000000\n1s0"));
        assert!(!export.contains("0s0\n#"));
    }

    #[test]
    fn vcd_preserves_bus_width_floating_values_and_capture_offset() {
        let mut circuit = Circuit::default();
        let clock = Node::new(Kind::Clock, Point(0, 0), "CLK");
        let mut bus = Node::new(Kind::Output, Point(60, 0), "data bus");
        bus.bits = 4;
        circuit.nodes = vec![clock, bus];
        let mut frame = capture(
            14,
            vec![
                vec![Signal::Bits(0, 1), Signal::Z],
                vec![Signal::Bits(1, 1), Signal::Bits(10, 4)],
                vec![Signal::Bits(1, 1), Signal::Conflict],
            ],
        );
        Arc::make_mut(&mut frame).trace_channels = Arc::new(
            circuit
                .nodes
                .iter()
                .enumerate()
                .map(|(index, node)| TraceChannel::root(index, node))
                .collect(),
        );
        let text = vcd(&frame, 0..frame.trace.len()).unwrap();
        assert!(text.contains("Capture starts at update 12."));
        assert!(text.contains("$var wire 1 s0 CLK_0 $end\n$var wire 4 s1 data_bus_1 $end"));
        assert!(text.ends_with("#0\n$dumpvars\n0s0\nbz s1\n$end\n#1\n1s0\nb1010 s1\n#2\nbx s1\n"));

        // Optionally check the generated dump with GTKWave's command-line reader.
        if let Some(reader) = std::env::var_os("GTK_WAVE_VCD_READER") {
            let dir = tempfile::tempdir().unwrap();
            let input = dir.path().join("capture.vcd");
            std::fs::write(&input, &text).unwrap();
            let result = std::process::Command::new(reader)
                .arg(input)
                .arg(dir.path().join("capture.fst"))
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            assert!(
                std::fs::metadata(dir.path().join("capture.fst"))
                    .unwrap()
                    .len()
                    > 0
            );
        }
    }
}
