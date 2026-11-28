use super::{Capture, DigitalAxis, waveform_rect};
use crate::{analog::format_quantity, circuit::Signal, paint, runtime::SimulationFrame};
use eframe::egui::{self, Align2, Rect, Sense, Stroke, Ui, pos2, vec2};
use std::sync::{Arc, Weak};

#[derive(Clone, Copy, Default, PartialEq)]
enum Protocol {
    #[default]
    Off,
    Uart,
    I2c,
    Spi,
}

impl Protocol {
    fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Uart => "UART",
            Self::I2c => "I²C",
            Self::Spi => "SPI",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Decoder {
    protocol: Protocol,
    data: usize,
    clock: usize,
    select: Option<usize>,
    baud: u32,
    falling: bool,
    lsb_first: bool,
}

impl Default for Decoder {
    fn default() -> Self {
        Self {
            protocol: Protocol::Off,
            data: 0,
            clock: 1,
            select: None,
            baud: 9600,
            falling: false,
            lsb_first: false,
        }
    }
}

impl Decoder {
    pub(super) fn enabled(self) -> bool {
        self.protocol != Protocol::Off
    }

    fn valid(self, frame: &SimulationFrame) -> bool {
        let eligible = |column| frame.trigger_unit(column).is_some();
        eligible(self.data)
            && match self.protocol {
                Protocol::Off => false,
                Protocol::Uart => true,
                Protocol::I2c | Protocol::Spi => {
                    self.data != self.clock
                        && eligible(self.clock)
                        && (self.protocol != Protocol::Spi
                            || self.select.is_none_or(|column| {
                                column != self.data && column != self.clock && eligible(column)
                            }))
                }
            }
    }
}

pub(super) fn protocol_picker(ui: &mut Ui, config: &mut Decoder) {
    ui.horizontal_wrapped(|ui| {
        for protocol in [Protocol::Off, Protocol::Uart, Protocol::I2c, Protocol::Spi] {
            ui.selectable_value(&mut config.protocol, protocol, protocol.label());
        }
    });
}

pub(super) fn settings<'a>(
    ui: &mut Ui,
    config: &mut Decoder,
    channels: impl Iterator<Item = (usize, &'a str)>,
) {
    let channels: Vec<_> = channels.collect();
    if config.protocol != Protocol::Off {
        let label = match config.protocol {
            Protocol::I2c => "SDA",
            Protocol::Uart => "RX",
            _ => "Data",
        };
        egui::ComboBox::from_label(label)
            .selected_text(channel_name(&channels, config.data))
            .show_ui(ui, |ui| {
                for &(column, label) in &channels {
                    ui.selectable_value(&mut config.data, column, label);
                }
            });
    }
    if matches!(config.protocol, Protocol::I2c | Protocol::Spi) {
        egui::ComboBox::from_label(if config.protocol == Protocol::I2c {
            "SCL"
        } else {
            "Clock"
        })
        .selected_text(channel_name(&channels, config.clock))
        .show_ui(ui, |ui| {
            for &(column, label) in &channels {
                ui.selectable_value(&mut config.clock, column, label);
            }
        });
    }
    match config.protocol {
        Protocol::Off => {}
        Protocol::Uart => {
            ui.label("8 data bits, no parity, one stop bit");
            ui.add(
                egui::DragValue::new(&mut config.baud)
                    .range(1..=10_000_000)
                    .suffix(" baud"),
            );
        }
        Protocol::I2c => {
            ui.label("7-bit address, read/write and ACK/NACK");
        }
        Protocol::Spi => {
            egui::ComboBox::from_label("Select (active low)")
                .selected_text(
                    config
                        .select
                        .map_or("None", |column| channel_name(&channels, column)),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut config.select, None, "None");
                    for &(column, label) in &channels {
                        ui.selectable_value(&mut config.select, Some(column), label);
                    }
                });
            ui.checkbox(&mut config.falling, "Sample on falling edge");
            ui.checkbox(&mut config.lsb_first, "Least significant bit first");
        }
    }
}

fn channel_name<'a>(channels: &[(usize, &'a str)], column: usize) -> &'a str {
    channels
        .iter()
        .find(|(index, _)| *index == column)
        .map_or("Choose a signal", |(_, label)| *label)
}

struct Event {
    first: usize,
    last: usize,
    label: String,
    error: bool,
}

#[derive(Default)]
pub(super) struct Cache {
    frame: Weak<SimulationFrame>,
    config: Decoder,
    events: Vec<Event>,
}

impl Cache {
    fn events(&mut self, frame: &Arc<SimulationFrame>, config: Decoder) -> &[Event] {
        if self.frame.as_ptr() != Arc::as_ptr(frame) || self.config != config {
            self.events = match config.protocol {
                Protocol::Off => Vec::new(),
                Protocol::Uart => uart(frame, config),
                Protocol::I2c => i2c(frame, config),
                Protocol::Spi => spi(frame, config),
            };
            self.frame = Arc::downgrade(frame);
            self.config = config;
        }
        &self.events
    }
}

fn bit(frame: &SimulationFrame, index: usize, column: usize) -> Option<bool> {
    level(frame.trace.get(index)?, column)
}

fn level(row: &[Signal], column: usize) -> Option<bool> {
    row.get(column)?.logic_level()
}

fn uart(frame: &SimulationFrame, config: Decoder) -> Vec<Event> {
    let times = &frame.trace_times;
    if times.len() != frame.trace.len() {
        return Vec::new();
    }
    let period = 1.0 / f64::from(config.baud);
    let mut events = Vec::new();
    let mut available_at = f64::NEG_INFINITY;
    for index in 1..times.len() {
        let start = times[index];
        if start < available_at
            || bit(frame, index - 1, config.data) != Some(true)
            || bit(frame, index, config.data) != Some(false)
        {
            continue;
        }
        let bit_index = |offset: f64| {
            times
                .partition_point(|time| *time <= start + offset * period)
                .saturating_sub(1)
        };
        if start + 9.5 * period > *times.last().unwrap() {
            break;
        }
        let mut byte = 0u8;
        let mut valid = bit(frame, bit_index(0.5), config.data) == Some(false);
        for offset in 0..8 {
            match bit(frame, bit_index(1.5 + f64::from(offset)), config.data) {
                Some(high) => byte |= u8::from(high) << offset,
                None => valid = false,
            }
        }
        let last = bit_index(9.5);
        valid &= bit(frame, last, config.data) == Some(true);
        events.push(Event {
            first: index,
            last,
            label: if valid {
                format!("0x{byte:02X}")
            } else {
                "Framing error".into()
            },
            error: !valid,
        });
        available_at = start + 9.5 * period;
    }
    events
}

fn i2c(frame: &SimulationFrame, config: Decoder) -> Vec<Event> {
    let mut events = Vec::new();
    let mut word = 0u8;
    let mut bits = 0;
    let mut first = 0;
    let mut address = true;
    let mut active = false;
    let mut previous = (None, None);
    for (index, row) in frame.trace.range(0..frame.trace.len()).enumerate() {
        let current = (level(row, config.clock), level(row, config.data));
        let before = std::mem::replace(&mut previous, current);
        let ((Some(clock_before), Some(data_before)), (Some(clock), Some(data))) = (before, current)
        else {
            active = false;
            continue;
        };
        if clock_before && clock && data_before != data {
            let label = if data {
                "STOP"
            } else if active {
                "RESTART"
            } else {
                "START"
            };
            events.push(Event {
                first: index,
                last: index,
                label: label.into(),
                error: false,
            });
            active = !data;
            address = true;
            bits = 0;
            word = 0;
        } else if active && !clock_before && clock {
            if bits == 0 {
                first = index;
            }
            if bits == 8 {
                let value = if address {
                    format!(
                        "0x{:02X} {}",
                        word >> 1,
                        if word & 1 == 0 { "W" } else { "R" }
                    )
                } else {
                    format!("0x{word:02X}")
                };
                let ack = if data { "NACK" } else { "ACK" };
                events.push(Event {
                    first,
                    last: index,
                    label: format!("{value} {ack}"),
                    error: false,
                });
                address = false;
                bits = 0;
                word = 0;
            } else {
                word = word << 1 | u8::from(data);
                bits += 1;
            }
        }
    }
    events
}

fn spi(frame: &SimulationFrame, config: Decoder) -> Vec<Event> {
    let mut events = Vec::new();
    let mut bits = 0;
    let mut first = 0;
    let mut word = 0u8;
    let mut previous = (None, false);
    for (index, row) in frame.trace.range(0..frame.trace.len()).enumerate() {
        let clock = level(row, config.clock);
        let selected = config
            .select
            .is_none_or(|select| level(row, select) == Some(false));
        let (clock_before, selected_before) = std::mem::replace(&mut previous, (clock, selected));
        if clock.is_none() || clock_before.is_none() || !selected || !selected_before {
            bits = 0;
            word = 0;
            continue;
        }
        if clock_before == Some(config.falling) && clock == Some(!config.falling) {
            let Some(data) = level(row, config.data) else {
                bits = 0;
                word = 0;
                continue;
            };
            if bits == 0 {
                first = index;
            }
            let shift = if config.lsb_first { bits } else { 7 - bits };
            word |= u8::from(data) << shift;
            bits += 1;
            if bits == 8 {
                events.push(Event {
                    first,
                    last: index,
                    label: format!("0x{word:02X}"),
                    error: false,
                });
                word = 0;
                bits = 0;
            }
        }
    }
    events
}

pub(super) fn events_panel(
    ui: &mut Ui,
    frame: &Arc<SimulationFrame>,
    range: &std::ops::Range<usize>,
    origin: f64,
    config: Decoder,
    cache: &mut Cache,
) -> Option<usize> {
    if !config.valid(frame) {
        if config.enabled() {
            ui.label("Choose distinct one-bit signals.");
        } else {
            ui.label("Choose UART, I²C, or SPI to decode the visible window.");
        }
        return None;
    }
    let events = cache.events(frame, config);
    let start = events.partition_point(|event| event.last < range.start);
    let end = events.partition_point(|event| event.first < range.end).max(start);
    let events = &events[start..end];
    if events.is_empty() {
        ui.label("No complete events in this window.");
        return None;
    }
    let mut selected = None;
    egui::ScrollArea::vertical().id_salt("protocol events").show_rows(
        ui, 21.0, events.len(), |ui, rows| {
            for row in rows {
                let event = &events[row];
                let at = format_quantity(frame.event_time(event.first) - origin, "s");
                let text = egui::RichText::new(format!("{at}   {}", event.label)).monospace();
                let text = if event.error { text.color(paint::ORANGE) } else { text };
                if ui.add(egui::Button::new(text).frame(false).truncate()).on_hover_text("Place cursor A at this event").clicked() {
                    selected = Some(event.first.max(range.start));
                }
            }
        },
    );
    selected
}

pub(super) fn show(
    ui: &mut Ui,
    frame: &Arc<SimulationFrame>,
    axis: &DigitalAxis<'_>,
    trigger_time: Option<f64>,
    config: Decoder,
    cache: &mut Cache,
) {
    let range = axis.range;
    if config.protocol == Protocol::Off {
        return;
    }
    if !config.valid(frame) {
        ui.label("Choose distinct single-bit signals under Decode.");
        return;
    }
    let events = cache.events(frame, config);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 23.0), Sense::hover());
    let plot = waveform_rect(row);
    let visible = events
        .iter()
        .filter(|event| event.first < range.end && event.last >= range.start);
    let list = ui
        .place(
            Rect::from_min_max(row.min, pos2(plot.left() - 8.0, row.bottom())),
            egui::Button::new(if events.is_empty() {
                "Waiting for data…"
            } else {
                config.protocol.label()
            })
            .small(),
        )
        .on_hover_text("Show decoded events in the displayed window");
    egui::Popup::menu(&list).width(220.0).show(|ui| {
        let events: Vec<_> = visible.clone().collect();
        if events.is_empty() {
            ui.label("No complete decoded events in this window.");
        }
        egui::ScrollArea::vertical().max_height(240.0).show_rows(
            ui,
            20.0,
            events.len(),
            |ui, rows| {
                egui::Grid::new("decoded events")
                    .striped(true)
                    .show(ui, |ui| {
                        for index in rows {
                            let event = events[index];
                            let at = frame.event_time(event.first) - trigger_time.unwrap_or(0.0);
                            ui.monospace(format_quantity(at, "s"));
                            ui.monospace(&event.label);
                            ui.end_row();
                        }
                    });
            },
        );
    });
    let painter = ui.painter().with_clip_rect(plot);
    for event in visible {
        let start = event.first.max(range.start);
        let end = (event.last + 1).min(range.end);
        let left = axis.x(plot, start);
        let right = axis.x(plot, end).max(left + 2.0).min(plot.right());
        let rect = Rect::from_min_max(
            pos2(left, plot.top() + 2.0),
            pos2(right, plot.bottom() - 2.0),
        )
        .intersect(plot);
        if !rect.is_positive() {
            continue;
        }
        let color = if event.error {
            paint::ORANGE
        } else {
            paint::BLUE
        };
        painter.rect(
            rect,
            3.0,
            color.gamma_multiply(0.17),
            Stroke::new(1.0, color),
            egui::StrokeKind::Inside,
        );
        if rect.width() > event.label.len() as f32 * 6.5 + 6.0 {
            paint::mono(
                &painter,
                rect.center(),
                Align2::CENTER_CENTER,
                &event.label,
                10.5,
                color,
            );
        }
        ui.interact(rect, ui.id().with(("decoded", event.first)), Sense::hover())
            .on_hover_text(format!(
                "{} · {}",
                event.label,
                format_quantity(
                    frame.event_time(event.first) - trigger_time.unwrap_or(0.0),
                    "s"
                )
            ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push(frame: &mut SimulationFrame, time: f64, bits: &[bool]) {
        frame.trace_times.push(time);
        let row: Vec<_> = bits
            .iter()
            .map(|&high| Signal::Bits(u64::from(high), 1))
            .collect();
        frame.trace.push(&row);
    }

    #[test]
    fn uart_uses_timestamps_and_reports_a_bad_stop_bit() {
        for stop in [true, false] {
            let mut frame = SimulationFrame::default();
            let baud = 9600;
            let period = 1.0 / f64::from(baud);
            push(&mut frame, 0.0, &[true]);
            push(&mut frame, period, &[false]);
            for bit in 0..8 {
                let time = f64::from(bit + 2) * period;
                push(&mut frame, time, &[0xA5 & (1 << bit) != 0]);
                push(&mut frame, time + period * 0.1, &[0xA5 & (1 << bit) != 0]);
            }
            push(&mut frame, 10.0 * period, &[stop]);
            push(&mut frame, 11.0 * period, &[true]);
            let events = uart(
                &frame,
                Decoder {
                    baud,
                    ..Decoder::default()
                },
            );
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].label, if stop { "0xA5" } else { "Framing error" });
            assert_eq!(events[0].error, !stop);
        }
    }

    #[test]
    fn i2c_decodes_start_address_direction_ack_data_nack_and_stop() {
        let mut frame = SimulationFrame::default();
        let mut emit = |data, clock| {
            let time = frame.trace.len() as f64 / 400_000.0;
            push(&mut frame, time, &[data, clock]);
        };
        emit(true, true);
        emit(false, true);
        for (byte, nack) in [(0xA1, false), (0x52, true)] {
            for shift in (0..8).rev() {
                let data = byte & (1 << shift) != 0;
                emit(data, false);
                emit(data, true);
            }
            emit(nack, false);
            emit(nack, true);
        }
        emit(false, false);
        emit(false, true);
        emit(true, true);
        let events = i2c(&frame, Decoder::default());
        assert_eq!(
            events
                .iter()
                .map(|event| event.label.as_str())
                .collect::<Vec<_>>(),
            ["START", "0x50 R ACK", "0x52 NACK", "STOP"]
        );
    }

    #[test]
    fn selecting_a_decoder_event_places_the_scope_cursor() {
        use crate::circuit::{Kind, Node, Point};
        use crate::runtime::TraceChannel;
        use crate::timing::{ScopeTool, TimingView};

        let mut frame = SimulationFrame::default();
        for (index, data) in [true, false, true].into_iter().enumerate() {
            push(&mut frame, index as f64 * 0.001, &[data, true]);
        }
        frame.trace_channels = Arc::new(
            ["SDA", "SCL"]
                .into_iter()
                .enumerate()
                .map(|(index, name)| {
                    TraceChannel::root(index, &Node::new(Kind::Input, Point(0, 0), name))
                })
                .collect(),
        );
        let frame = Arc::new(frame);
        let mut view = TimingView {
            tool: ScopeTool::Decode,
            decoder: Decoder {
                protocol: Protocol::I2c,
                ..Decoder::default()
            },
            ..TimingView::default()
        };
        let ctx = egui::Context::default();
        let mut render = |events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 420.0))),
                    events,
                    ..Default::default()
                },
                |ui| view.tools_panel(ui, &frame),
            );
            output.textures_delta.clear();
            output
        };
        render(vec![]);
        let output = render(vec![]);
        let pos = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().ends_with("START") => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect("decoded START appears in the scope panel");
        for pressed in [true, false] {
            render(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        assert_eq!(view.markers(), [Some(1), None]);
        assert!(Arc::ptr_eq(view.frozen.as_ref().unwrap(), &frame));
    }

    #[test]
    fn spi_resets_incomplete_words_when_select_deasserts() {
        let mut frame = SimulationFrame::default();
        let mut emit = |data, clock, select| {
            let time = frame.trace.len() as f64 / 400_000.0;
            push(&mut frame, time, &[data, clock, select]);
        };
        emit(false, true, false);
        emit(true, false, false);
        emit(false, true, true);
        emit(false, true, false);
        for bit in 0..8 {
            let high = 0x93 & (1 << bit) != 0;
            emit(high, true, false);
            emit(high, false, false);
        }
        let frame = Arc::new(frame);
        let mut config = Decoder {
            protocol: Protocol::Spi,
            select: Some(2),
            falling: true,
            lsb_first: true,
            ..Decoder::default()
        };
        let mut cache = Cache::default();
        let events = cache.events(&frame, config);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].label, "0x93");
        let event_address = events.as_ptr();
        assert_eq!(cache.events(&frame, config).as_ptr(), event_address);
        assert_eq!(Arc::strong_count(&frame), 1);

        config.lsb_first = false;
        assert_eq!(cache.events(&frame, config)[0].label, "0xC9");
        assert!(cache.events(&Arc::default(), config).is_empty());
    }
}
