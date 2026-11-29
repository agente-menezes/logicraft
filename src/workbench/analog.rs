use super::*;
use crate::analog::{MAX_SWITCH_THROWS, Sample, TRACE_CHANNELS, TraceChannel, TraceTarget};
use crate::model_library::Model;
use crate::ui::{
    SIGNAL_ROW_HEIGHT, SIGNAL_SECTION_GAP, SignalMarker, SignalRow, SignalValue, inspector_card,
    inspector_row, quantity_drag, signal_list,
};
use std::io::{self, Write};
#[path = "analog_signals.rs"]
mod analog_signals;
pub(super) use analog_signals::SignalList;
#[path = "model_libraries.rs"]
pub(super) mod model_libraries;
#[path = "op_amp_inspector.rs"]
mod op_amp_inspector;
#[path = "semiconductor_inspector.rs"]
mod semiconductor_inspector;

const CHANNEL_COLORS: [Color32; TRACE_CHANNELS] =
    [MINT, BLUE, ORANGE, Color32::from_rgb(200, 151, 250)];
const THROW_NAMES: [&str; MAX_SWITCH_THROWS as usize] = [
    "Throw 1", "Throw 2", "Throw 3", "Throw 4", "Throw 5", "Throw 6", "Throw 7", "Throw 8",
    "Throw 9", "Throw 10",
];

fn numeric_property(
    ui: &mut Ui,
    caption: &str,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    speed: f64,
) -> bool {
    let (title, unit) = caption
        .strip_suffix(')')
        .and_then(|caption| caption.rsplit_once(" ("))
        .map(|(title, unit)| (title, unit.split_once(',').map_or(unit, |(unit, _)| unit)))
        .filter(|(_, unit)| unit.chars().count() <= 5)
        .unwrap_or((caption, ""));
    inspector_row(ui, title, |ui| {
        quantity_drag(ui, caption, value, unit, range, speed).changed()
    })
}

pub(super) fn source_frequency(ui: &mut Ui, source: &mut Node) {
    let mut value = source.analog.frequency();
    if numeric_property(ui, "Frequency (Hz)", &mut value, 0.01..=1e6, 1.0) {
        source.analog.set_frequency(value);
    }
}

fn boolean_property(ui: &mut Ui, caption: &str, enabled: &mut bool) -> bool {
    inspector_row(ui, caption, |ui| {
        let label = if *enabled { "On" } else { "Off" };
        let response = ui.add(
            egui::Button::new(RichText::new(label).size(12.5))
                .selected(*enabled)
                .min_size(ui.spacing().interact_size),
        );
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *enabled, caption)
        });
        if response.clicked() {
            *enabled = !*enabled;
            true
        } else {
            false
        }
    })
}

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

    pub(super) fn voltage_at(&self, point: Point) -> String {
        self.sample
            .analog
            .as_ref()
            .and_then(|sample| sample.voltage(point))
            .map_or_else(|| "Voltage unavailable".into(), |v| format_quantity(v, "V"))
    }

    pub(super) fn trace_analog(&mut self, target: TraceTarget, label: String) {
        self.set_analysis_mode(Some(Analysis::Timing));
        if self.analog_trace_slot(target).is_some() {
            return;
        }
        self.analog_timing_view.channels_changed();
        self.command(Command::AddAnalogTrace(TraceChannel { target, label }));
    }

    fn analog_trace_slot(&self, target: TraceTarget) -> Option<usize> {
        let sample = self.sample.analog.as_ref()?;
        sample.trace_channels.iter().position(|channel| {
            channel.as_ref().is_some_and(|channel| {
                channel
                    .target
                    .same_signal(target, Some(sample.voltage_nodes.as_ref()))
            })
        })
    }

    /// One analog reading. `trace` adds the scope toggle to the action slot.
    fn measurement_row(
        &mut self,
        ui: &mut Ui,
        title: &str,
        value: Option<f64>,
        unit: &str,
        trace: Option<(TraceTarget, &str)>,
    ) -> Response {
        let marker = trace
            .and_then(|(target, _)| self.analog_trace_slot(target))
            .map_or(SignalMarker::None, |slot| {
                SignalMarker::Trace(CHANNEL_COLORS[slot])
            });
        let row = SignalRow {
            name: title,
            marker,
            value: SignalValue::Quantity(value, unit),
            sense: Sense::hover(),
        }
        .show(ui);
        if let Some((target, name)) = trace {
            self.plot_button(ui, row.action, row.response.id.with("scope"), target, name);
        }
        row.response
    }

    fn plot_button(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        id: egui::Id,
        target: TraceTarget,
        name: &str,
    ) {
        let channel = self.analog_trace_slot(target);
        let enabled = channel.is_some()
            || !self
                .sample
                .analog
                .as_ref()
                .is_some_and(|sample| sample.trace_channels.iter().all(Option::is_some));
        let response = ui.interact(
            rect,
            id,
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        let tint = channel.map_or(
            if enabled {
                MUTED
            } else {
                DIM.gamma_multiply(0.65)
            },
            |index| CHANNEL_COLORS[index],
        );
        if response.hovered() && enabled || channel.is_some() {
            ui.painter()
                .rect_filled(rect, 4.0, tint.gamma_multiply(0.14));
        }
        icon(ui.painter(), rect.center(), 15.0, tint, Icon::Scope);
        let action = if channel.is_some() {
            "Remove from scope"
        } else {
            "Plot on scope"
        };
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                enabled,
                format!("{action}: {name}"),
            )
        });
        if response
            .on_hover_text(if enabled {
                action
            } else {
                "Scope is full. Remove a plotted signal to add another."
            })
            .clicked()
        {
            if let Some(index) = channel {
                self.remove_analog_trace(index);
            } else if enabled {
                self.trace_analog(target, name.into());
            }
        }
    }

    pub(super) fn analog_inspector(&mut self, ui: &mut Ui) {
        self.inspector_tabs(ui);
        if self.signals_tab {
            self.analog_signal_list(ui);
            return;
        }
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
                        self.analog_node_header(ui, part);
                        ui.add_space(3.0);
                        let model = if part == AnalogPart::ConfigurableOpAmp {
                            Some(Model::OpAmp(draft.analog.op_amp()))
                        } else {
                            draft.semiconductor_settings().map(Model::Semiconductor)
                        };
                        ui.push_id(index, |ui| {
                            if let Some(model) = model {
                                self.configurable_model(ui, &mut draft, model);
                            } else {
                                section(ui, "PROPERTIES");
                                inspector_card(ui, |ui| {
                                    Self::analog_label(ui, &mut draft);
                                    self.analog_node_properties(ui, index, &mut draft, part);
                                });
                            }
                        });
                        ui.add_space(5.0);
                        section(ui, "LIVE MEASUREMENTS");
                        signal_list(ui, |ui| self.node_measurements(ui, index, &draft, part));
                        if draft != self.circuit.nodes[index] {
                            self.edit_node(index, draft);
                        }
                    }
                    Some(Selected::Wire(index)) => {
                        section(ui, "SELECTED WIRE");
                        let point = self.circuit.wires[index].0;
                        signal_list(ui, |ui| {
                            self.voltage_row(
                                ui,
                                "Voltage",
                                point,
                                &format!("Wire {},{}", point.0, point.1),
                            );
                        });
                        if ui.button("Delete wire").clicked() {
                            self.delete();
                        }
                    }
                    None if !self.region.is_empty() => self.region_inspector(ui),
                    None => text(
                        ui,
                        "Select a part or wire to see its measurements.",
                        13.0,
                        MUTED,
                    ),
                }
            });
    }

    fn analog_node_header(&self, ui: &mut Ui, part: AnalogPart) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 9.0;
            let (tile, _) = ui.allocate_exact_size(vec2(31.0, 31.0), Sense::hover());
            ui.painter().rect_filled(tile, 6.0, SURFACE);
            paint::component_icon(ui.painter(), tile.center(), Kind::Analog(part), BLUE);
            ui.add(egui::Label::new(RichText::new(part.name()).size(15.0).strong()).wrap());
        });
    }

    fn analog_label(ui: &mut Ui, draft: &mut Node) {
        inspector_row(ui, "Label", |ui| {
            let width = ui.spacing().interact_size.x;
            ui.add(
                egui::TextEdit::singleline(&mut draft.label)
                    .hint_text("Optional")
                    .desired_width(width)
                    .font(FontId::proportional(12.5)),
            )
            .on_hover_text("Component label");
        });
        inspector_row(ui, "Caption", |ui| {
            egui::ComboBox::from_id_salt("analog caption side")
                .width(ui.spacing().interact_size.x)
                .selected_text(draft.caption.name())
                .show_ui(ui, |ui| {
                    for side in crate::circuit::CaptionSide::ALL {
                        ui.selectable_value(&mut draft.caption, side, side.name());
                    }
                })
                .response
                .on_hover_text("Where the name and value are drawn on the canvas");
        });
        if draft.caption != crate::circuit::CaptionSide::Hidden && paint::captions_value(draft) {
            boolean_property(ui, "Value in caption", &mut draft.caption_value);
        }
    }

    fn configurable_model(&mut self, ui: &mut Ui, draft: &mut Node, original: Model) {
        let mut model = original;
        section(ui, "MODEL PROPERTIES");
        inspector_card(ui, |ui| {
            Self::analog_label(ui, draft);
            model = self.model_libraries.controls(ui, model);
            if let Model::Semiconductor(settings) = &mut model {
                semiconductor_inspector::base_fields(ui, settings);
            }
        });
        match model {
            Model::OpAmp(mut settings) => {
                op_amp_inspector::effects(ui, &mut settings);
                op_amp_inspector::characteristics(ui, settings);
                if Model::OpAmp(settings) != original {
                    draft.analog.set_op_amp(settings);
                }
            }
            Model::Semiconductor(mut settings) => {
                semiconductor_inspector::effects(ui, &mut settings);
                semiconductor_inspector::characteristics(ui, settings);
                if Model::Semiconductor(settings) != original
                    && let Err(message) = draft.set_semiconductor_settings(settings)
                {
                    text(ui, message, 11.0, ORANGE);
                }
            }
        }
    }

    fn analog_node_properties(
        &mut self,
        ui: &mut Ui,
        index: usize,
        draft: &mut Node,
        part: AnalogPart,
    ) {
        if let Some((title, _, range)) = part.parameter() {
            let mut value = draft.analog.value();
            let speed = (value.abs() * 0.01).max(0.001);
            if numeric_property(ui, title, &mut value, range, speed) {
                draft.analog.set_value(part, value);
            }
        }
        if part.periodic() {
            source_frequency(ui, draft);
        }
        if part.has_series_resistance() {
            let mut value = draft.analog.series_resistance();
            if numeric_property(ui, "Series resistance (Ω)", &mut value, 0.0..=1e9, 0.1) {
                draft.analog.set_series_resistance(value);
            }
        }
        for (index, field) in part.extras().iter().copied().enumerate() {
            let mut value = draft.analog.extra(index);
            let changed = if let Some(choices) = field.choices() {
                let mut selected = (value.max(0.0).round() as usize).min(choices.len() - 1);
                let before = selected;
                inspector_row(ui, field.label, |ui| {
                    egui::ComboBox::from_id_salt(("analog field choice", index))
                        .width(ui.spacing().interact_size.x)
                        .selected_text(choices[selected])
                        .show_ui(ui, |ui| {
                            for (option, &name) in choices.iter().enumerate() {
                                ui.selectable_value(&mut selected, option, name);
                            }
                        });
                });
                value = selected as f64;
                selected != before
            } else if field.is_boolean() {
                let mut enabled = value != 0.0;
                let changed = boolean_property(ui, field.label, &mut enabled);
                value = f64::from(enabled);
                changed
            } else {
                let minimum_speed = if field.min > 0.0 && field.min < 1e-7 {
                    field.default * 0.001
                } else {
                    0.00001
                };
                let speed = (value.abs() * 0.01).max(minimum_speed);
                numeric_property(ui, field.label, &mut value, field.min..=field.max, speed)
            };
            if changed {
                draft.analog.set_extra(part, index, value);
            }
        }

        if part == AnalogPart::Spdt {
            let mut throws = draft.analog.throw_count();
            let response = inspector_row(ui, "Throws", |ui| {
                egui::ComboBox::from_id_salt("analog switch throws")
                    .width(ui.spacing().interact_size.x)
                    .selected_text(throws.to_string())
                    .show_ui(ui, |ui| {
                        for count in 2..=MAX_SWITCH_THROWS {
                            ui.selectable_value(&mut throws, count, count.to_string());
                        }
                    })
            });
            if throws != draft.analog.throw_count() {
                draft.analog.set_throw_count(throws);
                if draft.initial >= u64::from(throws) {
                    draft.initial = 0;
                }
            }
            response
                .response
                .on_hover_text("Number of contacts that the common pin can select");
        }
        if part.is_gate() && part != AnalogPart::NotGate {
            let mut inputs = draft.analog.gate_inputs();
            inspector_row(ui, "Inputs", |ui| {
                egui::ComboBox::from_id_salt("analog gate inputs")
                    .width(ui.spacing().interact_size.x)
                    .selected_text(inputs.to_string())
                    .show_ui(ui, |ui| {
                        for count in 2..=crate::analog::MAX_GATE_INPUTS {
                            ui.selectable_value(&mut inputs, count, count.to_string());
                        }
                    });
            });
            draft.analog.set_gate_inputs(inputs);
        }
        for (index, field) in part.structure().iter().enumerate() {
            use crate::analog::Choice;
            let mut value = draft.analog.structure(part, index);
            match field.choice {
                Choice::Flag => {
                    let mut on = value != 0;
                    boolean_property(ui, field.label, &mut on);
                    value = u8::from(on);
                }
                Choice::Count { min, max, .. } => inspector_row(ui, field.label, |ui| {
                    egui::ComboBox::from_id_salt(("analog structure", index))
                        .width(ui.spacing().interact_size.x)
                        .selected_text(value.to_string())
                        .show_ui(ui, |ui| {
                            for count in min..=max {
                                ui.selectable_value(&mut value, count, count.to_string());
                            }
                        });
                }),
                Choice::Named(names, _) => inspector_row(ui, field.label, |ui| {
                    egui::ComboBox::from_id_salt(("analog structure", index))
                        .width(ui.spacing().interact_size.x)
                        .selected_text(names[usize::from(value)])
                        .show_ui(ui, |ui| {
                            for (choice, name) in names.iter().enumerate() {
                                ui.selectable_value(&mut value, choice as u8, *name);
                            }
                        });
                }),
            }
            draft.analog.set_structure(part, index, value);
        }
        if part.is_flip_flop() {
            let mut shown = draft.analog.control_pins(part);
            let mut reset = shown >= 1;
            let mut set = shown >= 2;
            boolean_property(ui, "Reset pin", &mut reset);
            if part.max_control_pins() > 1 {
                boolean_property(ui, "Set pin", &mut set);
                // The set pin comes after the reset pin.
                if set && shown < 2 {
                    reset = true;
                } else if !reset {
                    set = false;
                }
            }
            shown = u8::from(reset) + u8::from(reset && set);
            draft.analog.set_control_pins(part, shown);
        }
        if part == AnalogPart::LogicInput {
            // Leaving three-level mode can strand the middle or high position.
            draft.initial = draft.initial.min(draft.analog.max_switch_position(part));
        }
        let positions: &[&str] = match part {
            AnalogPart::Spdt if draft.analog.throw_count() == 2 => {
                &["Throw 1", "Throw 2", "Disconnected"]
            }
            AnalogPart::Spdt => &THROW_NAMES[..usize::from(draft.analog.throw_count())],
            AnalogPart::Dpdt => &["Throw 1", "Throw 2"],
            AnalogPart::CrossSwitch => &["Straight", "Crossed"],
            AnalogPart::LogicInput if draft.analog.extra(1) != 0.0 => &["Low", "Middle", "High"],
            AnalogPart::LogicInput => &["Low", "High"],
            AnalogPart::MakeBeforeBreak => &["Throw 1", "Both → 2", "Throw 2", "Both → 1"],
            _ => &[],
        };
        let name = |position| {
            positions
                .get(position as usize)
                .copied()
                .unwrap_or("Unavailable")
        };
        if part == AnalogPart::Switch {
            let mut closed = draft.initial != 0;
            if boolean_property(ui, "Start closed", &mut closed) {
                draft.initial = u64::from(closed);
            }
        } else if !positions.is_empty() {
            inspector_row(ui, "Start position", |ui| {
                egui::ComboBox::from_id_salt("analog switch position")
                    .width(ui.spacing().interact_size.x)
                    .selected_text(name(draft.initial))
                    .show_ui(ui, |ui| {
                        for (index, &label) in positions.iter().enumerate() {
                            ui.selectable_value(&mut draft.initial, index as u64, label);
                        }
                    });
            });
        }
        if draft.analog.toggle_positions(part) > 0 {
            let position = self
                .sample
                .analog
                .as_ref()
                .and_then(|sample| sample.switches.get(index))
                .copied()
                .flatten()
                .unwrap_or(draft.initial);
            let (caption, button, tooltip) = if positions.is_empty() {
                let action = if position == 0 { "Close" } else { "Open" };
                ("Live switch", action, "Toggle the live switch")
            } else {
                (
                    "Live position",
                    name(position),
                    "Click to advance to the next switch position",
                )
            };
            if inspector_row(ui, caption, |ui| {
                ui.add(
                    egui::Button::new(RichText::new(button).size(12.5))
                        .min_size(ui.spacing().interact_size),
                )
                .on_hover_text(tooltip)
                .clicked()
            }) {
                self.command(Command::ToggleAnalogSwitch(index));
            }
        } else if part == AnalogPart::PushSwitch {
            text(ui, "Press and hold on the canvas.", 11.5, MUTED);
        }
    }

    fn node_measurements(&mut self, ui: &mut Ui, index: usize, node: &Node, part: AnalogPart) {
        for (pin, point) in node.positioned_pins() {
            let name = format!("{} {}", node.display_label(), pin.name);
            self.voltage_row(ui, pin.name, point, &name);
        }

        let sample = self.sample.analog.clone();
        let measure = |target| {
            sample
                .as_ref()
                .and_then(|sample| sample.measurement(target))
        };
        if let Some(direction) = part.current_direction() {
            let target = TraceTarget::Current(index);
            self.measurement_row(
                ui,
                "Current",
                measure(target),
                "A",
                Some((target, node.display_label())),
            )
            .on_hover_text(format!("Current {direction}"));
        }
        if part == AnalogPart::DifferentialProbe {
            let pins = node.pins();
            let target = TraceTarget::VoltageBetween(
                node.transform(pins[0].offset),
                node.transform(pins[1].offset),
            );
            self.measurement_row(
                ui,
                "A − B",
                measure(target),
                "V",
                Some((target, node.display_label())),
            );
        }
        let extra = match part {
            AnalogPart::Ohmmeter => Some(("Resistance", "Ω")),
            AnalogPart::Lamp => Some(("Power", "W")),
            AnalogPart::Battery => Some(("Terminal voltage", "V")),
            _ => None,
        };
        if let Some((title, unit)) = extra {
            let value = sample
                .as_ref()
                .and_then(|sample| sample.part_reading(index, node))
                .map(|(_, value)| value);
            self.measurement_row(ui, title, value, unit, None);
        }
    }

    fn voltage_row(&mut self, ui: &mut Ui, terminal: &str, point: Point, name: &str) {
        let value = self
            .sample
            .analog
            .as_ref()
            .and_then(|sample| sample.voltage(point));
        let row = self.measurement_row(
            ui,
            terminal,
            value,
            "V",
            Some((TraceTarget::Voltage(point), name)),
        );
        if row.hovered() || ui.rect_contains_pointer(row.rect) {
            self.inspector_pin = Some(point);
        }
        row.on_hover_text(name);
    }

    fn remove_analog_trace(&mut self, slot: usize) {
        self.analog_timing_view.channels_changed();
        self.analog_timing_view.show_signal(slot);
        self.command(Command::RemoveAnalogTrace(slot));
    }

    pub(super) fn save_analog_scope_csv(&mut self) {
        if self.sample.analog.is_some() {
            self.save_analysis_file(
                "analog scope",
                "CSV spreadsheet",
                "csv",
                |editor, output| {
                    let capture = editor
                        .analog_timing_view
                        .frame(editor.sample.analog.as_ref().unwrap());
                    let range = editor.analog_timing_view.export_range(capture.trace.len());
                    scope_csv(output, capture, range)
                },
            );
        }
    }

    pub(super) fn analog_scope(&mut self, ui: &mut Ui) {
        let Some(live) = self
            .sample
            .analog
            .as_ref()
            .filter(|live| live.trace_channels.iter().any(Option::is_some))
        else {
            if ui.button("Browse signals…").clicked() {
                self.show_analog_signals();
            }
            return;
        };
        let sample = Arc::clone(self.analog_timing_view.frame(live));
        if self.analog_timing_view.waiting_for_trigger() {
            ui.label("Waiting for a trigger and a complete sweep…");
            return;
        }
        let range = self.analog_timing_view.visible_range(sample.trace.len());
        let channels = sample
            .trace_channels
            .iter()
            .enumerate()
            .filter(|(slot, _)| self.analog_timing_view.is_visible(*slot))
            .filter_map(|(slot, channel)| Some((slot, channel.as_ref()?)))
            .collect::<Vec<_>>();
        let markers = self.analog_timing_view.markers();
        ui.horizontal_wrapped(|ui| {
            if markers.iter().any(Option::is_some) {
                let time = |index: usize| format_quantity(sample.trace[index].time, "s");
                for (name, marker) in ["A", "B"].into_iter().zip(markers) {
                    if let Some(index) = marker {
                        ui.label(format!("{name}  {}", time(index)));
                    }
                }
                if let [Some(a), Some(b)] = markers {
                    ui.label(format!(
                        "Δ {}",
                        format_quantity((sample.trace[a].time - sample.trace[b].time).abs(), "s")
                    ));
                }
                if ui
                    .small_button("Clear")
                    .on_hover_text("Clear both cursors")
                    .clicked()
                {
                    self.analog_timing_view.clear_markers();
                }
                ui.separator();
            }
            for &(slot, channel) in &channels {
                let reading = |value: Option<f64>| {
                    value.map_or_else(
                        || "Unavailable".into(),
                        |v| format_quantity(v, channel.target.unit()),
                    )
                };
                let value = if markers.iter().any(Option::is_some) {
                    ["A", "B"]
                        .into_iter()
                        .zip(markers)
                        .filter_map(|(name, marker)| {
                            Some(format!(
                                "{name} {}",
                                reading(sample.trace[marker?].values[slot])
                            ))
                        })
                        .collect::<Vec<_>>()
                        .join("  ")
                } else {
                    reading(
                        range
                            .clone()
                            .last()
                            .and_then(|index| sample.trace[index].values[slot]),
                    )
                };
                let name: String = channel.label.chars().take(20).collect();
                if ui
                    .small_button(
                        RichText::new(format!("{name}  {value}  ×"))
                            .color(CHANNEL_COLORS[slot])
                            .size(11.5),
                    )
                    .on_hover_text(format!("Remove {} from the scope", channel.label))
                    .clicked()
                {
                    self.remove_analog_trace(slot);
                }
            }
        });
        if let Some(error) = sample.error {
            ui.label(error);
        }
        if channels.is_empty() {
            ui.label(timing::NO_VISIBLE_SIGNALS);
            return;
        }
        if range.is_empty() {
            ui.label("Run or step the simulation to collect samples.");
            return;
        }

        let (outer, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        let plot = Rect::from_min_max(outer.min + vec2(68., 7.), outer.max - vec2(6., 23.));
        if plot.width() <= 0.0 || plot.height() < 40.0 {
            return;
        }
        let start = sample.trace[range.start].time;
        let end = sample.trace[range.end - 1].time;
        let x = |time| {
            if end > start {
                egui::lerp(plot.x_range(), ((time - start) / (end - start)) as f32)
            } else {
                plot.center().x
            }
        };
        let nearest = |pointer: Pos2| {
            let time = egui::lerp(
                start..=end,
                f64::from((pointer.x - plot.left()) / plot.width()),
            );
            let index = sample.trace.partition_point(|row| row.time < time);
            let before = index.saturating_sub(1).clamp(range.start, range.end - 1);
            let after = index.clamp(range.start, range.end - 1);
            if time - sample.trace[before].time < sample.trace[after].time - time {
                before
            } else {
                after
            }
        };
        let ruler = Rect::from_min_max(
            pos2(plot.left(), plot.bottom() + 3.0),
            pos2(plot.right(), outer.bottom()),
        );
        let response = self.analog_timing_view.cursor_area(
            ui,
            &sample,
            plot,
            ui.id().with("analog waveforms"),
            nearest,
        );
        self.analog_timing_view
            .cursor_area(ui, &sample, ruler, ui.id().with("scope ruler"), nearest)
            .on_hover_text(timing::CURSOR_HELP);

        let painter = ui.painter();
        let voltages = scope_slots(&channels, "V");
        let currents = scope_slots(&channels, "A");
        let trigger_time = self
            .analog_timing_view
            .trigger_index()
            .map(|index| sample.trace[index].time);
        let now = ui.input(|input| input.time);
        let scope = AnalogSweep {
            sample: &sample,
            range: range.clone(),
            anchor: sample.trace[self.analog_timing_view.persistence_anchor(&range)].time,
        };
        let past = self
            .analog_timing_view
            .past_sweeps(now)
            .map(|(sweep, opacity)| {
                (
                    AnalogSweep {
                        sample: &sweep.frame,
                        range: sweep.range.clone(),
                        anchor: sweep.frame.trace[sweep.edge].time,
                    },
                    opacity,
                )
            });
        if !voltages.is_empty() && !currents.is_empty() {
            let middle = plot.center().y;
            let voltage_plot = Rect::from_min_max(plot.min, pos2(plot.right(), middle - 5.0));
            let current_plot = Rect::from_min_max(pos2(plot.left(), middle + 5.0), plot.max);
            draw_scope_band(
                painter,
                voltage_plot,
                &scope,
                &voltages,
                "V",
                x,
                past.clone(),
            );
            draw_scope_band(painter, current_plot, &scope, &currents, "A", x, past);
        } else if currents.is_empty() {
            draw_scope_band(painter, plot, &scope, &voltages, "V", x, past);
        } else {
            draw_scope_band(painter, plot, &scope, &currents, "A", x, past);
        }
        if let Some(time) = trigger_time {
            timing::paint_trigger(painter, plot, x(time));
        }

        for tick in 0..=4 {
            if start == end && tick != 2 {
                continue;
            }
            let position = tick as f32 / 4.0;
            let time = egui::lerp(start..=end, f64::from(position));
            let align = if tick == 0 {
                Align2::LEFT_CENTER
            } else if tick == 4 {
                Align2::RIGHT_CENTER
            } else {
                Align2::CENTER_CENTER
            };
            label(
                painter,
                pos2(egui::lerp(plot.x_range(), position), ruler.center().y),
                align,
                &format_quantity(time - trigger_time.unwrap_or(0.0), "s"),
                10.5,
                MUTED,
            );
        }
        if let Some(time) = trigger_time {
            timing::paint_trigger_badge(painter, ruler, x(time));
        }
        for (area, badges) in [(plot, false), (ruler, true)] {
            timing::paint_cursors(
                painter,
                area,
                &range,
                self.analog_timing_view.markers(),
                |index| x(sample.trace[index].time),
                badges,
            );
        }
        if let Some(pointer) = response.hover_pos() {
            let row = &sample.trace[nearest(pointer)];
            painter.vline(x(row.time), plot.y_range(), Stroke::new(1.0, MUTED));
            response.on_hover_ui_at_pointer(|ui| {
                ui.strong(format_quantity(row.time, "s"));
                for &(slot, channel) in &channels {
                    if let Some(value) = row.values[slot] {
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
                ui.label(timing::CURSOR_HELP);
            });
        }
    }
}

fn scope_slots(channels: &[(usize, &TraceChannel)], unit: &str) -> Vec<usize> {
    channels
        .iter()
        .filter_map(|&(slot, channel)| (channel.target.unit() == unit).then_some(slot))
        .collect()
}

#[derive(Clone)]
struct AnalogSweep<'a> {
    sample: &'a Sample,
    range: std::ops::Range<usize>,
    anchor: f64,
}

fn draw_scope_band<'a>(
    painter: &Painter,
    plot: Rect,
    scope: &AnalogSweep<'_>,
    slots: &[usize],
    unit: &str,
    x: impl Fn(f64) -> f32,
    past: impl Iterator<Item = (AnalogSweep<'a>, f32)> + Clone,
) {
    let (mut low, mut high) = (0.0_f64, 0.0_f64);
    let current = scope.sample.trace.range(scope.range.clone());
    let history = past
        .clone()
        .flat_map(|(sweep, _)| sweep.sample.trace.range(sweep.range));
    for row in current.chain(history) {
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
    let paint_rows = |sweep: &AnalogSweep<'_>, opacity: f32, width: f32| {
        let offset = scope.anchor - sweep.anchor;
        for &slot in slots {
            let stroke = Stroke::new(width, CHANNEL_COLORS[slot].gamma_multiply(opacity));
            let mut line = Vec::new();
            for row in sweep.sample.trace.range(sweep.range.clone()) {
                if let Some(value) = row.values[slot] {
                    line.push(pos2(x(row.time + offset), y(value)));
                } else if !line.is_empty() {
                    paint_scope_line(&painter, std::mem::take(&mut line), stroke);
                }
            }
            paint_scope_line(&painter, line, stroke);
        }
    };
    for (sweep, opacity) in past {
        paint_rows(&sweep, opacity, 2.4);
    }
    paint_rows(scope, 1.0, 1.6);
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

fn scope_csv(
    csv: &mut dyn Write,
    sample: &Sample,
    range: std::ops::Range<usize>,
) -> io::Result<()> {
    let channels = sample
        .trace_channels
        .iter()
        .enumerate()
        .filter_map(|(slot, channel)| channel.as_ref().map(|channel| (slot, channel)))
        .collect::<Vec<_>>();
    csv_row(
        csv,
        std::iter::once("Time (s)".to_owned()).chain(channels.iter().map(|(_, channel)| {
            let unit = channel.target.unit();
            let name = if unit == "V" { "Voltage" } else { "Current" };
            format!("{name} {} ({unit})", channel.label)
        })),
    )?;
    for row in sample.trace.range(range) {
        write!(csv, "{}", row.time)?;
        for &(slot, _) in &channels {
            csv.write_all(b",")?;
            if let Some(value) = row.values[slot] {
                write!(csv, "{value}")?;
            }
        }
        csv.write_all(b"\r\n")?;
    }
    Ok(())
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
    fn analog_afterglow_preserves_the_scale_of_earlier_peaks() {
        let sample = |values: [f64; 3], start: f64| Sample {
            trace: values
                .into_iter()
                .enumerate()
                .map(|(i, value)| crate::analog::TraceRow {
                    time: start + i as f64,
                    values: [Some(value), None, None, None],
                })
                .collect(),
            ..Sample::default()
        };
        let live = sample([0.0, 0.0, 0.0], 10.0);
        let previous = sample([0.0, 5.0, 0.0], 0.0);
        let plot = Rect::from_min_max(pos2(100.0, 40.0), pos2(300.0, 150.0));
        let ctx = Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let current = AnalogSweep {
                sample: &live,
                range: 0..3,
                anchor: 12.0,
            };
            let history = AnalogSweep {
                sample: &previous,
                range: 0..3,
                anchor: 2.0,
            };
            draw_scope_band(
                ui.painter(),
                plot,
                &current,
                &[0],
                "V",
                |time| egui::lerp(plot.x_range(), ((time - 10.0) / 2.0) as f32),
                std::iter::once((history, 0.4)),
            );
        });
        output.textures_delta.clear();
        assert!(output.shapes.iter().any(|entry| matches!(
            &entry.shape,
            egui::Shape::Path(path) if path.stroke.width == 2.4
                && path.points.iter().all(|&point| plot.contains(point))
                && (path.points[1].x - plot.center().x).abs() < 0.01
                && path.points[1].y < plot.center().y
        )));
    }

    #[test]
    fn both_scopes_restore_docked_height_and_analog_cursors_freeze_samples() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let (circuit, input, output) = rc_example();
        editor.load(circuit, "RC filter".into(), None);
        editor.set_analysis_mode(Some(Analysis::Timing));
        let render = |editor: &mut Workbench, events: Vec<egui::Event>| {
            let mut frame = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 650.))),
                    events,
                    ..Default::default()
                },
                |ui| editor.scope_panel(ui),
            );
            frame.textures_delta.clear();
            frame
        };
        let locate = |frame: &egui::FullOutput, caption: &str| {
            frame
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == caption => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing {caption}"))
        };
        render(&mut editor, Vec::new());
        let empty = render(&mut editor, Vec::new());
        let docked = locate(&empty, "Analog scope").y;
        editor.trace_analog(TraceTarget::Voltage(input), "Input".into());
        editor.trace_analog(TraceTarget::Voltage(output), "Output".into());
        editor.advance_clocks(0.1);
        let frame = render(&mut editor, Vec::new());
        assert!((locate(&frame, "Analog scope").y - docked).abs() < 1.0);
        let plot = frame
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(r)
                    if r.fill == BG && r.rect.top() > docked && r.rect.height() > 170. =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .expect("scope has room for the waveform");
        let click = |editor: &mut Workbench, pos, modifiers| {
            for pressed in [true, false] {
                render(
                    editor,
                    vec![
                        egui::Event::ModifiersChanged(modifiers),
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers,
                        },
                    ],
                );
            }
        };
        let no_modifiers = egui::Modifiers::NONE;
        click(
            &mut editor,
            pos2(plot.left() + plot.width() * 0.2, plot.center().y),
            no_modifiers,
        );
        let capture = Arc::clone(
            editor
                .analog_timing_view
                .frame(editor.sample.analog.as_ref().unwrap()),
        );
        editor.advance_clocks(0.2);
        let live = editor.sample.analog.as_ref().unwrap();
        assert!(live.trace.back().unwrap().time > capture.trace.back().unwrap().time);
        assert!(Arc::ptr_eq(&capture, editor.analog_timing_view.frame(live)));
        click(
            &mut editor,
            pos2(plot.left() + plot.width() * 0.75, plot.center().y),
            egui::Modifiers::SHIFT,
        );
        let [Some(a), Some(b)] = editor.analog_timing_view.markers() else {
            panic!("both analog cursors should be set");
        };
        assert!(a < b);
        let measured = render(&mut editor, Vec::new());
        let delta = format_quantity(capture.trace[b].time - capture.trace[a].time, "s");
        locate(&measured, &format!("Δ {delta}"));
        click(&mut editor, locate(&measured, "Clear"), no_modifiers);
        assert_eq!(editor.analog_timing_view.markers(), [None; 2]);

        for title in ["Analog scope", "Digital scope"] {
            if title == "Digital scope" {
                editor.perform(Action::Example(Example::AutomaticCounter), &ctx);
                editor.set_analysis_mode(Some(Analysis::Timing));
                editor.advance_clocks(1.0);
            }
            let frame = render(&mut editor, Vec::new());
            let docked = locate(&frame, title).y;
            let options = |frame: &egui::FullOutput, toolbar_y: f32| {
                let dots: Vec<_> = frame
                    .shapes
                    .iter()
                    .filter_map(|entry| match &entry.shape {
                        egui::Shape::Circle(circle)
                            if (circle.center.y - toolbar_y).abs() < 4.0
                                && (circle.radius - 1.36).abs() < 0.01 =>
                        {
                            Some(circle.center)
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(dots.len(), 3, "scope options button has three dots");
                dots[1]
            };
            click(&mut editor, options(&frame, docked), no_modifiers);
            let menu = render(&mut editor, Vec::new());
            click(&mut editor, locate(&menu, "Expand dock"), no_modifiers);
            let expanded = render(&mut editor, Vec::new());
            let expanded_y = locate(&expanded, title).y;
            assert!(expanded_y < docked - 100.);
            click(&mut editor, options(&expanded, expanded_y), no_modifiers);
            let menu = render(&mut editor, Vec::new());
            click(
                &mut editor,
                locate(&menu, "Restore dock height"),
                no_modifiers,
            );
            let restored = render(&mut editor, Vec::new());
            assert!((locate(&restored, title).y - docked).abs() < 1.0);
        }
    }

    #[test]
    fn configurable_op_amp_inspector_fits_and_undoes_effect_edits() {
        use crate::analog::op_amp::{Effect, OpAmpSettings, Parameter, Preset};

        for width in [213.0, 244.0] {
            let ctx = Context::default();
            let mut editor = Workbench::new(&ctx, None, None);
            let mut circuit = Circuit::analog_circuit();
            let mut node = Node::new(Kind::Analog(AnalogPart::ConfigurableOpAmp), Point(0, 0), "");
            let generic = OpAmpSettings::from_preset(Preset::Generic);
            node.analog.set_op_amp(generic);
            circuit.nodes.push(node);
            editor.load(circuit, "Configurable op-amp test".into(), None);
            editor.select(Some(Selected::Node(0)));
            let render = |editor: &mut Workbench, events| {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 1050.0))),
                        events,
                        ..Default::default()
                    },
                    |ui| editor.analog_inspector(ui),
                );
                output.textures_delta.clear();
                output
            };
            render(&mut editor, Vec::new());
            let frame = render(&mut editor, Vec::new());
            let locate = |frame: &egui::FullOutput, label: &str| {
                frame
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == label => {
                            let bounds = text.visual_bounding_rect();
                            assert!(
                                bounds.left() >= 0.0 && bounds.right() <= width,
                                "{label} at {width}: {bounds:?}"
                            );
                            Some(bounds.center())
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| {
                        let labels: Vec<_> = frame
                            .shapes
                            .iter()
                            .filter_map(|shape| match &shape.shape {
                                egui::Shape::Text(text) => Some(text.galley.text()),
                                _ => None,
                            })
                            .collect();
                        panic!("Missing {label} at {width}. Visible labels {labels:?}");
                    })
            };
            for label in [
                "Model preset",
                "Generic",
                "Finite open-loop gain",
                "Output current limiting",
                "Input common-mode range",
                "Small-signal bandwidth",
                "Slew-rate limiting",
                "Output swing (V)",
                "Output current (mA)",
            ] {
                locate(&frame, label);
            }
            let click = |editor: &mut Workbench, pos: Pos2| {
                let button = |pressed| egui::Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                render(editor, vec![egui::Event::PointerMoved(pos), button(true)]);
                render(editor, vec![button(false)]);
            };
            assert!((locate(&frame, "Model preset").y - locate(&frame, "Generic").y).abs() < 2.0);
            let swing_tick = |frame: &egui::FullOutput| {
                let swing_y = locate(frame, "Output swing").y;
                frame
                    .shapes
                    .iter()
                    .find_map(|entry| match &entry.shape {
                        egui::Shape::Rect(shape)
                            if (shape.rect.width() - shape.rect.height()).abs() < 0.25
                                && (9.0..=20.0).contains(&shape.rect.width())
                                && (shape.rect.center().y - swing_y).abs() < 3.0
                                && shape.rect.center().x > width - 38.0 =>
                        {
                            Some(shape.rect.center())
                        }
                        _ => None,
                    })
                    .expect("output swing checkbox at the right edge")
            };
            click(&mut editor, swing_tick(&frame));
            assert!(
                !editor.circuit.nodes[0]
                    .analog
                    .op_amp()
                    .enabled(Effect::OutputSwing)
            );
            let frame = render(&mut editor, Vec::new());
            click(&mut editor, swing_tick(&frame));
            assert!(
                editor.circuit.nodes[0]
                    .analog
                    .op_amp()
                    .enabled(Effect::OutputSwing)
            );
            let frame = render(&mut editor, Vec::new());
            let initial_headroom = format_quantity(generic.value(Parameter::HighHeadroom), "V");
            click(&mut editor, locate(&frame, &initial_headroom));
            render(&mut editor, vec![egui::Event::Text("2.25".into())]);
            let edited = editor.circuit.nodes[0].analog.op_amp();
            assert_eq!(edited.value(Parameter::HighHeadroom), 2.25);
            assert_eq!(edited.source_preset(), Some(Preset::Generic));
            assert_eq!(edited.preset(), None);
            let frame = render(&mut editor, Vec::new());
            click(&mut editor, locate(&frame, "TI LM101A reference"));
            let frame = render(&mut editor, Vec::new());
            locate(&frame, "TI Fig. 11 · typical · ±15 V, 25 °C");
            click(&mut editor, locate(&frame, "Plot conditions"));
            let frame = render(&mut editor, Vec::new());
            let source_curve_height = |frame: &egui::FullOutput| {
                let curve_y = frame
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::LineSegment { points, stroke }
                            if stroke.color == BLUE && stroke.width == 1.8 =>
                        {
                            Some(points[0].y)
                        }
                        _ => None,
                    })
                    .expect("source curve");
                curve_y - locate(frame, "Output swing (V)").y
            };
            let previous_height = source_curve_height(&frame);
            click(&mut editor, locate(&frame, "15.00 V"));
            render(&mut editor, vec![egui::Event::Text("12".into())]);
            render(
                &mut editor,
                vec![egui::Event::Key {
                    key: Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            assert_eq!(editor.circuit.nodes[0].analog.op_amp(), edited);
            let frame = render(&mut editor, Vec::new());
            locate(&frame, "12.00 V");
            locate(&frame, "Reference uses ±15 V and 25 °C");
            assert!(source_curve_height(&frame) > previous_height + 5.0);
            click(&mut editor, locate(&frame, "Plot conditions"));
            let frame = render(&mut editor, Vec::new());
            click(&mut editor, locate(&frame, "Disable all"));
            assert!(
                Effect::ALL
                    .iter()
                    .all(|&effect| !editor.circuit.nodes[0].analog.op_amp().enabled(effect))
            );
            let frame = render(&mut editor, Vec::new());
            locate(&frame, "Unlimited in this model");
            editor.undo(false);
            assert_eq!(editor.circuit.nodes[0].analog.op_amp(), edited);
            editor.undo(true);
            assert!(
                Effect::ALL
                    .iter()
                    .all(|&effect| !editor.circuit.nodes[0].analog.op_amp().enabled(effect))
            );
            editor.select(Some(Selected::Node(0)));
            let frame = render(&mut editor, Vec::new());
            click(&mut editor, locate(&frame, "Input common-mode range"));
            assert!(
                editor.circuit.nodes[0]
                    .analog
                    .op_amp()
                    .enabled(Effect::CommonMode)
            );
            assert!(
                !editor.circuit.nodes[0]
                    .analog
                    .op_amp()
                    .enabled(Effect::OutputSwing)
            );
            let frame = render(&mut editor, Vec::new());
            click(&mut editor, locate(&frame, "Slew-rate limiting"));
            let frame = render(&mut editor, Vec::new());
            click(&mut editor, locate(&frame, "Output swing vs. current"));
            let frame = render(&mut editor, Vec::new());
            click(&mut editor, locate(&frame, "Full-power response"));
            let frame = render(&mut editor, Vec::new());
            locate(&frame, "Frequency (Hz)");
            locate(&frame, "Output swing (Vpp)");
            let chart = |frame: &egui::FullOutput| {
                frame
                    .shapes
                    .iter()
                    .find_map(|entry| match &entry.shape {
                        egui::Shape::Rect(shape)
                            if shape.fill == BG && shape.rect.height() == 156.0 =>
                        {
                            Some(shape.rect)
                        }
                        _ => None,
                    })
                    .expect("characteristic plot background")
            };
            let collapsed = chart(&frame);
            click(&mut editor, locate(&frame, "Plot conditions"));
            let frame = render(&mut editor, Vec::new());
            let expanded = chart(&frame);
            assert_eq!(collapsed.x_range(), expanded.x_range());
            for label in [
                "Positive rail",
                "Negative rail",
                "Resistive load",
                "Closed-loop gain",
                "Output DC bias",
            ] {
                let left = frame
                    .shapes
                    .iter()
                    .find_map(|entry| match &entry.shape {
                        egui::Shape::Text(text) if text.galley.text() == label => Some(text.pos.x),
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("Missing property {label}"));
                assert!(
                    (left - expanded.left()).abs() <= 1.0,
                    "{label} is indented at {width}"
                );
            }
        }
    }

    #[test]
    fn configurable_semiconductor_inspectors_fit_and_keep_preview_edits_separate() {
        use crate::analog::semiconductor::{Preset, Settings};

        for width in [213.0, 244.0] {
            for (part, preset, initial, next, axis) in [
                (
                    AnalogPart::ConfigurableDiode,
                    Preset::N4148,
                    "Forward current–voltage",
                    "Reverse recovery",
                    "Time from commutation",
                ),
                (
                    AnalogPart::ConfigurableBjt,
                    Preset::N3904,
                    "Current gain",
                    "Turn-off after saturation",
                    "Time from turn-off",
                ),
                (
                    AnalogPart::ConfigurableMosfet,
                    Preset::Irlz44n,
                    "Transfer characteristics",
                    "Gate charge",
                    "Gate charge",
                ),
            ] {
                let ctx = Context::default();
                let mut editor = Workbench::new(&ctx, None, None);
                let mut circuit = Circuit::analog_circuit();
                let mut node = Node::new(Kind::Analog(part), Point(0, 0), "");
                let family = part.semiconductor_family().unwrap();
                let original = Settings::from_preset(family, preset).unwrap();
                node.set_semiconductor_settings(original).unwrap();
                circuit.nodes.push(node);
                editor.load(circuit, "Semiconductor Inspector test".into(), None);
                editor.select(Some(Selected::Node(0)));
                let render = |editor: &mut Workbench, events| {
                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 1000.0))),
                            events,
                            ..Default::default()
                        },
                        |ui| editor.analog_inspector(ui),
                    );
                    output.textures_delta.clear();
                    output
                };
                let locate = |frame: &egui::FullOutput, label: &str| {
                    frame
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Text(text) if text.galley.text() == label => {
                                let bounds = text.visual_bounding_rect();
                                assert!(
                                    bounds.left() >= 0.0 && bounds.right() <= width,
                                    "{part:?} {label}: {bounds:?} at {width}"
                                );
                                Some(bounds.center())
                            }
                            _ => None,
                        })
                        .unwrap_or_else(|| panic!("Missing {part:?} {label} at {width}"))
                };
                let click = |editor: &mut Workbench, point| {
                    let event = |pressed| egui::Event::PointerButton {
                        pos: point,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    };
                    render(editor, vec![egui::Event::PointerMoved(point), event(true)]);
                    render(editor, vec![event(false)]);
                };
                render(&mut editor, vec![]);
                let frame = render(&mut editor, vec![]);
                let preset_value = locate(&frame, preset.label());
                assert!((preset_value.y - locate(&frame, "Model preset").y).abs() < 2.0);
                assert!(locate(&frame, "MODEL PROPERTIES").y < preset_value.y);
                let effects = locate(&frame, "MODEL EFFECTS");
                assert!(preset_value.y < effects.y);
                assert!((locate(&frame, "Disable all").y - effects.y).abs() < 3.0);
                assert!(effects.y < locate(&frame, "Characteristic curves").y);
                locate(&frame, "Datasheet reference");
                click(&mut editor, locate(&frame, initial));
                let frame = render(&mut editor, vec![]);
                click(&mut editor, locate(&frame, next));
                let frame = render(&mut editor, vec![]);
                locate(&frame, axis);
                let chart = |frame: &egui::FullOutput| {
                    frame
                        .shapes
                        .iter()
                        .find_map(|entry| match &entry.shape {
                            egui::Shape::Rect(shape)
                                if shape.fill == BG && shape.rect.height() == 156.0 =>
                            {
                                Some(shape.rect)
                            }
                            _ => None,
                        })
                        .expect("characteristic plot background")
                };
                let collapsed = chart(&frame);
                click(&mut editor, locate(&frame, "Plot conditions"));
                let frame = render(&mut editor, vec![]);
                assert_eq!(collapsed.x_range(), chart(&frame).x_range());
                assert_eq!(
                    editor.circuit.nodes[0].semiconductor_settings(),
                    Some(original)
                );
                click(&mut editor, locate(&frame, "Disable all"));
                let disabled = editor.circuit.nodes[0].semiconductor_settings().unwrap();
                assert!(
                    family
                        .effects()
                        .iter()
                        .all(|&effect| !disabled.enabled(effect))
                );
                assert_eq!(disabled.encoding().values, original.encoding().values);
                editor.undo(false);
                assert_eq!(
                    editor.circuit.nodes[0].semiconductor_settings(),
                    Some(original)
                );
            }
        }
    }

    #[test]
    fn source_properties_share_rows_and_accept_typed_values() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut circuit = Circuit::analog_circuit();
        circuit.nodes.push(Node::new(
            Kind::Analog(AnalogPart::AcVoltage),
            Point(0, 0),
            "",
        ));
        editor.load(circuit, "AC source test".into(), None);
        editor.select(Some(Selected::Node(0)));
        let mut render = |events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(212.0, 620.0))),
                    events,
                    ..Default::default()
                },
                |ui| editor.analog_inspector(ui),
            );
            output.textures_delta.clear();
            output
        };
        render(Vec::new());
        let frame = render(Vec::new());
        let locate = |label: &str| {
            frame
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text().trim() == label => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing property {label}"))
        };
        let amplitude = locate("Amplitude");
        let frequency = locate("Frequency");
        let amplitude_value = locate("5.00 V");
        let frequency_value = locate("40.00 Hz");
        assert!((amplitude.y - amplitude_value.y).abs() < 3.0);
        assert!((frequency.y - frequency_value.y).abs() < 3.0);
        assert!((frequency.y - amplitude.y - 27.0).abs() < 1.0);
        let click = |pressed| egui::Event::PointerButton {
            pos: amplitude_value,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        render(vec![
            egui::Event::PointerMoved(amplitude_value),
            click(true),
        ]);
        render(vec![click(false)]);
        render(vec![egui::Event::Text("7.25".into())]);
        assert_eq!(editor.circuit.nodes[0].analog.value(), 7.25);
    }

    #[test]
    fn analog_readings_share_columns_and_scope_buttons_toggle_the_signal() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut circuit = Circuit::analog_circuit();
        circuit.nodes.push(Node::new(
            Kind::Analog(AnalogPart::Optocoupler),
            Point(0, 0),
            "",
        ));
        let pin = circuit.nodes[0].positioned_pins().next().unwrap().1;
        editor.load(circuit, "Optocoupler test".into(), None);
        editor.select(Some(Selected::Node(0)));
        let frame = |editor: &mut Workbench, events| {
            editor.inspector_pin = None;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(212., 620.))),
                    events,
                    ..Default::default()
                },
                |ui| editor.analog_inspector(ui),
            );
            output.textures_delta.clear();
            output
        };
        frame(&mut editor, Vec::new());
        let output = frame(&mut editor, Vec::new());
        let locate = |label: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(Rect::from_min_size(text.pos, text.galley.size()))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing measurement {label}"))
        };
        let anode = locate("Anode");
        let cathode = locate("Cathode");
        let volts = locate("0.00");
        let volt_unit = locate("V");
        let amp_unit = locate("A");
        let current = locate("Current");
        assert!((anode.left() - cathode.left()).abs() < 0.5);
        assert!((volt_unit.left() - amp_unit.left()).abs() < 0.5);
        assert!(volts.right() < volt_unit.left());
        assert!((current.center().y - amp_unit.center().y).abs() < 1.0);
        assert!((anode.center().y - volts.center().y).abs() < 1.0);
        assert!(cathode.center().y - anode.center().y < 30.0);
        assert_eq!(format_quantity(-0.0, "V"), "0.00 V");
        frame(&mut editor, vec![egui::Event::PointerMoved(anode.center())]);
        assert_eq!(editor.inspector_pin, Some(pin));

        let plot = volt_unit.right_center() + vec2(19., 0.);
        let click = |pressed| egui::Event::PointerButton {
            pos: plot,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let target = TraceTarget::Voltage(pin);
        for plotted in [true, false] {
            frame(
                &mut editor,
                vec![egui::Event::PointerMoved(plot), click(true)],
            );
            frame(&mut editor, vec![click(false)]);
            assert_eq!(
                editor
                    .sample
                    .analog
                    .as_ref()
                    .unwrap()
                    .trace_channels
                    .iter()
                    .flatten()
                    .any(|channel| channel.target == target),
                plotted,
            );
        }
    }

    #[test]
    fn signal_lists_share_columns_between_analog_and_digital_panels() {
        const SIZE: Vec2 = vec2(244., 620.);
        let texts = |output: &egui::FullOutput, matches: &dyn Fn(&str) -> bool| -> Vec<Rect> {
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if matches(text.galley.text()) => {
                        Some(Rect::from_min_size(text.pos, text.galley.size()))
                    }
                    _ => None,
                })
                .collect()
        };
        let render = |ctx: &Context, editor: &mut Workbench, events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SIZE)),
                    events,
                    ..Default::default()
                },
                |ui| editor.inspector(ui),
            );
            output.textures_delta.clear();
            output
        };
        // Name left edge, number right edge and unit left edge of one list.
        let columns = |output: &egui::FullOutput, name: &str| {
            let name = texts(output, &|text| text.ends_with(name))[0];
            let number = texts(output, &|text| text == "0.00")[0];
            let unit = texts(output, &|text| text == "V")[0];
            assert!((name.center().y - number.center().y).abs() < 1.0);
            (name, number.right(), unit.left())
        };

        let ctx = Context::default();
        let mut analog = Workbench::new(&ctx, None, None);
        let mut circuit = Circuit::analog_circuit();
        circuit.nodes.push(Node::new(
            Kind::Analog(AnalogPart::Optocoupler),
            Point(0, 0),
            "",
        ));
        let pin = circuit.nodes[0].positioned_pins().next().unwrap().1;
        analog.load(circuit, "Optocoupler test".into(), None);
        analog.select(Some(Selected::Node(0)));
        let mut lists = Vec::new();
        for signals in [false, true] {
            analog.signals_tab = signals;
            render(&ctx, &mut analog, Vec::new());
            let output = render(&ctx, &mut analog, Vec::new());
            lists.push(columns(&output, "Anode"));
        }
        let (name, number_right, unit_left) = lists[0];
        assert!((name.left() - lists[1].0.left()).abs() < 0.5);
        assert!((number_right - lists[1].1).abs() < 0.5);
        assert!((unit_left - lists[1].2).abs() < 0.5);

        // A digital row has its name at the analog name edge and its badge
        // ends where the analog unit column ends.
        let ctx = Context::default();
        let mut digital = Workbench::new(&ctx, None, None);
        digital.signals_tab = true;
        render(&ctx, &mut digital, Vec::new());
        let output = render(&ctx, &mut digital, Vec::new());
        let first = digital.circuit.nodes[digital.scene.signals[0]].display_label();
        let digital_name = texts(&output, &|text| text == first)[0];
        assert!((digital_name.left() - name.left()).abs() < 0.5);
        let dot = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Circle(circle) if circle.radius == 3.0 => Some(circle.center),
                _ => None,
            })
            .expect("level dot");
        assert!(dot.x < digital_name.left());
        let row = Rect::from_min_max(
            pos2(dot.x - 6.0, dot.y - SIGNAL_ROW_HEIGHT / 2.0),
            pos2(SIZE.x, dot.y + SIGNAL_ROW_HEIGHT / 2.0),
        );
        let badge = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if (rect.rect.center().y - dot.y).abs() < 0.5 => {
                    Some(rect.rect)
                }
                _ => None,
            })
            .next_back()
            .expect("value badge");
        let layout = crate::ui::SignalColumns::of(row.with_max_x(badge.right() + 30.0));
        assert!((layout.name_left - name.left()).abs() < 0.5);
        assert!((layout.unit_left - unit_left).abs() < 0.5);
        assert!(number_right < layout.unit_left);

        // The action slot found from the digital badge toggles the scope in
        // both analog lists.
        let plot = pos2(layout.action.center().x, name.center().y);
        let target = TraceTarget::Voltage(pin);
        for (signals, plotted) in [(false, true), (true, false)] {
            analog.signals_tab = signals;
            let y = lists[usize::from(signals)].0.center().y;
            let pos = pos2(plot.x, y);
            let click = |pressed| egui::Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            render(&ctx, &mut analog, Vec::new());
            render(
                &ctx,
                &mut analog,
                vec![egui::Event::PointerMoved(pos), click(true)],
            );
            render(&ctx, &mut analog, vec![click(false)]);
            let live = analog.sample.analog.as_ref().unwrap();
            assert_eq!(
                live.trace_channels.iter().flatten().any(|channel| channel
                    .target
                    .same_signal(target, Some(live.voltage_nodes.as_ref()))),
                plotted,
            );
        }
    }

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
        for (x, expected) in [(30, "10.00 mA"), (130, "5.00 mA")] {
            let labels = render(&editor, x);
            assert!(labels.contains(&("Analog Wire".into(), 1)));
            assert!(labels.contains(&("Voltage  5.00 V".into(), 1)));
            assert!(labels.contains(&(format!("Current  {expected}"), 1)));
        }
        editor.edit(|circuit| circuit.nodes[0].analog.set_value(AnalogPart::DcRail, 0.0));
        assert!(render(&editor, 30).contains(&("Current  0.00 A".into(), 1)));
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
        let channels = sample
            .trace_channels
            .iter()
            .enumerate()
            .filter_map(|(slot, channel)| Some((slot, channel.as_ref()?)))
            .collect::<Vec<_>>();
        assert_eq!(scope_slots(&channels, "V"), [0, 1]);
        assert_eq!(scope_slots(&channels, "A"), [2]);
        let mut csv = Vec::new();
        scope_csv(&mut csv, sample, 0..sample.trace.len()).unwrap();
        let csv = String::from_utf8(csv).unwrap();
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
