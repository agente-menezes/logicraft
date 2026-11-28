use super::*;
use crate::analog::semiconductor::preview::{Curve, Plot, Reference};
use crate::analog::semiconductor::{Effect, Family, Parameter, Preset, Settings};

pub(super) fn properties(ui: &mut Ui, settings: &mut Settings) {
    let family = settings.family();
    ui.label(RichText::new("Model preset").size(12.5).color(MUTED));
    egui::ComboBox::from_id_salt("semiconductor preset")
        .width((ui.available_width() - 8.0).max(1.0))
        .selected_text(settings.preset().map_or("Custom", Preset::label))
        .show_ui(ui, |ui| {
            for &preset in family.presets() {
                if ui
                    .selectable_label(settings.preset() == Some(preset), preset.label())
                    .clicked()
                {
                    *settings = Settings::from_preset(family, preset).unwrap();
                }
            }
        });
    if settings.preset().is_none()
        && let Some(preset) = settings.source_preset()
    {
        if ui
            .small_button(format!("Reset to {}", preset.label()))
            .clicked()
        {
            settings.reset_preset();
        }
    }
    if family != Family::Diode {
        let labels = if family == Family::Bjt {
            ["NPN", "PNP"]
        } else {
            ["N-channel", "P-channel"]
        };
        let mut negative = settings.negative();
        inspector_row(ui, "Polarity", |ui| {
            egui::ComboBox::from_id_salt("polarity")
                .width(ui.spacing().interact_size.x - 4.0)
                .selected_text(labels[usize::from(negative)])
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut negative, false, labels[0]);
                    ui.selectable_value(&mut negative, true, labels[1]);
                });
        });
        settings.set_negative(negative);
    }
    parameter_group(ui, settings, family.base_parameters());
    let any_enabled = family
        .effects()
        .iter()
        .any(|&effect| settings.enabled(effect));
    if ui
        .add_enabled(
            any_enabled,
            egui::Button::new("Disable all effects").small(),
        )
        .clicked()
    {
        settings.disable_all();
    }
    for &effect in family.effects() {
        let label = effect.label(family);
        let mut enabled = settings.enabled(effect);
        let id = ui.make_persistent_id(label);
        let (arrow, _, _) =
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false)
                .show_header(ui, |ui| {
                    if ui
                        .checkbox(&mut enabled, RichText::new(label).size(12.5))
                        .changed()
                    {
                        settings.set_enabled(effect, enabled);
                    }
                })
                .body(|ui| {
                    if !settings.enabled(effect) {
                        ui.disable();
                    }
                    parameter_group(ui, settings, effect.parameters(family));
                });
        arrow.on_hover_text(format!("{label} parameters"));
    }
}

fn parameter_group(ui: &mut Ui, settings: &mut Settings, parameters: &[Parameter]) {
    for &parameter in parameters {
        let mut value = settings.value(parameter);
        if field(
            ui,
            parameter.label(),
            parameter.unit(),
            &mut value,
            parameter.range(),
        ) && let Err(message) = settings.set_value(parameter, value)
        {
            text(ui, message, 11.0, ORANGE);
        }
    }
}

fn field(
    ui: &mut Ui,
    label: &str,
    unit: &str,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
) -> bool {
    let speed = if *value == 0.0 {
        0.01
    } else {
        value.abs() * 0.01
    };
    inspector_row(ui, label, |ui| {
        quantity_drag(ui, label, value, unit, range, speed).changed()
    })
}

struct CachedCurve {
    settings: Settings,
    values: [f64; 3],
    temperature: Option<f64>,
    curve: Curve,
}

pub(super) fn characteristics(ui: &mut Ui, settings: Settings) {
    ui.add_space(5.0);
    egui::CollapsingHeader::new(RichText::new("Characteristic curves").size(12.5).strong())
        .default_open(true)
        .show(ui, |ui| {
            let plots = Plot::for_family(settings.family());
            let selection = ui.id().with("semiconductor plot");
            let mut index = ui
                .data(|data| data.get_temp::<usize>(selection))
                .filter(|&index| index < plots.len())
                .unwrap_or(0);
            egui::ComboBox::from_id_salt(selection)
                .width((ui.available_width() - 8.0).max(1.0))
                .selected_text(plots[index].label())
                .show_ui(ui, |ui| {
                    for (candidate, plot) in plots.iter().enumerate() {
                        ui.selectable_value(&mut index, candidate, plot.label());
                    }
                });
            ui.data_mut(|data| data.insert_temp(selection, index));
            let plot = plots[index];
            let cache_id = selection.with((settings.family() as u8, index));
            let cached = ui.data(|data| data.get_temp::<Arc<CachedCurve>>(cache_id));
            let mut values = cached
                .as_ref()
                .map_or_else(|| plot.defaults(), |cached| cached.values);
            let mut temperature = cached.as_ref().and_then(|cached| cached.temperature);
            egui::CollapsingHeader::new("Plot conditions").show(ui, |ui| {
                for (value, setting) in values.iter_mut().zip(plot.fields()) {
                    field(
                        ui,
                        setting.label,
                        setting.unit,
                        value,
                        setting.range.clone(),
                    );
                }
                if settings.enabled(Effect::Temperature) {
                    let mut override_temperature = temperature.is_some();
                    ui.checkbox(
                        &mut override_temperature,
                        RichText::new("Set preview temperature").size(12.5),
                    );
                    if override_temperature {
                        let parameter = Parameter::JunctionTemperature;
                        let value = temperature.get_or_insert_with(|| settings.value(parameter));
                        field(
                            ui,
                            "Preview temperature",
                            parameter.unit(),
                            value,
                            parameter.range(),
                        );
                    } else {
                        temperature = None;
                    }
                }
            });
            let mut preview_settings = settings;
            if let Some(value) = temperature {
                let _ = preview_settings.set_value(Parameter::JunctionTemperature, value);
            }
            let cached = cached
                .filter(|cache| {
                    cache.settings == settings
                        && cache.values == values
                        && cache.temperature == temperature
                })
                .unwrap_or_else(|| {
                    let cache = Arc::new(CachedCurve {
                        settings,
                        values,
                        temperature,
                        curve: plot.evaluate(preview_settings, values),
                    });
                    ui.data_mut(|data| data.insert_temp(cache_id, Arc::clone(&cache)));
                    cache
                });
            let reference = plot.reference(preview_settings, values).filter(|_| {
                let reference_id = cache_id.with("datasheet reference");
                let mut visible = ui
                    .data(|data| data.get_temp::<bool>(reference_id))
                    .unwrap_or(false);
                if ui
                    .checkbox(
                        &mut visible,
                        RichText::new("Datasheet reference").size(12.5),
                    )
                    .changed()
                {
                    ui.data_mut(|data| data.insert_temp(reference_id, visible));
                }
                visible
            });
            chart(ui, plot, &cached.curve, reference);
        });
}

const SERIES: [Color32; 3] = [BLUE, MINT, ORANGE];

// Both drawing and pointer selection traverse the small, cached fixture series once.
fn chart(ui: &mut Ui, plot: Plot, curve: &Curve, reference: Option<Reference>) {
    if let Some(status) = curve.status {
        ui.label(RichText::new(status).size(11.0).color(MUTED));
        return;
    }
    let points = || curve.series.iter().flat_map(|series| &series.points);
    let log_floor = match plot {
        Plot::Forward => Some(1e-6),
        Plot::Reverse => Some(1e-10),
        Plot::Transfer | Plot::Drain => Some(0.1),
        _ => None,
    };
    let coordinates = |[x, y]: [f64; 2]| {
        [
            if plot.log_x() { x.log10() } else { x },
            log_floor.map_or(y, |floor| if y >= floor { y.log10() } else { f64::NAN }),
        ]
    };
    let mut low = [f64::INFINITY; 2];
    let mut high = [f64::NEG_INFINITY; 2];
    for &point in points() {
        for (axis, value) in coordinates(point).into_iter().enumerate() {
            if value.is_finite() {
                low[axis] = low[axis].min(value);
                high[axis] = high[axis].max(value);
            }
        }
    }
    if let Some(reference) = reference {
        for [x, y] in reference.points.iter().copied().map(coordinates) {
            if x >= low[0] && x <= high[0] && y.is_finite() {
                low[1] = low[1].min(y);
                high[1] = high[1].max(y);
            }
        }
    }
    if low.iter().any(|limit| !limit.is_finite()) {
        ui.label(
            RichText::new("No samples in the plot range.")
                .size(11.0)
                .color(MUTED),
        );
        return;
    }
    for axis in 0..2 {
        if high[axis] <= low[axis] {
            high[axis] = low[axis] + 1.0;
        }
    }
    let (bounds, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 165.0), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Other, true, plot.label()));
    let painter = ui.painter_at(bounds);
    painter.rect_filled(bounds, 5.0, BG);
    let rect = Rect::from_min_max(
        bounds.left_top() + vec2(46.0, 26.0),
        bounds.right_bottom() - vec2(8.0, 35.0),
    );
    if !rect.is_positive() {
        return;
    }
    let position = |[x, y]: [f64; 2]| {
        pos2(
            rect.left() + rect.width() * ((x - low[0]) / (high[0] - low[0])) as f32,
            rect.bottom() - rect.height() * ((y - low[1]) / (high[1] - low[1])) as f32,
        )
    };
    let [(x_label, x_unit), (y_label, y_unit)] = plot.axes();
    let text_font = FontId::proportional(10.0);
    for (index, fraction) in [0.0, 0.5, 1.0].into_iter().enumerate() {
        let x = (high[0] - low[0]).mul_add(fraction, low[0]);
        let y = (high[1] - low[1]).mul_add(fraction, low[1]);
        let tick = position([x, y]);
        painter.vline(tick.x, rect.y_range(), Stroke::new(1.0, BORDER));
        painter.hline(rect.x_range(), tick.y, Stroke::new(1.0, BORDER));
        painter.text(
            pos2(tick.x, rect.bottom() + 4.0),
            [Align2::LEFT_TOP, Align2::CENTER_TOP, Align2::RIGHT_TOP][index],
            short_value(if plot.log_x() { 10_f64.powf(x) } else { x }, x_unit),
            text_font.clone(),
            MUTED,
        );
        painter.text(
            pos2(rect.left() - 3.0, tick.y),
            Align2::RIGHT_CENTER,
            short_value(
                if log_floor.is_some() {
                    10_f64.powf(y)
                } else {
                    y
                },
                y_unit,
            ),
            text_font.clone(),
            MUTED,
        );
    }
    painter.text(
        bounds.left_top() + vec2(6.0, 4.0),
        Align2::LEFT_TOP,
        y_label,
        text_font.clone(),
        TEXT,
    );
    painter.text(
        bounds.center_bottom() - vec2(0.0, 4.0),
        Align2::CENTER_BOTTOM,
        x_label,
        text_font,
        TEXT,
    );
    let plot_painter = painter.with_clip_rect(rect.expand(1.0));
    if let Some(reference) = reference {
        let path: Vec<_> = reference
            .points
            .iter()
            .copied()
            .map(coordinates)
            .map(position)
            .collect();
        plot_painter.extend(egui::Shape::dashed_line(
            &path,
            Stroke::new(1.2, ORANGE),
            4.0,
            3.0,
        ));
        ui.label(RichText::new(reference.label).size(11.0).color(ORANGE));
    }
    for (index, series) in curve.series.iter().enumerate() {
        let line = series
            .points
            .iter()
            .copied()
            .map(coordinates)
            .map(position)
            .filter(|pos| pos.x.is_finite() && pos.y.is_finite())
            .collect();
        plot_painter.add(egui::Shape::line(
            line,
            Stroke::new(1.6, SERIES[index % SERIES.len()]),
        ));
    }
    if curve.series.iter().any(|series| !series.label.is_empty()) {
        ui.horizontal_wrapped(|ui| {
            for (index, series) in curve.series.iter().enumerate() {
                if !series.label.is_empty() {
                    ui.label(
                        RichText::new(&series.label)
                            .size(10.0)
                            .color(SERIES[index % SERIES.len()]),
                    );
                }
            }
        });
    }
    if let Some(pointer) = response
        .hover_pos()
        .filter(|pointer| rect.contains(*pointer))
        && let Some(point) = points()
            .filter(|point| coordinates(**point).iter().all(|value| value.is_finite()))
            .min_by(|a, b| {
                position(coordinates(**a))
                    .distance_sq(pointer)
                    .total_cmp(&position(coordinates(**b)).distance_sq(pointer))
            })
    {
        let cursor = position(coordinates(*point));
        painter.vline(cursor.x, rect.y_range(), Stroke::new(1.0, DIM));
        painter.circle_filled(cursor, 3.0, TEXT);
        ui.label(
            RichText::new(format!(
                "{} · {}",
                format_quantity(point[0], x_unit),
                format_quantity(point[1], y_unit)
            ))
            .size(11.0),
        );
    }
}

fn short_value(value: f64, unit: &str) -> String {
    if unit.is_empty() {
        return format!("{value:.0}");
    }
    let magnitude = value.abs();
    if magnitude == 0.0 {
        return "0".into();
    }
    for (scale, prefix) in [
        (1e3, "k"),
        (1.0, ""),
        (1e-3, "m"),
        (1e-6, "µ"),
        (1e-9, "n"),
        (1e-12, "p"),
    ] {
        if magnitude >= scale {
            let scaled = value / scale;
            return if scaled.abs() >= 10.0 {
                format!("{scaled:.0}{prefix}{unit}")
            } else {
                format!("{scaled:.1}{prefix}{unit}")
            };
        }
    }
    format!("{value:.0e}{unit}")
}
