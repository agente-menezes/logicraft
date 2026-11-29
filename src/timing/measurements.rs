use super::Capture;
use crate::analog::format_quantity;
use crate::paint::MUTED;
use eframe::egui::{self, RichText, Ui, vec2};
use std::ops::Range;

#[derive(Debug)]
struct Summary {
    count: usize,
    min: f64,
    max: f64,
    mean: f64,
    rms: f64,
    frequency: Option<f64>,
    high_fraction: Option<f64>,
}

fn measure<T: Capture>(frame: &T, range: Range<usize>, channel: usize) -> Option<Summary> {
    let values = || {
        range
            .clone()
            .filter_map(|index| frame.trigger_value(index, channel))
            .filter(|value| value.is_finite())
    };
    let mut count = 0;
    let (mut min, mut max, mut sum, mut squares) = (f64::INFINITY, f64::NEG_INFINITY, 0.0, 0.0);
    for value in values() {
        min = min.min(value);
        max = max.max(value);
        count += 1;
        sum += value;
        squares = value.mul_add(value, squares);
    }
    if count == 0 {
        return None;
    }
    let midpoint = if T::SUPPORTS_VCD {
        0.5
    } else {
        min * 0.5 + max * 0.5
    };
    let mut previous = None;
    let mut rising = None;
    let (mut cycles, mut cycle_time, mut high_time, mut known_time) = (0, 0.0, 0.0, 0.0);
    for index in range {
        let Some(value) = frame
            .trigger_value(index, channel)
            .filter(|value| value.is_finite())
        else {
            previous = None;
            rising = None;
            continue;
        };
        let at = frame.event_time(index);
        if let Some((previous_at, previous_value)) = previous {
            let elapsed = at - previous_at;
            if elapsed >= 0.0 {
                known_time += elapsed;
                if previous_value >= midpoint {
                    high_time += elapsed;
                } else if value >= midpoint && min < max {
                    let crossing = if T::SUPPORTS_VCD {
                        at
                    } else {
                        previous_at
                            + elapsed * (midpoint - previous_value) / (value - previous_value)
                    };
                    if let Some(last) = rising
                        && crossing > last
                    {
                        cycles += 1;
                        cycle_time += crossing - last;
                    }
                    rising = Some(crossing);
                }
            }
        }
        previous = Some((at, value));
    }
    Some(Summary {
        count,
        min,
        max,
        mean: sum / count as f64,
        rms: (squares / count as f64).sqrt(),
        frequency: (cycle_time > 0.0).then(|| f64::from(cycles) / cycle_time),
        high_fraction: (known_time > 0.0).then(|| high_time / known_time),
    })
}

pub(super) fn show<T: Capture>(
    ui: &mut Ui,
    frame: &T,
    range: Range<usize>,
    visible: impl Fn(usize) -> bool,
) {
    let mut channels = frame
        .channels()
        .filter(|(channel, _)| visible(*channel))
        .filter_map(|(channel, label)| Some((channel, label, frame.trigger_unit(channel)?)))
        .peekable();
    if channels.peek().is_none() {
        ui.label("Add a measurable signal to the scope.");
        return;
    }
    let label_width = (ui.available_width() - 126.0).max(46.0);
    egui::ScrollArea::vertical()
        .id_salt("scope measurements")
        .auto_shrink([false, true])
        .show(ui, |ui| {
            if T::SUPPORTS_VCD {
                egui::Grid::new("digital statistics")
                    .spacing(vec2(8.0, 4.0))
                    .striped(true)
                    .show(ui, |ui| {
                        for heading in ["Signal", "High", "Frequency"] {
                            ui.label(RichText::new(heading).small().color(MUTED));
                        }
                        ui.end_row();
                        for (channel, label, _) in channels {
                            let stats = measure(frame, range.clone(), channel);
                            let count = stats.as_ref().map_or(0, |stats| stats.count);
                            ui.allocate_ui_with_layout(
                                vec2(label_width, 19.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.set_max_width(label_width);
                                    ui.add(egui::Label::new(label).truncate())
                                        .on_hover_text(format!("{label} · {count} valid samples"));
                                },
                            );
                            ui.label(
                                stats
                                    .as_ref()
                                    .and_then(|stats| stats.high_fraction)
                                    .map_or_else(|| "—".into(), |value| {
                                        format!("{:.2}%", value * 100.0)
                                    }),
                            );
                            ui.label(frequency(stats.as_ref()));
                            ui.end_row();
                        }
                    });
            } else {
                for (channel, label, unit) in channels {
                    ui.push_id(channel, |ui| {
                        ui.strong(label);
                        let Some(stats) = measure(frame, range.clone(), channel) else {
                            ui.label("Waiting for samples…");
                            return;
                        };
                        // Two name and value pairs per row. Names share a
                        // column and values end on a common right edge.
                        let value_width = ((ui.available_width() - 132.0) / 2.0).clamp(64.0, 110.0);
                        egui::Grid::new("analog statistics")
                            .spacing(vec2(10.0, 5.0))
                            .show(ui, |ui| {
                                for pair in [
                                    [("Min", format_quantity(stats.min, unit)), ("Max", format_quantity(stats.max, unit))],
                                    [("Mean", format_quantity(stats.mean, unit)), ("RMS", format_quantity(stats.rms, unit))],
                                    [("Pk–pk", format_quantity(stats.max - stats.min, unit)), ("Freq", frequency(Some(&stats)))],
                                ] {
                                    for (name, value) in pair {
                                        ui.label(RichText::new(name).size(12.0).color(MUTED));
                                        ui.allocate_ui_with_layout(
                                            vec2(value_width, 18.0),
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.set_min_width(value_width);
                                                ui.label(RichText::new(value).size(12.0).monospace());
                                            },
                                        );
                                    }
                                    ui.end_row();
                                }
                            });
                    });
                    ui.add_space(7.0);
                }
            }
        });
}

fn frequency(stats: Option<&Summary>) -> String {
    stats.and_then(|stats| stats.frequency)
        .map_or_else(|| "—".into(), |hz| format_quantity(hz, "Hz"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{circuit::Signal, runtime::SimulationFrame};

    #[test]
    fn measures_frequency_from_elapsed_time_with_uneven_update_spacing() {
        let mut frame = SimulationFrame::default();
        for (time, bit) in [
            (0.0, 0),
            (0.1, 1),
            (0.18, 1),
            (0.2, 0),
            (0.5, 1),
            (0.6, 0),
            (0.9, 1),
        ] {
            frame.trace_times.push(time);
            frame.trace.push(&[Signal::Bits(bit, 1)]);
        }
        let summary = measure(&frame, 0..frame.trace.len(), 0).unwrap();
        assert!((summary.frequency.unwrap() - 2.5).abs() < 1e-9);
        assert!((summary.high_fraction.unwrap() - 2.0 / 9.0).abs() < 1e-9);
    }
}
