use super::Capture;
use crate::analog::quantity_parts;
use crate::render::paint::MUTED;
use crate::widgets::{SIGNAL_SECTION_GAP, reading_row, reading_title, signal_list, text};
use eframe::egui::{self, Ui};
use logicraft_trace::measurements::{Sampling, measure};
use std::ops::Range;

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
    egui::ScrollArea::vertical()
        .id_salt("scope measurements")
        .auto_shrink([false, true])
        .show(ui, |ui| {
            signal_list(ui, |ui| {
                for (channel, label, unit) in channels {
                    let sampling = if T::SUPPORTS_VCD {
                        Sampling::Digital
                    } else {
                        Sampling::Analog
                    };
                    let stats = measure(
                        range.clone(),
                        sampling,
                        |index| frame.event_time(index),
                        |index| frame.trigger_value(index, channel),
                    );
                    let count = stats.as_ref().map_or(0, |stats| stats.count);
                    reading_title(ui, label)
                        .on_hover_text(format!("{label} · {count} valid samples"));
                    let frequency = stats
                        .as_ref()
                        .and_then(|stats| stats.frequency)
                        .and_then(|hz| quantity_parts(hz, "Hz"));
                    if T::SUPPORTS_VCD {
                        let high = stats
                            .as_ref()
                            .and_then(|stats| stats.high_fraction)
                            .map(|value| (format!("{:.2}", value * 100.0), "%".to_owned()));
                        reading_row(ui, [("High", high), ("Freq", frequency)]);
                    } else if let Some(stats) = stats {
                        let reading = |value| quantity_parts(value, unit);
                        reading_row(
                            ui,
                            [("Min", reading(stats.min)), ("Max", reading(stats.max))],
                        );
                        reading_row(
                            ui,
                            [("Mean", reading(stats.mean)), ("RMS", reading(stats.rms))],
                        );
                        reading_row(
                            ui,
                            [
                                ("Pk–pk", reading(stats.max - stats.min)),
                                ("Freq", frequency),
                            ],
                        );
                    } else {
                        text(ui, "Waiting for samples…", 12.5, MUTED);
                    }
                    ui.add_space(SIGNAL_SECTION_GAP);
                }
            });
        });
}
