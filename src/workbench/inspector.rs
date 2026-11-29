//! The Inspector panel: its tabs, the dispatch on the selection, and the
//! pieces that the digital and analog Inspectors share.
use super::*;
use crate::ui::{
    Property, SignalMarker, SignalRow, SignalValue, hint, inspector_card, signal_list, warning,
};

#[path = "chip_inspector.rs"]
mod chip_inspector;
#[path = "clock_inspector.rs"]
mod clock_inspector;
#[path = "memory_inspector.rs"]
mod memory_inspector;
#[path = "node_inspector.rs"]
mod node_inspector;
#[path = "signal_inspector.rs"]
mod signal_inspector;

pub(super) use clock_inspector::{clock_controls, fast_clock, toggling_label};
#[cfg(test)]
pub(super) use node_inspector::{Row, actions, live_value_title};

/// Title of the section that holds the editable rows of a component.
pub(super) const PROPERTIES: &str = "PROPERTIES";
/// Title of the section that holds the live value of a digital selection.
pub(super) const LIVE_SIGNALS: &str = "LIVE SIGNALS";
/// Title of the section that holds the live readings of an analog selection.
pub(super) const LIVE_MEASUREMENTS: &str = "LIVE MEASUREMENTS";
pub(super) const SELECTED_WIRE: &str = "SELECTED WIRE";
pub(super) const DELETE_WIRE: &str = "Delete wire";
/// Title of the button that stores the text fields of a property card.
pub(super) const APPLY: &str = "Apply";
pub(super) const EMPTY_STATE: &str = "Select a component or wire to inspect it.";

/// Gap between two sections of the Inspector.
const SECTION_GAP: f32 = 9.0;

/// A section title with the gap that separates it from the section above.
pub(super) fn inspector_section(ui: &mut Ui, title: &str) {
    ui.add_space(SECTION_GAP);
    section(ui, title);
}

/// Icon, name, family and description of a component. `details` adds rows
/// below the description.
pub(super) fn node_header(
    ui: &mut Ui,
    kind: Kind,
    name: &str,
    family: &str,
    description: &str,
    details: impl FnOnce(&mut Ui),
) {
    box_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (tile, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
            ui.painter().rect_filled(tile, 7.0, MINT_BG);
            paint::component_icon(ui.painter(), tile.center(), kind, MINT);
            ui.add_space(2.0);
            ui.vertical(|ui| {
                ui.add(egui::Label::new(RichText::new(name).size(16.0).strong()).wrap());
                text(ui, family, 11.5, MUTED);
            });
        });
        ui.add_space(2.0);
        text(ui, description, 12.0, MUTED);
        details(ui);
    });
}

/// The family named under a component's name in its header.
pub(super) fn family(node: &Node) -> &'static str {
    let kind = node.kind;
    if matches!(kind, Kind::Analog(_)) {
        "Analog part"
    } else if node.module.as_ref().is_some_and(|module| module.built_in) {
        "74xx logic"
    } else if kind == Kind::Subcircuit {
        "Subcircuit"
    } else if kind.fan_in() {
        "Logic gate"
    } else if kind.source() {
        "Signal source"
    } else if kind.sink() {
        "Signal monitor"
    } else if kind.stores_data() {
        "Sequential logic"
    } else {
        "Component"
    }
}

/// The message of an Inspector with nothing selected.
pub(super) fn empty_state(ui: &mut Ui) {
    text(ui, EMPTY_STATE, 13.0, MUTED);
}

/// Whether the Inspector edits the stored value of `node` as text.
pub(super) fn has_value_field(node: &Node) -> bool {
    matches!(
        node.kind,
        Kind::Input | Kind::DipSwitch | Kind::Constant | Kind::Demux
    ) || node.kind.initial_storage_value()
}

impl PropertyDraft {
    fn new(circuit: &Circuit, index: usize) -> Self {
        let node = &circuit.nodes[index];
        Self {
            label: node.label.clone(),
            value: node.initial.to_string(),
            stored: (node.label.clone(), node.initial),
            splitter: node.splitter.as_deref().cloned(),
            rom_text: None,
            rom_error: None,
            inferred_inout: node.kind == Kind::Input
                && node.bidirectional.is_none()
                && node.high_z
                && node.three_state
                && crate::circuit::topology::bidirectional_ports(circuit).contains(&index),
        }
    }

    /// Refill a text field whose stored value changed outside the field.
    fn sync(&mut self, node: &Node) {
        if node.label != self.stored.0 {
            self.label.clone_from(&node.label);
            self.stored.0.clone_from(&node.label);
        }
        if node.initial != self.stored.1 {
            if number(&self.value) != Some(node.initial) {
                self.value = node.initial.to_string();
            }
            self.stored.1 = node.initial;
        }
    }

    /// The label row of a component. Returns whether Return was pressed in
    /// it.
    pub(super) fn label_row(&mut self, ui: &mut Ui, node: &Node) -> bool {
        let row = if node.kind == Kind::Tunnel {
            Property::inspector("Net name")
                .hover("Tunnels with the same name are connected.")
                .text(ui, &mut self.label, "Shared name")
        } else {
            Property::inspector("Label")
                .hover("Name shown on the canvas and in signal lists.")
                .text(ui, &mut self.label, "Optional")
        };
        entered(ui, &row)
    }

    /// The typed value of a component that has a value field. The inner
    /// `None` is text that is no number.
    fn typed_value(&self, node: &Node) -> Option<Option<u64>> {
        has_value_field(node).then(|| number(&self.value))
    }

    /// Whether every text field holds something that can be stored.
    fn valid(&self, node: &Node) -> bool {
        self.typed_value(node) != Some(None)
            && self
                .splitter
                .as_ref()
                .is_none_or(|splitter| splitter.ports.is_ok())
    }

    /// Whether a text field differs from what `node` stores.
    fn pending(&self, node: &Node) -> bool {
        self.label != node.label
            || self
                .typed_value(node)
                .is_some_and(|value| value != Some(node.initial))
            || self.splitter.as_ref() != node.splitter.as_deref()
    }

    /// The Apply button, shown while a text field differs from `node`.
    /// Returns whether it was clicked.
    pub(super) fn apply_row(&self, ui: &mut Ui, node: &Node) -> bool {
        if !self.pending(node) {
            return false;
        }
        ui.horizontal(|ui| {
            let apply = ui
                .add_enabled(self.valid(node), egui::Button::new(APPLY))
                .on_hover_text("Store the typed values. You can also press Return.")
                .clicked();
            if self.typed_value(node) == Some(None) {
                warning(ui, "Enter a valid number.");
            }
            apply
        })
        .inner
    }

    /// Copy the text fields into `draft`. Nothing is copied while one of
    /// them is invalid.
    pub(super) fn apply(&self, draft: &mut Node) {
        if !self.valid(draft) {
            return;
        }
        draft.label.clone_from(&self.label);
        if let Some(Some(value)) = self.typed_value(draft) {
            draft.initial = value;
        }
        if let Some(splitter) = &self.splitter {
            draft.splitter = Some(Box::new(splitter.clone()));
        }
    }
}

/// Whether Return ended the edit of a text field.
pub(super) fn entered(ui: &Ui, field: &Response) -> bool {
    field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter))
}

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
                if self.signals_tab {
                    self.signal_inspector(ui);
                    ui.add_space(10.0);
                    if ui.button("Open timing view").clicked() {
                        self.set_analysis(Analysis::Timing);
                    }
                    return;
                }
                match self.selected {
                    Some(Selected::Node(index)) => self.node_inspector(ui, index),
                    Some(Selected::Wire(index)) => self.wire_inspector(ui, index),
                    None if !self.region.is_empty() => self.region_inspector(ui),
                    None => {
                        empty_state(ui);
                        // The circuit's signals belong to the Signals tab.
                        // The Inspector lists them only while nothing is
                        // selected.
                        ui.add_space(SECTION_GAP);
                        self.signal_inspector(ui);
                    }
                }
            });
    }

    /// Take the text fields of the selected component, creating them on the
    /// first frame of a selection. The caller stores them back in
    /// `self.property` once the form is drawn.
    pub(super) fn take_property_draft(&mut self, index: usize) -> PropertyDraft {
        let mut fields = self
            .property
            .take()
            .unwrap_or_else(|| PropertyDraft::new(&self.circuit, index));
        fields.sync(&self.circuit.nodes[index]);
        fields
    }

    /// The Inspector of a selected wire in either domain and in a subcircuit
    /// view: end points, the delete action, then the live reading.
    pub(super) fn wire_inspector(&mut self, ui: &mut Ui, index: usize) {
        let wire = self.visible_circuit().wires[index];
        section(ui, SELECTED_WIRE);
        inspector_card(ui, |ui| {
            for (title, Point(x, y)) in [("From", wire.0), ("To", wire.1)] {
                Property::inspector(title).value(ui, &format!("{x}, {y}"), TEXT);
            }
        });
        if self.module_view().is_none() {
            ui.add_space(5.0);
            if ui.button(DELETE_WIRE).clicked() {
                self.delete();
                return;
            }
        }
        let point = wire.0;
        if self.circuit.analog.is_some() {
            inspector_section(ui, LIVE_MEASUREMENTS);
            signal_list(ui, |ui| {
                self.voltage_row(
                    ui,
                    "Voltage",
                    point,
                    &format!("Wire {},{}", point.0, point.1),
                );
            });
            return;
        }
        inspector_section(ui, LIVE_SIGNALS);
        let signal = self.visible_signal(point);
        signal_list(ui, |ui| {
            self.level_row(ui, "Signal", Some(point), signal, NumberFormat::Automatic);
        });
        let width = self
            .module_view()
            .is_none()
            .then(|| self.sample.signals.width_at(point))
            .flatten();
        if let Some(issue) = self.visible_issue(point) {
            warning(ui, issue);
        } else if let Some(width) = width {
            hint(
                ui,
                format!("{width} bit{}", if width == 1 { "" } else { "s" }),
            );
        }
    }

    /// One live digital value. Hovering the row marks `point` on the canvas.
    pub(super) fn level_row(
        &mut self,
        ui: &mut Ui,
        name: &str,
        point: Option<Point>,
        signal: Signal,
        format: NumberFormat,
    ) {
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
        if row.hovered() && point.is_some() {
            self.inspector_pin = point;
        }
        row.on_hover_text(format!("{name} · {value}"));
    }

    /// The read-only Inspector of a subcircuit view.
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
            warning(ui, "This instance is outside the simulated hierarchy.");
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                match self.selected {
                    Some(Selected::Node(index)) => {
                        let node = &view.module.circuit.nodes[index];
                        self.module_node_inspector(ui, index, node);
                    }
                    Some(Selected::Wire(index)) => self.wire_inspector(ui, index),
                    None if !self.region.is_empty() => self.region_inspector(ui),
                    None => empty_state(ui),
                }
                inspector_section(ui, "PUBLIC PINS");
                signal_list(ui, |ui| {
                    for port in &view.module.ports {
                        let node = &view.module.circuit.nodes[port.node];
                        let signal = self.visible_signal(node.pos);
                        self.level_row(ui, &port.name, Some(node.pos), signal, node.number_format);
                    }
                });
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: f32 = 215.0;

    /// Run two frames of `contents` and return the second, in which every
    /// layout has settled.
    fn render(
        ctx: &Context,
        editor: &mut Workbench,
        events: Vec<egui::Event>,
        contents: impl Fn(&mut Workbench, &mut Ui),
    ) -> egui::FullOutput {
        let frame = |editor: &mut Workbench, events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, 3000.0))),
                    events,
                    ..Default::default()
                },
                |ui| contents(editor, ui),
            );
            output.textures_delta.clear();
            output
        };
        frame(editor, events);
        frame(editor, Vec::new())
    }

    /// Every painted text with the centre of its bounds, from top to bottom.
    fn texts(output: &egui::FullOutput) -> Vec<(String, Pos2)> {
        let mut texts: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|entry| match &entry.shape {
                egui::Shape::Text(text) if !text.galley.text().is_empty() => Some((
                    text.galley.text().to_owned(),
                    text.visual_bounding_rect().center(),
                )),
                _ => None,
            })
            .collect();
        texts.sort_by(|left, right| left.1.y.total_cmp(&right.1.y));
        texts
    }

    fn height_of(texts: &[(String, Pos2)], title: &str) -> Option<f32> {
        texts
            .iter()
            .find(|(text, _)| text == title)
            .map(|(_, center)| center.y)
    }

    /// Role and label of every labelled control in the accessibility tree.
    fn controls(output: &egui::FullOutput) -> Vec<(String, egui::accesskit::Role)> {
        let update = output.platform_output.accesskit_update.as_ref().unwrap();
        update
            .nodes
            .iter()
            .filter_map(|(_, node)| Some((node.label()?.to_owned(), node.role())))
            .collect()
    }

    /// One component of every digital kind, and one 74xx chip.
    fn digital_nodes() -> Vec<Node> {
        let mut nodes: Vec<_> = crate::format::all_kinds()
            .filter(|kind| !matches!(kind, Kind::Analog(_)))
            .map(|kind| Node::new(kind, Point(0, 0), ""))
            .collect();
        let mut chip = Node::new(Kind::Subcircuit, Point(0, 0), "");
        chip.original_id = "7400.dig".into();
        chip.module = Some(chips::definition(chips::find(&chip.original_id).unwrap()));
        nodes.push(chip);
        nodes
    }

    fn editor_with(ctx: &Context, circuit: Circuit, selected: Selected) -> Workbench {
        let mut editor = Workbench::new(ctx, None, None);
        editor.load(circuit, "Inspector test".into(), None);
        editor.select(Some(selected));
        editor
    }

    #[test]
    fn every_digital_kind_shows_its_sections_and_rows_in_the_canonical_order() {
        // Titles of rows that several kinds share, in the order of the card.
        const SHARED: [&str; 8] = [
            "Label",
            "Bit width",
            "Address width",
            "Number format",
            "Initial value",
            "Light color",
            "Display as chip",
            "Pin layout",
        ];
        let ctx = Context::default();
        for node in digital_nodes() {
            let kind = node.kind;
            let mut circuit = Circuit::default();
            circuit.nodes.push(node.clone());
            let mut editor = editor_with(&ctx, circuit, Selected::Node(0));
            let output = render(&ctx, &mut editor, Vec::new(), |editor, ui| {
                editor.node_inspector(ui, 0)
            });
            assert_eq!(editor.circuit.nodes[0], node, "{kind:?} changed when shown");
            let texts = texts(&output);
            let at = |title: &str| height_of(&texts, title);

            let header = at(family(&node)).unwrap_or_else(|| panic!("{kind:?} has no header"));
            let properties = at(PROPERTIES).unwrap();
            assert!(header < properties, "{kind:?}");
            let rows: Vec<_> = SHARED.iter().filter_map(|title| at(title)).collect();
            assert!(rows.is_sorted(), "{kind:?} rows {rows:?}");
            let first = if kind == Kind::Tunnel {
                "Net name"
            } else {
                "Label"
            };
            assert!(properties < at(first).unwrap(), "{kind:?}");
            let card_end = rows.last().copied().unwrap_or(properties);

            let live = at(LIVE_SIGNALS);
            assert_eq!(
                live.is_some(),
                kind == Kind::Clock || node.module.is_some() || live_value_title(&node).is_some(),
                "{kind:?}"
            );
            for action in actions(&node, true, false) {
                let button =
                    at(action.title).unwrap_or_else(|| panic!("{kind:?} lacks {}", action.title));
                assert!(card_end < button, "{kind:?} {}", action.title);
                assert!(live.is_none_or(|live| button < live), "{kind:?}");
            }
            if let Some(live) = live {
                assert!(card_end < live, "{kind:?}");
                if node.module.is_some() {
                    assert!(live < at("SIGNAL").unwrap(), "{kind:?}");
                    continue;
                }
                // The live section is the last one: a row per pin, and one
                // more for a stored value.
                let rows = node.pins().len() as f32 + 1.0;
                let last = texts.last().unwrap().1.y;
                assert!(last - live < 13.0 + 27.0 * rows, "{kind:?} draws below its live values");
            }
        }
    }

    #[test]
    fn a_property_has_one_control_type_for_every_kind_that_has_it() {
        use egui::accesskit::Role;
        let ctx = Context::default();
        ctx.enable_accesskit();
        let mut seen: HashMap<String, (Role, Kind)> = HashMap::new();
        let mut kinds_with = HashMap::<&str, usize>::new();
        for node in digital_nodes() {
            let kind = node.kind;
            let mut circuit = Circuit::default();
            circuit.nodes.push(node);
            let mut editor = editor_with(&ctx, circuit, Selected::Node(0));
            let output = render(&ctx, &mut editor, Vec::new(), |editor, ui| {
                editor.node_inspector(ui, 0)
            });
            for (label, role) in controls(&output) {
                for title in ["Label", "Bit width", "Number format", "Display as chip"] {
                    if label == title {
                        *kinds_with.entry(title).or_default() += 1;
                    }
                }
                let (first_role, first_kind) = *seen.entry(label.clone()).or_insert((role, kind));
                assert_eq!(
                    role, first_role,
                    "{label} is a {role:?} for {kind:?} and a {first_role:?} for {first_kind:?}"
                );
            }
        }
        assert_eq!(seen["Label"].0, Role::TextInput);
        assert_eq!(seen["Bit width"].0, Role::SpinButton);
        assert_eq!(seen["Number format"].0, Role::ComboBox);
        assert_eq!(seen["Display as chip"].0, Role::CheckBox);
        assert_eq!(seen["High"].0, Role::RadioButton);
        for (title, count) in kinds_with {
            assert!(count > 4, "{title} was found for {count} kinds");
        }
    }

    #[test]
    fn rows_follow_one_order_and_apply_to_the_kinds_that_store_them() {
        let position = |row| Row::ORDER.iter().position(|&other| other == row).unwrap();
        assert_eq!(position(Row::Label), 0);
        assert!(position(Row::BitWidth) < position(Row::NumberFormat));
        assert!(position(Row::NumberFormat) < position(Row::Value));
        assert!(position(Row::Value) < position(Row::ChipView));
        assert!(position(Row::ChipView) < position(Row::PinLayout));
        for node in digital_nodes() {
            let has = |row: Row| row.applies(&node);
            assert!(has(Row::Label));
            assert_eq!(has(Row::BitWidth), node.kind.width_editable());
            assert_eq!(has(Row::NumberFormat), node.kind.number_format());
            assert_eq!(has(Row::Value), has_value_field(&node));
        }
    }

    #[test]
    fn a_value_changed_outside_its_field_leaves_nothing_to_apply() {
        let ctx = Context::default();
        let mut circuit = Circuit::default();
        circuit.nodes.push(Node::new(Kind::Fuse, Point(0, 0), "F1"));
        circuit.nodes.push(Node::new(Kind::Dff, Point(0, 200), ""));
        for index in 0..2 {
            let mut editor = editor_with(&ctx, circuit.clone(), Selected::Node(index));
            let show = |editor: &mut Workbench| {
                let output = render(&ctx, editor, Vec::new(), |editor, ui| {
                    editor.node_inspector(ui, index)
                });
                texts(&output)
            };
            assert_eq!(height_of(&show(&mut editor), APPLY), None);
            // The Blown switch and a remembered DIP position store the
            // value without the text field.
            let mut changed = editor.circuit.nodes[index].clone();
            changed.initial = 1;
            editor.edit_node(index, changed);
            let texts = show(&mut editor);
            assert_eq!(height_of(&texts, APPLY), None, "node {index}");
            assert_eq!(editor.circuit.nodes[index].initial, 1);
            assert_eq!(editor.property.as_ref().unwrap().value, "1");
        }
    }

    #[test]
    fn labels_are_typed_then_applied_once_in_both_domains() {
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let ctx = Context::default();
        let mut digital = Circuit::default();
        digital.nodes.push(Node::new(Kind::And, Point(0, 0), ""));
        let (mut analog, ..) = analog_ui::rc_example();
        analog.nodes[1].label.clear();
        for (circuit, index) in [(digital, 0), (analog, 1)] {
            let analog = circuit.analog.is_some();
            let mut editor = editor_with(&ctx, circuit, Selected::Node(index));
            let show = |editor: &mut Workbench, events| {
                let output = render(&ctx, editor, events, |editor, ui| editor.inspector(ui));
                texts(&output)
            };
            let field = show(&mut editor, Vec::new())
                .into_iter()
                .find(|(text, _)| text == "Optional")
                .unwrap()
                .1;
            let button = |pressed| egui::Event::PointerButton {
                pos: field,
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            show(
                &mut editor,
                vec![egui::Event::PointerMoved(field), button(true)],
            );
            show(&mut editor, vec![button(false)]);
            let texts = show(&mut editor, vec![egui::Event::Text("U7".into())]);
            assert!(height_of(&texts, APPLY).is_some(), "analog {analog}");
            assert_eq!(editor.circuit.nodes[index].label, "", "analog {analog}");
            let texts = show(&mut editor, vec![key(Key::Enter)]);
            assert_eq!(editor.circuit.nodes[index].label, "U7", "analog {analog}");
            assert_eq!(height_of(&texts, APPLY), None, "analog {analog}");
            editor.undo(false);
            assert_eq!(editor.circuit.nodes[index].label, "", "analog {analog}");
        }
    }

    #[test]
    fn headers_wires_and_the_empty_state_read_the_same_in_both_domains() {
        let ctx = Context::default();
        let mut digital = Circuit::default();
        digital.nodes.push(Node::new(Kind::And, Point(0, 0), ""));
        digital
            .wires
            .push(crate::circuit::Wire(Point(0, 0), Point(100, 0)));
        let (analog, ..) = analog_ui::rc_example();
        for circuit in [digital, analog] {
            let analog = circuit.analog.is_some();
            let live = if analog {
                LIVE_MEASUREMENTS
            } else {
                LIVE_SIGNALS
            };
            let node = circuit.nodes[0].clone();
            let show = |selected| {
                let mut editor = editor_with(&ctx, circuit.clone(), Selected::Node(0));
                editor.select(selected);
                let output = render(&ctx, &mut editor, Vec::new(), |editor, ui| {
                    editor.inspector(ui)
                });
                texts(&output)
            };

            let texts = show(Some(Selected::Node(0)));
            let order = [node.kind.name(), family(&node), PROPERTIES, "Label", live]
                .map(|title| height_of(&texts, title).unwrap_or_else(|| panic!("no {title}")));
            assert!(order.is_sorted(), "analog {analog}: {order:?}");

            let texts = show(Some(Selected::Wire(0)));
            let order = [SELECTED_WIRE, "From", "To", DELETE_WIRE, live]
                .map(|title| height_of(&texts, title).unwrap_or_else(|| panic!("no {title}")));
            assert!(order.is_sorted(), "analog {analog}: {order:?}");

            assert!(
                height_of(&show(None), EMPTY_STATE).is_some(),
                "analog {analog}"
            );
        }
    }

    #[test]
    fn a_subcircuit_view_shows_the_same_sections_without_edits() {
        let ctx = Context::default();
        let mut circuit = Circuit::default();
        circuit.nodes.push(digital_nodes().pop().unwrap());
        let mut editor = editor_with(&ctx, circuit, Selected::Node(0));
        editor.inspect_module_tab(0);
        let module = editor.module_view().unwrap().module.clone();
        let show = |editor: &mut Workbench, selected| {
            editor.select(selected);
            let output = render(&ctx, editor, Vec::new(), |editor, ui| {
                editor.module_inspector(ui)
            });
            texts(&output)
        };

        let node = &module.circuit.nodes[0];
        let texts = show(&mut editor, Some(Selected::Node(0)));
        let order = [family(node), LIVE_SIGNALS, "PUBLIC PINS"]
            .map(|title| height_of(&texts, title).unwrap_or_else(|| panic!("no {title}")));
        assert!(order.is_sorted(), "{order:?}");
        assert_eq!(height_of(&texts, PROPERTIES), None);

        assert!(!module.circuit.wires.is_empty());
        let texts = show(&mut editor, Some(Selected::Wire(0)));
        let order = [SELECTED_WIRE, "From", "To", LIVE_SIGNALS, "PUBLIC PINS"]
            .map(|title| height_of(&texts, title).unwrap_or_else(|| panic!("no {title}")));
        assert!(order.is_sorted(), "{order:?}");
        assert_eq!(height_of(&texts, DELETE_WIRE), None);

        assert!(height_of(&show(&mut editor, None), EMPTY_STATE).is_some());
    }
}
