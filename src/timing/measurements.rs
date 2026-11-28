use super::Capture;
use crate::analog::format_quantity;
use eframe::egui::{self, Ui};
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

pub(super) fn show<T: Capture>(ui: &mut Ui, frame: &T, range: Range<usize>) {
    egui::ScrollArea::vertical()
        .max_height(280.0)
        .show(ui, |ui| {
            let mut present = false;
            for (channel, label) in frame.channels() {
                let Some(unit) = frame.trigger_unit(channel) else {
                    continue;
                };
                present = true;
                ui.strong(label);
                if let Some(stats) = measure(frame, range.clone(), channel) {
                    if T::SUPPORTS_VCD {
                        if let Some(fraction) = stats.high_fraction {
                            ui.label(format!("High {:.2}%", fraction * 100.0));
                        }
                    } else {
                        ui.label(format!(
                            "Min {} · Max {}",
                            format_quantity(stats.min, unit),
                            format_quantity(stats.max, unit)
                        ));
                        ui.label(format!(
                            "Peak to peak {}",
                            format_quantity(stats.max - stats.min, unit)
                        ));
                        ui.label(format!(
                            "Mean {} · RMS {}",
                            format_quantity(stats.mean, unit),
                            format_quantity(stats.rms, unit)
                        ));
                    }
                    let frequency = stats
                        .frequency
                        .map_or_else(|| "—".into(), |hz| format_quantity(hz, "Hz"));
                    ui.label(format!("Frequency {frequency} · {} samples", stats.count));
                } else {
                    ui.label("Waiting for samples…");
                }
                ui.separator();
            }
            if !present {
                ui.label("Add an analog trace or a one-bit digital signal to measure it.");
            }
        });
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
            frame.trace_times.push_back(time);
            frame.trace.push_back(vec![Signal::Bits(bit, 1)]);
        }
        let summary = measure(&frame, 0..frame.trace.len(), 0).unwrap();
        assert!((summary.frequency.unwrap() - 2.5).abs() < 1e-9);
        assert!((summary.high_fraction.unwrap() - 2.0 / 9.0).abs() < 1e-9);
    }
}
