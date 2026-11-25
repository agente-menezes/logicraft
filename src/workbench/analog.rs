use super::*;
use crate::analog::{Sample, Settings, TRACE_CHANNELS, TraceChannel, TraceTarget};
const CHANNEL_COLORS: [Color32; TRACE_CHANNELS] =
    [MINT, BLUE, ORANGE, Color32::from_rgb(200, 151, 250)];

pub(super) struct ElectronDisplay {
    pub(super) enabled: bool,
    pub(super) show_voltage: bool,
    speed: f32,
    previous: Option<f64>,
    wire_phase: HashMap<(Point, Point), f32>,
    pin_phase: HashMap<(usize, usize), f32>,
}

impl Default for ElectronDisplay {
    fn default() -> Self {
        Self {
            enabled: false,
            show_voltage: false,
            speed: 1.0,
            previous: None,
            wire_phase: HashMap::new(),
            pin_phase: HashMap::new(),
        }
    }
}

impl ElectronDisplay {
    pub(super) fn reset(&mut self) {
        self.previous = None;
        self.wire_phase.clear();
        self.pin_phase.clear();
    }

    pub(super) fn advance(&mut self, sample: &Sample, now: f64, running: bool) -> bool {
        if !self.enabled {
            return false;
        }
        let previous = self.previous.replace(now).unwrap_or(now);
        let elapsed = if running {
            (now - previous).clamp(0.0, 0.05) as f32
        } else {
            0.0
        };
        let mut animated = false;
        for wire in &sample.wire_flow {
            if !crate::analog::wire_flow::moving(wire.current) {
                continue;
            }
            animated = true;
            let phase = self.wire_phase.entry((wire.start, wire.end)).or_insert(5.0);
            *phase = electron_phase(*phase, wire.current, elapsed, self.speed);
        }
        for (node, currents) in sample.pin_currents.iter().enumerate() {
            for (pin, &current) in currents.iter().enumerate() {
                if crate::analog::wire_flow::moving(current) {
                    let phase = self.pin_phase.entry((node, pin)).or_insert(5.0);
                    *phase = electron_phase(*phase, current, elapsed, self.speed);
                    animated = true;
                }
            }
        }
        running && animated
    }

    pub(super) fn wire_phase(&self, start: Point, end: Point) -> f32 {
        self.wire_phase.get(&(start, end)).copied().unwrap_or(5.0)
    }

    pub(super) fn pin_phase(&self, sample: &Sample, node: usize, pin: usize) -> Option<f32> {
        let current = *sample.pin_currents.get(node)?.get(pin)?;
        crate::analog::wire_flow::moving(current)
            .then(|| self.pin_phase.get(&(node, pin)).copied().unwrap_or(5.0))
    }
}

fn electron_phase(phase: f32, current: f64, elapsed: f32, speed: f32) -> f32 {
    // Electrons travel opposite the conventional current. Compress the visual
    // speed range so both small and large currents are legible.
    let rate = (5.0 + 27.0 * (current.abs() / 0.001).asinh().min(4.0)) as f32;
    (phase - (current.signum() as f32) * rate * elapsed * speed).rem_euclid(paint::ELECTRON_SPACING)
}

impl Workbench {
    pub(super) fn analog_signal_display(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Analog signal display").strong());
        let previous = self.electron_display.enabled;
        ui.radio_value(&mut self.electron_display.enabled, false, "Voltage colour");
        ui.radio_value(&mut self.electron_display.enabled, true, "Moving electrons");
        if previous != self.electron_display.enabled {
            self.electron_display.reset();
            self.update_analog_flow_sampling(false);
        }
        if self.electron_display.enabled {
            ui.checkbox(
                &mut self.electron_display.show_voltage,
                "Also show voltage colours",
            )
            .on_hover_text("Show voltage on wires even where no current flows");
            ui.add(
                egui::Slider::new(&mut self.electron_display.speed, 0.25..=4.0)
                    .logarithmic(true)
                    .suffix("×")
                    .text("Speed"),
            );
        }
    }

    pub(super) fn analog_settings(&mut self, ui: &mut Ui) {
        let button = toolbar_button(
            ui,
            Icon::Clock,
            "Solver",
            74.0,
            false,
            true,
            "Analog time step and integration method",
        );
        egui::Popup::menu(&button).width(224.0).show(|ui| {
            let Some(mut settings) = self.circuit.analog else {
                return;
            };
            ui.strong("Analog solver");
            ui.label("Time step (µs)");
            let range = Settings::STEP_RANGE;
            let mut step = f64::from(settings.step_ns) / 1_000.0;
            if ui
                .add(
                    egui::DragValue::new(&mut step).speed(0.1).range(
                        f64::from(*range.start()) / 1_000.0..=f64::from(*range.end()) / 1_000.0,
                    ),
                )
                .changed()
            {
                settings.step_ns = (step * 1_000.0).round() as u32;
            }
            ui.radio_value(&mut settings.trapezoidal, true, "Trapezoidal");
            ui.radio_value(&mut settings.trapezoidal, false, "Backward Euler");
            if Some(settings) != self.circuit.analog {
                self.edit(|circuit| circuit.analog = Some(settings));
            }
        });
    }

    pub(super) fn voltage_at(&self, point: Point) -> String {
        self.sample
            .analog
            .as_ref()
            .and_then(|sample| sample.voltage(point))
            .map_or_else(|| "Voltage unavailable".into(), |v| format_quantity(v, "V"))
    }

    pub(super) fn trace_analog(&mut self, target: TraceTarget, label: String) {
        self.set_analysis_mode(Some(Analysis::Timing));
        self.command(Command::AddAnalogTrace(TraceChannel { target, label }));
    }

    fn plot_button(&mut self, ui: &mut Ui, target: TraceTarget, label: &str) {
        let traces = self
            .sample
            .analog
            .as_ref()
            .map(|sample| &sample.trace_channels);
        if let Some(index) = traces.and_then(|channels| {
            channels.iter().position(|channel| {
                channel
                    .as_ref()
                    .is_some_and(|channel| channel.target == target)
            })
        }) {
            if ui
                .small_button("Unplot")
                .on_hover_text("Remove this signal from the scope")
                .clicked()
            {
                self.command(Command::RemoveAnalogTrace(index));
            }
        } else {
            let full = traces.is_some_and(|channels| channels.iter().all(Option::is_some));
            let response = ui.add_enabled(!full, egui::Button::new("Plot").small());
            if response
                .on_disabled_hover_text("Remove a scope channel to add another signal")
                .clicked()
            {
                self.trace_analog(target, label.into());
            }
        }
    }

    pub(super) fn analog_inspector(&mut self, ui: &mut Ui) {
        ui.add(
            egui::Label::new(RichText::new("Inspector").size(16.0).strong()).sense(Sense::click()),
        )
        .context_menu(|ui| {
            if ui.button("Hide inspector").clicked() {
                self.panels.inspector = false;
                ui.close();
            }
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if let Some(error) = self.sample.analog.as_ref().and_then(|sample| sample.error) {
                    text(ui, error, 12.0, ORANGE);
                }
                match self.selected {
                    Some(Selected::Node(index)) => {
                        let mut draft = self.circuit.nodes[index].clone();
                        let Kind::Analog(part) = draft.kind else {
                            self.node_inspector(ui, index);
                            return;
                        };
                        ui.strong(part.name());
                        ui.label("Label");
                        ui.text_edit_singleline(&mut draft.label);
                        if let Some((name, _, range)) = part.parameter() {
                            ui.label(name);
                            let mut value = draft.analog.value();
                            let speed = (value.abs() * 0.01).max(0.001);
                            if ui
                                .add(egui::DragValue::new(&mut value).range(range).speed(speed))
                                .changed()
                            {
                                draft.analog.set_value(part, value);
                            }
                        }
                        if part.periodic() {
                            ui.label("Frequency (Hz)");
                            let mut frequency = draft.analog.frequency();
                            if ui
                                .add(egui::DragValue::new(&mut frequency).range(0.01..=1e6))
                                .changed()
                            {
                                draft.analog.set_frequency(frequency);
                            }
                        }
                        if part.junction()
                            || matches!(part, AnalogPart::Inductor | AnalogPart::Capacitor)
                        {
                            ui.label("Series resistance (Ω)");
                            let mut resistance = draft.analog.series_resistance();
                            if ui
                                .add(
                                    egui::DragValue::new(&mut resistance)
                                        .range(0.0..=1e9)
                                        .speed(0.1),
                                )
                                .changed()
                            {
                                draft.analog.set_series_resistance(resistance);
                            }
                        }
                        for (i, field) in part.extras().iter().copied().enumerate() {
                            let mut value = draft.analog.extra(i);
                            if field.is_boolean() {
                                let mut enabled = value != 0.0;
                                if ui.checkbox(&mut enabled, field.label).changed() {
                                    draft.analog.set_extra(part, i, f64::from(enabled));
                                }
                            } else {
                                ui.label(field.label);
                                let speed = (value.abs() * 0.01).max(
                                    if field.min > 0.0 && field.min < 1e-7 {
                                        field.default * 0.001
                                    } else {
                                        0.00001
                                    },
                                );
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut value)
                                            .range(field.min..=field.max)
                                            .speed(speed),
                                    )
                                    .changed()
                                {
                                    draft.analog.set_extra(part, i, value);
                                }
                            }
                        }
                        if part == AnalogPart::Switch {
                            let mut closed = draft.initial != 0;
                            if ui.checkbox(&mut closed, "Start closed").changed() {
                                draft.initial = u64::from(closed);
                            }
                        } else if part == AnalogPart::Spdt {
                            ui.label("Start position");
                            egui::ComboBox::from_id_salt("analog switch position")
                                .selected_text(
                                    ["Throw 1", "Throw 2", "Disconnected"]
                                        [draft.initial.min(2) as usize],
                                )
                                .show_ui(ui, |ui| {
                                    for (position, label) in ["Throw 1", "Throw 2", "Disconnected"]
                                        .into_iter()
                                        .enumerate()
                                    {
                                        ui.selectable_value(
                                            &mut draft.initial,
                                            position as u64,
                                            label,
                                        );
                                    }
                                });
                        }
                        if matches!(part, AnalogPart::Switch | AnalogPart::Spdt) {
                            let position = self
                                .sample
                                .analog
                                .as_ref()
                                .and_then(|sample| sample.switches.get(index))
                                .copied()
                                .flatten()
                                .unwrap_or(draft.initial);
                            let change = if part == AnalogPart::Spdt {
                                let label = ["Throw 1", "Throw 2", "Disconnected"]
                                    [position.min(2) as usize];
                                format!("Toggle switch ({label})")
                            } else if position == 0 {
                                "Close switch".into()
                            } else {
                                "Open switch".into()
                            };
                            if ui.button(change).clicked() {
                                self.command(Command::ToggleAnalogSwitch(index));
                            }
                        } else if part == AnalogPart::PushSwitch {
                            ui.label("Press and hold the switch on the canvas.");
                        }
                        ui.separator();
                        section(ui, "LIVE MEASUREMENTS");
                        for pin in draft.pins() {
                            let point = draft.transform(pin.offset);
                            let name = format!("{} {}", draft.display_label(), pin.name);
                            self.voltage_row(ui, pin.name, point, &name);
                        }
                        if let Some(direction) = part.current_direction() {
                            let target = TraceTarget::Current(index);
                            let current = self
                                .sample
                                .analog
                                .as_ref()
                                .and_then(|sample| sample.measurement(target))
                                .map_or_else(
                                    || "Unavailable".to_owned(),
                                    |value| format_quantity(value, "A"),
                                );
                            ui.label(format!("Current ({direction})"));
                            ui.horizontal(|ui| {
                                ui.label(current);
                                self.plot_button(ui, target, draft.display_label());
                            });
                        }
                        if part == AnalogPart::DifferentialProbe {
                            let pins = draft.pins();
                            let target = TraceTarget::VoltageBetween(
                                draft.transform(pins[0].offset),
                                draft.transform(pins[1].offset),
                            );
                            let voltage = self
                                .sample
                                .analog
                                .as_ref()
                                .and_then(|sample| sample.measurement(target));
                            ui.horizontal(|ui| {
                                ui.label(format!(
                                    "A − B  {}",
                                    voltage.map_or_else(
                                        || "Unavailable".into(),
                                        |v| format_quantity(v, "V")
                                    )
                                ));
                                self.plot_button(ui, target, draft.display_label());
                            });
                        }
                        if draft != self.circuit.nodes[index] {
                            self.edit(|circuit| circuit.set_node(index, draft));
                        }
                    }
                    Some(Selected::Wire(index)) => {
                        section(ui, "SELECTED WIRE");
                        let point = self.circuit.wires[index].0;
                        self.voltage_row(
                            ui,
                            "Voltage",
                            point,
                            &format!("Wire {},{}", point.0, point.1),
                        );
                        if ui.button("Delete wire").clicked() {
                            self.delete();
                        }
                    }
                    None => text(
                        ui,
                        "Select a part or wire to see its measurements.",
                        13.0,
                        MUTED,
                    ),
                }
            });
    }

    fn voltage_row(&mut self, ui: &mut Ui, terminal: &str, point: Point, name: &str) {
        ui.horizontal(|ui| {
            let response = ui.label(format!("{terminal}   {}", self.voltage_at(point)));
            if response.hovered() {
                self.inspector_pin = Some(point);
            }
            self.plot_button(ui, TraceTarget::Voltage(point), name);
        });
    }

    pub(super) fn analog_scope(&mut self, ui: &mut Ui) {
        let sample = self.sample.analog.clone();
        let can_export = sample
            .as_ref()
            .is_some_and(|sample| !sample.trace.is_empty());
        ui.horizontal(|ui| {
            ui.strong("Analog scope");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.small_button("Close").clicked() {
                    self.set_analysis_mode(None);
                }
                if ui
                    .add_enabled(can_export, egui::Button::new("Export CSV…").small())
                    .clicked()
                    && let Some(sample) = &sample
                {
                    self.save_analysis_file(
                        scope_csv(sample),
                        "analog scope",
                        "CSV spreadsheet",
                        "csv",
                    );
                }
            });
        });

        let Some(sample) = sample else {
            return;
        };
        if sample.trace_channels.iter().all(Option::is_none) {
            ui.label("Use Plot in the Inspector or right-click a wire to add a signal.");
            return;
        }
        ui.horizontal_wrapped(|ui| {
            for (slot, channel) in sample.trace_channels.iter().enumerate() {
                let Some(channel) = channel else {
                    continue;
                };
                let value = sample.measurement(channel.target).map_or_else(
                    || "Unavailable".into(),
                    |value| format_quantity(value, channel.target.unit()),
                );
                let name: String = channel.label.chars().take(20).collect();
                let unit = channel.target.unit();
                if ui
                    .small_button(
                        RichText::new(format!("{name} [{unit}]  {value}  ×"))
                            .color(CHANNEL_COLORS[slot]),
                    )
                    .on_hover_text(format!("Remove {} from the scope", channel.label))
                    .clicked()
                {
                    self.command(Command::RemoveAnalogTrace(slot));
                }
            }
        });
        if let Some(error) = sample.error {
            ui.label(error);
            return;
        }
        if sample.trace.len() < 2 {
            ui.label("Run or step the simulation to collect samples.");
            return;
        }

        let (outer, response) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        let plot = Rect::from_min_max(outer.min + vec2(72., 8.), outer.max - vec2(14., 22.));
        if plot.width() <= 0.0 || plot.height() < 40.0 {
            return;
        }
        let start = sample.trace.front().unwrap().time;
        let end = sample.trace.back().unwrap().time;
        let x = |time| egui::lerp(plot.x_range(), ((time - start) / (end - start)) as f32);
        let painter = ui.painter();
        let voltages = scope_slots(&sample, "V");
        let currents = scope_slots(&sample, "A");
        if !voltages.is_empty() && !currents.is_empty() {
            let middle = plot.center().y;
            let voltage_plot = Rect::from_min_max(plot.min, pos2(plot.right(), middle - 5.0));
            let current_plot = Rect::from_min_max(pos2(plot.left(), middle + 5.0), plot.max);
            draw_scope_band(painter, voltage_plot, &sample, &voltages, "V", x);
            draw_scope_band(painter, current_plot, &sample, &currents, "A", x);
        } else if currents.is_empty() {
            draw_scope_band(painter, plot, &sample, &voltages, "V", x);
        } else {
            draw_scope_band(painter, plot, &sample, &currents, "A", x);
        }

        for tick in 0..=4 {
            let time = egui::lerp(start..=end, f64::from(tick) / 4.0);
            let align = if tick == 0 {
                Align2::LEFT_TOP
            } else if tick == 4 {
                Align2::RIGHT_TOP
            } else {
                Align2::CENTER_TOP
            };
            label(
                painter,
                pos2(x(time), plot.bottom() + 5.),
                align,
                &format_quantity(time, "s"),
                10.5,
                MUTED,
            );
        }
        if let Some(pointer) = response
            .hover_pos()
            .filter(|pointer| plot.contains(*pointer))
        {
            let time = egui::lerp(
                start..=end,
                f64::from((pointer.x - plot.left()) / plot.width()),
            );
            let index = sample.trace.partition_point(|row| row.time < time);
            let before = &sample.trace[index.saturating_sub(1)];
            let after = &sample.trace[index.min(sample.trace.len() - 1)];
            let row = if time - before.time < after.time - time {
                before
            } else {
                after
            };
            painter.vline(x(row.time), plot.y_range(), Stroke::new(1.0, MUTED));
            response.on_hover_ui_at_pointer(|ui| {
                ui.strong(format_quantity(row.time, "s"));
                for (slot, channel) in sample.trace_channels.iter().enumerate() {
                    if let Some((channel, value)) = channel.as_ref().zip(row.values[slot]) {
                        ui.colored_label(
                            CHANNEL_COLORS[slot],
                            format!(
                                "{}  {}",
                                channel.label,
                                format_quantity(value, channel.target.unit())
                            ),
                        );
                    }
                }
            });
        }
    }
}

fn scope_slots(sample: &Sample, unit: &str) -> Vec<usize> {
    sample
        .trace_channels
        .iter()
        .enumerate()
        .filter_map(|(slot, channel)| (channel.as_ref()?.target.unit() == unit).then_some(slot))
        .collect()
}

fn draw_scope_band(
    painter: &Painter,
    plot: Rect,
    sample: &Sample,
    slots: &[usize],
    unit: &str,
    x: impl Fn(f64) -> f32,
) {
    let (mut low, mut high) = (0.0_f64, 0.0_f64);
    for row in &sample.trace {
        for &slot in slots {
            if let Some(value) = row.values[slot] {
                low = low.min(value);
                high = high.max(value);
            }
        }
    }
    let margin = ((high - low) * 0.08).max(1e-9);
    low -= margin;
    high += margin;
    let y = |value| {
        egui::lerp(
            plot.bottom()..=plot.top(),
            ((value - low) / (high - low)) as f32,
        )
    };
    painter.rect_filled(plot, 4.0, BG);
    for tick in 0..=4 {
        let column = egui::lerp(plot.x_range(), tick as f32 / 4.0);
        painter.vline(column, plot.y_range(), Stroke::new(1.0, BORDER));
    }
    for tick in 0..=2 {
        let value = egui::lerp(low..=high, f64::from(tick) / 2.0);
        let row = y(value);
        painter.hline(plot.x_range(), row, Stroke::new(1.0, BORDER));
        label(
            painter,
            pos2(plot.left() - 6., row),
            Align2::RIGHT_CENTER,
            &format_quantity(value, unit),
            10.5,
            MUTED,
        );
    }
    if low < 0.0 && high > 0.0 {
        painter.hline(plot.x_range(), y(0.0), Stroke::new(1.0, DIM));
    }
    let painter = painter.with_clip_rect(plot);
    for &slot in slots {
        let stroke = Stroke::new(1.6, CHANNEL_COLORS[slot]);
        let mut line = Vec::new();
        for row in &sample.trace {
            if let Some(value) = row.values[slot] {
                line.push(pos2(x(row.time), y(value)));
            } else if !line.is_empty() {
                paint_scope_line(&painter, std::mem::take(&mut line), stroke);
            }
        }
        paint_scope_line(&painter, line, stroke);
    }
}

fn paint_scope_line(painter: &Painter, line: Vec<Pos2>, stroke: Stroke) {
    match line.as_slice() {
        [] => {}
        [point] => {
            painter.circle_filled(*point, 2.0, stroke.color);
        }
        _ => {
            painter.add(egui::Shape::line(line, stroke));
        }
    }
}

fn scope_csv(sample: &Sample) -> String {
    let mut csv = String::new();
    let channels = sample
        .trace_channels
        .iter()
        .enumerate()
        .filter_map(|(slot, channel)| channel.as_ref().map(|channel| (slot, channel)))
        .collect::<Vec<_>>();
    csv_row(
        &mut csv,
        std::iter::once("Time (s)".to_owned()).chain(channels.iter().map(|(_, channel)| {
            let unit = channel.target.unit();
            let name = if unit == "V" { "Voltage" } else { "Current" };
            format!("{name} {} ({unit})", channel.label)
        })),
    );
    for row in &sample.trace {
        csv_row(
            &mut csv,
            std::iter::once(row.time.to_string()).chain(channels.iter().map(|&(slot, _)| {
                row.values[slot]
                    .map(|value| value.to_string())
                    .unwrap_or_default()
            })),
        );
    }
    csv
}

pub(super) fn voltage_color(voltage: f64) -> Color32 {
    let accent = if voltage >= 0.0 { MINT } else { ORANGE };
    DIM.lerp_to_gamma(accent, (voltage.abs() / 5.0).clamp(0.0, 1.0) as f32)
}

pub(super) fn rc_example() -> (Circuit, Point, Point) {
    use crate::circuit::Wire;
    let mut circuit = Circuit::analog_circuit();
    let add = |part, x, y, rotation, label| {
        let mut node = Node::new(Kind::Analog(part), Point(x, y), label);
        node.rotation = rotation;
        node
    };
    let probe = Point(260, 20);
    circuit.nodes = vec![
        add(AnalogPart::AcVoltage, 0, 20, 3, "V1"),
        add(AnalogPart::Resistor, 80, 20, 0, "R1"),
        add(AnalogPart::Capacitor, 200, 20, 3, "C1"),
        add(AnalogPart::Ground, 200, 140, 0, ""),
        add(AnalogPart::Probe, probe.0, probe.1, 0, "Vout"),
    ];
    circuit.wires = vec![
        Wire(Point(0, 20), Point(80, 20)),
        Wire(Point(160, 20), Point(200, 20)),
        Wire(Point(200, 20), probe),
        Wire(Point(0, 100), Point(200, 100)),
        Wire(Point(200, 100), Point(200, 140)),
    ];
    (circuit, Point(0, 20), probe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_tooltip_stays_on_one_line_and_reads_both_sides_of_a_junction() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut circuit = Circuit::analog_circuit();
        let wire = crate::circuit::Wire(Point(0, 0), Point(200, 0));
        circuit
            .nodes
            .push(Node::new(Kind::Analog(AnalogPart::DcRail), wire.0, ""));
        for x in [80, 200] {
            let mut load = Node::new(Kind::Analog(AnalogPart::Resistor), Point(x, 0), "");
            load.rotation = 3;
            circuit.nodes.push(load);
            circuit.nodes.push(Node::new(
                Kind::Analog(AnalogPart::Ground),
                Point(x, 80),
                "",
            ));
        }
        circuit.wires.push(wire);
        editor.load(circuit, "Wire tooltip test".into(), None);
        assert!(!editor.electron_display.enabled);
        assert!(editor.sample.analog.as_ref().unwrap().wire_flow.is_empty());
        editor.update_analog_flow_sampling(true);
        let view = View {
            origin: pos2(200.0, 250.0),
            zoom: 1.0,
        };
        let render = |editor: &Workbench, x| {
            let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_max_width(45.0);
                editor.wire_tooltip(ui, wire, &view, view.at(Point(x, 2)));
            });
            frame.textures_delta.clear();
            frame
                .shapes
                .into_iter()
                .filter_map(|shape| match shape.shape {
                    egui::Shape::Text(text) => {
                        Some((text.galley.text().to_owned(), text.galley.rows.len()))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        for (x, expected) in [(30, "10.000 mA"), (130, "5.000 mA")] {
            let labels = render(&editor, x);
            assert!(labels.contains(&("Analog Wire".into(), 1)));
            assert!(labels.contains(&("Voltage  5.000 V".into(), 1)));
            assert!(labels.contains(&(format!("Current  {expected}"), 1)));
        }
        editor.edit(|circuit| circuit.nodes[0].analog.set_value(AnalogPart::DcRail, 0.0));
        assert!(render(&editor, 30).contains(&("Current  0.000 A".into(), 1)));
        editor.electron_display.enabled = true;
        assert!(render(&editor, 30).contains(&("No current flows here.".into(), 1)));
        editor.electron_display.enabled = false;
        editor.update_analog_flow_sampling(false);
        assert!(editor.sample.analog.as_ref().unwrap().wire_flow.is_empty());
    }

    #[test]
    fn electron_display_speed_direction_and_pause() {
        let mut display = ElectronDisplay {
            enabled: true,
            ..ElectronDisplay::default()
        };
        let start = Point(0, 0);
        let end = Point(80, 0);
        let mut sample = Sample {
            wire_flow: vec![crate::analog::wire_flow::Segment {
                start,
                end,
                current: 0.001,
            }],
            ..Sample::default()
        };
        assert!(display.advance(&sample, 0.0, true));
        let initial = display.wire_phase(start, end);
        display.advance(&sample, 0.01, true);
        let normal = display.wire_phase(start, end);
        assert!(normal < initial);
        display.speed = 2.0;
        display.advance(&sample, 0.02, true);
        let fast = display.wire_phase(start, end);
        assert!(((normal - fast) - 2.0 * (initial - normal)).abs() < 1e-5);
        assert!(!display.advance(&sample, 1.0, false));
        assert_eq!(display.wire_phase(start, end), fast);
        sample.wire_flow[0].current = -0.001;
        display.advance(&sample, 1.01, true);
        assert!(display.wire_phase(start, end) > fast);
    }

    #[test]
    fn analog_example_runs_scopes_steps_and_returns_to_digital() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        editor.perform(Action::RcExample, &ctx);
        assert!(editor.analysis == Some(Analysis::Timing));
        let first = editor.sample.analog.as_ref().unwrap().time;
        editor.advance_clocks(0.01);
        let sample = editor.sample.analog.as_ref().unwrap();
        assert!(sample.time > first);
        assert!(sample.trace.len() > 3);
        assert!(sample.trace.back().unwrap().values[1].unwrap() > 0.0);
        assert_eq!(sample.trace_channels[0].as_ref().unwrap().label, "Vin");
        assert_eq!(sample.trace_channels[1].as_ref().unwrap().label, "Vout");
        editor.trace_analog(TraceTarget::Current(1), "R1".into());
        let sample = editor.sample.analog.as_ref().unwrap();
        assert_eq!(scope_slots(sample, "V"), [0, 1]);
        assert_eq!(scope_slots(sample, "A"), [2]);
        let csv = scope_csv(sample);
        assert_eq!(
            csv.lines().next(),
            Some("Time (s),Voltage Vin (V),Voltage Vout (V),Current R1 (A)")
        );
        assert!(csv.lines().nth(1).unwrap().ends_with(','));
        assert!(!csv.lines().last().unwrap().ends_with(','));
        editor.step();
        let stepped = editor.sample.analog.as_ref().unwrap().time;
        editor.advance_clocks(1.0);
        assert_eq!(editor.sample.analog.as_ref().unwrap().time, stepped);

        let mut frame = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1352.0, 848.0))),
                ..Default::default()
            },
            |ui| editor.draw(ui),
        );
        frame.textures_delta.clear();
        let labels: Vec<_> = frame
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .collect();
        assert!(labels.contains(&"Analog scope"));
        assert!(labels.contains(&"Resistor"));

        editor.perform(Action::Example(Example::HalfAdder), &ctx);
        assert!(editor.sample.analog.is_none());
        assert!(editor.analysis.is_none());
        assert_eq!(editor.circuit.nodes.len(), 6);
    }
}
