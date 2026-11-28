use super::*;
use crate::analog::op_amp::{
    Effect, FrequencyConditions, OpAmpSettings, Parameter, Preset, Region, SwingConditions,
    SwingStatus, maximum_undistorted_swing, output_swing,
};

// TI SNOSBS0D Figure 11, 25 °C, ±15 V. Digitized magnitude pairs in mA and V.
const LM101A_SWING_REFERENCE: [(f64, f64); 12] = [
    (1.0, 14.2),
    (3.0, 14.1),
    (8.0, 13.9),
    (13.0, 13.4),
    (18.0, 12.8),
    (21.0, 12.1),
    (23.0, 11.6),
    (24.0, 11.1),
    (25.84, 8.0),
    (26.17, 6.0),
    (26.33, 4.0),
    (26.39, 0.5),
];

pub(super) fn properties(ui: &mut Ui, settings: &mut OpAmpSettings) {
    inspector_row(ui, "Model preset", |ui| {
        // Keep the field aligned with the other inputs and anchor its menu to the left edge.
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            egui::ComboBox::from_id_salt("model preset")
                .width(ui.available_width())
                .wrap_mode(egui::TextWrapMode::Truncate)
                .selected_text(settings.preset().map_or("Custom", Preset::label))
                .show_ui(ui, |ui| {
                    for preset in Preset::ALL {
                        let selected = settings.preset() == Some(preset);
                        if ui.selectable_label(selected, preset.label()).clicked() {
                            *settings = OpAmpSettings::from_preset(preset);
                        }
                    }
                });
        });
    });
    let reset = settings
        .source_preset()
        .filter(|_| settings.preset().is_none());
    let any_enabled = Effect::ALL.iter().any(|&effect| settings.enabled(effect));
    if reset.is_some() || any_enabled {
        ui.horizontal_wrapped(|ui| {
            if let Some(preset) = reset {
                if ui
                    .small_button("Reset preset")
                    .on_hover_text(format!("Reset to {}", preset.label()))
                    .clicked()
                {
                    settings.reset_preset();
                }
            }
            if any_enabled
                && ui
                    .small_button("Disable all")
                    .on_hover_text("Disable all effects")
                    .clicked()
            {
                settings.disable_all();
            }
        });
    }
    ui.add_space(3.0);
    for effect in Effect::ALL {
        let mut enabled = settings.enabled(effect);
        let mut details = egui::collapsing_header::CollapsingState::load_with_default_open(
            ui.ctx(),
            ui.make_persistent_id(effect.label()),
            effect == Effect::OutputSwing && enabled,
        );
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        let (name, controls) = row.split_left_right_at_x((row.right() - 46.0).max(row.left()));
        {
            let name = ui
                .new_child(
                    egui::UiBuilder::new()
                        .max_rect(name)
                        .layout(Layout::left_to_right(Align::Center)),
                )
                .add(
                    egui::Label::new(RichText::new(effect.label()).size(12.5))
                        .truncate()
                        .sense(Sense::click()),
                )
                .on_hover_text(effect.label());
            let mut controls = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(controls)
                    .layout(Layout::right_to_left(Align::Center)),
            );
            controls.spacing_mut().item_spacing.x = 0.0;
            controls.spacing_mut().indent = 20.0;
            let tick = controls
                .checkbox(&mut enabled, "")
                .on_hover_text(format!("Toggle {}", effect.label().to_lowercase()));
            tick.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::Checkbox,
                    ui.is_enabled(),
                    enabled,
                    effect.label(),
                )
            });
            let details_label = format!("{} parameters", effect.label());
            let disclosure = details
                .show_toggle_button(&mut controls, egui::collapsing_header::paint_default_icon)
                .on_hover_text(&details_label);
            disclosure.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::Button,
                    ui.is_enabled(),
                    details.is_open(),
                    details_label.as_str(),
                )
            });
            if name.clicked() {
                enabled = !enabled;
            }
            if tick.changed() || name.clicked() {
                settings.set_enabled(effect, enabled);
            }
        }
        details.show_body_unindented(ui, |ui| {
            if !settings.enabled(effect) {
                ui.disable();
            }
            for &parameter in effect.parameters() {
                let mut value = settings.value(parameter);
                if edit_value(
                    ui,
                    parameter.label(),
                    parameter.unit(),
                    &mut value,
                    parameter.range(),
                ) {
                    if let Err(message) = settings.set_value(parameter, value) {
                        text(ui, message, 11.0, ORANGE);
                    }
                }
            }
        });
    }
}

fn edit_value(
    ui: &mut Ui,
    caption: &str,
    unit: &str,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
) -> bool {
    let speed = (value.abs() * 0.01).max(0.001);
    inspector_row(ui, caption, |ui| {
        ui.spacing_mut().button_padding.x = 4.0;
        ui.style_mut()
            .text_styles
            .insert(egui::TextStyle::Monospace, FontId::monospace(11.0));
        quantity_drag(ui, caption, value, unit, range, speed).changed()
    })
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum Plot {
    #[default]
    OutputSwing,
    FullPower,
}

impl Plot {
    const ALL: [Self; 2] = [Self::OutputSwing, Self::FullPower];

    fn label(self) -> &'static str {
        match self {
            Self::OutputSwing => "Output swing vs. current",
            Self::FullPower => "Full-power response",
        }
    }

    fn axis_labels(self) -> [&'static str; 2] {
        match self {
            Self::OutputSwing => ["Output current (mA)", "Output swing (V)"],
            Self::FullPower => ["Frequency (Hz)", "Output swing (Vpp)"],
        }
    }

    fn units(self) -> [&'static str; 2] {
        match self {
            Self::OutputSwing => ["A", "V"],
            Self::FullPower => ["Hz", "Vpp"],
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct PreviewConditions {
    rails: SwingConditions,
    load: f64,
    gain: f64,
    bias: f64,
}

impl Default for PreviewConditions {
    fn default() -> Self {
        Self {
            rails: SwingConditions {
                positive_rail_v: 15.0,
                negative_rail_v: -15.0,
                temperature_c: 25.0,
            },
            load: 2_000.0,
            gain: 1.0,
            bias: 0.0,
        }
    }
}

struct PlotPoint {
    x: f64,
    y: Option<f64>,
    region: Region,
    status: SwingStatus,
}

impl PlotPoint {
    fn bound(&self) -> Option<f64> {
        if self.status == SwingStatus::Bounded {
            self.y
        } else {
            None
        }
    }
}

struct CachedPreview {
    settings: OpAmpSettings,
    conditions: PreviewConditions,
    plot: Plot,
    series: [Vec<PlotPoint>; 2],
}

impl CachedPreview {
    fn new(settings: OpAmpSettings, conditions: PreviewConditions, plot: Plot) -> Self {
        let series = match plot {
            Plot::OutputSwing => {
                let extent = if settings.enabled(Effect::CurrentLimit) {
                    settings
                        .value(Parameter::SourceLimit)
                        .max(settings.value(Parameter::SinkLimit))
                        * 1.25
                } else {
                    0.04
                };
                let output = output_swing(&settings, conditions.rails, extent, 81);
                [output.source, output.sink].map(|series| {
                    series
                        .into_iter()
                        .map(|sample| PlotPoint {
                            x: sample.output_current_a,
                            y: sample.output_voltage_v,
                            status: sample.status,
                            region: sample.region,
                        })
                        .collect()
                })
            }
            Plot::FullPower => {
                let frequencies = std::array::from_fn::<_, 101, _>(|index| {
                    10_f64.powf(2.0 + index as f64 / 20.0)
                });
                let samples = maximum_undistorted_swing(
                    &settings,
                    FrequencyConditions {
                        positive_rail_v: conditions.rails.positive_rail_v,
                        negative_rail_v: conditions.rails.negative_rail_v,
                        temperature_c: conditions.rails.temperature_c,
                        load_ohms: conditions.load,
                        closed_loop_gain: conditions.gain,
                        output_bias_v: conditions.bias,
                    },
                    &frequencies,
                );
                [
                    samples
                        .into_iter()
                        .map(|sample| PlotPoint {
                            x: sample.frequency_hz,
                            y: sample.output_peak_to_peak_v,
                            region: sample.region,
                            status: sample.status,
                        })
                        .collect(),
                    Vec::new(),
                ]
            }
        };
        Self {
            settings,
            conditions,
            plot,
            series,
        }
    }
}

pub(super) fn characteristics(ui: &mut Ui, settings: OpAmpSettings) {
    ui.add_space(5.0);
    egui::CollapsingHeader::new(RichText::new("Characteristic curves").size(12.5).strong())
        .default_open(true)
        .show_unindented(ui, |ui| {
            let id = ui.id().with("op-amp preview");
            let cached = ui.data(|data| data.get_temp::<Arc<CachedPreview>>(id));
            let mut conditions = cached
                .as_ref()
                .map_or_else(PreviewConditions::default, |cache| cache.conditions);
            let mut plot = cached.as_ref().map_or(Plot::default(), |cache| cache.plot);
            egui::ComboBox::from_id_salt("characteristic plot")
                .width(ui.available_width())
                .wrap_mode(egui::TextWrapMode::Truncate)
                .selected_text(plot.label())
                .show_ui(ui, |ui| {
                    for choice in Plot::ALL {
                        ui.selectable_value(&mut plot, choice, choice.label());
                    }
                });
            egui::CollapsingHeader::new(RichText::new("Plot conditions").size(12.0).color(MUTED))
                .show_unindented(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    edit_value(
                        ui,
                        "Positive rail",
                        "V",
                        &mut conditions.rails.positive_rail_v,
                        -1000.0..=1000.0,
                    );
                    edit_value(
                        ui,
                        "Negative rail",
                        "V",
                        &mut conditions.rails.negative_rail_v,
                        -1000.0..=1000.0,
                    );
                    if plot == Plot::FullPower {
                        edit_value(
                            ui,
                            "Resistive load",
                            "Ω",
                            &mut conditions.load,
                            0.001..=1e12,
                        );
                        edit_value(
                            ui,
                            "Closed-loop gain",
                            "V/V",
                            &mut conditions.gain,
                            1.0..=1e6,
                        );
                        edit_value(
                            ui,
                            "Output DC bias",
                            "V",
                            &mut conditions.bias,
                            -1000.0..=1000.0,
                        );
                    }
                });
            let preview = cached
                .filter(|cache| {
                    cache.conditions == conditions
                        && cache.settings == settings
                        && cache.plot == plot
                })
                .unwrap_or_else(|| {
                    let cache = Arc::new(CachedPreview::new(settings, conditions, plot));
                    ui.data_mut(|data| data.insert_temp(id, Arc::clone(&cache)));
                    cache
                });
            let reference_id = id.with("reference overlay");
            let mut reference_on = ui
                .data(|data| data.get_temp::<bool>(reference_id))
                .unwrap_or(false);
            let reference = if preview.plot == Plot::OutputSwing {
                let matches_conditions = conditions.rails.positive_rail_v == 15.0
                    && conditions.rails.negative_rail_v == -15.0
                    && conditions.rails.temperature_c == 25.0;
                ui.add_enabled(
                    matches_conditions,
                    egui::Checkbox::new(
                        &mut reference_on,
                        RichText::new("TI LM101A reference").size(12.5),
                    ),
                )
                .on_disabled_hover_text("TI Figure 11 uses ±15 V and 25 °C");
                if reference_on && !matches_conditions {
                    ui.label(
                        RichText::new("Reference uses ±15 V and 25 °C")
                            .size(11.0)
                            .color(MUTED),
                    );
                }
                ui.data_mut(|data| data.insert_temp(reference_id, reference_on));
                matches_conditions && reference_on
            } else {
                false
            };
            characteristic_plot(ui, preview.plot, &preview.series, reference);
        });
}

// Draws and hit-tests O(n) fixture samples using O(n) transient paint storage.
fn characteristic_plot(ui: &mut Ui, kind: Plot, lines: &[Vec<PlotPoint>; 2], reference: bool) {
    let width = ui.available_width().max(1.0);
    let (bounds, response) = ui.allocate_exact_size(vec2(width, 156.0), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Other, true, kind.label()));
    let painter = ui.painter_at(bounds);
    painter.rect_filled(bounds, 5.0, BG);
    let plot = Rect::from_min_max(
        bounds.left_top() + vec2(37.0, 24.0),
        bounds.right_bottom() - vec2(16.0, 35.0),
    );
    if !plot.is_positive() {
        return;
    }

    let samples = || lines.iter().flatten();
    let reference_points = if reference {
        LM101A_SWING_REFERENCE.as_slice()
    } else {
        &[]
    };
    let voltage_span = samples()
        .filter_map(PlotPoint::bound)
        .map(f64::abs)
        .chain(reference_points.iter().map(|&(_, voltage)| voltage))
        .fold(1.0_f64, f64::max);
    let (x_min, x_max, y_min) = match kind {
        Plot::OutputSwing => {
            let current_span = samples()
                .map(|point| point.x.abs())
                .chain(
                    reference_points
                        .iter()
                        .map(|&(milliamps, _)| milliamps * 1e-3),
                )
                .reduce(f64::max)
                .filter(|span| *span > 0.0)
                .unwrap_or(0.001);
            (-current_span, current_span, -voltage_span)
        }
        Plot::FullPower => (2.0, 7.0, 0.0),
    };
    let x_axis = |value: f64| match kind {
        Plot::OutputSwing => value,
        Plot::FullPower => value.log10(),
    };
    let position = |x: f64, y: f64| {
        pos2(
            plot.left() + ((x_axis(x) - x_min) / (x_max - x_min)) as f32 * plot.width(),
            plot.bottom() - ((y - y_min) / (voltage_span - y_min)) as f32 * plot.height(),
        )
    };
    let tick_font = FontId::proportional(10.0);
    let x_ticks = match kind {
        Plot::OutputSwing => vec![
            (x_min, tick_value(x_min * 1e3)),
            (0.0, "0".into()),
            (x_max, tick_value(x_max * 1e3)),
        ],
        Plot::FullPower => [
            (100.0, "100"),
            (10_000.0, "10k"),
            (1_000_000.0, "1M"),
            (10_000_000.0, "10M"),
        ]
        .into_iter()
        .map(|(hz, label)| (hz, label.into()))
        .collect(),
    };
    for (index, (value, label)) in x_ticks.iter().enumerate() {
        let x = position(*value, 0.0).x;
        painter.vline(x, plot.y_range(), Stroke::new(1.0, BORDER));
        let alignment = if index == 0 {
            Align2::LEFT_TOP
        } else if index + 1 == x_ticks.len() {
            Align2::RIGHT_TOP
        } else {
            Align2::CENTER_TOP
        };
        painter.text(
            pos2(x, plot.bottom() + 3.0),
            alignment,
            label,
            tick_font.clone(),
            MUTED,
        );
    }
    for value in [y_min, (y_min + voltage_span) * 0.5, voltage_span] {
        let y = position(x_ticks[0].0, value).y;
        painter.hline(plot.x_range(), y, Stroke::new(1.0, BORDER));
        painter.text(
            pos2(plot.left() - 4.0, y),
            Align2::RIGHT_CENTER,
            tick_value(value),
            tick_font.clone(),
            MUTED,
        );
    }
    let [x_label, y_label] = kind.axis_labels();
    painter.text(
        bounds.left_top() + vec2(8.0, 4.0),
        Align2::LEFT_TOP,
        y_label,
        FontId::proportional(11.0),
        TEXT,
    );
    painter.text(
        pos2(bounds.center().x, bounds.bottom() - 4.0),
        Align2::CENTER_BOTTOM,
        x_label,
        FontId::proportional(11.0),
        TEXT,
    );

    let plot_painter = painter.with_clip_rect(plot.expand(2.0));
    if reference {
        for side in [-1.0, 1.0] {
            let path: Vec<_> = reference_points
                .iter()
                .map(|&(milliamps, voltage)| position(side * milliamps * 1e-3, side * voltage))
                .collect();
            plot_painter.extend(egui::Shape::dashed_line(
                &path,
                Stroke::new(1.2, ORANGE),
                4.0,
                3.0,
            ));
        }
    }
    for (line, color) in lines.iter().zip([BLUE, MINT]) {
        let mut previous = None;
        for point in line {
            let Some(voltage) = point.bound() else {
                previous = None;
                continue;
            };
            let next = position(point.x, voltage);
            if let Some(start) = previous {
                plot_painter.line_segment([start, next], Stroke::new(1.8, color));
            }
            if previous.is_none()
                || kind == Plot::OutputSwing
                    && matches!(point.region, Region::SourceLimit | Region::SinkLimit)
            {
                plot_painter.circle_filled(next, 2.5, color);
            }
            previous = Some(next);
        }
    }
    if kind == Plot::OutputSwing {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Source").size(11.0).color(BLUE));
            ui.label(RichText::new("Sink").size(11.0).color(MINT));
        });
    }
    if reference {
        ui.label(
            RichText::new("TI Fig. 11 · typical · ±15 V, 25 °C")
                .size(11.0)
                .color(ORANGE),
        );
    }
    if let Some(pointer) = response
        .hover_pos()
        .filter(|pointer| plot.contains(*pointer))
    {
        let x_coord = x_min + f64::from((pointer.x - plot.left()) / plot.width()) * (x_max - x_min);
        let line = &lines[usize::from(kind == Plot::OutputSwing && x_coord < 0.0)];
        if let Some(point) = line.iter().min_by(|left, right| {
            (x_axis(left.x) - x_coord)
                .abs()
                .total_cmp(&(x_axis(right.x) - x_coord).abs())
        }) {
            let x = position(point.x, 0.0).x;
            plot_painter.vline(x, plot.y_range(), Stroke::new(1.0, DIM));
            let [x_unit, y_unit] = kind.units();
            let detail = if let Some(voltage) = point.bound() {
                plot_painter.circle_filled(position(point.x, voltage), 3.2, TEXT);
                format!(
                    "{} · {}",
                    format_quantity(voltage, y_unit),
                    point.region.label()
                )
            } else {
                status_label(kind, point.status).into()
            };
            ui.label(
                RichText::new(format!("{} · {detail}", format_quantity(point.x, x_unit)))
                    .size(11.0),
            );
            return;
        }
    }
    let summary = samples().next().and_then(|first| {
        if first.status != SwingStatus::Bounded
            && samples().all(|sample| sample.status == first.status)
        {
            Some(status_label(kind, first.status))
        } else if kind == Plot::OutputSwing
            && samples().any(|sample| sample.status == SwingStatus::Unbounded)
            && samples().all(|sample| {
                matches!(
                    sample.status,
                    SwingStatus::Unbounded | SwingStatus::Infeasible
                )
            })
        {
            Some("Voltage is unlimited within the current limits")
        } else {
            None
        }
    });
    if let Some(summary) = summary {
        ui.label(RichText::new(summary).size(11.0).color(MUTED));
    }
}

fn status_label(plot: Plot, status: SwingStatus) -> &'static str {
    if plot == Plot::FullPower && status == SwingStatus::Infeasible {
        "Output bias outside model limits"
    } else {
        status.label()
    }
}

fn tick_value(value: f64) -> String {
    if value == 0.0 {
        "0".into()
    } else if value.abs() >= 1_000.0 || value.abs() < 0.01 {
        format!("{value:.0e}")
    } else if value.abs() >= 10.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.2}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .into()
    }
}
