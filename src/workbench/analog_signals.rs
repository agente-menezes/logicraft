use super::*;

type NetMap = HashMap<Point, Option<usize>>;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum VoltageKey {
    Net(Option<usize>),
    Point(Point),
}

fn voltage_key(nets: Option<&NetMap>, point: Point) -> VoltageKey {
    nets.and_then(|nets| nets.get(&point))
        .map_or(VoltageKey::Point(point), |&net| VoltageKey::Net(net))
}

pub(super) fn same_signal(sample: Option<&Sample>, a: TraceTarget, b: TraceTarget) -> bool {
    if let (TraceTarget::Voltage(a), TraceTarget::Voltage(b)) = (a, b) {
        let nets = sample.map(|sample| sample.voltage_nodes.as_ref());
        voltage_key(nets, a) == voltage_key(nets, b)
    } else {
        a == b
    }
}

struct Entry {
    target: TraceTarget,
    label: String,
    search: String,
    priority: u8,
}

#[derive(Default)]
pub(in crate::workbench) struct SignalList {
    query: String,
    cache: Option<Catalog>,
}

struct Catalog {
    revision: u64,
    nets: Option<Arc<NetMap>>,
    entries: Arc<[Entry]>,
}

impl Catalog {
    fn new(revision: u64, nets: Option<Arc<NetMap>>, circuit: &Circuit) -> Self {
        let mut entries = Vec::new();
        let mut voltages = HashMap::new();
        for (index, node) in circuit.nodes.iter().enumerate() {
            let Kind::Analog(part) = node.kind else {
                continue;
            };
            let label = if node.label.trim().is_empty() {
                format!("{} {}", part.symbol(), index + 1)
            } else {
                node.label.trim().to_owned()
            };
            let priority = if !node.label.trim().is_empty() {
                2
            } else {
                u8::from(!part.is_standalone_source())
            };
            for (pin, point) in node.positioned_pins() {
                let target = TraceTarget::Voltage(point);
                let title = format!("{label} {}", pin.name);
                let search =
                    format!("{part_name} {title} voltage", part_name = part.name()).to_lowercase();
                let key = voltage_key(nets.as_deref(), point);
                match voltages.entry(key) {
                    std::collections::hash_map::Entry::Vacant(slot) => {
                        slot.insert(entries.len());
                        entries.push(Entry {
                            target,
                            label: title,
                            search,
                            priority,
                        });
                    }
                    std::collections::hash_map::Entry::Occupied(slot) => {
                        let entry = &mut entries[*slot.get()];
                        entry.search.push(' ');
                        entry.search.push_str(&search);
                        if priority > entry.priority {
                            entry.label = title;
                            entry.target = target;
                            entry.priority = priority;
                        }
                    }
                }
            }

            if let Some(direction) = part.current_direction() {
                entries.push(Entry {
                    target: TraceTarget::Current(index),
                    label: format!("{label} current"),
                    search: format!("{label} {} current {direction}", part.name()).to_lowercase(),
                    priority: 0,
                });
            }
            if part == AnalogPart::DifferentialProbe {
                let mut pins = node.positioned_pins();
                if let (Some((_, a)), Some((_, b))) = (pins.next(), pins.next()) {
                    entries.push(Entry {
                        target: TraceTarget::VoltageBetween(a, b),
                        label: format!("{label} A − B"),
                        search: format!("{label} differential voltage").to_lowercase(),
                        priority: 0,
                    });
                }
            }
        }

        for wire in &circuit.wires {
            let point = wire.0;
            let key = voltage_key(nets.as_deref(), point);
            if let std::collections::hash_map::Entry::Vacant(slot) = voltages.entry(key) {
                slot.insert(entries.len());
                let label = format!("Wire {}, {}", point.0, point.1);
                entries.push(Entry {
                    target: TraceTarget::Voltage(point),
                    search: format!("{label} voltage").to_lowercase(),
                    label,
                    priority: 0,
                });
            }
        }
        // Voltages first, with component currents in a separate section.
        entries.sort_by_key(|entry| matches!(entry.target, TraceTarget::Current(_)));
        Self {
            revision,
            nets,
            entries: entries.into(),
        }
    }

    fn matches(&self, revision: u64, nets: Option<&Arc<NetMap>>) -> bool {
        self.revision == revision
            && match (self.nets.as_ref(), nets) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }
}

impl Workbench {
    pub(in crate::workbench) fn show_analog_signals(&mut self) {
        self.panels.inspector = true;
        self.signals_tab = true;
    }

    pub(super) fn analog_signal_list(&mut self, ui: &mut Ui) {
        let revision = self.runtime.revision();
        let live = self.sample.analog.clone();
        let nets = live.as_ref().map(|sample| &sample.voltage_nodes);
        if !self
            .analog_signals
            .cache
            .as_ref()
            .is_some_and(|cache| cache.matches(revision, nets))
        {
            self.analog_signals.cache = Some(Catalog::new(revision, nets.cloned(), &self.circuit));
        }
        let entries = Arc::clone(&self.analog_signals.cache.as_ref().unwrap().entries);
        ui.add(
            egui::TextEdit::singleline(&mut self.analog_signals.query)
                .hint_text("Find a voltage or current")
                .desired_width(f32::INFINITY),
        );
        let plotted = live
            .as_ref()
            .map_or(0, |sample| sample.trace_channels.iter().flatten().count());
        text(
            ui,
            format!("{plotted} of {TRACE_CHANNELS} plotted"),
            11.5,
            MUTED,
        );
        if entries.is_empty() {
            text(
                ui,
                "Add components or wires to browse signals.",
                12.5,
                MUTED,
            );
            return;
        }
        let query = self.analog_signals.query.trim().to_lowercase();
        let filtered = entries.iter().filter(|entry| {
            query.is_empty()
                || query
                    .split_whitespace()
                    .all(|word| entry.search.contains(word))
        });
        let rows: Vec<_> = filtered.collect();
        if rows.is_empty() {
            text(ui, "No signals match your search.", 12.5, MUTED);
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt("analog signals")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let voltages =
                    rows.partition_point(|entry| !matches!(entry.target, TraceTarget::Current(_)));
                for (id, title, group) in [
                    ("analog voltages", "VOLTAGES", &rows[..voltages]),
                    ("analog currents", "CURRENTS", &rows[voltages..]),
                ] {
                    if group.is_empty() {
                        continue;
                    }
                    section(ui, title);
                    panel_rows(ui, id, group.len(), 25.0, |ui, row| {
                        let entry = group[row];
                        let response = self.measurement_row(
                            ui,
                            &entry.label,
                            live.as_ref()
                                .and_then(|sample| sample.measurement(entry.target)),
                            entry.target.unit(),
                            Some((entry.target, &entry.label)),
                        );
                        if response.hovered() || ui.rect_contains_pointer(response.rect) {
                            self.inspector_pin = match entry.target {
                                TraceTarget::Voltage(point)
                                | TraceTarget::VoltageBetween(point, _) => Some(point),
                                TraceTarget::Current(index) => {
                                    self.circuit.nodes.get(index).map(|node| node.pos)
                                }
                            };
                        }
                        response.on_hover_text(&entry.label);
                    });
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_can_plot_voltage_and_current_without_a_canvas_selection() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut circuit =
            Circuit::from_json(include_str!("../../examples/analog/pnp.logicraft")).unwrap();
        circuit.nodes[1].label = "Q1".into();
        editor.load(circuit, "PNP scope".into(), None);
        editor.set_analysis_mode(Some(Analysis::Timing));
        editor.panels.inspector = false;
        let render = |editor: &mut Workbench, scope, events| {
            let width = if scope { 780.0 } else { 244.0 };
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 600.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    if scope {
                        editor.scope_toolbar(ui);
                    } else {
                        editor.analog_inspector(ui);
                    }
                },
            );
            output.textures_delta.clear();
            output
        };
        let locate = |frame: &egui::FullOutput, caption: &str| {
            frame
                .shapes
                .iter()
                .find_map(|entry| match &entry.shape {
                    egui::Shape::Text(text) if text.galley.text() == caption => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing {caption}"))
        };
        let click = |editor: &mut Workbench, scope, pos| {
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            render(
                editor,
                scope,
                vec![egui::Event::PointerMoved(pos), button(true)],
            );
            render(editor, scope, vec![button(false)]);
        };
        render(&mut editor, true, Vec::new());
        let scope = render(&mut editor, true, Vec::new());
        click(&mut editor, true, locate(&scope, "Add signal…"));
        assert!(editor.panels.inspector && editor.signals_tab);
        assert!(editor.selected.is_none());

        render(&mut editor, false, Vec::new());
        let frame = render(&mut editor, false, Vec::new());
        locate(&frame, "VOLTAGES");
        locate(&frame, "CURRENTS");
        assert_eq!(
            editor
                .analog_signals
                .cache
                .as_ref()
                .unwrap()
                .entries
                .iter()
                .filter(|entry| matches!(entry.target, TraceTarget::Voltage(_)))
                .count(),
            3
        );
        let voltage = pos2(232.0, locate(&frame, "Q1 B").y);
        click(&mut editor, false, voltage);
        let live = editor.sample.analog.as_ref().unwrap();
        assert_eq!(
            live.trace_channels[0].as_ref().unwrap().target,
            TraceTarget::Voltage(Point(340, 220))
        );
        assert!(same_signal(
            Some(live),
            TraceTarget::Voltage(Point(260, 220)),
            TraceTarget::Voltage(Point(340, 220))
        ));
        let current = pos2(232.0, locate(&frame, "Q1 current").y);
        click(&mut editor, false, current);
        assert_eq!(
            editor.sample.analog.as_ref().unwrap().trace_channels[1]
                .as_ref()
                .unwrap()
                .target,
            TraceTarget::Current(1),
        );
        click(&mut editor, false, voltage);
        assert!(editor.sample.analog.as_ref().unwrap().trace_channels[0].is_none());
    }
}
