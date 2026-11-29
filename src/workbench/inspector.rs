//! Component properties, module pins, and the live signal inspector.
use super::*;
use crate::circuit::{
    BUTTON_CYCLES, MAX_DELAY_CYCLES, MAX_PACED_CLOCK_HZ, MAX_RECTANGLE_STROKE, ShiftMode,
};
use crate::matrix::{MAX_MATRIX_SIZE, MatrixProtocol, MatrixSettings};
use crate::package::{MAX_PACKAGE_PINS, MAX_PIN_SPACING};
use crate::rom::MAX_ADDRESS_BITS;
use crate::terminal::TelnetStatus;
use crate::ui::{
    CONTROL_NUMBER, CONTROL_PADDING, Form, Property, SIGNAL_ROW_HEIGHT, SignalMarker, SignalRow,
    SignalValue, control_frame_shape, inspector_card, signal_list,
};

impl Workbench {
    pub(super) fn inspector_tabs(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            for (title, signals) in [("Inspector", false), ("Signals", true)] {
                let active = self.signals_tab == signals;
                let (rect, res) = ui.allocate_exact_size(
                    vec2(if signals { 70.0 } else { 83.0 }, 28.0),
                    Sense::click(),
                );
                label(
                    ui.painter(),
                    rect.left_center() + vec2(2.0, -2.0),
                    Align2::LEFT_CENTER,
                    title,
                    15.0,
                    if active { TEXT } else { MUTED },
                );
                if active {
                    ui.painter().hline(
                        rect.left()..=rect.right() - 10.0,
                        rect.bottom(),
                        Stroke::new(2.0, MINT),
                    );
                }
                res.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title)
                });
                if res.clicked() {
                    self.signals_tab = signals;
                }
                res.context_menu(|ui| {
                    if ui.button("Hide inspector").clicked() {
                        self.panels.inspector = false;
                        ui.close();
                    }
                });
            }
        });
        ui.separator();
    }

    pub(super) fn inspector(&mut self, ui: &mut Ui) {
        if self.circuit.analog.is_some() {
            self.analog_inspector(ui);
            return;
        }
        self.inspector_tabs(ui);
        let conflicts = self.sample.signals.conflicts();
        if conflicts > 0 {
            ui.horizontal(|ui| {
                text(ui, format!("{conflicts} conflicting net(s)"), 12.0, RED);
                if ui.small_button("Next conflict").clicked() {
                    self.next_conflict();
                }
            });
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if !self.signals_tab {
                    if let Some(Selected::Node(index)) = self.selected {
                        self.node_inspector(ui, index);
                    } else if let Some(Selected::Wire(i)) = self.selected {
                        let wire = self.circuit.wires[i];
                        section(ui, "SELECTED WIRE");
                        box_frame().show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            text(ui, "Signal", 13.0, MUTED);
                            let signal = self.sample.signals.at(wire.0);
                            text(ui, signal.display(), 22.0, signal_color(signal));
                            if let Some(issue) = self.sample.signals.issue_at(wire.0) {
                                text(ui, issue, 12.0, ORANGE);
                            } else if let Some(width) = self.sample.signals.width_at(wire.0) {
                                text(
                                    ui,
                                    format!("{width} bit{}", if width == 1 { "" } else { "s" }),
                                    12.0,
                                    MUTED,
                                );
                            }
                            ui.separator();
                            text(ui, format!("From  {}, {}", wire.0.0, wire.0.1), 12.0, MUTED);
                            text(
                                ui,
                                format!("To       {}, {}", wire.1.0, wire.1.1),
                                12.0,
                                MUTED,
                            );
                            if ui.button("Delete wire").clicked() {
                                self.delete();
                            }
                        });
                    } else if !self.region.is_empty() {
                        self.region_inspector(ui);
                    } else {
                        text(ui, "Select a component or wire to inspect it.", 13.0, MUTED);
                    }
                    ui.add_space(11.0);
                }
                // The circuit's signals belong to the Signals tab. The
                // Inspector lists them only while nothing is selected.
                if self.signals_tab || self.selected.is_none() && self.region.is_empty() {
                    self.signal_inspector(ui);
                }
                if self.signals_tab {
                    ui.add_space(10.0);
                    if ui.button("Open timing view").clicked() {
                        self.set_analysis(Analysis::Timing);
                    }
                }
            });
    }

    pub(super) fn module_inspector(&mut self, ui: &mut Ui) {
        let view = self.module_view().unwrap().clone();
        ui.add(egui::Label::new(RichText::new("Subcircuit").heading()).sense(Sense::click()))
            .context_menu(|ui| {
                if ui.button("Hide inspector").clicked() {
                    self.panels.inspector = false;
                    ui.close();
                }
            });
        text(ui, "Live signals from this instance", 12.0, MUTED);
        ui.separator();
        if self.view_scope().is_none() {
            text(
                ui,
                "This instance is outside the simulated hierarchy.",
                12.0,
                ORANGE,
            );
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                match self.selected {
                    Some(Selected::Node(index)) => {
                        let node = &view.module.circuit.nodes[index];
                        ui.label(RichText::new(node.display_label()).strong());
                        signal_list(ui, |ui| {
                            for pin in node.pins() {
                                self.module_signal_row(
                                    ui,
                                    &node.pin_name(&pin),
                                    node.transform(pin.offset),
                                    node.number_format,
                                );
                            }
                        });
                        if node.kind == Kind::Mos6502 {
                            self.instruction_button(ui, node, index);
                        }
                        if node.kind.writable_memory() || node.kind.read_only_memory() {
                            self.memory_button(ui, node, index);
                        } else if node.kind.register_view() && self.view_scope().is_some() {
                            let value = node
                                .pins()
                                .into_iter()
                                .find(|pin| pin.output)
                                .map_or(Signal::Unknown, |pin| {
                                    self.visible_signal(node.transform(pin.offset))
                                });
                            self.register_inspector(ui, node, value);
                        }
                        if node.kind == Kind::SdCard
                            && let Some(scope) = self.view_scope()
                            && Self::sd_image_status(
                                &self.sample.signals,
                                ui,
                                &node.sd_card.image,
                                scope,
                                index,
                            )
                        {
                            self.command(Command::MountSdImage(node.sd_card.image.clone()));
                        }
                        if ui
                            .add_enabled(
                                node.module_usable(),
                                egui::Button::new("Inspect in new view"),
                            )
                            .clicked()
                        {
                            self.inspect_module_tab(index);
                        }
                        ui.separator();
                    }
                    Some(Selected::Wire(index)) => {
                        let point = view.module.circuit.wires[index].0;
                        self.module_signal_row(ui, "Selected wire", point, NumberFormat::Automatic);
                        if let Some(issue) = self.visible_issue(point) {
                            text(ui, issue, 12.0, ORANGE);
                        }
                        ui.separator();
                    }
                    None if !self.region.is_empty() => self.region_inspector(ui),
                    None => {}
                }
                section(ui, "PUBLIC PINS");
                signal_list(ui, |ui| {
                    for port in &view.module.ports {
                        let node = &view.module.circuit.nodes[port.node];
                        self.module_signal_row(ui, &port.name, node.pos, node.number_format);
                    }
                });
            });
    }

    fn module_signal_row(&mut self, ui: &mut Ui, name: &str, point: Point, format: NumberFormat) {
        let signal = self.visible_signal(point);
        let value = signal.display_as(format);
        let tint = signal_color(signal);
        let row = SignalRow {
            name,
            marker: SignalMarker::Level(tint),
            value: SignalValue::Level(&value, tint),
            sense: Sense::hover(),
        }
        .show(ui)
        .response;
        if row.hovered() {
            self.inspector_pin = Some(point);
        }
        row.on_hover_text(format!("{name} · {value}"));
    }

    pub(super) fn node_inspector(&mut self, ui: &mut Ui, index: usize) {
        let mut draft = self.circuit.nodes[index].clone();
        let original = draft.clone();
        let selected_value = self.signal(index);
        let catalog_chip = draft
            .module
            .as_ref()
            .filter(|module| module.built_in)
            .and_then(|_| chips::find(&draft.original_id))
            .map(|index| &chips::CATALOG[index]);
        box_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
                ui.painter().rect_filled(rect, 7.0, MINT_BG);
                paint::component_icon(ui.painter(), rect.center(), draft.kind, MINT);
                ui.add_space(2.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(draft.name()).size(16.0).strong());
                    text(
                        ui,
                        if catalog_chip.is_some() {
                            "74xx logic"
                        } else if draft.kind.fan_in() {
                            "Logic gate"
                        } else if draft.kind.source() {
                            "Signal source"
                        } else if draft.kind.sink() {
                            "Signal monitor"
                        } else if draft.kind.stores_data() {
                            "Sequential logic"
                        } else {
                            "Component"
                        },
                        11.5,
                        MUTED,
                    );
                });
            });
            ui.add_space(2.0);
            let description =
                catalog_chip.map_or(draft.kind.description(), |chip| chip.description);
            text(ui, description, 12.0, MUTED);
            if let Some(chip) = catalog_chip {
                ui.add_space(5.0);
                section(ui, "OPERATION");
                text(ui, chip.operation(), 12.0, TEXT);
                ui.hyperlink_to("Open datasheet ↗", chip.datasheet())
                    .on_hover_text("Open the Texas Instruments PDF in your browser");
            }
        });
        ui.add_space(9.0);
        section(ui, "PROPERTIES");
        let fields = self.property.get_or_insert_with(|| PropertyDraft {
            label: draft.label.clone(),
            value: draft.initial.to_string(),
            splitter: draft.splitter.as_deref().cloned(),
            rom_text: None,
            rom_error: None,
            inferred_inout: draft.kind == Kind::Input
                && draft.bidirectional.is_none()
                && draft.high_z
                && draft.three_state
                && crate::sim::bidirectional_ports(&self.circuit).contains(&index),
        });
        let tunnel = draft.kind == Kind::Tunnel;
        let mut apply = false;
        let mut save_speaker_audio = false;
        let mut mount_sd_image = false;
        let mut inspect_module = false;
        let mut open_module = false;
        let mut pulse_clock = false;
        inspector_card(ui, |ui| {
            let name = if tunnel {
                Property::inspector("Net name")
                    .hover("Same name on both tunnels")
                    .text(ui, &mut fields.label, "Shared name")
            } else {
                Property::inspector("Label").text(ui, &mut fields.label, "Optional")
            };
            apply = name.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if let Some(splitter) = &mut fields.splitter
                && splitter_editor(ui, splitter)
            {
                draft.splitter = Some(Box::new(splitter.clone()));
            }
            if draft.kind.display() {
                Property::inspector("Display size").count(ui, &mut draft.display.size, 0..=5, "");
                if draft.kind == Kind::SevenSegment {
                    use crate::displays::BusSide;
                    let mut packed = draft.display.bus_side.is_some();
                    if Property::inspector("Use a segment bus").toggle(ui, &mut packed) {
                        draft.display.bus_side = packed.then_some(BusSide::Left);
                    }
                    if let Some(side) = &mut draft.display.bus_side {
                        Property::inspector("Bus side").choice(
                            ui,
                            side,
                            BusSide::ALL.map(|choice| (choice, choice.label())),
                        );
                    }
                    Property::inspector("Decimal point")
                        .toggle(ui, &mut draft.display.decimal_point);
                    Property::inspector("Use a common pin").toggle(ui, &mut draft.display.common);
                    if draft.display.common {
                        Property::inspector("Common pin").segments(
                            ui,
                            &mut draft.display.anode,
                            &[(false, "Cathode", ""), (true, "Anode", "")],
                        );
                    } else {
                        Property::inspector("Active low").toggle(ui, &mut draft.display.active_low);
                    }
                }
            }
            if draft.kind == Kind::Speaker {
                Property::inspector("Audio buffer")
                .hover("A larger buffer absorbs longer scheduling gaps and adds audio delay. Speakers share the largest active buffer.")
                .count(
                    ui,
                    &mut draft.speaker_buffer_ms,
                    crate::circuit::SPEAKER_BUFFER_MS,
                    " ms",
                );
                Property::inspector("Volume").count(ui, &mut draft.volume, 0..=100, "%");
                let status = if draft.volume == 0 {
                    "Muted"
                } else if self.sample.audio_status == AudioStatus::Unavailable {
                    "Host audio unavailable"
                } else if self.sample.audio_status == AudioStatus::Playing {
                    "Default audio output"
                } else {
                    "Audio idle"
                };
                text(ui, status, 11.5, MUTED);
                save_speaker_audio = ui
                    .add_enabled(
                        self.runtime.audio_monitor().has_audio(),
                        egui::Button::new("Save recent audio…"),
                    )
                    .on_hover_text(
                        "Save up to the last 30 seconds of the speaker mix as a WAV file.",
                    )
                    .clicked();
            }
            if draft.kind.button() {
                let mut toggles = draft.button.mode == ButtonMode::Toggle;
                if Property::inspector("Behavior").segments(
                    ui,
                    &mut toggles,
                    &[(false, "Push", ""), (true, "Toggle", "")],
                ) {
                    draft.button.mode = if toggles {
                        ButtonMode::Toggle
                    } else {
                        ButtonMode::Hold
                    };
                }
                Property::inspector("Active level").segments(
                    ui,
                    &mut draft.button.active_low,
                    &[(false, "High", "High (1)"), (true, "Low", "Low (0)")],
                );
                if draft.button.mode != ButtonMode::Toggle {
                    Property::inspector("Duration").choice(
                        ui,
                        &mut draft.button.mode,
                        [
                            (ButtonMode::Hold, "While held"),
                            (ButtonMode::Clocked, "Clock cycles"),
                        ],
                    );
                }
                if draft.button.mode == ButtonMode::Clocked {
                    Property::inspector("Cycles").count(
                        ui,
                        &mut draft.button.cycles,
                        BUTTON_CYCLES,
                        "",
                    );
                    text(
                        ui,
                        "Connect CLK. The pulse ends after the chosen number of rising edges.",
                        11.5,
                        MUTED,
                    );
                }
            }
            if draft.kind == Kind::MatrixDisplay {
                let size = 1..=MAX_MATRIX_SIZE;
                Property::inspector("Width").count(
                    ui,
                    &mut draft.matrix.width,
                    size.clone(),
                    " px",
                );
                Property::inspector("Height").count(ui, &mut draft.matrix.height, size, " px");
                Property::inspector("Color depth")
                    .placeholder("Choose depth")
                    .choice(ui, &mut draft.matrix.depth, MatrixSettings::DEPTHS);
                Property::inspector("Protocol").choice(
                    ui,
                    &mut draft.matrix.protocol,
                    MatrixProtocol::ALL.map(|protocol| (protocol, protocol.name())),
                );
                text(ui, draft.matrix.protocol.instructions(), 11.5, MUTED);
            }
            if draft.kind == Kind::ParallelTerminal {
                Property::inspector("Columns").count(
                    ui,
                    &mut draft.terminal.columns,
                    crate::terminal::COLUMNS,
                    "",
                );
                Property::inspector("Rows").count(
                    ui,
                    &mut draft.terminal.rows,
                    crate::terminal::ROWS,
                    "",
                );
            }
            if draft.kind == Kind::BusTransceiver {
                Property::inspector("Pin spacing").count(ui, &mut draft.bus_spacing, 1..=16, "");
            }
            if draft.kind == Kind::Terminal {
                Property::inspector("Columns").count(
                    ui,
                    &mut draft.terminal.columns,
                    terminal::COLUMNS,
                    "",
                );
                Property::inspector("Rows").count(ui, &mut draft.terminal.rows, terminal::ROWS, "");
                let placeholder = format!("{}-bit", draft.terminal.depth);
                Property::inspector("Color depth")
                    .placeholder(&placeholder)
                    .choice(
                        ui,
                        &mut draft.terminal.depth,
                        [(1, "Monochrome"), (4, "16 colors"), (8, "256 colors")],
                    );
                Property::inspector("Receive text (RX)").toggle(ui, &mut draft.terminal.rx);
                Property::inspector("Send keys and replies (TX)")
                    .hover("Add a TX pin for typed characters, Telnet input, and terminal replies.")
                    .toggle(ui, &mut draft.terminal.tx);
                if draft.terminal.tx {
                    Property::inspector("Local echo").toggle(ui, &mut draft.terminal.local_echo);
                }
                Property::inspector("Enable local Telnet").toggle(ui, &mut draft.terminal.telnet);
                if draft.terminal.telnet {
                    Property::inspector("Telnet port").count(
                        ui,
                        &mut draft.terminal.port,
                        1..=u16::MAX,
                        "",
                    );
                    let status = self
                        .sample
                        .signals
                        .terminal(0, index)
                        .map_or(TelnetStatus::Off, |terminal| terminal.telnet);
                    let caption = match status {
                        TelnetStatus::Off => "Starting listener…",
                        TelnetStatus::Listening => "Listening",
                        TelnetStatus::Connected => "Client connected",
                        TelnetStatus::Unavailable => "Port unavailable",
                    };
                    text(
                        ui,
                        caption,
                        11.5,
                        if status == TelnetStatus::Unavailable {
                            ORANGE
                        } else {
                            MUTED
                        },
                    );
                    ui.monospace(format!("telnet 127.0.0.1 {}", draft.terminal.port));
                    if !draft.terminal.tx {
                        text(
                            ui,
                            "Enable TX to forward what the Telnet client types.",
                            11.5,
                            MUTED,
                        );
                    }
                }
            }
            if draft.kind == Kind::Keyboard {
                Property::inspector("Output mode").choice(
                    ui,
                    &mut draft.terminal.keyboard_mode,
                    KeyboardMode::ALL.map(|mode| (mode, mode.name())),
                );
                match draft.terminal.keyboard_mode {
                    KeyboardMode::Ps2 => text(
                        ui,
                        "Sends PS/2 Set 2 make and break codes on Data and Clock.",
                        11.5,
                        MUTED,
                    ),
                    KeyboardMode::Matrix => {
                        text(
                            ui,
                            "Rows and Columns are 8-bit outputs. Each held key pulls its row and column bits low.",
                            11.5,
                            MUTED,
                        );
                        ui.collapsing("Key matrix", |ui| {
                            egui::ScrollArea::horizontal().show(ui, |ui| {
                                egui::Grid::new("keyboard matrix").show(ui, |ui| {
                                    ui.label("Row");
                                    for column in 0..8 {
                                        ui.monospace(column.to_string());
                                    }
                                    ui.end_row();
                                    for (index, row) in keycapture::matrix_labels().enumerate() {
                                        ui.monospace(index.to_string());
                                        for key in row {
                                            ui.label(key);
                                        }
                                        ui.end_row();
                                    }
                                });
                            });
                        });
                    }
                    KeyboardMode::Uart => {}
                }
            }
            if draft.kind == Kind::DigitKeypad {
                Property::inspector("Output").choice(
                    ui,
                    &mut draft.keypad_mode,
                    KeypadMode::ALL.map(|mode| (mode, mode.name())),
                );
                let hint = match draft.keypad_mode {
                    KeypadMode::Bus => {
                        "Click to toggle each key. Bits 0–9 are digits, bit 10 is *, and bit 11 is #."
                    }
                    KeypadMode::Tone => {
                        "Hold a key to dial. Connect PWM to a Speaker to hear the tone."
                    }
                };
                text(ui, hint, 11.5, MUTED);
            }
            if draft.kind == Kind::Terminal
                || draft.kind == Kind::Keyboard
                    && draft.terminal.keyboard_mode == KeyboardMode::Uart
            {
                Property::inspector("Baud rate").count(
                    ui,
                    &mut draft.terminal.baud,
                    terminal::BAUD_RANGE,
                    "",
                );
                text(
                    ui,
                    "UART uses 8 data bits, no parity, and 1 stop bit.",
                    11.5,
                    MUTED,
                );
            }
            if draft.kind.light_color() {
                Property::inspector(if matches!(draft.kind, Kind::Led | Kind::LedArray) {
                    "Light color"
                } else {
                    "Segment color"
                })
                .show(ui, |ui| {
                    let color = paint::component_color(&draft).to_array();
                    let mut rgb = [color[0], color[1], color[2]];
                    if ui.color_edit_button_srgb(&mut rgb).changed() {
                        draft.display.color = Some(rgb);
                    }
                });
            }
            if draft.supports_chip_view() {
                Property::inspector("Display as chip").toggle(ui, &mut draft.chip_view);
            }
            if let Some(error) = &draft.module_error {
                text(ui, error, 12.0, ORANGE);
            }
            if let Some(module) = &draft.module {
                let inherited_chip = module.chip_default;
                let mut chip = draft.module_chip();
                if Property::inspector("Display as chip").toggle(ui, &mut chip) {
                    draft.module_layout = if chip == inherited_chip {
                        None
                    } else {
                        Some(if chip {
                            crate::circuit::SymbolLayout::Dil
                        } else {
                            crate::circuit::SymbolLayout::Simple
                        })
                    };
                }
            }
            if let Some(package) = draft.package() {
                let default = draft.default_chip_spacing();
                let mut spacing = package.spacing;
                if Property::inspector("Pin spacing")
                    .count(ui, &mut spacing, 1..=MAX_PIN_SPACING, " steps")
                    .on_hover_text("Distance between neighboring pins in grid steps")
                    .changed()
                {
                    draft.chip_pin_spacing = (spacing != default).then_some(spacing);
                }
                if draft.chip_pin_spacing.is_some()
                    && ui
                        .small_button("Reset pin spacing")
                        .on_hover_text(format!("Use {default} grid steps"))
                        .clicked()
                {
                    draft.chip_pin_spacing = None;
                }
            }
            open_module = if let Some(module) = &draft.module {
                if module.generic {
                    text(
                        ui,
                        "This definition requires Digital’s generic circuit scripts.",
                        12.0,
                        ORANGE,
                    );
                } else if !draft.module_usable() {
                    text(
                        ui,
                        "This subcircuit uses an unsupported pin layout.",
                        12.0,
                        ORANGE,
                    );
                } else if module.circuit.unsupported() > 0 {
                    text(
                        ui,
                        "The definition contains unsupported parts or settings.",
                        12.0,
                        ORANGE,
                    );
                }
                inspect_module = ui
                    .add_enabled(
                        draft.module_usable(),
                        egui::Button::new("Inspect in new view"),
                    )
                    .clicked();
                self.inspector_pin =
                    subcircuit_pin_table(ui, &original, module, &self.sample.signals);
                if module.built_in {
                    text(
                        ui,
                        "VCC and GND are shown for reference in these digital models.",
                        11.5,
                        MUTED,
                    );
                    false
                } else {
                    ui.button("Open definition")
                        .on_hover_text("Use File → Chip pin layout to edit the package.")
                        .clicked()
                }
            } else {
                false
            };
            if draft.kind == Kind::Rectangle {
                Property::inspector("Width").count(ui, &mut draft.dimensions.0, RECTANGLE_SIZE, "");
                Property::inspector("Height").count(
                    ui,
                    &mut draft.dimensions.1,
                    RECTANGLE_SIZE,
                    "",
                );
                Property::inspector("Stroke color").show(ui, |ui| {
                    let [r, g, b, a] = BORDER.to_srgba_unmultiplied();
                    let mut stroke = draft.rectangle.stroke.unwrap_or([r, g, b, a]);
                    if ui
                        .color_edit_button_srgba_unmultiplied(&mut stroke)
                        .changed()
                    {
                        draft.rectangle.stroke = Some(stroke);
                    }
                });
                Property::inspector("Stroke width")
                    .hover("Set to zero to hide the stroke.")
                    .count(
                        ui,
                        &mut draft.rectangle.stroke_width,
                        0..=MAX_RECTANGLE_STROKE,
                        "",
                    );
                Property::inspector("Fill color").show(ui, |ui| {
                    ui.color_edit_button_srgba_unmultiplied(&mut draft.rectangle.fill);
                });
                let alpha = &mut draft.rectangle.fill[3];
                let mut percent = f32::from(*alpha) * 100.0 / 255.0;
                if Property::inspector("Fill opacity")
                    .count(ui, &mut percent, 0.0..=100.0, "%")
                    .changed()
                {
                    *alpha = (percent * 255.0 / 100.0).round() as u8;
                }
            }
            if draft.kind.width_editable() {
                let caption = match draft.kind {
                    Kind::DipSwitch => "Switch count",
                    Kind::LedArray => "LED count",
                    _ => "Bit width",
                };
                let max = if draft.kind == Kind::Multiply { 32 } else { 64 };
                Property::inspector(caption).keep_out_of_range().count(
                    ui,
                    &mut draft.bits,
                    1..=max,
                    "",
                );
                if draft.kind == Kind::Multiply && draft.bits > 32 {
                    text(
                        ui,
                        "Multipliers support up to 32 bits per input.",
                        11.5,
                        ORANGE,
                    );
                }
            }
            if draft.kind == Kind::PropagationDelay {
                Property::inspector("Propagation steps").count(
                    ui,
                    &mut draft.delay_cycles,
                    1..=20,
                    "",
                );
            }
            if draft.kind == Kind::DelayedBuffer {
                Property::inspector("Delay")
                    .hover("A sample is output this many rising clock edges after it is taken.")
                    .count(ui, &mut draft.delay_cycles, 1..=MAX_DELAY_CYCLES, " cycles");
            }
            if draft.kind == Kind::BitExtend {
                Property::inspector("Output bits")
                    .keep_out_of_range()
                    .count(ui, &mut draft.output_bits, 2..=64, "");
                if draft.output_bits <= draft.bits {
                    text(ui, "Output width must exceed input width.", 11.5, ORANGE);
                }
            }
            if draft.kind == Kind::Shift {
                Property::inspector("Direction").segments(
                    ui,
                    &mut draft.shift_right,
                    &[(false, "Left", ""), (true, "Right", "")],
                );
                Property::inspector("Mode").choice(
                    ui,
                    &mut draft.shift_mode,
                    ShiftMode::ALL.map(|mode| (mode, mode.name())),
                );
                Property::inspector("Signed shift amount").toggle(ui, &mut draft.signed);
                text(
                    ui,
                    format!("Shift input: {} bits", draft.shift_width()),
                    11.5,
                    MUTED,
                );
            }
            if draft.kind == Kind::DipSwitch && draft.bits > 1 {
                draft.original_id = Kind::DipSwitch.id().into();
            }
            if draft.kind.number_format() {
                let mut format = draft.number_format;
                Property::inspector("Number format").choice(
                    ui,
                    &mut format,
                    NumberFormat::ALL.map(|choice| (choice, choice.name())),
                );
                if format != draft.number_format {
                    draft.set_number_format(format);
                }
            }
            if draft.kind.writable_memory() {
                Property::inspector("Address bits").count(
                    ui,
                    &mut draft.address_bits,
                    1..=MAX_ADDRESS_BITS,
                    "",
                );
                text(
                    ui,
                    format!("{} words", 1_usize << draft.address_bits),
                    11.5,
                    MUTED,
                );
            }
            if draft.kind == Kind::TFlipFlop {
                Property::inspector("Use T input").toggle(ui, &mut draft.with_enable);
            }
            if draft.kind.signed_arithmetic() {
                Property::inspector("Signed (two’s complement)").toggle(ui, &mut draft.signed);
                if draft.kind == Kind::DigitalDivide && draft.signed {
                    Property::inspector("Nonnegative remainder")
                        .toggle(ui, &mut draft.remainder_positive);
                }
            }
            if draft.kind == Kind::CounterPreset {
                Property::inspector("Maximum count").count(
                    ui,
                    &mut draft.count_max,
                    0..=i32::MAX as u32,
                    "",
                );
                text(
                    ui,
                    format!(
                        "Wraps at {}. Set 0 for the width’s maximum.",
                        draft.count_limit()
                    ),
                    11.5,
                    MUTED,
                );
            }
            if draft.kind == Kind::Driver {
                let mut low = draft.active_low_driver();
                if Property::inspector("Enable when select is low").toggle(ui, &mut low) {
                    draft.select_active_low = low;
                }
                Property::inspector("Invert the output").toggle(ui, &mut draft.invert_output);
                Property::inspector("Select pin below").toggle(ui, &mut draft.flip_selector);
            }
            if draft.supports_pin_layout() {
                Property::inspector("Pin layout").choice(
                    ui,
                    &mut draft.pin_layout,
                    crate::circuit::PinLayout::ALL.map(|layout| (layout, layout.name())),
                );
            }
            if draft.kind == Kind::SdCard {
                Property::inspector("Capacity").count(
                    ui,
                    &mut draft.sd_card.size_mib,
                    1..=crate::sdcard::MAX_SIZE_MIB,
                    " MiB",
                );
                ui.horizontal(|ui| {
                    let choice = if ui.button("Choose image…").clicked() {
                        rfd::FileDialog::new()
                            .add_filter("Raw SD card image", &["img", "bin", "raw"])
                            .pick_file()
                    } else if ui.button("New image…").clicked() {
                        rfd::FileDialog::new()
                            .add_filter("Raw SD card image", &["img"])
                            .set_file_name("sdcard.img")
                            .save_file()
                    } else {
                        None
                    };
                    if let Some(path) = choice.and_then(|path| path.to_str().map(str::to_owned)) {
                        draft.sd_card.image = path;
                        mount_sd_image = true;
                    }
                });
                mount_sd_image |=
                    Self::sd_image_status(&self.sample.signals, ui, &draft.sd_card.image, 0, index);
            }
            if draft.kind.can_blow() {
                let mut blown = draft.initial != 0;
                if Property::inspector("Blown").toggle(ui, &mut blown) {
                    draft.initial = u64::from(blown);
                }
            }
            if draft.kind == Kind::StartupReset {
                Property::inspector("Active low").toggle(ui, &mut draft.invert_output);
            }
            if draft.kind.read_only_memory() {
                let (label, range) = if draft.kind == Kind::LookupTable {
                    ("Number of inputs", 2..=20)
                } else {
                    ("Address width", 1..=MAX_ADDRESS_BITS)
                };
                Property::inspector(label).count(ui, &mut draft.address_bits, range, "");
                let capacity = 1_u32 << draft.address_bits;
                let stored = draft.rom.as_ref().map_or(0, |image| image.len());
                text(
                    ui,
                    format!("{stored} stored words · {capacity} addresses"),
                    11.5,
                    MUTED,
                );
                if stored > capacity {
                    text(
                        ui,
                        "Some stored words are outside the address range.",
                        11.5,
                        ORANGE,
                    );
                }
                if draft.unsupported_options {
                    text(
                        ui,
                        "This ROM uses data or options that cannot be edited here.",
                        11.5,
                        ORANGE,
                    );
                } else {
                    ui.collapsing("Edit ROM contents", |ui| {
                        text(
                            ui,
                            "Enter hex words in address order. Use 4*00 for four zero words.",
                            11.5,
                            MUTED,
                        );
                        let content = fields.rom_text.get_or_insert_with(|| {
                            draft
                                .rom
                                .as_ref()
                                .map_or_else(String::new, |image| image.to_text())
                        });
                        ui.add(
                            egui::TextEdit::multiline(content)
                                .code_editor()
                                .desired_width(f32::INFINITY)
                                .desired_rows(4),
                        );
                        if ui.button("Write ROM").clicked() {
                            match RomImage::from_text(content) {
                                Ok(image) => {
                                    draft.rom = (!image.is_empty()).then(|| Arc::new(image));
                                    fields.rom_error = None;
                                }
                                Err(error) => fields.rom_error = Some(error),
                            }
                        }
                        if let Some(error) = fields.rom_error {
                            text(ui, error, 11.5, ORANGE);
                        }
                    });
                }
            }
            if draft.kind.fan_in() {
                Property::inspector("Inputs").count(ui, &mut draft.inputs, 2..=62, "");
            }
            if draft.kind.has_selector()
                || matches!(draft.kind, Kind::BitSelect | Kind::PinPriorityEncoder)
            {
                let max = if draft.kind == Kind::BitSelect {
                    crate::circuit::MAX_BIT_INDEX_BITS
                } else {
                    crate::circuit::MAX_SELECTOR_BITS
                };
                let label = if draft.kind == Kind::PinPriorityEncoder {
                    "Index width"
                } else {
                    "Selector width"
                };
                Property::inspector(label).count(ui, &mut draft.selector_bits, 1..=max, "");
                if draft.kind != Kind::PinPriorityEncoder {
                    Property::inspector("Selector on top").toggle(ui, &mut draft.flip_selector);
                }
            }
            if matches!(
                draft.kind,
                Kind::Input | Kind::DipSwitch | Kind::Constant | Kind::Demux
            ) || draft.kind.initial_storage_value()
            {
                let name = match draft.kind {
                    Kind::Constant => "Value",
                    Kind::Demux => "Unselected output value",
                    _ => "Initial value",
                };
                let response = Property::inspector(name).text(ui, &mut fields.value, "");
                apply |= response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if draft.kind == Kind::Input {
                let mut inout = draft.bidirectional.unwrap_or(fields.inferred_inout);
                if Property::inspector("Use as bidirectional pin (INOUT)")
                    .hover("When used in a subcircuit, this pin can read and drive the same wire.")
                    .toggle(ui, &mut inout)
                {
                    draft.bidirectional = Some(inout);
                    if inout {
                        draft.three_state = true;
                        draft.high_z = true;
                    }
                }
                if !inout {
                    Property::inspector("Allow high impedance (Z)")
                        .toggle(ui, &mut draft.three_state);
                }
                Property::inspector("Start disconnected (Z)").toggle(ui, &mut draft.high_z);
                if draft.can_float() && draft.bits == 1 {
                    Property::inspector("Skip low when cycling from Z")
                        .toggle(ui, &mut draft.avoid_active_low);
                }
            } else if draft.kind == Kind::DipSwitch
                && Property::inspector("Remember switch positions")
                    .hover("Use the current positions when resetting or after saving and reopening.")
                    .toggle(ui, &mut draft.remember_dip)
                && draft.remember_dip
                && let Signal::Bits(value, _) = self.sample.signals.source_value(index)
            {
                draft.initial = value;
                fields.value = format!("0x{value:X}");
            }
            }
            pulse_clock = draft.kind == Kind::Clock
                && clock_controls(
                    ui,
                    Form::Inspector,
                    &mut draft,
                    selected_value,
                    self.running,
                    (index, self.runtime.revision()),
                );

            let candidate = number(&fields.value);
            if fields.label != original.label || candidate != Some(original.initial) {
                ui.horizontal(|ui| {
                    apply |= ui
                        .add_enabled(candidate.is_some(), egui::Button::new("Apply"))
                        .clicked();
                    if candidate.is_none() {
                        text(ui, "Enter a valid number.", 11.0, ORANGE);
                    }
                });
            }
        });
        let candidate = number(&fields.value);
        if apply && let Some(value) = candidate {
            draft.label = fields.label.clone();
            draft.initial = value;
        }
        if save_speaker_audio && let Some(wav) = self.runtime.audio_monitor().recent_wav() {
            self.save_analysis_file("speaker audio", "WAV audio", "wav", |_, output| {
                output.write_all(&wav)
            });
        }
        if draft != original {
            if draft.kind == Kind::Rectangle {
                self.edit_rectangle(index, draft);
            } else {
                self.edit_node(index, draft);
            }
            ui.ctx().request_repaint();
        }
        if mount_sd_image {
            self.command(Command::MountSdImage(
                self.circuit.nodes[index].sd_card.image.clone(),
            ));
        }
        if pulse_clock {
            self.pulse_clock(index);
        }
        if open_module {
            self.action(Action::OpenModule(index), ui.ctx());
        } else if inspect_module {
            self.inspect_module_tab(index);
            ui.ctx().request_repaint();
        }
        if original.kind == Kind::Mos6502 {
            self.instruction_button(ui, &original, index);
        }
        if original.kind.writable_memory() || original.kind.read_only_memory() {
            self.memory_button(ui, &original, index);
        }
        if matches!(original.kind, Kind::Register | Kind::ShiftRegister) {
            self.register_inspector(ui, &original, selected_value);
        } else if !matches!(
            original.kind,
            Kind::Clock
                | Kind::MatrixDisplay
                | Kind::Terminal
                | Kind::Keyboard
                | Kind::DigitKeypad
                | Kind::RegisterBank
                | Kind::Sram
        ) && original.module.is_none()
        {
            ui.separator();
            Property::inspector("Signal").value(
                ui,
                &original.format_signal(selected_value),
                signal_color(selected_value),
            );
        }
    }

    fn sd_image_status(
        signals: &SignalView,
        ui: &mut Ui,
        image: &str,
        scope: usize,
        index: usize,
    ) -> bool {
        if image.is_empty() {
            text(ui, "No SD image selected", 12.0, MUTED);
            return false;
        }
        ui.add(egui::Label::new(image).truncate())
            .on_hover_text(image);
        if let Some(error) = signals.sd_card_error(scope, index) {
            text(ui, error, 12.0, ORANGE);
        }
        if signals.sd_image_mounted(image) {
            text(ui, "Image inserted · writes update this file", 12.0, MUTED);
            false
        } else {
            ui.button("Insert image")
                .on_hover_text("Allow the circuit to read and write this image.")
                .clicked()
        }
    }

    fn register_inspector(&self, ui: &mut Ui, node: &Node, signal: Signal) {
        ui.separator();
        section(ui, "STORED VALUES");
        ui.label(
            RichText::new(node.format_signal(signal))
                .monospace()
                .color(signal_color(signal))
                .size(20.0),
        );
    }

    fn instruction_button(&mut self, ui: &mut Ui, node: &Node, index: usize) {
        if ui.button("Instruction trace…").clicked() {
            let path = self
                .module_view()
                .map_or_else(Vec::new, |view| view.path.clone());
            self.instruction_window =
                Some((self.runtime.revision(), node.display_label().to_owned()));
            self.command(Command::TraceCpu(Some((path, index))));
        }
    }

    pub(super) fn instruction_dialog(&mut self, ctx: &Context) {
        let Some((revision, label)) = &self.instruction_window else {
            return;
        };
        if *revision != self.runtime.revision() {
            self.instruction_window = None;
            self.command(Command::TraceCpu(None));
            return;
        }
        let mut open = true;
        egui::Window::new(format!("{label} · Instruction trace"))
            .id(egui::Id::new("6502 instruction trace"))
            .open(&mut open)
            .default_width(400.0)
            .show(ctx, |ui| {
                let Some(trace) = self.sample.instructions.as_ref() else {
                    text(ui, "Waiting for the selected processor…", 12.0, MUTED);
                    return;
                };
                if trace.is_empty() {
                    text(
                        ui,
                        "Run or step the clock to capture instructions.",
                        12.0,
                        MUTED,
                    );
                    return;
                }
                section(ui, "ADDRESS     BYTES        INSTRUCTION");
                ui.spacing_mut().item_spacing.y = 0.0;
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .max_height(320.0)
                    .show_rows(ui, 20.0, trace.len(), |ui, visible| {
                        for row in visible {
                            let instruction = trace[row];
                            let bytes = instruction
                                .bytes()
                                .iter()
                                .map(|byte| format!("{byte:02X}"))
                                .collect::<Vec<_>>()
                                .join(" ");
                            let (rect, _) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 20.0),
                                Sense::hover(),
                            );
                            if row % 2 == 0 {
                                ui.painter().rect_filled(rect, 3.0, TOP);
                            }
                            let line = format!(
                                "{:04X}        {bytes:<8}     {}",
                                instruction.address,
                                instruction.disassemble()
                            );
                            mono(
                                ui.painter(),
                                rect.left_center(),
                                Align2::LEFT_CENTER,
                                &line,
                                12.0,
                                TEXT,
                            );
                        }
                    });
            });
        if !open {
            self.instruction_window = None;
            self.command(Command::TraceCpu(None));
        }
    }

    fn memory_button(&mut self, ui: &mut Ui, node: &Node, index: usize) {
        ui.separator();
        if ui.button("Browse memory…").clicked() {
            let tab = self.active_view_id();
            self.memory_viewer = Some(memory::Viewer::new(
                tab,
                index,
                self.runtime.revision(),
                node.address_bits,
            ));
        }
    }

    pub(super) fn memory_dialog(&mut self, ctx: &Context) {
        let Some(mut viewer) = self.memory_viewer.take() else {
            return;
        };
        if self.active_view_id() != viewer.tab || self.runtime.revision() != viewer.revision {
            return;
        }
        let Some(node) = self.visible_circuit().nodes.get(viewer.index) else {
            return;
        };
        let words = self
            .view_scope()
            .and_then(|scope| self.sample.signals.register_words(scope, viewer.index));
        let editable = self.module_view().is_none() && !node.library_options_unsupported();
        let kind = node.kind;
        if viewer.show(ctx, node, words, editable) {
            if let Some((start, image, startup)) = viewer.patch.take() {
                if editable && (kind.read_only_memory() || startup) {
                    let mut draft = self.circuit.nodes[viewer.index].clone();
                    let stored = if kind.read_only_memory() {
                        &mut draft.rom
                    } else {
                        &mut draft.ram_image
                    };
                    let patched = stored
                        .as_deref()
                        .cloned()
                        .unwrap_or_default()
                        .patched(start, &image)
                        .expect("validated memory range");
                    *stored = Some(Arc::new(patched));
                    self.edit_node(viewer.index, draft);
                    self.property = None;
                    viewer.revision = self.runtime.revision();
                } else if let Some(scope) = self.view_scope() {
                    self.command(Command::PatchRam {
                        scope,
                        node: viewer.index,
                        start,
                        image,
                    });
                }
            }
            self.memory_viewer = Some(viewer);
        }
    }

    pub(super) fn chip_layout_dialog(&mut self, ctx: &Context) {
        let Some(editor) = &mut self.chip_editor else {
            return;
        };
        let mut accept = false;
        let mut cancel = false;
        let dialog = egui::Modal::new(egui::Id::new("chip pin layout")).show(ctx, |ui| {
            ui.set_width(526.0);
            ui.heading("Chip pin layout");
            text(
                ui,
                "Set the symbol used when this circuit is inserted into another one.",
                12.5,
                MUTED,
            );
            let form = |ui: &mut Ui, rows: &mut dyn FnMut(&mut Ui)| {
                ui.allocate_ui(vec2(260.0, 0.0), |ui| {
                    ui.spacing_mut().item_spacing.y = 5.0;
                    rows(ui);
                });
            };
            form(ui, &mut |ui| {
                Property::settings("Chip package")
                    .hover("Use a chip package for this circuit")
                    .toggle(ui, &mut editor.enabled);
            });
            if editor.enabled {
                form(ui, &mut |ui| {
                    Property::settings("Total pins").step(2.0).count(
                        ui,
                        &mut editor.package.count,
                        2..=MAX_PACKAGE_PINS,
                        "",
                    );
                    Property::settings("Package width").count(
                        ui,
                        &mut editor.package.width,
                        2..=100,
                        " grid steps",
                    );
                    Property::settings("Pin spacing")
                        .hover("Distance between neighboring pins along each row")
                        .count(
                            ui,
                            &mut editor.package.spacing,
                            1..=MAX_PIN_SPACING,
                            " grid steps",
                        );
                });
                ui.separator();
                ui.columns(2, |columns| {
                    let [left, right] = columns else {
                        return;
                    };
                    section(left, "CIRCUIT SIGNALS");
                    egui::ScrollArea::vertical()
                        .id_salt("assignment")
                        .max_height(276.0)
                        .show(left, |ui| {
                            for port in &mut editor.ports {
                                ui.horizontal(|ui| {
                                    ui.add_sized(
                                        [34.0, 20.0],
                                        egui::DragValue::new(&mut port.number)
                                            .range(1..=MAX_PACKAGE_PINS)
                                            .clamp_existing_to_range(false),
                                    );
                                    let (role, color) = pin_role(port.output, port.bidirectional);
                                    text(ui, role, 10.0, color);
                                    let name = if port.name.is_empty() {
                                        "Unlabeled"
                                    } else {
                                        &port.name
                                    };
                                    ui.add(egui::Label::new(name).truncate())
                                        .on_hover_text(name);
                                });
                            }
                        });
                    if left
                        .button("Auto-number")
                        .on_hover_text("Assign pins in signal order starting at pin 1")
                        .clicked()
                    {
                        for (i, port) in editor.ports.iter_mut().enumerate() {
                            port.number = (i + 1).min(usize::from(MAX_PACKAGE_PINS)) as u16;
                        }
                        editor.package.count = editor
                            .package
                            .count
                            .max(editor.ports.len().min(usize::from(MAX_PACKAGE_PINS)) as u16)
                            .next_multiple_of(2);
                    }
                    section(right, "PIN ROWS · NOTCH AT TOP");
                    let count = editor.package.count;
                    let rows = count / 2;
                    let mut assigned = HashMap::new();
                    for port in &editor.ports {
                        assigned.entry(port.number).or_insert(port.name.as_str());
                    }
                    egui::ScrollArea::vertical()
                        .id_salt("package preview")
                        .max_height(276.0)
                        .show_rows(right, 22.0, usize::from(rows), |ui, visible| {
                            for row in visible {
                                ui.columns(2, |columns| {
                                    let left = row as u16 + 1;
                                    let right = count - row as u16;
                                    for (ui, number) in columns.iter_mut().zip([left, right]) {
                                        ui.horizontal(|ui| {
                                            mono(
                                                ui.painter(),
                                                ui.next_widget_position() + vec2(0.0, 9.0),
                                                Align2::LEFT_CENTER,
                                                &number.to_string(),
                                                10.0,
                                                BLUE,
                                            );
                                            ui.add_space(30.0);
                                            let name =
                                                assigned.get(&number).copied().unwrap_or("—");
                                            ui.add(egui::Label::new(name).truncate())
                                                .on_hover_text(name);
                                        });
                                    }
                                });
                            }
                        });
                });
            }
            let issue = editor.issue();
            if let Some(issue) = issue {
                text(ui, issue, 12.0, ORANGE);
            }
            ui.separator();
            ui.horizontal(|ui| {
                accept = ui
                    .add_enabled(issue.is_none(), egui::Button::new("Apply layout"))
                    .clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if accept {
            let editor = self.chip_editor.take().unwrap();
            let pins = if editor.enabled {
                editor
                    .ports
                    .into_iter()
                    .map(|port| (port.index, port.number))
                    .collect()
            } else {
                Vec::new()
            };
            self.edit(|circuit| circuit.configure_chip(editor.enabled, editor.package, &pins));
        } else if cancel || dialog.should_close() {
            self.chip_editor = None;
        }
    }

    pub(super) fn live_input_dialog(&mut self, ctx: &Context) {
        let Some(edit) = &mut self.live_input else {
            return;
        };
        let index = edit.index;
        let node = &self.circuit.nodes[index];
        let width = node.bits;
        let mut result = None;
        let dialog = egui::Modal::new(egui::Id::new("live input value")).show(ctx, |ui| {
            ui.set_min_width(265.0);
            ui.heading(format!("Set {}", node.display_label()));
            text(ui, format!("{width}-bit value"), 13.0, MUTED);
            let field = ui.add(
                egui::TextEdit::singleline(&mut edit.value)
                    .hint_text("Decimal, 0x hex, or 0b binary")
                    .desired_width(f32::INFINITY),
            );
            if edit.focus {
                field.request_focus();
                edit.focus = false;
            }
            let value = number(&edit.value).filter(|value| *value <= mask(width));
            if value.is_none() {
                text(
                    ui,
                    format!("Enter a value from 0 to {}.", mask(width)),
                    12.0,
                    ORANGE,
                );
            }
            ui.horizontal(|ui| {
                let confirmed = ui
                    .add_enabled(value.is_some(), egui::Button::new("Set value"))
                    .clicked()
                    || field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if confirmed && let Some(value) = value {
                    result = Some(Some(Signal::Bits(value, width)));
                }
                if node.can_float() && ui.button("Set Z").clicked() {
                    result = Some(Some(Signal::Z));
                }
                if ui.button("Cancel").clicked() {
                    result = Some(None);
                }
            });
        });
        if let Some(signal) = result.flatten() {
            self.set_live_input(index, signal);
        }
        if result.is_some() || dialog.should_close() {
            self.live_input = None;
        }
    }

    fn signal_inspector(&mut self, ui: &mut Ui) {
        section(ui, "LIVE SIGNALS");
        let count = self.scene.signals.len();
        if count == 0 {
            text(ui, "Add inputs or outputs to monitor signals.", 13.0, MUTED);
            return;
        }
        signal_list(ui, |ui| self.signal_rows(ui, count));
        if self.sample.signals.oscillating {
            text(ui, "The circuit is oscillating.", 12.0, ORANGE);
        }
    }

    fn signal_rows(&mut self, ui: &mut Ui, count: usize) {
        panel_rows(
            ui,
            "live signal rows",
            count,
            SIGNAL_ROW_HEIGHT,
            |ui, row| {
                let index = self.scene.signals[row];
                let node = &self.circuit.nodes[index];
                let signal = self.signal(index);
                let toggling = fast_clock(node, self.running);
                let tint = if toggling { MINT } else { signal_color(signal) };
                let clickable = matches!(node.kind, Kind::Input | Kind::DipSwitch)
                    || node.kind == Kind::Clock && !node.realtime;
                let name = node.display_label();
                let signal_text = if toggling {
                    "Toggling".to_owned()
                } else {
                    node.format_signal(signal)
                };
                let response = SignalRow {
                    name,
                    marker: SignalMarker::Level(tint),
                    value: SignalValue::Level(&signal_text, tint),
                    sense: Sense::click(),
                }
                .show(ui)
                .response;
                let tip = if clickable {
                    "Change signal value"
                } else {
                    "Select this component"
                };
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        true,
                        format!("{name}: {tip}"),
                    )
                });
                let response = if toggling {
                    response.on_hover_text(toggling_label(node))
                } else {
                    response.on_hover_text(format!("{tip} · {signal_text}"))
                };
                if response.clicked() {
                    self.select(Some(Selected::Node(index)));
                    if clickable {
                        self.activate_source(index);
                    }
                }
                response.context_menu(|ui| {
                    if self.circuit.nodes[index].can_float()
                        && ui.button("Disconnect signal (Z)").clicked()
                    {
                        self.command(Command::SetInput(index, Signal::Z));
                        ui.close();
                    }
                });
            },
        );
    }
}

fn pin_role(output: bool, bidirectional: bool) -> (&'static str, Color32) {
    if bidirectional {
        ("INOUT", TEXT)
    } else if output {
        ("OUT", BLUE)
    } else {
        ("IN", MINT)
    }
}

fn subcircuit_pin_table(
    ui: &mut Ui,
    node: &Node,
    module: &Module,
    sim: &SignalView,
) -> Option<Point> {
    let numbered = node.module_chip();
    let mut highlight = None;
    egui::CollapsingHeader::new(format!("Pins ({})", module.ports.len()))
        .id_salt("subcircuit pin table")
        .default_open(true)
        .show(ui, |ui| {
            let mut ports: Vec<_> = module.ports.iter().zip(node.pins()).collect();
            if numbered {
                ports.sort_by_key(|(port, _)| port.number);
            }

            let row_size = vec2(ui.available_width(), 22.0);
            let (header, _) = ui.allocate_exact_size(row_size, Sense::hover());
            let columns = |rect: Rect| {
                [
                    rect.left() + 5.0,
                    rect.left() + if numbered { 28.0 } else { 5.0 },
                    rect.right() - 89.0,
                    rect.right() - 52.0,
                    rect.right() - 6.0,
                ]
            };
            let headers = [
                if numbered { "#" } else { "" },
                "SIGNAL",
                "TYPE",
                "BITS",
                "VALUE",
            ];
            for (index, (x, header_text)) in columns(header).into_iter().zip(headers).enumerate() {
                let align = if index < 2 {
                    Align2::LEFT_CENTER
                } else {
                    Align2::RIGHT_CENTER
                };
                mono(
                    ui.painter(),
                    pos2(x, header.center().y),
                    align,
                    header_text,
                    9.0,
                    MUTED,
                );
            }
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                for (row, (port, pin)) in ports.into_iter().enumerate() {
                    let (rect, response) = ui.allocate_exact_size(row_size, Sense::hover());
                    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
                    let [number, name, direction, width, value] = columns(rect);
                    let y = rect.center().y;
                    let point = node.transform(pin.offset);
                    let signal = sim.at(point);
                    let reading = module.circuit.nodes[port.node].format_signal(signal);
                    let supply = module.built_in && matches!(port.name.as_str(), "VCC" | "GND");
                    let (role, tint) = if supply {
                        ("PWR", ORANGE)
                    } else {
                        pin_role(port.output, port.bidirectional)
                    };
                    if response.hovered() {
                        painter.rect_filled(rect, 4.0, MINT_BG);
                        highlight = Some(point);
                    } else if row % 2 == 0 {
                        painter.rect_filled(rect, 4.0, SURFACE);
                    }
                    if numbered {
                        mono(
                            &painter,
                            pos2(number, y),
                            Align2::LEFT_CENTER,
                            &port.number.to_string(),
                            11.0,
                            MUTED,
                        );
                    }
                    for (x, alignment, label, font, color, available) in [
                        (
                            name,
                            Align2::LEFT_CENTER,
                            port.name.as_str(),
                            FontId::proportional(11.5),
                            TEXT,
                            direction - name - 32.0,
                        ),
                        (
                            value,
                            Align2::RIGHT_CENTER,
                            reading.as_str(),
                            FontId::monospace(10.5),
                            signal_color(signal),
                            value - width - 6.0,
                        ),
                    ] {
                        let galley =
                            paint::one_line(&painter, label, font, color, available.max(6.0));
                        painter.galley(
                            alignment.anchor_size(pos2(x, y), galley.size()).min,
                            galley,
                            color,
                        );
                    }
                    mono(
                        &painter,
                        pos2(direction, y),
                        Align2::RIGHT_CENTER,
                        role,
                        9.5,
                        tint,
                    );
                    mono(
                        &painter,
                        pos2(width, y),
                        Align2::RIGHT_CENTER,
                        &port.bits.to_string(),
                        10.5,
                        MUTED,
                    );
                    let number = if numbered {
                        format!("Pin {} · ", port.number)
                    } else {
                        String::new()
                    };
                    let details = format!(
                        "{number}{} · {role} · {} bit · {reading}",
                        port.name, port.bits
                    );
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &details)
                    });
                    response.on_hover_text(details);
                }
            });
        });
    highlight
}

pub(super) fn fast_clock(clock: &Node, running: bool) -> bool {
    clock.kind == Kind::Clock && clock.realtime && running && clock.frequency > 30
}

pub(super) fn toggling_label(clock: &Node) -> String {
    if clock.clock_unpaced() {
        "Toggling (maximum speed)".to_owned()
    } else {
        format!(
            "Toggling ({})",
            format_quantity(f64::from(clock.frequency), "Hz")
        )
    }
}

pub(super) fn clock_controls(
    ui: &mut Ui,
    form: Form,
    clock: &mut Node,
    signal: Signal,
    running: bool,
    identity: (usize, u64),
) -> bool {
    segments(
        ui,
        &mut clock.realtime,
        &[
            (
                true,
                "Automatic",
                "Tick at the configured frequency when the simulation runs",
            ),
            (false, "Manual", "Advance this clock one edge at a time"),
        ],
    );
    if clock.realtime {
        let mut unpaced = clock.clock_unpaced();
        if Property::new(form, "Maximum speed")
            .hover("Advance as fast as the simulator can settle each edge")
            .toggle(ui, &mut unpaced)
        {
            clock.frequency = if unpaced { i32::MAX as u32 } else { 1_000 };
        }
        if !unpaced {
            clock.frequency = clock_number(
                ui,
                form,
                identity,
                "Frequency",
                "Hz",
                clock.frequency,
                MAX_PACED_CLOCK_HZ,
            );
            clock.duty = clock_number(
                ui,
                form,
                identity,
                "High time",
                "%",
                u32::from(clock.duty),
                99,
            ) as u8;
        }
    }
    ui.separator();
    ui.horizontal(|ui| {
        if fast_clock(clock, running) {
            text(ui, toggling_label(clock), 12.0, MINT);
        } else {
            let level = match signal {
                Signal::Bits(1, 1) => "High (1)",
                Signal::Bits(0, 1) => "Low (0)",
                _ => "Level unavailable",
            };
            text(ui, level, 12.0, signal_color(signal));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            bar_button_sized(
                ui,
                Icon::Step,
                "Step edge",
                vec2(91.0, 24.0),
                false,
                true,
                "Flip this clock once, even while paused",
            )
            .clicked()
        })
        .inner
    })
    .inner
}

/// A whole number that is applied with Return or the Set button. The Set
/// button takes the place of the unit while the entry differs from `current`.
fn clock_number(
    ui: &mut Ui,
    form: Form,
    (index, revision): (usize, u64),
    caption: &'static str,
    unit: &'static str,
    mut current: u32,
    max: u32,
) -> u32 {
    const SET_WIDTH: f32 = 30.0;
    let id = ui.id().with((caption, index));
    let mut entry = ui
        .data_mut(|data| data.get_temp::<(u64, String)>(id))
        .filter(|(saved_revision, _)| *saved_revision == revision)
        .map_or_else(|| current.to_string(), |(_, entry)| entry);
    let invalid = Property::new(form, caption).show(ui, |ui| {
        let candidate = |entry: &str| {
            entry
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|value| (1..=max).contains(value))
        };
        let pending = candidate(&entry).is_some_and(|value| value != current);
        let (field, _) = ui.allocate_exact_size(ui.spacing().interact_size, Sense::hover());
        let hint = if unit == "%" {
            "Percentage of each clock cycle spent high."
        } else {
            "Complete high-low cycles per second."
        };
        let frame = ui.painter().add(egui::Shape::Noop);
        let font = FontId::monospace(CONTROL_NUMBER);
        let content = field.shrink2(vec2(CONTROL_PADDING, 0.0));
        let trailing = if pending {
            SET_WIDTH
        } else {
            let unit = ui.painter().text(
                content.right_center(),
                Align2::RIGHT_CENTER,
                unit,
                font.clone(),
                MUTED,
            );
            unit.width()
        };
        let inner = content.with_max_x(content.right() - trailing - 4.0);
        let response = ui.place(
            inner,
            egui::TextEdit::singleline(&mut entry)
                .id(id)
                .frame(Frame::NONE)
                .desired_width(inner.width())
                .min_size(inner.size())
                .horizontal_align(Align::Max)
                .vertical_align(Align::Center)
                .margin(Margin::ZERO)
                .font(font),
        );
        ui.painter().set(
            frame,
            control_frame_shape(field, response.hovered(), response.has_focus()),
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::TextEdit,
                true,
                format!("{caption} ({unit})"),
            )
        });
        let response = response.on_hover_text(hint);
        let enter = (response.has_focus() || response.lost_focus())
            && ui.input(|input| input.key_pressed(Key::Enter));
        let set = pending
            && ui
                .place(
                    Rect::from_min_max(
                        pos2(content.right() - SET_WIDTH, field.top() + 4.0),
                        pos2(content.right(), field.bottom() - 4.0),
                    ),
                    egui::Button::new(RichText::new("Set").size(11.0).color(MINT)).small(),
                )
                .on_hover_text("Apply the value. You can also press Return.")
                .clicked();
        let candidate = candidate(&entry);
        if (enter || set)
            && let Some(value) = candidate
        {
            current = value;
        }
        candidate.is_none()
    });
    if invalid {
        text(
            ui,
            format!("Enter a whole number from 1 to {max} {unit}."),
            11.5,
            ORANGE,
        );
    }
    ui.data_mut(|data| data.insert_temp(id, (revision, entry)));
    current
}

fn splitter_editor(ui: &mut Ui, splitter: &mut Splitter) -> bool {
    let input = Property::inspector("Input groups").text(ui, &mut splitter.inputs, "");
    let output = Property::inspector("Output groups").text(ui, &mut splitter.outputs, "");
    let spacing_changed = Property::inspector("Pin spacing")
        .count(ui, &mut splitter.spacing, 1..=20, "")
        .changed();
    text(
        ui,
        "Use 4,4 for two groups, 0-3 for a range, or 1*8 for eight single bits.",
        11.5,
        MUTED,
    );
    let swap = ui.small_button("Swap inputs and outputs").clicked();
    if swap {
        std::mem::swap(&mut splitter.inputs, &mut splitter.outputs);
    }
    if input.changed() || output.changed() || spacing_changed || swap {
        *splitter = Splitter::new(
            splitter.inputs.clone(),
            splitter.outputs.clone(),
            splitter.spacing,
        );
    }
    if let Err(message) = splitter.ports {
        text(ui, message, 12.0, ORANGE);
    }
    let enter =
        (input.lost_focus() || output.lost_focus()) && ui.input(|i| i.key_pressed(Key::Enter));
    ui.add_enabled(
        splitter.ports.is_ok(),
        egui::Button::new("Apply bus layout"),
    )
    .clicked()
        || enter && splitter.ports.is_ok()
}
