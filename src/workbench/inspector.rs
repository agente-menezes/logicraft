//! Component properties, module pins, and the live signal inspector.
use super::*;
use crate::circuit::{
    BUTTON_CYCLES, MAX_DELAY_CYCLES, MAX_PACED_CLOCK_HZ, MAX_RECTANGLE_STROKE, ShiftMode,
};
use crate::matrix::{MAX_MATRIX_SIZE, MatrixProtocol, MatrixSettings};
use crate::package::{MAX_PACKAGE_PINS, MAX_PIN_SPACING};
use crate::rom::MAX_ADDRESS_BITS;
use crate::terminal::TelnetStatus;
use crate::ui::{property_row, settings_row};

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
                self.signal_inspector(ui);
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
                        for pin in node.pins() {
                            self.module_signal_row(
                                ui,
                                &node.pin_name(&pin),
                                node.transform(pin.offset),
                                node.number_format,
                            );
                        }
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
                for port in &view.module.ports {
                    let node = &view.module.circuit.nodes[port.node];
                    self.module_signal_row(ui, &port.name, node.pos, node.number_format);
                }
            });
    }

    fn module_signal_row(&mut self, ui: &mut Ui, name: &str, point: Point, format: NumberFormat) {
        let signal = self.visible_signal(point);
        let value = signal.display_as(format);
        let row = ui.horizontal(|ui| {
            let width = ui.available_width();
            ui.add_sized(
                [(width - 72.0).max(36.0), 23.0],
                egui::Label::new(name).truncate(),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(&value)
                        .monospace()
                        .color(signal_color(signal)),
                )
                .truncate(),
            );
        });
        if row.response.hovered() {
            self.inspector_pin = Some(point);
        }
        row.response.on_hover_text(format!("{name} · {value}"));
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
        text(ui, if tunnel { "Net name" } else { "Label" }, 12.0, MUTED);
        let name = ui.add(
            egui::TextEdit::singleline(&mut fields.label)
                .hint_text(if tunnel {
                    "Same name on both tunnels"
                } else {
                    "Optional label"
                })
                .desired_width(f32::INFINITY),
        );
        let mut apply = name.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let mut save_speaker_audio = false;
        let mut mount_sd_image = false;
        if let Some(splitter) = &mut fields.splitter
            && splitter_editor(ui, splitter)
        {
            draft.splitter = Some(Box::new(splitter.clone()));
        }
        if draft.kind.display() {
            property_row(ui, "Display size", |ui| {
                ui.add(egui::DragValue::new(&mut draft.display.size).range(0..=5));
            });
            if draft.kind == Kind::SevenSegment {
                use crate::displays::BusSide;
                let mut packed = draft.display.bus_side.is_some();
                if ui.checkbox(&mut packed, "Use a segment bus").changed() {
                    draft.display.bus_side = packed.then_some(BusSide::Left);
                }
                if let Some(side) = &mut draft.display.bus_side {
                    property_row(ui, "Bus side", |ui| {
                        egui::ComboBox::from_id_salt("segment bus side")
                            .selected_text(side.label())
                            .show_ui(ui, |ui| {
                                for choice in BusSide::ALL {
                                    ui.selectable_value(side, choice, choice.label());
                                }
                            });
                    });
                }
                ui.checkbox(&mut draft.display.decimal_point, "Decimal point");
                ui.checkbox(&mut draft.display.common, "Use a common pin");
                if draft.display.common {
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut draft.display.anode, false, "Cathode");
                        ui.selectable_value(&mut draft.display.anode, true, "Anode");
                    });
                } else {
                    ui.checkbox(&mut draft.display.active_low, "Active low");
                }
            }
        }
        if draft.kind == Kind::Speaker {
            property_row(ui, "Audio buffer", |ui| {
                ui.add(egui::DragValue::new(&mut draft.speaker_buffer_ms)
                    .range(crate::circuit::SPEAKER_BUFFER_MS).suffix(" ms"))
                    .on_hover_text("A larger buffer absorbs longer scheduling gaps and adds audio delay. Speakers share the largest active buffer.");
            });
            property_row(ui, "Volume", |ui| {
                ui.add(
                    egui::DragValue::new(&mut draft.volume)
                        .range(0..=100)
                        .suffix("%"),
                );
            });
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
                .on_hover_text("Save up to the last 30 seconds of the speaker mix as a WAV file.")
                .clicked();
        }
        if draft.kind.button() {
            property_row(ui, "Behavior", |ui| {
                if ui
                    .selectable_label(draft.button.mode != ButtonMode::Toggle, "Push")
                    .clicked()
                    && draft.button.mode == ButtonMode::Toggle
                {
                    draft.button.mode = ButtonMode::Hold;
                }
                ui.selectable_value(&mut draft.button.mode, ButtonMode::Toggle, "Toggle");
            });
            property_row(ui, "Active level", |ui| {
                ui.selectable_value(&mut draft.button.active_low, false, "High (1)");
                ui.selectable_value(&mut draft.button.active_low, true, "Low (0)");
            });
            if draft.button.mode != ButtonMode::Toggle {
                property_row(ui, "Duration", |ui| {
                    egui::ComboBox::from_id_salt("button duration")
                        .selected_text(if draft.button.mode == ButtonMode::Clocked {
                            "Clock cycles"
                        } else {
                            "While held"
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut draft.button.mode,
                                ButtonMode::Hold,
                                "While held",
                            );
                            ui.selectable_value(
                                &mut draft.button.mode,
                                ButtonMode::Clocked,
                                "Clock cycles",
                            );
                        });
                });
            }
            if draft.button.mode == ButtonMode::Clocked {
                property_row(ui, "Cycles", |ui| {
                    ui.add(egui::DragValue::new(&mut draft.button.cycles).range(BUTTON_CYCLES));
                });
                text(
                    ui,
                    "Connect CLK. The pulse ends after the chosen number of rising edges.",
                    11.5,
                    MUTED,
                );
            }
        }
        if draft.kind == Kind::MatrixDisplay {
            property_row(ui, "Width", |ui| {
                ui.add(
                    egui::DragValue::new(&mut draft.matrix.width)
                        .range(1..=MAX_MATRIX_SIZE)
                        .suffix(" px"),
                );
            });
            property_row(ui, "Height", |ui| {
                ui.add(
                    egui::DragValue::new(&mut draft.matrix.height)
                        .range(1..=MAX_MATRIX_SIZE)
                        .suffix(" px"),
                );
            });
            property_row(ui, "Color depth", |ui| {
                let label = MatrixSettings::DEPTHS
                    .iter()
                    .find(|&&(depth, _)| depth == draft.matrix.depth)
                    .map_or("Choose depth", |&(_, name)| name);
                egui::ComboBox::from_id_salt("matrix depth")
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        for (depth, name) in MatrixSettings::DEPTHS {
                            ui.selectable_value(&mut draft.matrix.depth, depth, name);
                        }
                    });
            });
            property_row(ui, "Protocol", |ui| {
                egui::ComboBox::from_id_salt("matrix protocol")
                    .selected_text(draft.matrix.protocol.name())
                    .show_ui(ui, |ui| {
                        for protocol in MatrixProtocol::ALL {
                            ui.selectable_value(
                                &mut draft.matrix.protocol,
                                protocol,
                                protocol.name(),
                            );
                        }
                    });
            });
            text(ui, draft.matrix.protocol.instructions(), 11.5, MUTED);
        }
        if draft.kind == Kind::ParallelTerminal {
            property_row(ui, "Columns", |ui| {
                ui.add(
                    egui::DragValue::new(&mut draft.terminal.columns)
                        .range(crate::terminal::COLUMNS),
                );
            });
            property_row(ui, "Rows", |ui| {
                ui.add(egui::DragValue::new(&mut draft.terminal.rows).range(crate::terminal::ROWS));
            });
        }
        if draft.kind == Kind::BusTransceiver {
            property_row(ui, "Pin spacing", |ui| {
                ui.add(egui::DragValue::new(&mut draft.bus_spacing).range(1..=16));
            });
        }
        if draft.kind == Kind::Terminal {
            property_row(ui, "Columns", |ui| {
                ui.add(egui::DragValue::new(&mut draft.terminal.columns).range(terminal::COLUMNS));
            });
            property_row(ui, "Rows", |ui| {
                ui.add(egui::DragValue::new(&mut draft.terminal.rows).range(terminal::ROWS));
            });
            property_row(ui, "Color depth", |ui| {
                egui::ComboBox::from_id_salt("terminal depth")
                    .selected_text(format!("{}-bit", draft.terminal.depth))
                    .show_ui(ui, |ui| {
                        for (depth, name) in
                            [(1, "Monochrome"), (4, "16 colors"), (8, "256 colors")]
                        {
                            ui.selectable_value(&mut draft.terminal.depth, depth, name);
                        }
                    });
            });
            ui.checkbox(&mut draft.terminal.rx, "Receive text (RX)");
            ui.checkbox(&mut draft.terminal.tx, "Send keys and replies (TX)")
                .on_hover_text(
                    "Add a TX pin for typed characters, Telnet input, and terminal replies.",
                );
            if draft.terminal.tx {
                ui.checkbox(&mut draft.terminal.local_echo, "Local echo");
            }
            ui.checkbox(&mut draft.terminal.telnet, "Enable local Telnet");
            if draft.terminal.telnet {
                property_row(ui, "Telnet port", |ui| {
                    ui.add(egui::DragValue::new(&mut draft.terminal.port).range(1..=u16::MAX));
                });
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
            property_row(ui, "Output mode", |ui| {
                egui::ComboBox::from_id_salt("keyboard output")
                    .selected_text(draft.terminal.keyboard_mode.name())
                    .show_ui(ui, |ui| {
                        for mode in KeyboardMode::ALL {
                            ui.selectable_value(
                                &mut draft.terminal.keyboard_mode,
                                mode,
                                mode.name(),
                            );
                        }
                    });
            });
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
            property_row(ui, "Output", |ui| {
                egui::ComboBox::from_id_salt("keypad output")
                    .selected_text(draft.keypad_mode.name())
                    .show_ui(ui, |ui| {
                        for mode in KeypadMode::ALL {
                            ui.selectable_value(&mut draft.keypad_mode, mode, mode.name());
                        }
                    });
            });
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
            || draft.kind == Kind::Keyboard && draft.terminal.keyboard_mode == KeyboardMode::Uart
        {
            property_row(ui, "Baud rate", |ui| {
                ui.add(egui::DragValue::new(&mut draft.terminal.baud).range(terminal::BAUD_RANGE));
            });
            text(
                ui,
                "UART uses 8 data bits, no parity, and 1 stop bit.",
                11.5,
                MUTED,
            );
        }
        if draft.kind.light_color() {
            property_row(
                ui,
                if matches!(draft.kind, Kind::Led | Kind::LedArray) {
                    "Light color"
                } else {
                    "Segment color"
                },
                |ui| {
                    let color = paint::component_color(&draft).to_array();
                    let mut rgb = [color[0], color[1], color[2]];
                    if ui.color_edit_button_srgb(&mut rgb).changed() {
                        draft.display.color = Some(rgb);
                    }
                },
            );
        }
        if draft.supports_chip_view() {
            ui.checkbox(&mut draft.chip_view, "Display as chip");
        }
        if let Some(error) = &draft.module_error {
            text(ui, error, 12.0, ORANGE);
        }
        if let Some(module) = &draft.module {
            let inherited_chip = module.chip_default;
            let mut chip = draft.module_chip();
            if ui.checkbox(&mut chip, "Display as chip").changed() {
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
            property_row(ui, "Pin spacing", |ui| {
                if ui
                    .add(
                        egui::DragValue::new(&mut spacing)
                            .range(1..=MAX_PIN_SPACING)
                            .suffix(" grid steps"),
                    )
                    .changed()
                {
                    draft.chip_pin_spacing = (spacing != default).then_some(spacing);
                }
                if draft.chip_pin_spacing.is_some()
                    && ui
                        .small_button("Reset")
                        .on_hover_text(format!("Use {default} grid steps"))
                        .clicked()
                {
                    draft.chip_pin_spacing = None;
                }
            });
        }
        let mut inspect_module = false;
        let open_module = if let Some(module) = &draft.module {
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
            self.inspector_pin = subcircuit_pin_table(ui, &original, module, &self.sample.signals);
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
            property_row(ui, "Width", |ui| {
                ui.add(egui::DragValue::new(&mut draft.dimensions.0).range(RECTANGLE_SIZE));
            });
            property_row(ui, "Height", |ui| {
                ui.add(egui::DragValue::new(&mut draft.dimensions.1).range(RECTANGLE_SIZE));
            });
            property_row(ui, "Stroke color", |ui| {
                let [r, g, b, a] = BORDER.to_srgba_unmultiplied();
                let mut stroke = draft.rectangle.stroke.unwrap_or([r, g, b, a]);
                if ui
                    .color_edit_button_srgba_unmultiplied(&mut stroke)
                    .changed()
                {
                    draft.rectangle.stroke = Some(stroke);
                }
            });
            property_row(ui, "Stroke width", |ui| {
                ui.add(
                    egui::DragValue::new(&mut draft.rectangle.stroke_width)
                        .range(0..=MAX_RECTANGLE_STROKE),
                )
                .on_hover_text("Set to zero to hide the stroke.");
            });
            property_row(ui, "Fill color", |ui| {
                ui.color_edit_button_srgba_unmultiplied(&mut draft.rectangle.fill);
            });
            property_row(ui, "Fill opacity", |ui| {
                let alpha = &mut draft.rectangle.fill[3];
                let mut percent = f32::from(*alpha) * 100.0 / 255.0;
                if ui
                    .add(
                        egui::DragValue::new(&mut percent)
                            .range(0.0..=100.0)
                            .fixed_decimals(0)
                            .suffix("%"),
                    )
                    .changed()
                {
                    *alpha = (percent * 255.0 / 100.0).round() as u8;
                }
            });
        }
        if draft.kind.width_editable() {
            let caption = match draft.kind {
                Kind::DipSwitch => "Switch count",
                Kind::LedArray => "LED count",
                _ => "Bit width",
            };
            property_row(ui, caption, |ui| {
                let max = if draft.kind == Kind::Multiply { 32 } else { 64 };
                ui.add(
                    egui::DragValue::new(&mut draft.bits)
                        .range(1..=max)
                        .clamp_existing_to_range(false),
                );
            });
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
            property_row(ui, "Propagation steps", |ui| {
                ui.add(egui::DragValue::new(&mut draft.delay_cycles).range(1..=20));
            });
        }
        if draft.kind == Kind::DelayedBuffer {
            property_row(ui, "Delay", |ui| {
                ui.add(
                    egui::DragValue::new(&mut draft.delay_cycles)
                        .range(1..=MAX_DELAY_CYCLES)
                        .suffix(" cycles"),
                )
                .on_hover_text(
                    "A sample is output this many rising clock edges after it is taken.",
                );
            });
        }
        if draft.kind == Kind::BitExtend {
            property_row(ui, "Output bits", |ui| {
                ui.add(
                    egui::DragValue::new(&mut draft.output_bits)
                        .range(2..=64)
                        .clamp_existing_to_range(false),
                );
            });
            if draft.output_bits <= draft.bits {
                text(ui, "Output width must exceed input width.", 11.5, ORANGE);
            }
        }
        if draft.kind == Kind::Shift {
            property_row(ui, "Direction", |ui| {
                ui.selectable_value(&mut draft.shift_right, false, "Left");
                ui.selectable_value(&mut draft.shift_right, true, "Right");
            });
            property_row(ui, "Mode", |ui| {
                egui::ComboBox::from_id_salt("shift mode")
                    .selected_text(draft.shift_mode.name())
                    .show_ui(ui, |ui| {
                        for mode in ShiftMode::ALL {
                            ui.selectable_value(&mut draft.shift_mode, mode, mode.name());
                        }
                    });
            });
            ui.checkbox(&mut draft.signed, "Signed shift amount");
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
            property_row(ui, "Number format", |ui| {
                egui::ComboBox::from_id_salt("signal number format")
                    .selected_text(format.name())
                    .show_ui(ui, |ui| {
                        for choice in NumberFormat::ALL {
                            ui.selectable_value(&mut format, choice, choice.name());
                        }
                    });
            });
            if format != draft.number_format {
                draft.set_number_format(format);
            }
        }
        if draft.kind.writable_memory() {
            property_row(ui, "Address bits", |ui| {
                ui.add(egui::DragValue::new(&mut draft.address_bits).range(1..=MAX_ADDRESS_BITS));
            });
            text(
                ui,
                format!("{} words", 1_usize << draft.address_bits),
                11.5,
                MUTED,
            );
        }
        if draft.kind == Kind::TFlipFlop {
            ui.checkbox(&mut draft.with_enable, "Use T input");
        }
        if draft.kind.signed_arithmetic() {
            ui.checkbox(&mut draft.signed, "Signed (two’s complement)");
            if draft.kind == Kind::DigitalDivide && draft.signed {
                ui.checkbox(&mut draft.remainder_positive, "Nonnegative remainder");
            }
        }
        if draft.kind == Kind::CounterPreset {
            property_row(ui, "Maximum count", |ui| {
                ui.add(egui::DragValue::new(&mut draft.count_max).range(0..=i32::MAX as u32));
            });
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
            if ui.checkbox(&mut low, "Enable when select is low").changed() {
                draft.select_active_low = low;
            }
            ui.checkbox(&mut draft.invert_output, "Invert the output");
            ui.checkbox(&mut draft.flip_selector, "Select pin below");
        }
        if draft.supports_pin_layout() {
            property_row(ui, "Pin layout", |ui| {
                egui::ComboBox::from_id_salt("component pin layout")
                    .selected_text(draft.pin_layout.name())
                    .show_ui(ui, |ui| {
                        for layout in crate::circuit::PinLayout::ALL {
                            ui.selectable_value(&mut draft.pin_layout, layout, layout.name());
                        }
                    });
            });
        }
        if draft.kind == Kind::SdCard {
            property_row(ui, "Capacity", |ui| {
                ui.add(
                    egui::DragValue::new(&mut draft.sd_card.size_mib)
                        .range(1..=crate::sdcard::MAX_SIZE_MIB)
                        .suffix(" MiB"),
                );
            });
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
            if ui.checkbox(&mut blown, "Blown").changed() {
                draft.initial = u64::from(blown);
            }
        }
        if draft.kind == Kind::StartupReset {
            ui.checkbox(&mut draft.invert_output, "Active low");
        }
        if draft.kind.read_only_memory() {
            let (label, range) = if draft.kind == Kind::LookupTable {
                ("Number of inputs", 2..=20)
            } else {
                ("Address width", 1..=MAX_ADDRESS_BITS)
            };
            property_row(ui, label, |ui| {
                ui.add(egui::DragValue::new(&mut draft.address_bits).range(range));
            });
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
            property_row(ui, "Inputs", |ui| {
                ui.add(egui::DragValue::new(&mut draft.inputs).range(2..=62));
            });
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
            property_row(ui, label, |ui| {
                ui.add(egui::DragValue::new(&mut draft.selector_bits).range(1..=max));
            });
            if draft.kind != Kind::PinPriorityEncoder {
                ui.checkbox(&mut draft.flip_selector, "Selector on top");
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
            text(ui, name, 12.0, MUTED);
            let response =
                ui.add(egui::TextEdit::singleline(&mut fields.value).desired_width(f32::INFINITY));
            apply |= response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if draft.kind == Kind::Input {
                let mut inout = draft.bidirectional.unwrap_or(fields.inferred_inout);
                if ui
                    .checkbox(&mut inout, "Use as bidirectional pin (INOUT)")
                    .on_hover_text(
                        "When used in a subcircuit, this pin can read and drive the same wire.",
                    )
                    .changed()
                {
                    draft.bidirectional = Some(inout);
                    if inout {
                        draft.three_state = true;
                        draft.high_z = true;
                    }
                }
                if !inout {
                    ui.checkbox(&mut draft.three_state, "Allow high impedance (Z)");
                }
                ui.checkbox(&mut draft.high_z, "Start disconnected (Z)");
                if draft.can_float() && draft.bits == 1 {
                    ui.checkbox(&mut draft.avoid_active_low, "Skip low when cycling from Z");
                }
            } else if draft.kind == Kind::DipSwitch
                && ui
                    .checkbox(&mut draft.remember_dip, "Remember switch positions")
                    .on_hover_text(
                        "Use the current positions when resetting or after saving and reopening.",
                    )
                    .changed()
                && draft.remember_dip
                && let Signal::Bits(value, _) = self.sample.signals.source_value(index)
            {
                draft.initial = value;
                fields.value = format!("0x{value:X}");
            }
        }
        let pulse_clock = draft.kind == Kind::Clock
            && clock_controls(
                ui,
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
        if apply && let Some(value) = candidate {
            draft.label = fields.label.clone();
            draft.initial = value;
        }
        if save_speaker_audio && let Some(wav) = self.runtime.audio_monitor().recent_wav() {
            self.save_analysis_file(wav, "speaker audio", "WAV audio", "wav");
        }
        if draft != original {
            if draft.kind == Kind::Rectangle {
                self.edit_rectangle(index, draft);
            } else {
                self.edit(|circuit| circuit.set_node(index, draft));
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
            ui.horizontal(|ui| {
                text(ui, "Signal", 12.0, MUTED);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(original.format_signal(selected_value))
                                .monospace()
                                .color(signal_color(selected_value)),
                        )
                        .wrap()
                        .selectable(true),
                    );
                });
            });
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
            let tab = self.tabs[self.active_tab].id;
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
        if self.tabs[self.active_tab].id != viewer.tab || self.runtime.revision() != viewer.revision
        {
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
                    self.edit(|circuit| circuit.set_node(viewer.index, draft));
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
            ui.checkbox(&mut editor.enabled, "Use a chip package for this circuit");
            ui.add_space(5.0);
            if editor.enabled {
                ui.horizontal(|ui| {
                    ui.label("Total pins");
                    ui.add(
                        egui::DragValue::new(&mut editor.package.count)
                            .range(2..=MAX_PACKAGE_PINS)
                            .speed(2),
                    );
                    ui.add_space(12.0);
                    ui.label("Package width");
                    ui.add(
                        egui::DragValue::new(&mut editor.package.width)
                            .range(2..=100)
                            .suffix(" grid steps"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("Pin spacing");
                    ui.add(
                        egui::DragValue::new(&mut editor.package.spacing)
                            .range(1..=MAX_PIN_SPACING)
                            .suffix(" grid steps"),
                    )
                    .on_hover_text("Distance between neighboring pins along each row");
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
        panel_rows(ui, "live signal rows", count, 28.0, |ui, row| {
            let index = self.scene.signals[row];
            let node = &self.circuit.nodes[index];
            let signal = self.signal(index);
            let toggling = fast_clock(node, self.running);
            let tint = if toggling { MINT } else { signal_color(signal) };
            let clickable = matches!(node.kind, Kind::Input | Kind::DipSwitch)
                || node.kind == Kind::Clock && !node.realtime;
            let (rect, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
            let p = ui.painter();
            let fill = if response.hovered() { SURFACE } else { PANEL };
            p.rect_filled(rect, 5.0, fill);
            p.circle_filled(pos2(rect.left() + 8.0, rect.center().y), 3.0, tint);
            let name = node.display_label();
            let signal_text = if toggling {
                "Toggling".to_owned()
            } else {
                node.format_signal(signal)
            };
            let chip_width = (signal_text.len() as f32 * 7.0 + 14.0).clamp(21.0, 155.0);
            let caption = paint::one_line(
                p,
                name,
                FontId::proportional(13.0),
                TEXT,
                rect.width() - chip_width - 30.0,
            );
            p.galley(
                pos2(rect.left() + 20.0, rect.center().y - caption.size().y / 2.0),
                caption,
                TEXT,
            );
            chip(
                p,
                rect.right_center() - vec2(4.0 + chip_width / 2.0, 0.0),
                &signal_text,
                tint,
            );
            let tip = if clickable {
                "Change signal value"
            } else {
                "Select this component"
            };
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, format!("{name}: {tip}"))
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
        });
        if self.sample.signals.oscillating {
            text(ui, "The circuit is oscillating.", 12.0, ORANGE);
        }
    }
}

// The Inspector already scrolls as a whole. Reserve the full row area and
// only create widgets inside its clip so large lists keep one scrollbar.
pub(super) fn panel_rows(
    ui: &mut Ui,
    id: &'static str,
    count: usize,
    height: f32,
    mut draw: impl FnMut(&mut Ui, usize),
) {
    let spacing = ui.spacing().item_spacing.y;
    let step = height + spacing;
    let total = (count as f32 * step - spacing).max(0.0);
    let (block, _) = ui.allocate_exact_size(vec2(ui.available_width(), total), Sense::hover());
    let clip = ui.clip_rect().intersect(block);
    if clip.is_negative() || count == 0 {
        return;
    }
    let first = (((clip.top() - block.top()) / step).floor() as usize).min(count);
    let last = (((clip.bottom() - block.top()) / step).ceil() as usize).min(count);
    let bounds = Rect::from_min_max(
        pos2(block.left(), block.top() + first as f32 * step),
        pos2(block.right(), block.bottom()),
    );
    let mut rows = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(bounds));
    for index in first..last {
        rows.push_id(index, |ui| draw(ui, index));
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
        if ui
            .checkbox(&mut unpaced, "Maximum speed")
            .on_hover_text("Advance as fast as the simulator can settle each edge")
            .changed()
        {
            clock.frequency = if unpaced { i32::MAX as u32 } else { 1_000 };
        }
        if !unpaced {
            clock.frequency = clock_number(
                ui,
                identity,
                "Frequency",
                "Hz",
                clock.frequency,
                MAX_PACED_CLOCK_HZ,
            );
            clock.duty =
                clock_number(ui, identity, "High time", "%", u32::from(clock.duty), 99) as u8;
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

fn clock_number(
    ui: &mut Ui,
    (index, revision): (usize, u64),
    caption: &'static str,
    unit: &'static str,
    mut current: u32,
    max: u32,
) -> u32 {
    let id = ui.id().with((caption, index));
    let mut entry = ui
        .data_mut(|data| data.get_temp::<(u64, String)>(id))
        .filter(|(saved_revision, _)| *saved_revision == revision)
        .map_or_else(|| current.to_string(), |(_, entry)| entry);
    let invalid = settings_row(ui, caption, |ui| {
        let pending = entry
            .trim()
            .parse::<u32>()
            .ok()
            .is_some_and(|value| (1..=max).contains(&value) && value != current);
        let (field, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        let hint = if unit == "%" {
            "Percentage of each clock cycle spent high."
        } else {
            "Complete high-low cycles per second."
        };
        let unit_right = field.right() - 8.0;
        let action_right = unit_right - 25.0;
        let inner = Rect::from_min_max(
            field.min + vec2(8.0, 0.0),
            pos2(
                action_right - if pending { 38.0 } else { 0.0 },
                field.bottom(),
            ),
        );
        ui.painter().rect_filled(field, 5.0, BG);
        let response = ui.place(
            inner,
            egui::TextEdit::singleline(&mut entry)
                .id(id)
                .frame(Frame::NONE)
                .desired_width(inner.width())
                .min_size(inner.size())
                .vertical_align(Align::Center)
                .margin(Margin::ZERO)
                .font(FontId::monospace(12.0)),
        );
        ui.painter().rect_stroke(
            field,
            5.0,
            Stroke::new(
                1.0,
                if response.has_focus() {
                    MINT.gamma_multiply(0.5)
                } else {
                    BORDER
                },
            ),
            StrokeKind::Inside,
        );
        label(
            ui.painter(),
            pos2(unit_right, field.center().y),
            Align2::RIGHT_CENTER,
            unit,
            11.5,
            MUTED,
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::TextEdit,
                true,
                format!("{caption} ({unit})"),
            )
        });
        let response = response.on_hover_text(hint);
        let candidate = entry
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|&value| (1..=max).contains(&value));
        let enter = (response.has_focus() || response.lost_focus())
            && ui.input(|input| input.key_pressed(Key::Enter));
        let set = pending
            && ui
                .place(
                    Rect::from_min_max(
                        pos2(action_right - 35.0, field.top() + 2.0),
                        pos2(action_right, field.bottom() - 2.0),
                    ),
                    egui::Button::new(RichText::new("Set").size(11.0).color(MINT)).small(),
                )
                .on_hover_text("Apply the value. You can also press Return.")
                .clicked();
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
    text(ui, "Input groups", 12.0, MUTED);
    let input =
        ui.add(egui::TextEdit::singleline(&mut splitter.inputs).desired_width(f32::INFINITY));
    text(ui, "Output groups", 12.0, MUTED);
    let output =
        ui.add(egui::TextEdit::singleline(&mut splitter.outputs).desired_width(f32::INFINITY));
    let mut spacing_changed = false;
    property_row(ui, "Pin spacing", |ui| {
        spacing_changed = ui
            .add(egui::DragValue::new(&mut splitter.spacing).range(1..=20))
            .changed();
    });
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
