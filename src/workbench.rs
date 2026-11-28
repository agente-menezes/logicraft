use crate::analog::{Part as AnalogPart, TraceTarget as AnalogTraceTarget, format_quantity};
use crate::audio::AudioStatus;
use crate::bus::Splitter;
use crate::chips;
use crate::circuit::{
    ButtonMode, Circuit, CircuitEdit, GRID, Kind, Node, NumberFormat, Point, RECTANGLE_SIZE,
    Signal, mask, number,
};
use crate::examples::Example;
use crate::keycapture;
use crate::keypad::KeypadMode;
use crate::package::Package;
use crate::paint::{
    self, BG, BLUE, BORDER, CanvasBackground, DIM, Icon, MINT, MINT_BG, MUTED, ORANGE, PANEL, RED,
    SURFACE, TEXT, TOP, View, icon, label, mono, signal_color,
};
use crate::rom::RomImage;
use crate::runtime::{
    Command, DEFAULT_DIGITAL_KERNEL, Runtime, SAMPLE_INTERVAL, SimulationFrame, TruthTask,
};
use crate::scene::{Scene, world_pos};
use crate::sim::{Kernel, SignalView, TruthTable};
use crate::snapshot;
use crate::subcircuit::{self, Module};
use crate::terminal::{self, KeyboardMode};
use crate::timing::{self, TimingView};
use crate::ui::{
    TabStrip, bar_button, bar_button_sized, card_frame, divider, focus_outline, icon_button,
    panel_frame, panel_rows, section, segments, settings_card, settings_window, text, visible_rows,
};
use eframe::egui::{
    self, Align, Align2, Color32, Context, FontId, Frame, Key, Layout, Margin, Painter,
    PointerButton, Pos2, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[path = "workbench/analysis.rs"]
mod analysis;
use analysis::{Analysis, csv_row};

#[path = "workbench/analog.rs"]
mod analog_ui;

#[path = "workbench/canvas.rs"]
mod canvas;
use canvas::{Gestures, MatrixTexture};

#[path = "workbench/document.rs"]
mod document;
use document::Action;

#[path = "workbench/example_browser.rs"]
mod example_browser;
#[path = "workbench/inspector.rs"]
mod inspector;
use inspector::{clock_controls, fast_clock, toggling_label};

#[path = "workbench/library.rs"]
mod library;

#[path = "workbench/memory.rs"]
mod memory;
#[path = "workbench/model_inspector.rs"]
mod model_inspector;
#[path = "workbench/region.rs"]
mod region;
use region::{Region, Transform};
#[path = "workbench/simulation_settings.rs"]
mod simulation_settings;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Select,
    Wire,
    Pan,
    Place(Kind),
}

#[derive(Clone, Copy)]
enum Selected {
    Node(usize),
    Wire(usize),
}

enum HeldControl {
    Button(usize),
    AnalogButton(usize),
    ToneKey(usize),
}

struct LiveInput {
    index: usize,
    value: String,
    focus: bool,
}

struct PropertyDraft {
    label: String,
    value: String,
    splitter: Option<Splitter>,
    rom_text: Option<String>,
    rom_error: Option<&'static str>,
    inferred_inout: bool,
}

struct ChipPort {
    index: usize,
    name: String,
    output: bool,
    bidirectional: bool,
    number: u16,
}

struct ChipEditor {
    enabled: bool,
    package: Package,
    ports: Vec<ChipPort>,
}

impl ChipEditor {
    fn new(circuit: &Circuit) -> Self {
        let (enabled, package) = circuit.chip_settings();
        let bidirectional = crate::sim::bidirectional_ports(circuit);
        let mut ports: Vec<_> = circuit
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| node.kind.public_port())
            .map(|(index, node)| ChipPort {
                index,
                name: node.label.trim().to_owned(),
                output: node.kind == Kind::Output,
                bidirectional: bidirectional.contains(&index),
                number: node.pin_number.unwrap_or(0),
            })
            .collect();
        ports.sort_by_key(|port| port.output);
        let (package, numbers) = package.assign(ports.iter().map(|port| Some(port.number)));
        for (port, number) in ports.iter_mut().zip(numbers) {
            port.number = number;
        }
        Self {
            enabled,
            package,
            ports,
        }
    }

    fn issue(&self) -> Option<&'static str> {
        if !self.enabled {
            return None;
        }
        if !self
            .ports
            .iter()
            .any(|port| port.output || port.bidirectional)
        {
            return Some(
                "Add a labeled output or bidirectional pin to use this circuit as a chip.",
            );
        }
        if self.ports.len() > 1024 {
            return Some("A subcircuit can have up to 1024 connected pins.");
        }
        let mut names = std::collections::HashSet::new();
        if self
            .ports
            .iter()
            .any(|port| port.name.is_empty() || !names.insert(&port.name))
        {
            return Some("Give each input, output, and clock a distinct label.");
        }
        if !self.package.count.is_multiple_of(2) {
            return Some("Use an even pin count for the two rows.");
        }
        let mut numbers = std::collections::HashSet::new();
        if self
            .ports
            .iter()
            .any(|port| port.number == 0 || port.number > self.package.count)
        {
            return Some("Pin numbers must fit within the package.");
        }
        if self.ports.iter().any(|port| !numbers.insert(port.number)) {
            return Some("Each signal needs its own pin number.");
        }
        None
    }
}

#[derive(Default)]
struct ComponentFinder {
    query: String,
    focus: bool,
}

impl ComponentFinder {
    fn matches(query: &str, node: &Node) -> bool {
        let description = format!("{} {}", node.label, node.name()).to_lowercase();
        query
            .split_whitespace()
            .all(|word| description.contains(word))
    }
}

#[derive(Clone)]
struct ModuleView {
    path: Vec<usize>,
    module: Arc<Module>,
    scene: Rc<Scene>,
}

#[derive(Clone)]
struct CanvasTab {
    id: usize,
    title: String,
    target: Option<ModuleView>,
    pan: Vec2,
    zoom: f32,
    fit: bool,
    selected: Option<Selected>,
    region: Region,
    analysis: Option<Analysis>,
}

impl CanvasTab {
    fn new(id: usize, title: impl Into<String>, target: Option<ModuleView>) -> Self {
        Self {
            id,
            title: title.into(),
            target,
            pan: Vec2::ZERO,
            zoom: 1.25,
            fit: true,
            selected: None,
            region: Region::default(),
            analysis: None,
        }
    }

    fn label(&self) -> &str {
        if self.title.trim().is_empty() {
            "Untitled view"
        } else {
            &self.title
        }
    }
}

#[derive(Clone, Copy)]
enum TabAction {
    Activate(usize),
    Duplicate(usize),
    Close(usize),
}

fn tab_widget(
    ui: &mut Ui,
    rect: Rect,
    tab: &mut CanvasTab,
    index: usize,
    active: bool,
) -> Option<TabAction> {
    let id = ui.id().with(tab.id);
    let closable = index != 0;
    let close = Rect::from_center_size(rect.right_center() - vec2(14.0, 0.0), vec2(22.0, 24.0));
    let main = if closable {
        Rect::from_min_max(rect.min, pos2(close.left(), rect.bottom()))
    } else {
        rect
    };
    let selected = ui.interact(main, id, Sense::click());
    let close_response = closable.then(|| ui.interact(close, id.with("close"), Sense::click()));
    let hot = selected.hovered()
        || selected.has_focus()
        || close_response
            .as_ref()
            .is_some_and(|response| response.hovered() || response.has_focus());
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
    let surface = rect.shrink2(vec2(1.5, 1.0));
    if active || hot {
        painter.rect_filled(surface, 5.0, if active { SURFACE } else { BG });
    }
    if active {
        painter.hline(
            (surface.left() + 7.0)..=(surface.right() - 7.0),
            surface.bottom() - 1.0,
            Stroke::new(2.0, MINT),
        );
    }
    let title = tab.label();
    let tint = if active { TEXT } else { MUTED };
    let layout = paint::one_line(
        &painter,
        title,
        FontId::proportional(12.5),
        tint,
        main.width() - 17.0,
    );
    painter.galley(
        Align2::LEFT_CENTER
            .anchor_size(rect.left_center() + vec2(10.0, 0.0), layout.size())
            .min,
        layout,
        tint,
    );
    selected.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, active, title)
    });
    focus_outline(&painter, surface.intersect(main), &selected);
    let mut action = selected.clicked().then_some(TabAction::Activate(index));
    if let Some(response) = close_response {
        if active || hot {
            if response.hovered() {
                painter.rect_filled(close.shrink(2.0), 4.0, BORDER);
            }
            let center = close.center();
            for diagonal in [vec2(3.0, 3.0), vec2(3.0, -3.0)] {
                painter.line_segment(
                    [center - diagonal, center + diagonal],
                    Stroke::new(1.3, MUTED),
                );
            }
        }
        focus_outline(&painter, close, &response);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Close view")
        });
        if response.on_hover_text("Close view").clicked() || selected.middle_clicked() {
            action = Some(TabAction::Close(index));
        }
    }
    // Only the tab under the pointer and the tab with an open menu need a popup.
    if hot || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&selected)) {
        selected.on_hover_text(title).context_menu(|ui| {
            ui.label("View name");
            ui.add(
                egui::TextEdit::singleline(&mut tab.title)
                    .id(id.with("title"))
                    .desired_width(150.0),
            );
            if ui.button("Duplicate view").clicked() {
                action = Some(TabAction::Duplicate(index));
                ui.close();
            }
            if closable && ui.button("Close view").clicked() {
                action = Some(TabAction::Close(index));
                ui.close();
            }
        });
    }
    action
}

struct WorkspacePanels {
    library: bool,
    inspector: bool,
    status: bool,
    map: bool,
    controls: bool,
    background: CanvasBackground,
}

impl Default for WorkspacePanels {
    fn default() -> Self {
        Self {
            library: true,
            inspector: true,
            status: true,
            map: true,
            controls: true,
            background: CanvasBackground::default(),
        }
    }
}

struct Snapshot {
    path: PathBuf,
    frames: u16,
    started: Instant,
}

pub struct Workbench {
    electron_display: analog_ui::ElectronDisplay,
    analog_flow_sampling: bool,
    circuit: Circuit,
    saved: Circuit,
    dirty_cache: Cell<Option<bool>>,
    runtime: Runtime,
    sample: Arc<SimulationFrame>,
    title: String,
    example: Option<Example>,
    path: Option<PathBuf>,
    running: bool,
    kernel: Kernel,
    tool: Tool,
    selected: Option<Selected>,
    region: Region,
    component_library: library::Panel,
    property: Option<PropertyDraft>,
    placing_module: Option<Arc<Module>>,
    placement_rotation: u8,
    wire_start: Option<Point>,
    wire_flip: bool,
    gestures: Gestures,
    canvas_bounds: Option<Rect>,
    pan: Vec2,
    zoom: f32,
    fit: bool,
    undo: Vec<CircuitEdit>,
    redo: Vec<CircuitEdit>,
    table: Option<Result<TruthTable, &'static str>>,
    truth_task: TruthTask,
    analysis: Option<Analysis>,
    timing_view: TimingView,
    analog_timing_view: timing::ScopeView<crate::analog::Sample>,
    scope_expanded: bool,
    signals_tab: bool,
    analog_signals: analog_ui::SignalList,
    inspector_pin: Option<Point>,
    conflict_cursor: Option<Point>,
    finder: Option<ComponentFinder>,
    tabs: Vec<CanvasTab>,
    active_tab: usize,
    next_view_id: usize,
    scene: Scene,
    matrix_textures: RefCell<HashMap<(usize, usize), MatrixTexture>>,
    keyboard_capture: Option<keycapture::Capture>,
    held_control: Option<HeldControl>,
    panels: WorkspacePanels,
    rate: SimulationRate,
    notice: Option<String>,
    /// Source format and report lines of the last import, while its dialog is open.
    import_report: Option<(&'static str, Vec<String>)>,
    pending: Option<Action>,
    example_browser: example_browser::Browser,
    live_input: Option<LiveInput>,
    memory_viewer: Option<memory::Viewer>,
    instruction_window: Option<(u64, String)>,
    chip_editor: Option<ChipEditor>,
    allow_close: bool,
    simulation_settings: simulation_settings::Panel,
    model_libraries: analog_ui::model_libraries::Panel,
    shot: Option<Snapshot>,
}

#[derive(Default)]
struct SimulationRate {
    baseline: Option<(f64, u64)>,
    hz: f64,
}

impl SimulationRate {
    const WINDOW: f64 = 2.0;

    fn observe(&mut self, now: f64, steps: u64) {
        let (start, initial) = *self.baseline.get_or_insert((now, steps));
        if steps < initial || now < start {
            *self = Self {
                baseline: Some((now, steps)),
                hz: 0.0,
            };
        } else if now - start >= Self::WINDOW {
            self.hz = (steps - initial) as f64 / (now - start);
            self.baseline = Some((now, steps));
        }
    }

    fn next_sample(&self, now: f64, steps: u64) -> Option<Duration> {
        let (start, initial) = self.baseline?;
        (self.hz > 0.0 || steps != initial)
            .then(|| Duration::from_secs_f64((start + Self::WINDOW - now).max(0.0)))
    }

    fn label(&self) -> String {
        format!("≈{}", format_quantity(self.hz, "Hz"))
    }
}

impl Workbench {
    pub fn new(ctx: &Context, screenshot: Option<PathBuf>, file: Option<PathBuf>) -> Self {
        configure(ctx);
        let example = Example::HalfAdder;
        let circuit = example.circuit();
        #[cfg(not(test))]
        let runtime = {
            let repaint = ctx.clone();
            Runtime::spawn(circuit.clone(), screenshot.is_none(), move || {
                repaint.request_repaint()
            })
        };
        #[cfg(test)]
        let runtime = Runtime::manual(circuit.clone());
        let sample = runtime.sample().unwrap_or_default();
        let scene = Scene::new(&circuit);
        let mut editor = Self {
            runtime,
            sample,
            saved: circuit.clone(),
            dirty_cache: Cell::new(Some(false)),
            circuit,
            title: example.title().into(),
            example: Some(example),
            path: None,
            running: true,
            kernel: DEFAULT_DIGITAL_KERNEL,
            tool: Tool::Select,
            selected: Some(Selected::Node(2)),
            region: Region::default(),
            component_library: library::Panel::default(),
            property: None,
            placing_module: None,
            placement_rotation: 0,
            wire_start: None,
            wire_flip: false,
            gestures: Gestures::default(),
            canvas_bounds: None,
            pan: Vec2::ZERO,
            zoom: 1.25,
            fit: true,
            undo: Vec::new(),
            redo: Vec::new(),
            table: None,
            truth_task: TruthTask::default(),
            analysis: None,
            timing_view: TimingView::default(),
            analog_timing_view: timing::ScopeView::default(),
            scope_expanded: false,
            signals_tab: false,
            analog_signals: analog_ui::SignalList::default(),
            inspector_pin: None,
            conflict_cursor: None,
            finder: None,
            tabs: vec![CanvasTab::new(1, "Circuit", None)],
            active_tab: 0,
            next_view_id: 2,
            scene,
            matrix_textures: RefCell::default(),
            keyboard_capture: None,
            held_control: None,
            electron_display: analog_ui::ElectronDisplay::default(),
            analog_flow_sampling: false,
            panels: WorkspacePanels::default(),
            rate: SimulationRate::default(),
            notice: None,
            import_report: None,
            pending: None,
            example_browser: example_browser::Browser::default(),
            live_input: None,
            memory_viewer: None,
            instruction_window: None,
            chip_editor: None,
            allow_close: false,
            simulation_settings: simulation_settings::Panel::default(),
            model_libraries: analog_ui::model_libraries::Panel::default(),
            shot: screenshot.map(|path| Snapshot {
                path,
                frames: 0,
                started: Instant::now(),
            }),
        };
        if let Some(file) = file {
            editor.open_path(file);
        }
        editor
    }

    fn edit(&mut self, action: impl FnOnce(&mut Circuit)) {
        self.edit_with_preview(None, action);
    }

    fn edit_with_preview(
        &mut self,
        preview: Option<Arc<SimulationFrame>>,
        action: impl FnOnce(&mut Circuit),
    ) {
        self.release_keyboard();
        self.release_control();
        let previous = self.circuit.clone();
        action(&mut self.circuit);
        if let Some(edit) = CircuitEdit::between(previous, &self.circuit) {
            self.reconcile_module_tabs(&edit);
            self.rebuild(true, preview);
            self.record_edit(edit);
        }
    }

    fn edit_rectangle(&mut self, index: usize, draft: Node) {
        let original = &self.circuit.nodes[index];
        if original == &draft {
            return;
        }
        let geometry_changed = original.pos != draft.pos
            || original.dimensions != draft.dimensions
            || original.label != draft.label;
        self.command(Command::UpdateRectangle(index, Box::new(draft.clone())));
        let previous = std::mem::replace(&mut self.circuit.nodes[index], draft);
        if geometry_changed {
            self.scene = Scene::new(&self.circuit);
        }
        self.record_edit(CircuitEdit::node(index, previous));
    }

    fn record_edit(&mut self, edit: CircuitEdit) {
        self.dirty_cache.set(None);
        self.undo.push(edit);
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn rebuild(&mut self, preserve: bool, preview: Option<Arc<SimulationFrame>>) {
        self.release_keyboard();
        self.release_control();
        self.matrix_textures.get_mut().clear();
        self.gestures = Gestures::default();
        self.electron_display.reset();
        self.scene = Scene::new(&self.circuit);
        self.sample = preview.unwrap_or_default();
        self.timing_view = TimingView::default();
        self.analog_timing_view = timing::ScopeView::default();
        self.command(Command::Replace {
            circuit: self.circuit.clone(),
            preserve,
        });
        self.conflict_cursor = None;
        self.rate = SimulationRate::default();
        self.table = None;
    }

    fn undo(&mut self, reverse: bool) {
        self.release_keyboard();
        self.release_control();
        let source = if reverse {
            &mut self.redo
        } else {
            &mut self.undo
        };
        if let Some(previous) = source.pop() {
            let before = previous.apply(&mut self.circuit);
            self.dirty_cache.set(None);
            self.reconcile_module_tabs(&before);
            let target = if reverse {
                &mut self.undo
            } else {
                &mut self.redo
            };
            target.push(before);
            self.select(None);
            self.wire_start = None;
            self.rebuild(false, None);
        }
    }

    fn select(&mut self, sel: Option<Selected>) {
        if !matches!((self.selected, sel), (Some(Selected::Node(a)), Some(Selected::Node(b))) if a == b)
        {
            self.property = None;
            self.gestures.cancel_resize();
        }
        self.selected = sel;
        self.region = Region::default();
        self.conflict_cursor = None;
    }

    fn module_view(&self) -> Option<&ModuleView> {
        self.tabs[self.active_tab].target.as_ref()
    }

    fn visible_circuit(&self) -> &Circuit {
        self.module_view()
            .map_or(&self.circuit, |view| &view.module.circuit)
    }

    fn visible_scene(&self) -> &Scene {
        self.module_view().map_or(&self.scene, |view| &view.scene)
    }

    fn view_scope(&self) -> Option<usize> {
        match self.module_view() {
            None => Some(0),
            Some(view) => self.sample.signals.scope(&view.path),
        }
    }

    fn visible_signal(&self, point: Point) -> Signal {
        self.view_scope().map_or(Signal::Unknown, |scope| {
            self.sample.signals.scoped_at(scope, point)
        })
    }

    fn visible_issue(&self, point: Point) -> Option<&'static str> {
        self.sample.signals.scoped_issue(self.view_scope()?, point)
    }

    fn update_analog_flow_sampling(&mut self, wire_hovered: bool) {
        let wanted =
            self.circuit.analog.is_some() && (wire_hovered || self.electron_display.enabled);
        if self.analog_flow_sampling != wanted {
            self.analog_flow_sampling = wanted;
            self.command(Command::ShowAnalogFlow(wanted));
        }
    }

    fn wire_tooltip(&self, ui: &mut Ui, wire: crate::circuit::Wire, view: &View, pointer: Pos2) {
        let point = wire.0;
        if self.circuit.analog.is_some() {
            use egui::{Label, TextWrapMode};
            let start = world_pos(wire.0);
            let end = world_pos(wire.1);
            let axis = end - start;
            let t = if axis.length_sq() > 0.0 {
                ((view.world(pointer) - start).dot(axis) / axis.length_sq()).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let target = start + axis * t;
            let coordinate = if axis.x.abs() >= axis.y.abs() {
                target.x
            } else {
                target.y
            };
            let voltage = self
                .sample
                .analog
                .as_ref()
                .and_then(|sample| sample.voltage(point))
                .map(|value| format_quantity(value, "V"));
            let current = self
                .sample
                .analog
                .as_ref()
                .and_then(|sample| sample.wire_current(wire, coordinate));
            let flow_note = if self.electron_display.enabled {
                match current {
                    Some(0.0) => Some("No current flows here."),
                    Some(value) if !crate::analog::wire_flow::moving(value) => {
                        Some("Current is too small to animate.")
                    }
                    None if voltage.is_some()
                        && self.analog_flow_sampling
                        && self.runtime.is_current(&self.sample) =>
                    {
                        Some("This segment has no unique current.")
                    }
                    _ => None,
                }
            } else {
                None
            };
            let current = current.map(|value| format_quantity(value.abs(), "A"));
            ui.add(
                Label::new(RichText::new("Analog Wire").strong()).wrap_mode(TextWrapMode::Extend),
            );
            for (name, value) in [("Voltage", voltage), ("Current", current)] {
                ui.add(
                    Label::new(format!(
                        "{name}  {}",
                        value.as_deref().unwrap_or("Unavailable")
                    ))
                    .wrap_mode(TextWrapMode::Extend),
                );
            }
            if let Some(note) = flow_note {
                ui.add(
                    Label::new(RichText::new(note).size(11.5).color(MUTED))
                        .wrap_mode(TextWrapMode::Extend),
                );
            }
            return;
        }
        let signals = &self.sample.signals;
        let Some(scope) = self
            .view_scope()
            .filter(|&scope| signals.scoped_net(scope, point).is_some())
        else {
            ui.strong("Wire · Width unavailable");
            text(ui, "No simulation data for this wire.", 12.0, MUTED);
            return;
        };
        let mut widths = signals.scoped_widths(scope, point);
        let first = widths.next();
        if let Some(second) = widths.next() {
            ui.strong("Wire · Width mismatch");
            let widths = first
                .into_iter()
                .chain([second])
                .chain(widths)
                .map(|width| width.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            text(
                ui,
                format!("Connected widths · {widths} bits"),
                12.0,
                ORANGE,
            );
        } else if let Some(width) = first {
            ui.strong(format!(
                "Wire · {width} {}",
                if width == 1 { "bit" } else { "bits" }
            ));
        } else {
            ui.strong("Wire · Width unknown");
            text(ui, "No connected pin specifies a width.", 12.0, MUTED);
        }
        let signal = signals.scoped_at(scope, point);
        match signal {
            Signal::Bits(value, 1) => {
                text(
                    ui,
                    if value == 1 { "High (1)" } else { "Low (0)" },
                    13.0,
                    signal_color(signal),
                );
            }
            Signal::Bits(_, _) => {
                let color = signal_color(signal);
                for (name, format) in [
                    ("Hex", NumberFormat::Hexadecimal),
                    ("Decimal", NumberFormat::Decimal),
                    ("Binary", NumberFormat::Binary),
                ] {
                    ui.horizontal(|ui| {
                        text(ui, name, 11.5, MUTED);
                        ui.add(
                            egui::Label::new(
                                RichText::new(signal.display_as(format))
                                    .size(12.0)
                                    .color(color)
                                    .monospace(),
                            )
                            .wrap(),
                        );
                    });
                }
            }
            Signal::PartialBus { .. } => text(ui, signal.display(), 13.0, signal_color(signal)),
            Signal::Z => text(ui, "High impedance (Z)", 13.0, signal_color(signal)),
            Signal::Unknown => text(ui, "Unknown (X)", 13.0, signal_color(signal)),
            Signal::Conflict => text(ui, "Conflicting signal", 13.0, signal_color(signal)),
        }
        if let Some(issue) = signals.scoped_issue(scope, point) {
            text(ui, issue, 12.0, ORANGE);
        }
    }

    fn save_tab(&mut self) {
        let tab = &mut self.tabs[self.active_tab];
        tab.pan = self.pan;
        tab.zoom = self.zoom;
        tab.fit = self.fit;
        tab.selected = self.selected;
        tab.region = self.region.clone();
        tab.analysis = self.analysis;
    }

    fn restore_tab(&mut self, index: usize) {
        self.active_tab = index;
        let tab = &self.tabs[index];
        self.pan = tab.pan;
        self.zoom = tab.zoom;
        self.fit = tab.fit;
        let (analysis, selected) = (tab.analysis, tab.selected);
        let region = tab.region.clone();
        self.set_analysis_mode(analysis);
        self.select(selected);
        self.region = region;
        self.canvas_bounds = None;
        self.property = None;
        self.change_tool(Tool::Select);
    }

    fn switch_tab(&mut self, target: usize) {
        if self.active_tab != target {
            self.save_tab();
            self.restore_tab(target);
        }
    }

    fn duplicate_tab(&mut self, source: usize) {
        self.save_tab();
        let mut tab = self.tabs[source].clone();
        tab.id = self.next_view_id;
        tab.title = if tab.target.is_none() {
            format!("View {}", tab.id)
        } else {
            format!("{} ({})", tab.title, tab.id)
        };
        self.next_view_id += 1;
        self.tabs.push(tab);
        self.restore_tab(self.tabs.len() - 1);
    }

    fn close_tab(&mut self, index: usize) {
        if index == 0 {
            return;
        }
        self.save_tab();
        self.tabs.remove(index);
        if self.active_tab == index {
            self.restore_tab(index - 1);
        } else if self.active_tab > index {
            self.active_tab -= 1;
        }
    }

    fn inspect_module_tab(&mut self, index: usize) {
        let Some(node) = self
            .visible_circuit()
            .nodes
            .get(index)
            .filter(|node| node.module_usable())
        else {
            return;
        };
        let mut path = self
            .module_view()
            .map_or_else(Vec::new, |view| view.path.clone());
        path.push(index);
        if let Some(existing) = self.tabs.iter().position(|tab| {
            tab.target
                .as_ref()
                .is_some_and(|target| target.path == path)
        }) {
            self.switch_tab(existing);
            return;
        }
        let module = node.module.as_ref().unwrap().clone();
        let scene = self
            .tabs
            .iter()
            .filter_map(|tab| tab.target.as_ref())
            .find(|target| Arc::ptr_eq(&target.module, &module))
            .map_or_else(
                || Rc::new(Scene::new(&module.circuit)),
                |target| Rc::clone(&target.scene),
            );
        let tab = CanvasTab::new(
            self.next_view_id,
            node.display_label(),
            Some(ModuleView {
                path,
                scene,
                module,
            }),
        );
        self.next_view_id += 1;
        self.save_tab();
        self.tabs.push(tab);
        self.restore_tab(self.tabs.len() - 1);
    }

    fn reconcile_module_tabs(&mut self, edit: &CircuitEdit) {
        let after = &self.circuit;
        let new = after.nodes.len();
        let (old, prefix, suffix) = edit.node_positions(new);
        let wires_changed = edit.changes_wires();
        let active_id = self.tabs[self.active_tab].id;
        // Drop deleted instances in a single pass, adjusting the paths of surviving siblings.
        self.tabs.retain_mut(|tab| {
            let Some(target) = &mut tab.target else {
                let invalid = match tab.selected {
                    Some(Selected::Node(_)) => old != new,
                    Some(Selected::Wire(_)) => wires_changed,
                    None => false,
                };
                if invalid {
                    tab.selected = None;
                }
                if old != new || wires_changed {
                    tab.region = Region::default();
                }
                return true;
            };
            let original = target.path[0];
            if original >= prefix {
                if original < old - suffix {
                    return false;
                }
                target.path[0] = new - (old - original);
            }
            let instance = target.path.iter().try_fold(after, |owner, &i| {
                owner
                    .nodes
                    .get(i)?
                    .module
                    .as_ref()
                    .map(|module| &module.circuit)
            });
            instance.is_some_and(|instance| std::ptr::eq(instance, &target.module.circuit))
        });
        if let Some(index) = self.tabs.iter().position(|tab| tab.id == active_id) {
            self.active_tab = index;
        } else {
            self.restore_tab(0);
        }
    }

    fn center_canvas(&mut self, point: Pos2) {
        self.fit = false;
        self.zoom = self.zoom.max(0.8);
        self.pan = -point.to_vec2() * self.zoom;
    }

    fn center_node(&mut self, index: usize) {
        let view = View {
            origin: Pos2::ZERO,
            zoom: 1.0,
        };
        let center = paint::node_rect(&view, &self.visible_circuit().nodes[index]).center();
        self.change_tool(Tool::Select);
        self.select(Some(Selected::Node(index)));
        self.signals_tab = false;
        self.center_canvas(center);
    }

    fn next_conflict(&mut self) {
        let points = self.sample.signals.visible_conflict_points();
        let Some(first) = points.first().copied() else {
            self.notice = Some("No conflicting connection is visible in this circuit.".into());
            return;
        };
        let point = self
            .conflict_cursor
            .and_then(|previous| {
                points
                    .iter()
                    .copied()
                    .find(|&point| (point.1, point.0) > (previous.1, previous.0))
            })
            .unwrap_or(first);
        let wire = self
            .circuit
            .wires
            .iter()
            .position(|wire| wire.0 == point || wire.1 == point);
        let selected = wire.map(Selected::Wire).or_else(|| {
            self.circuit
                .nodes
                .iter()
                .position(|node| {
                    node.pins()
                        .iter()
                        .any(|pin| node.transform(pin.offset) == point)
                })
                .map(Selected::Node)
        });
        self.change_tool(Tool::Select);
        self.select(selected);
        self.conflict_cursor = Some(point);
        self.center_canvas(pos2(point.0 as f32, point.1 as f32));
        self.notice = self.sample.signals.issue_at(point).map(str::to_owned);
    }

    fn highlighted_net(&self) -> Option<usize> {
        let point = self
            .inspector_pin
            .or_else(|| {
                self.conflict_cursor
                    .filter(|&point| self.sample.signals.issue_at(point).is_some())
            })
            .or_else(|| match self.selected {
                Some(Selected::Wire(index)) => self.circuit.wires.get(index).map(|wire| wire.0),
                _ => None,
            })?;
        self.sample.signals.scoped_net(self.view_scope()?, point)
    }

    fn open_finder(&mut self) {
        self.finder = Some(ComponentFinder {
            focus: true,
            ..Default::default()
        });
    }

    fn change_tool(&mut self, tool: Tool) {
        self.release_keyboard();
        self.release_control();
        self.tool = tool;
        self.placement_rotation = 0;
        if tool != Tool::Place(Kind::Subcircuit) {
            self.placing_module = None;
        }
        self.wire_start = None;
        self.gestures = Gestures::default();
        self.notice = None;
    }

    fn delete(&mut self) {
        self.sample_simulation();
        if !self.region.is_empty() {
            let region = std::mem::take(&mut self.region);
            self.edit(|circuit| region.remove(circuit));
            return;
        }
        match self.selected.take() {
            Some(Selected::Node(i)) => {
                let timing_column = self.scene.timing.binary_search(&i).ok();
                let preview = self.circuit.analog.is_none().then(|| {
                    Arc::new(
                        self.sample
                            .without_node(i, self.circuit.nodes.len(), timing_column),
                    )
                });
                self.edit_with_preview(preview, |c| {
                    c.nodes.remove(i);
                });
            }
            Some(Selected::Wire(i)) => {
                self.edit_with_preview(Some(Arc::clone(&self.sample)), |c| {
                    c.wires.remove(i);
                })
            }
            None => {}
        }
        self.property = None;
    }

    fn rotate(&mut self, reverse: bool) {
        let turns = if reverse { 3 } else { 1 };
        if matches!(self.tool, Tool::Place(_)) {
            self.placement_rotation = (self.placement_rotation + turns) % 4;
        } else if let Some(Selected::Node(i)) = self.selected {
            self.edit(|c| {
                let node = &c.nodes[i];
                c.move_node(i, node.pos, (node.rotation + turns) % 4);
            });
        } else if self.has_selection() {
            let pivot = paint::snap_offset(self.selection().bounds(&self.scene).center().to_vec2());
            self.transform_region(Transform::Rotate { pivot, turns });
        }
    }

    fn signal(&self, index: usize) -> Signal {
        self.sample
            .signals
            .read_node(index, &self.circuit.nodes[index])
    }
    fn sample_simulation(&mut self) {
        if let Some(sample) = self.runtime.sample() {
            self.sample = sample;
        }
    }

    fn command(&mut self, command: Command) {
        self.runtime.send(command);
        #[cfg(test)]
        self.sample_simulation();
    }

    fn release_control(&mut self) {
        match self.held_control.take() {
            Some(HeldControl::Button(index))
                if self
                    .circuit
                    .nodes
                    .get(index)
                    .is_some_and(|node| node.button.mode == ButtonMode::Hold) =>
            {
                self.command(Command::ButtonPressed(index, false));
            }
            Some(HeldControl::AnalogButton(index)) => {
                self.command(Command::AnalogSwitchPressed(index, false))
            }
            Some(HeldControl::ToneKey(index)) => self.command(Command::KeypadTone(index, None)),
            _ => {}
        }
    }

    fn send_keys(&mut self, index: usize, output: keycapture::Output) {
        if !output.bytes.is_empty() {
            self.command(Command::PeripheralBytes(index, output.bytes));
        }
        if let Some(mask) = output.matrix {
            self.command(Command::SetInput(index, Signal::Bits(mask, 64)));
        }
    }

    fn release_keyboard(&mut self) {
        if let Some(capture) = self.keyboard_capture.take() {
            let index = capture.index;
            self.send_keys(index, capture.release());
        }
    }

    fn keyboard_input(&mut self, ctx: &Context) -> bool {
        let Some(capture) = &mut self.keyboard_capture else {
            return false;
        };
        let escaped = ctx.input_mut(|input| input.consume_key(egui::Modifiers::SHIFT, Key::Escape));
        if escaped
            || ctx.input(|input| {
                !input.focused
                    || input.pointer.any_pressed()
                        && input
                            .pointer
                            .interact_pos()
                            .is_some_and(|pos| !capture.bounds.contains(pos))
            })
        {
            self.release_keyboard();
            return escaped;
        }
        let index = capture.index;
        let output = ctx.input_mut(|input| {
            let mut events = Vec::new();
            input.events.retain(|event| {
                if matches!(
                    event,
                    egui::Event::Key { .. }
                        | egui::Event::Text(_)
                        | egui::Event::Paste(_)
                        | egui::Event::Copy
                        | egui::Event::Cut
                        | egui::Event::ModifiersChanged(_)
                ) {
                    events.push(event.clone());
                    false
                } else {
                    true
                }
            });
            capture.handle(&events, input.modifiers)
        });
        self.send_keys(index, output);
        true
    }

    fn activate_source(&mut self, index: usize) {
        let node = &self.circuit.nodes[index];
        let signal = self.sample.signals.source_value(index);
        if node.kind == Kind::DipSwitch || node.kind == Kind::Input && node.bits > 1 {
            let value = match signal {
                Signal::Bits(_, _) => node.format_signal(signal),
                _ => "0".into(),
            };
            self.live_input = Some(LiveInput {
                index,
                value,
                focus: true,
            });
        } else {
            self.command(Command::ToggleInput(index));
        }
    }

    fn set_live_input(&mut self, index: usize, signal: Signal) {
        let node = &mut self.circuit.nodes[index];
        if node.kind == Kind::DipSwitch
            && node.remember_dip
            && let Signal::Bits(value, _) = signal
            && value != node.initial
        {
            let previous = node.clone();
            node.initial = value;
            if matches!(self.selected, Some(Selected::Node(selected)) if selected == index)
                && let Some(fields) = &mut self.property
            {
                fields.value = format!("0x{value:X}");
            }
            self.record_edit(CircuitEdit::node(index, previous));
        }
        self.command(Command::SetInput(index, signal));
    }

    fn step(&mut self) {
        self.running = false;
        self.rate = SimulationRate::default();
        self.command(Command::Step);
    }

    fn pulse_clock(&mut self, index: usize) {
        self.command(Command::Pulse(index));
    }

    fn pulse_clock_shortcut(&mut self) {
        if let Some(Selected::Node(index)) = self.selected
            && self.circuit.nodes[index].kind == Kind::Clock
        {
            self.pulse_clock(index);
            return;
        }
        let mut clocks = self
            .circuit
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(index, node)| (node.kind == Kind::Clock).then_some(index));
        match (clocks.next(), clocks.next()) {
            (Some(index), None) => self.pulse_clock(index),
            (Some(_), Some(_)) => self.notice = Some("Select a clock to pulse it with C.".into()),
            _ => {}
        }
    }

    fn toggle_run(&mut self) {
        self.running = !self.running;
        self.rate = SimulationRate::default();
        self.command(Command::Run(self.running));
    }

    #[cfg(test)]
    fn advance_clocks(&mut self, now: f64) -> Option<f64> {
        let delay = self.runtime.advance(now);
        self.sample_simulation();
        delay
    }

    fn shortcuts(&mut self, ctx: &Context) {
        if self.pending.is_some()
            || self.live_input.is_some()
            || self.chip_editor.is_some()
            || self.finder.is_some()
            || self.import_report.is_some()
        {
            return;
        }
        let modifiers = ctx.input(|i| i.modifiers);
        let on = |key| ctx.input_mut(|i| i.consume_key(modifiers, key));
        let command = modifiers.command;
        let shift = modifiers.shift;
        if modifiers.alt || (modifiers.ctrl && !command) {
            return;
        }
        if command && !shift && on(Key::F) {
            self.open_finder();
            return;
        }
        if command && !ctx.text_edit_focused() {
            if on(Key::T) {
                self.duplicate_tab(self.active_tab);
                return;
            }
            if on(Key::W) && self.active_tab != 0 {
                self.close_tab(self.active_tab);
                return;
            }
        }
        if command && on(Key::S) {
            self.save(shift);
        }
        if command && on(Key::O) {
            self.action(Action::Open, ctx);
        }
        if command && on(Key::N) {
            self.action(
                if self.circuit.analog.is_some() {
                    Action::NewAnalog
                } else {
                    Action::New
                },
                ctx,
            );
        }
        if ctx.text_edit_focused() {
            return;
        }
        let editable = self.module_view().is_none();
        let clipboard = ctx.input(|i| {
            i.events.iter().find_map(|event| match event {
                egui::Event::Copy => Some(egui::Event::Copy),
                egui::Event::Cut if editable => Some(egui::Event::Cut),
                egui::Event::Paste(text)
                    if editable
                        && text.len() as u64
                            <= crate::format::MAX_FILE_BYTES
                                + region::CLIPBOARD_PREFIX.len() as u64
                        && text.starts_with(region::CLIPBOARD_PREFIX) =>
                {
                    Some(egui::Event::Paste(text.clone()))
                }
                _ => None,
            })
        });
        match clipboard {
            Some(egui::Event::Copy) => {
                self.copy_selection(ctx);
            }
            Some(egui::Event::Cut) => {
                if self.copy_selection(ctx) {
                    self.delete();
                }
            }
            Some(egui::Event::Paste(text)) => self.paste_selection(ctx, &text),
            _ => {}
        }
        if command {
            if on(Key::A) {
                self.select_region(Region::all(self.visible_circuit()));
            }
            if on(Key::Plus) || on(Key::Equals) {
                self.zoom_centered(1.2);
            } else if on(Key::Minus) {
                self.zoom_centered(1.0 / 1.2);
            }
            if !editable {
                return;
            }
            if on(Key::Z) {
                self.undo(shift);
            }
            if on(Key::Y) {
                self.undo(true);
            }
            if on(Key::D) {
                self.duplicate_selection();
            }
            return;
        }
        if editable && self.has_selection() && self.tool == Tool::Select {
            let distance = if shift { GRID * 5 } else { GRID };
            let delta = [
                (Key::ArrowLeft, Point(-distance, 0)),
                (Key::ArrowRight, Point(distance, 0)),
                (Key::ArrowUp, Point(0, -distance)),
                (Key::ArrowDown, Point(0, distance)),
            ]
            .into_iter()
            .find_map(|(key, delta)| on(key).then_some(delta));
            if let Some(delta) = delta {
                if let Some(Selected::Node(index)) = self.selected {
                    self.edit(|circuit| {
                        let node = &circuit.nodes[index];
                        circuit.move_node(index, node.pos + delta, node.rotation);
                    });
                } else {
                    self.transform_region(Transform::Translate(delta));
                }
            }
        }
        if shift {
            if editable && on(Key::R) {
                self.rotate(true);
            }
            return;
        }
        if on(Key::Escape) {
            self.change_tool(Tool::Select);
            self.select(None);
        }
        if on(Key::V) {
            self.change_tool(Tool::Select);
        }
        if editable && on(Key::W) {
            self.change_tool(Tool::Wire);
        }
        if on(Key::H) {
            self.change_tool(Tool::Pan);
        }
        if editable && on(Key::F) {
            self.wire_flip = !self.wire_flip;
        }
        if editable && on(Key::R) {
            self.rotate(false);
        }
        if editable && (on(Key::Delete) || on(Key::Backspace)) {
            self.delete();
        }
        if editable && on(Key::C) {
            self.pulse_clock_shortcut();
        }
        if editable && on(Key::F6) {
            self.set_analysis(Analysis::Timing);
        }
        if editable && self.circuit.analog.is_none() && on(Key::F9) {
            self.set_analysis(Analysis::Truth);
        }
        if on(Key::Space) {
            self.toggle_run();
        }
        if on(Key::Period) {
            self.step();
        }
        if on(Key::Num0) {
            self.fit = true;
        }
    }

    fn finish_snapshot(&mut self, ctx: &Context, result: Result<(), String>) {
        if let Err(error) = result {
            eprintln!("Could not save screenshot: {error}");
            std::process::exit(1);
        }
        self.allow_close = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn snapshot_offscreen(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let Some(shot) = self.shot.take() else {
            return;
        };
        let capture = Context::default();
        configure(&capture);
        let (size, scale, time) = ctx.input(|input| {
            let size = input.viewport_rect().size();
            let size =
                if size.x >= 100.0 && size.y >= 100.0 && size.x < 10_000.0 && size.y < 10_000.0 {
                    size
                } else {
                    Vec2::from(snapshot::WINDOW_SIZE)
                };
            (
                size,
                input.viewport().native_pixels_per_point.unwrap_or(1.0),
                input.time,
            )
        });
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            time: Some(time),
            ..Default::default()
        };
        raw.viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(scale);
        let output = capture.run_ui(raw, |ui| self.draw(ui));
        let result = frame
            .wgpu_render_state()
            .ok_or_else(|| "The graphics device is unavailable".to_owned())
            .and_then(|state| snapshot::render(state, &capture, output, size, &shot.path));
        self.finish_snapshot(ctx, result);
    }

    fn capture_frame(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let Some(shot) = &mut self.shot else {
            return;
        };
        shot.frames += 1;
        let image = ctx.input(|input| {
            input.events.iter().find_map(|event| {
                if let egui::Event::Screenshot { image, .. } = event {
                    Some(Arc::clone(image))
                } else {
                    None
                }
            })
        });
        if let Some(image) = image {
            let result = snapshot::write(&shot.path, &image);
            self.shot = None;
            self.finish_snapshot(ctx, result);
        } else if shot.frames == 120 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        } else if shot.frames >= 150 {
            // An occluded Metal window can refuse drawable textures. Capture
            // the same egui view with wgpu even when the surface is unavailable.
            self.snapshot_offscreen(ctx, frame);
        }
    }
}

impl eframe::App for Workbench {
    fn logic(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        if let Some(shot) = &self.shot {
            if shot.started.elapsed() >= Duration::from_secs(5) {
                self.snapshot_offscreen(ctx, frame);
            } else {
                ctx.request_repaint_after(Duration::from_millis(16));
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        self.draw(ui);
        self.model_libraries.show(ui.ctx());
        self.capture_frame(ui.ctx(), frame);
    }
}

impl Workbench {
    fn view_tabs(&mut self, ui: &mut Ui) {
        const TAB_HEIGHT: f32 = 30.0;
        let mut action = None;
        Frame::NONE
            .fill(TOP)
            .inner_margin(Margin::symmetric(8, 3))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    const ADD_AND_OPTIONS_SPACE: f32 = 126.0;
                    const MORE_WIDTH: f32 = 30.0;
                    let fit = TabStrip::fit(
                        self.tabs.len(),
                        self.active_tab,
                        ui.available_width() - ADD_AND_OPTIONS_SPACE,
                        MORE_WIDTH + ui.spacing().item_spacing.x,
                    );
                    let (strip, _) = ui.allocate_exact_size(
                        vec2(fit.width * fit.visible as f32, TAB_HEIGHT),
                        Sense::hover(),
                    );
                    for slot in 0..fit.visible {
                        let index = fit.visible_index(slot);
                        let rect = Rect::from_min_size(
                            strip.min + vec2(slot as f32 * fit.width, 0.0),
                            vec2(fit.width, TAB_HEIGHT),
                        );
                        if let Some(pressed) = tab_widget(
                            ui,
                            rect,
                            &mut self.tabs[index],
                            index,
                            self.active_tab == index,
                        ) {
                            action = Some(pressed);
                        }
                    }

                    if bar_button(
                        ui,
                        Icon::Plus,
                        "",
                        28.0,
                        false,
                        true,
                        "New view from this tab",
                    )
                    .clicked()
                    {
                        action = Some(TabAction::Duplicate(self.active_tab));
                    }
                    if fit.hidden > 0 {
                        let more =
                            bar_button(ui, Icon::More, "", MORE_WIDTH, false, true, "More views");
                        egui::Popup::menu(&more).show(|ui| {
                            ui.set_min_width(180.0);
                            ui.label(RichText::new("More views").strong());
                            egui::ScrollArea::vertical().max_height(288.0).show_rows(
                                ui,
                                23.0,
                                fit.hidden,
                                |ui, rows| {
                                    for row in rows {
                                        let index = fit.hidden_index(row);
                                        if ui
                                            .add_sized(
                                                [180.0, 23.0],
                                                egui::Button::new(self.tabs[index].label())
                                                    .truncate(),
                                            )
                                            .clicked()
                                        {
                                            action = Some(TabAction::Activate(index));
                                            ui.close();
                                        }
                                    }
                                },
                            );
                        });
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.menu_button("View options", |ui| {
                            ui.checkbox(&mut self.panels.library, "Component library");
                            ui.checkbox(&mut self.panels.inspector, "Inspector");
                            ui.checkbox(&mut self.panels.status, "Status bar");
                            ui.checkbox(&mut self.panels.map, "Navigation map");
                            ui.checkbox(&mut self.panels.controls, "Canvas controls");
                            ui.separator();
                            if self.circuit.analog.is_some() {
                                self.analog_signal_display(ui);
                                ui.separator();
                            }
                            ui.label(RichText::new("Canvas background").strong());
                            for (background, name) in CanvasBackground::OPTIONS {
                                if ui
                                    .radio_value(&mut self.panels.background, background, name)
                                    .changed()
                                {
                                    ui.close();
                                }
                            }
                            ui.separator();
                            ui.menu_button("Keyboard shortcuts", shortcut_menu);
                        });
                    });
                });
            });
        if let Some(action) = action {
            match action {
                TabAction::Activate(index) => self.switch_tab(index),
                TabAction::Duplicate(index) => self.duplicate_tab(index),
                TabAction::Close(index) => self.close_tab(index),
            }
            ui.ctx().request_repaint();
        }
    }

    fn draw(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if self.held_control.is_some() && !ctx.input(|input| input.focused) {
            self.release_control();
        }
        if !self.allow_close && ctx.input(|i| i.viewport().close_requested()) && self.dirty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.pending = Some(Action::Quit);
        }
        if !self.keyboard_input(&ctx) {
            self.shortcuts(&ctx);
        }
        let now = ctx.input(|input| input.time);
        #[cfg(test)]
        self.advance_clocks(now);
        self.sample_simulation();
        let animate_electrons = self
            .sample
            .analog
            .as_ref()
            .is_some_and(|sample| self.electron_display.advance(sample, now, self.running));
        if self.running {
            self.rate.observe(now, self.sample.updates);
        }
        egui::Panel::top("toolbar")
            .exact_size(TOOLBAR_HEIGHT)
            .resizable(false)
            .frame(panel_frame(TOP, 13, 0))
            .show(ui, |ui| self.toolbar(ui));
        if self.panels.status {
            egui::Panel::bottom("status")
                .exact_size(32.0)
                .resizable(false)
                .frame(panel_frame(TOP, 17, 0))
                .show(ui, |ui| {
                    self.status(ui);
                    ui.interact(
                        ui.max_rect(),
                        ui.id().with("status options"),
                        Sense::click(),
                    )
                    .context_menu(|ui| {
                        if ui.button("Hide status bar").clicked() {
                            self.panels.status = false;
                            ui.close();
                        }
                    });
                });
        }
        let left = if ui.available_width() < 1100.0 {
            212.0
        } else {
            238.0
        };
        let right = if ui.available_width() < 1100.0 {
            245.0
        } else {
            276.0
        };
        if self.panels.library && self.module_view().is_none() {
            egui::Panel::left("library")
                .exact_size(left)
                .resizable(false)
                .frame(panel_frame(PANEL, 15, 16))
                .show(ui, |ui| self.library(ui));
        }
        self.inspector_pin = None;
        if self.panels.inspector {
            egui::Panel::right("inspector")
                .exact_size(right)
                .resizable(false)
                .frame(panel_frame(PANEL, 16, 15))
                .show(ui, |ui| {
                    if self.module_view().is_some() {
                        self.module_inspector(ui);
                    } else {
                        self.inspector(ui);
                    }
                });
        }
        if self.analysis == Some(Analysis::Timing) {
            self.scope_panel(ui);
        } else if self.analysis == Some(Analysis::Truth) && self.module_view().is_none() {
            egui::Panel::bottom("analysis")
                .default_size(235.0)
                .min_size(160.0)
                .max_size(355.0)
                .frame(panel_frame(PANEL, 16, 12))
                .show(ui, |ui| self.truth_panel(ui));
        }
        egui::CentralPanel::default()
            .frame(Frame::NONE)
            .show(ui, |ui| {
                self.view_tabs(ui);
                self.canvas(ui);
            });
        self.save_changes_dialog(&ctx);
        if self.pending.is_none() {
            if let Some(index) = self.example_browser.show(&ctx) {
                self.action(Action::InstalledExample(index), &ctx);
            }
            self.live_input_dialog(&ctx);
            self.chip_layout_dialog(&ctx);
            self.finder_dialog(&ctx);
            self.import_report_dialog(&ctx);
            self.memory_dialog(&ctx);
            self.instruction_dialog(&ctx);
        }
        // New simulation snapshots wake the UI. Only visual animation needs a frame timer.
        if animate_electrons {
            ctx.request_repaint_after(SAMPLE_INTERVAL);
        }
        if self.running
            && self.panels.status
            && let Some(delay) = self.rate.next_sample(now, self.sample.updates)
        {
            ctx.request_repaint_after(delay);
        }
    }
}

fn configure(ctx: &Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = PANEL;
    visuals.window_fill = PANEL;
    visuals.extreme_bg_color = BG;
    visuals.override_text_color = Some(TEXT);
    visuals.widgets.inactive.bg_fill = SURFACE;
    visuals.widgets.inactive.weak_bg_fill = SURFACE;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.hovered.bg_fill = BORDER;
    visuals.widgets.active.bg_fill = MINT_BG;
    visuals.selection.bg_fill = MINT_BG;
    visuals.selection.stroke = Stroke::new(1.0, MINT);
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals(visuals);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        style.spacing.item_spacing = vec2(6.0, 7.0);
        style.spacing.interact_size.y = 28.0;
        style
            .text_styles
            .insert(egui::TextStyle::Body, FontId::proportional(14.0));
    });
}

fn shortcut_menu(ui: &mut Ui) {
    let command = if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl+"
    };
    egui::Grid::new("editor shortcuts")
        .spacing(vec2(22.0, 5.0))
        .show(ui, |ui| {
            for (action, keys) in [
                ("Select", "V"),
                ("Select a region / add to selection", "Drag / Shift+drag"),
                ("Toggle one item in the selection", "Shift+click"),
                ("Nudge selection", "Arrow keys"),
                ("Wire", "W"),
                ("Pan", "H"),
                ("Rotate / reverse", "R / Shift+R"),
                ("Flip wire bend", "F"),
                ("Cancel the current tool", "Esc"),
                ("Delete selection", "Delete / Backspace"),
                ("Run or pause", "Space"),
                ("Step all clocks", "."),
                ("Pulse selected or only clock", "C"),
                ("Scope", "F6"),
                ("Truth table", "F9"),
                ("Fit to circuit", "0"),
            ] {
                ui.label(action);
                ui.monospace(keys);
                ui.end_row();
            }
            for (action, keys) in [
                ("Zoom in / out", format!("{command}+ / {command}−")),
                ("Find component", format!("{command}F")),
                ("Select all", format!("{command}A")),
                (
                    "Cut / copy / paste",
                    format!("{command}X / {command}C / {command}V"),
                ),
                ("Duplicate selection", format!("{command}D")),
                ("Undo / redo", format!("{command}Z / {command}Shift+Z")),
            ] {
                ui.label(action);
                ui.monospace(keys);
                ui.end_row();
            }
        });
}

fn box_frame() -> Frame {
    card_frame(SURFACE, 7, Margin::same(10))
}

const TOOLBAR_HEIGHT: f32 = if cfg!(target_os = "macos") {
    34.0
} else {
    46.0
};
const TOOLBAR_BUTTON_HEIGHT: f32 = if cfg!(target_os = "macos") {
    28.0
} else {
    33.0
};
#[cfg(target_os = "macos")]
const WINDOW_CONTROLS_GUTTER: f32 = 76.0;

fn toolbar_button(
    ui: &mut Ui,
    symbol: Icon,
    title: &str,
    width: f32,
    selected: bool,
    enabled: bool,
    tip: &str,
) -> Response {
    bar_button_sized(
        ui,
        symbol,
        title,
        vec2(width, TOOLBAR_BUTTON_HEIGHT),
        selected,
        enabled,
        tip,
    )
}

fn run_button(ui: &mut Ui, running: bool) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(88.0, TOOLBAR_BUTTON_HEIGHT), Sense::click());
    let (tint, icon_kind, title, action) = if running {
        (MINT, Icon::Pause, "Running", "Pause simulation (Space)")
    } else {
        (ORANGE, Icon::Play, "Paused", "Resume simulation (Space)")
    };
    let emphasis = if response.hovered() { 0.25 } else { 0.15 };
    ui.painter().rect(
        rect,
        6.0,
        tint.gamma_multiply(emphasis),
        Stroke::new(1.0, tint.gamma_multiply(0.53)),
        StrokeKind::Inside,
    );
    icon(
        ui.painter(),
        rect.left_center() + vec2(16.0, 0.0),
        16.0,
        tint,
        icon_kind,
    );
    label(
        ui.painter(),
        rect.left_center() + vec2(30.0, 0.0),
        Align2::LEFT_CENTER,
        title,
        13.0,
        tint,
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title));
    response.on_hover_text(action)
}

fn chip(p: &Painter, center: Pos2, value: &str, color: Color32) {
    let w = (value.len() as f32 * 7.0 + 14.0).clamp(21.0, 155.0);
    let rect = Rect::from_center_size(center, vec2(w, 22.0));
    p.rect_filled(rect, 4.0, color.gamma_multiply(0.16));
    let caption = paint::one_line(p, value, FontId::monospace(11.5), color, w - 10.0);
    p.galley(center - caption.size() / 2.0, caption, color);
}

impl Workbench {
    fn toolbar(&mut self, ui: &mut Ui) {
        let editable = self.module_view().is_none();
        let width = ui.available_width();
        #[cfg(target_os = "macos")]
        let width = width - WINDOW_CONTROLS_GUTTER;
        let compact = width < 1160.0;
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            #[cfg(target_os = "macos")]
            {
                let (_, drag) = ui.allocate_exact_size(
                    vec2(WINDOW_CONTROLS_GUTTER, TOOLBAR_BUTTON_HEIGHT),
                    Sense::drag(),
                );
                if drag.drag_started_by(PointerButton::Primary) {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
            }
            if compact {
                ui.spacing_mut().item_spacing.x = 4.0;
            }
            self.file_controls(ui, compact);
            for (tool, symbol, title, width, tip) in [
                (
                    Tool::Select,
                    Icon::Arrow,
                    "Select",
                    79.0,
                    "Select or move items. Drag empty space to select a region (V)",
                ),
                (
                    Tool::Wire,
                    Icon::Wire,
                    "Wire",
                    68.0,
                    "Draw wires and connect pins (W)",
                ),
                (Tool::Pan, Icon::Hand, "Pan", 63.0, "Pan the canvas (H)"),
            ] {
                if toolbar_button(
                    ui,
                    symbol,
                    if compact { "" } else { title },
                    if compact { 30.0 } else { width },
                    self.tool == tool,
                    editable || tool != Tool::Wire,
                    tip,
                )
                .clicked()
                {
                    self.change_tool(tool);
                }
            }
            divider(ui);
            if toolbar_button(
                ui,
                Icon::Undo,
                "",
                32.0,
                false,
                editable && !self.undo.is_empty(),
                "Undo last edit",
            )
            .clicked()
            {
                self.undo(false);
            }
            if toolbar_button(
                ui,
                Icon::Redo,
                "",
                32.0,
                false,
                editable && !self.redo.is_empty(),
                "Redo last edit",
            )
            .clicked()
            {
                self.undo(true);
            }
            divider(ui);
            if toolbar_button(
                ui,
                Icon::Rotate,
                "",
                32.0,
                false,
                editable && (self.has_selection() || matches!(self.tool, Tool::Place(_))),
                "Rotate part (R · Shift+R reverses)",
            )
            .clicked()
            {
                self.rotate(false);
            }
            if toolbar_button(
                ui,
                Icon::Delete,
                "",
                32.0,
                false,
                editable && self.has_selection(),
                "Delete selection",
            )
            .clicked()
            {
                self.delete();
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let analog = self.circuit.analog.is_some();
                if toolbar_button(
                    ui,
                    Icon::Step,
                    "",
                    32.0,
                    false,
                    true,
                    if analog {
                        "Pause and advance one time step (.)"
                    } else {
                        "Pause and advance all clocks by one edge (.)"
                    },
                )
                .clicked()
                {
                    self.step();
                }
                if run_button(ui, self.running).clicked() {
                    self.toggle_run();
                    ui.ctx().request_repaint();
                }
                if toolbar_button(
                    ui,
                    Icon::Reset,
                    "",
                    32.0,
                    false,
                    true,
                    if analog {
                        "Reset simulated time and stored charge"
                    } else {
                        "Reset inputs, clocks and memory"
                    },
                )
                .clicked()
                {
                    self.rebuild(false, None);
                }
                self.solver_button(ui, editable);
                divider(ui);
                let concise = compact || ui.available_width() < 96.0;
                if toolbar_button(
                    ui,
                    Icon::Scope,
                    if concise { "" } else { "Scope" },
                    if concise { 32.0 } else { 86.0 },
                    self.analysis == Some(Analysis::Timing),
                    editable,
                    "Open the signal scope (F6)",
                )
                .clicked()
                {
                    self.set_analysis(Analysis::Timing);
                }
                let compact_table = compact || ui.available_width() < 109.0;
                if !analog
                    && toolbar_button(
                        ui,
                        Icon::Table,
                        if compact_table { "" } else { "Truth table" },
                        if compact_table { 32.0 } else { 109.0 },
                        self.analysis == Some(Analysis::Truth),
                        editable,
                        "Generate a truth table (F9)",
                    )
                    .clicked()
                {
                    self.set_analysis(Analysis::Truth);
                }
            });
        });
    }

    fn finder_dialog(&mut self, ctx: &Context) {
        let target = self.module_view().cloned();
        let circuit = target
            .as_ref()
            .map_or(&self.circuit, |target| &target.module.circuit);
        let Some(finder) = &mut self.finder else {
            return;
        };
        let mut found = None;
        let response = egui::Modal::new(egui::Id::new("find component")).show(ctx, |ui| {
            ui.set_width(388.0);
            ui.heading("Find component");
            let field = ui.add(
                egui::TextEdit::singleline(&mut finder.query)
                    .hint_text("Search by label or component type")
                    .desired_width(f32::INFINITY),
            );
            if std::mem::take(&mut finder.focus) {
                field.request_focus();
            }
            let query = finder.query.to_lowercase();
            let matches: Vec<_> = circuit
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, node)| ComponentFinder::matches(&query, node))
                .collect();
            if matches.is_empty() {
                text(ui, "No matching components.", 12.0, MUTED);
            } else {
                egui::ScrollArea::vertical().max_height(290.0).show_rows(
                    ui,
                    27.0,
                    matches.len(),
                    |ui, rows| {
                        for row in rows {
                            let (index, node) = matches[row];
                            ui.push_id(index, |ui| {
                                let response = ui
                                    .add_sized(
                                        [ui.available_width(), 27.0],
                                        egui::Button::new(node.display_label())
                                            .truncate()
                                            .frame(false),
                                    )
                                    .on_hover_text(format!(
                                        "{} · {}, {}",
                                        node.name(),
                                        node.pos.0,
                                        node.pos.1
                                    ));
                                if response.clicked() {
                                    found = Some(index);
                                }
                            });
                        }
                    },
                );
                if field.lost_focus() && ctx.input(|input| input.key_pressed(Key::Enter)) {
                    found = Some(matches[0].0);
                }
            }
            ui.button("Close").clicked()
        });
        if let Some(index) = found {
            self.finder = None;
            self.center_node(index);
            ctx.request_repaint();
        } else if response.inner || response.should_close() {
            self.finder = None;
        }
    }

    fn status(&self, ui: &mut Ui) {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let failed = self.sample.analog.as_ref().is_some_and(|sample| sample.error.is_some());
            let active = self.running && !failed;
            let (dot, _) = ui.allocate_exact_size(vec2(8.0, 14.0), Sense::hover());
            ui.painter()
                .circle_filled(dot.center(), 3.7, if active { MINT } else { ORANGE });
            text(
                ui,
                if failed {
                    "Analog solver stopped"
                } else if active {
                    "Simulation running"
                } else {
                    "Simulation paused"
                },
                12.0,
                if active { MINT } else { ORANGE },
            );
            let analog = self.circuit.analog.is_some();
            if active
                && self.rate.hz > 0.0
                && (!analog || self.sample.analog.as_ref().is_some_and(|sample| sample.active))
            {
                ui.label(RichText::new(self.rate.label()).size(12.0).monospace().color(MINT))
                    .on_hover_text(if analog { "Estimated integration steps per second" }
                        else { "Estimated simulation updates per second. Each batch of clock edges or input change counts as one update." });
            }
            divider(ui);
            if let Some(sample) = &self.sample.analog {
                text(ui, format!("Analog  ·  t = {}", format_quantity(sample.time, "s")), 12.0, MUTED);
                if let Some(error) = sample.error {
                    text(ui, error, 12.0, ORANGE);
                } else if let Some(notice) = &self.notice {
                    text(ui, notice, 12.0, ORANGE);
                } else if sample.floating > 0 {
                    text(ui, format!("{} floating reference(s)", sample.floating), 12.0, ORANGE);
                }
            } else if self.sample.signals.hierarchy_truncated {
                text(
                    ui,
                    "This circuit exceeds the simulator’s nested component limit",
                    12.0,
                    ORANGE,
                );
            } else if self.sample.clock_limited {
                text(
                    ui,
                    "Clocks are running below the requested rate",
                    12.0,
                    ORANGE,
                );
            } else if let Some(notice) = &self.notice {
                text(ui, notice, 12.0, ORANGE);
            } else if self.module_view().is_some() {
                text(
                    ui,
                    "Live instance view · Double-click a subcircuit to inspect it",
                    12.0,
                    MUTED,
                );
            } else {
                let hint = match self.tool {
                    Tool::Select if self.running => self.example.filter(|_| !self.dirty()).map_or(
                        "Click an input to change it  ·  Double-click a subcircuit to inspect it",
                        Example::hint,
                    ),
                    Tool::Select => "Click to select  ·  Drag to move components",
                    Tool::Wire if self.wire_start.is_some() => {
                        "Click to route  ·  Double-click to end  ·  F to flip the bend"
                    }
                    Tool::Wire => "Click a pin, wire, or grid point to start a connection",
                    Tool::Pan => "Drag the canvas to pan  ·  Scroll to zoom",
                    Tool::Place(Kind::Clock) => "Click the grid to place an automatic clock",
                    Tool::Place(Kind::Subcircuit) => {
                        "Click the grid to place the selected subcircuit"
                    }
                    Tool::Place(kind) => kind.description(),
                };
                text(ui, hint, 12.0, MUTED);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                text(
                    ui,
                    format!(
                        "{} components   ·   {} wire segments",
                        self.visible_circuit().nodes.len(),
                        self.visible_circuit().wires.len()
                    ),
                    12.0,
                    MUTED,
                );
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembered_dip_positions_survive_reset_save_and_undo() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut circuit = Circuit::default();
        let mut bank = Node::new(Kind::DipSwitch, Point(0, 0), "Bank");
        bank.bits = 4;
        bank.remember_dip = true;
        circuit.nodes.push(bank);
        editor.load(circuit, "Switch positions".into(), None);
        let view = View {
            origin: pos2(140.0, 60.0),
            zoom: 1.0,
        };
        editor.canvas_click(&view, view.at(Point(-2 * GRID, 0)), false);
        assert_eq!(editor.signal(0), Signal::Bits(2, 4));
        assert!(editor.dirty());
        editor.set_live_input(0, Signal::Bits(6, 4));
        assert_eq!(editor.signal(0), Signal::Bits(6, 4));
        let reopened = Circuit::from_json(&editor.circuit.to_json()).unwrap();
        assert!(reopened.nodes[0].remember_dip);
        assert_eq!(reopened.nodes[0].initial, 6);
        editor.rebuild(false, None);
        assert_eq!(editor.signal(0), Signal::Bits(6, 4));
        editor.undo(false);
        assert_eq!(editor.signal(0), Signal::Bits(2, 4));
        editor.load(reopened, "Reopened".into(), None);
        assert_eq!(editor.signal(0), Signal::Bits(6, 4));
    }

    #[test]
    fn undo_and_redo_restore_the_saved_design_status_across_edit_types() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut initial = Circuit::default();
        initial
            .nodes
            .push(Node::new(Kind::Rectangle, Point(0, 0), "Annotation"));
        editor.load(initial.clone(), "Design history".into(), None);
        assert!(!editor.dirty());
        let mut styled = initial.nodes[0].clone();
        styled.rectangle.stroke_width += 1;
        editor.edit_rectangle(0, styled.clone());
        assert!(editor.dirty());
        editor.edit(|circuit| {
            circuit.nodes.push(Node::new(Kind::And, Point(100, 0), ""));
            circuit
                .wires
                .push(crate::circuit::Wire(Point(100, 0), Point(200, 0)));
        });
        let final_circuit = editor.circuit.clone();
        editor.undo(false);
        assert_eq!(editor.circuit.nodes, [styled]);
        assert!(editor.circuit.wires.is_empty() && editor.dirty());
        editor.undo(false);
        assert_eq!(editor.circuit, initial);
        assert!(!editor.dirty());
        editor.undo(true);
        assert!(editor.dirty());
        editor.undo(true);
        assert_eq!(editor.circuit, final_circuit);
    }

    #[test]
    fn automatic_counter_keeps_its_clock_phase_through_pause_and_resume() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        editor.perform(Action::Example(Example::AutomaticCounter), &ctx);
        let output = editor
            .circuit
            .nodes
            .iter()
            .position(|n| n.label == "Q")
            .unwrap();

        assert_eq!(editor.advance_clocks(0.0), Some(0.5));
        assert_eq!(editor.advance_clocks(0.5), Some(0.5));
        assert_eq!(editor.signal(output), Signal::Bits(1, 4));

        editor.runtime.set_time(0.75);
        editor.toggle_run();
        assert_eq!(editor.advance_clocks(10.0), None);
        assert_eq!(editor.signal(output), Signal::Bits(1, 4));
        editor.runtime.set_time(10.0);
        editor.toggle_run();
        assert_eq!(editor.advance_clocks(10.0), Some(0.25));
        assert_eq!(editor.advance_clocks(10.25), Some(0.5));
        assert_eq!(editor.signal(output), Signal::Bits(1, 4));
        assert_eq!(editor.advance_clocks(10.75), Some(0.5));
        assert_eq!(editor.signal(output), Signal::Bits(2, 4));
    }

    #[test]
    fn file_examples_open_both_kinds_of_circuit_and_close_the_menu() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let frame = |editor: &mut Workbench, events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1260.0, 800.0))),
                    events,
                    ..Default::default()
                },
                |ui| editor.draw(ui),
            );
            output.textures_delta.clear();
            output
        };
        let locate = |output: &egui::FullOutput, caption: &str| {
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == caption => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
        };
        let click = |editor: &mut Workbench, pos| {
            let event = |pressed| egui::Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(editor, vec![egui::Event::PointerMoved(pos), event(true)]);
            frame(editor, vec![event(false)]);
            frame(editor, vec![])
        };
        let initial = frame(&mut editor, vec![]);
        assert!(locate(&initial, "Browse examples").is_none());
        editor.panels.library = false;
        let file = locate(&frame(&mut editor, vec![]), "File").unwrap();
        let open_examples = |editor: &mut Workbench| {
            let browse = locate(&click(editor, file), "Browse examples").unwrap();
            click(editor, browse)
        };
        let digital = locate(&open_examples(&mut editor), "Digital").unwrap();
        let category = locate(&click(&mut editor, digital), "Arithmetic & bits").unwrap();
        let entry = locate(&click(&mut editor, category), "Count set bits").unwrap();
        let after = click(&mut editor, entry);
        assert_eq!(editor.example, Some(Example::CountOnes));
        assert!(locate(&after, "Browse examples").is_none());

        let analog = locate(&open_examples(&mut editor), "Analog").unwrap();
        let category = locate(&click(&mut editor, analog), "Fundamentals").unwrap();
        let entry = locate(&click(&mut editor, category), "Ohm’s law").unwrap();
        let after = click(&mut editor, entry);
        assert!(editor.circuit.analog.is_some());
        assert_eq!(editor.title, "Ohm’s law");
        assert!(locate(&after, "Browse examples").is_none());

        // Both banks remain reachable from an analog document.
        let from_analog = open_examples(&mut editor);
        assert!(locate(&from_analog, "Digital").is_some());
        assert!(locate(&from_analog, "Analog").is_some());
        let folder = tempfile::tempdir().unwrap();
        let folder_a = folder.path().join("sequential");
        let folder_b = folder.path().join("cmos");
        std::fs::create_dir(&folder_a).unwrap();
        std::fs::create_dir(&folder_b).unwrap();
        for file in [
            folder_a.join("Counter sample.dig"),
            folder_a.join("shiftRegister.dig"),
            folder_b.join("Inverter sample.dig"),
        ] {
            std::fs::write(file, "<circuit><version>2</version></circuit>").unwrap();
        }
        editor.example_browser.catalog =
            Some(crate::digital_examples::Catalog::scan(folder.path()).unwrap());
        let library = locate(&from_analog, "Digital example library…").unwrap();
        let browser = click(&mut editor, library);
        assert!(locate(&browser, "Inverter sample").is_some());
        assert!(locate(&browser, "Choose folder…").is_some());
        let sequential = locate(&browser, "sequential").unwrap();
        let filtered = click(&mut editor, sequential);
        assert!(locate(&filtered, "Inverter sample").is_none());
        assert!(locate(&filtered, "Shift Register").is_some());
        let search = locate(&filtered, "Search examples or folders").unwrap();
        click(&mut editor, search);
        let searched = frame(&mut editor, vec![egui::Event::Text("counter".into())]);
        assert!(locate(&searched, "Shift Register").is_none());
        let entry = locate(&searched, "Counter sample").unwrap();
        let after = click(&mut editor, entry);
        assert_eq!(editor.title, "Counter sample");
        assert!(editor.path.is_none());
        assert!(editor.circuit.analog.is_none());
        assert!(locate(&after, "Digital example library").is_none());
    }

    #[test]
    fn library_examples_use_the_existing_save_confirmation() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let folder = tempfile::tempdir().unwrap();
        let original = folder.path().join("Counter sample.dig");
        std::fs::write(&original, "<circuit><version>2</version></circuit>").unwrap();
        editor.example_browser.catalog =
            Some(crate::digital_examples::Catalog::scan(folder.path()).unwrap());
        editor.edit(|circuit| {
            circuit
                .nodes
                .push(Node::new(Kind::Note, Point(0, 0), "edit"))
        });
        editor.action(Action::InstalledExample(0), &ctx);
        assert!(matches!(editor.pending, Some(Action::InstalledExample(0))));
        editor.perform(Action::InstalledExample(0), &ctx);
        assert_eq!(editor.title, "Counter sample");
        assert!(editor.path.is_none());
        assert!(!editor.dirty());
    }

    #[test]
    fn status_samples_completed_updates_and_resets_when_paused() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        editor.perform(Action::Example(Example::AutomaticCounter), &ctx);
        let frame = |editor: &mut Workbench, now| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    time: Some(now),
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))),
                    ..Default::default()
                },
                |ui| editor.draw(ui),
            );
            output.textures_delta.clear();
            output.shapes.into_iter().any(|shape| {
                matches!(shape.shape, egui::Shape::Text(text) if text.galley.text() == "≈2.00 Hz")
            })
        };
        assert!(!frame(&mut editor, 0.0));
        assert!(frame(&mut editor, 2.0));
        assert_eq!(editor.rate.hz, 2.0);
        editor.runtime.set_time(2.1);
        editor.toggle_run();
        assert!(!frame(&mut editor, 4.1));
        assert_eq!(editor.rate.hz, 0.0);
        editor.runtime.set_time(5.0);
        editor.toggle_run();
        assert!(!frame(&mut editor, 5.0));
        assert!(frame(&mut editor, 7.0));
    }

    #[test]
    fn double_clicking_subcircuits_opens_and_reuses_instance_tabs() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let assembly = Example::InverterChip.circuit();
        let wrapper =
            subcircuit::Module::from_circuit(PathBuf::from("Wrapper.logicraft"), assembly.clone())
                .unwrap();
        let mut circuit = Circuit::default();
        circuit
            .nodes
            .push(subcircuit::component(Arc::new(wrapper), Point(0, 0)));
        editor.load(circuit, "Nested instances".into(), None);
        editor.panels.controls = false;
        editor.panels.map = false;

        let double_click = |editor: &mut Workbench, index, start_time| {
            let frame = |editor: &mut Workbench, events, time| {
                let mut target = Pos2::ZERO;
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960.0, 700.0))),
                        events,
                        time: Some(time),
                        ..Default::default()
                    },
                    |ui| {
                        let rect = ui.available_rect_before_wrap();
                        editor.canvas(ui);
                        if let Some(node) = editor.visible_circuit().nodes.get(index) {
                            let view = View {
                                origin: rect.center() + editor.pan,
                                zoom: editor.zoom,
                            };
                            target = paint::node_rect(&view, node).center();
                        }
                    },
                );
                output.textures_delta.clear();
                target
            };
            let pos = frame(editor, vec![], start_time);
            let click = |pressed| egui::Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(
                editor,
                vec![egui::Event::PointerMoved(pos), click(true)],
                start_time + 0.02,
            );
            frame(editor, vec![click(false)], start_time + 0.06);
            frame(editor, vec![click(true)], start_time + 0.10);
            frame(editor, vec![click(false)], start_time + 0.14);
        };
        double_click(&mut editor, 0, 0.0);
        assert_eq!(editor.module_view().unwrap().path, [0]);
        double_click(&mut editor, 2, 1.0);
        assert_eq!(editor.module_view().unwrap().path, [0, 2]);
        editor.switch_tab(0);
        double_click(&mut editor, 0, 2.0);
        assert_eq!(editor.module_view().unwrap().path, [0]);
        assert_eq!(editor.tabs.len(), 3);
    }

    #[test]
    fn memory_viewer_displays_ram_outside_the_live_read_port() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let circuit = Example::LiveRegisterBank.circuit();
        let index = |name| {
            circuit
                .nodes
                .iter()
                .position(|node| node.label == name)
                .unwrap()
        };
        let clock = index("CLK");
        let read = index("READ A");
        editor.load(circuit, "Memory test".into(), None);
        editor.pulse_clock(clock);
        editor.command(Command::SetInput(read, Signal::Bits(0, 2)));
        assert_eq!(editor.signal(0), Signal::Bits(0, 8));
        let mut frame = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(215.0, 800.0))),
                ..Default::default()
            },
            |ui| editor.node_inspector(ui, 0),
        );
        frame.textures_delta.clear();
        let labels: Vec<_> = frame
            .shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        assert!(labels.iter().any(|label| label == "Browse memory…"));
        editor.memory_viewer = Some(memory::Viewer::new(1, 0, editor.runtime.revision(), 2));
        let mut labels = Vec::new();
        for _ in 0..2 {
            let mut frame = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0))),
                    ..Default::default()
                },
                |_| editor.memory_dialog(&ctx),
            );
            frame.textures_delta.clear();
            labels.extend(
                frame
                    .shapes
                    .into_iter()
                    .filter_map(|shape| match shape.shape {
                        egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                        _ => None,
                    }),
            );
        }
        assert!(labels.iter().any(|label| label == "ADDRESS"));
        assert!(labels.iter().any(|label| label == "ASCII"));
        assert!(labels.iter().any(|label| label == "25"));
        assert!(labels.iter().any(|label| label == ".%.."));
        assert!(labels.iter().any(|label| label == "Last write  0x01"));
    }

    #[test]
    fn dip_switch_clicks_toggle_individual_bits_after_rotation() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut circuit = Example::SwitchLights.circuit();
        circuit.nodes[0].rotation = 1;
        editor.load(circuit, "Switch test".into(), None);
        let view = View {
            origin: pos2(300.0, 200.0),
            zoom: 1.25,
        };
        let point = |editor: &Workbench, bit: u8| {
            view.at(editor.circuit.nodes[0].transform(Point(-GRID * (i32::from(bit) + 1), 0)))
        };
        assert_eq!(editor.signal(1), Signal::Bits(0x259, 10));
        editor.canvas_click(&view, point(&editor, 0), false);
        assert_eq!(editor.signal(1), Signal::Bits(0x258, 10));
        editor.canvas_click(&view, point(&editor, 9), true);
        assert_eq!(editor.signal(1), Signal::Bits(0x058, 10));
        editor.canvas_click(&view, point(&editor, 0), false);
        assert_eq!(editor.signal(1), Signal::Bits(0x059, 10));
    }

    #[test]
    fn clock_icon_click_steps_only_the_target_clock_even_while_paused() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut circuit = Circuit::default();
        let manual = Node::new(Kind::Clock, Point(0, 0), "CLK");
        let mut automatic = Node::new(Kind::Clock, Point(140, 0), "AUTO");
        automatic.rotation = 1;
        automatic.realtime = true;
        automatic.frequency = 10;
        circuit.nodes = vec![manual, automatic];
        editor.load(circuit, "Clocks".into(), None);
        editor.toggle_run();
        let view = View {
            origin: pos2(300.0, 240.0),
            zoom: 1.0,
        };
        let click_at =
            |index: usize| paint::node_rect(&view, &editor.circuit.nodes[index]).center();
        let manual_face = click_at(0);
        let automatic_face = click_at(1);
        let output = view.at(editor.circuit.nodes[0].pos);

        editor.canvas_click(&view, manual_face, false);
        assert_eq!(editor.signal(0), Signal::Bits(1, 1));
        assert_eq!(editor.signal(1), Signal::Bits(0, 1));
        editor.canvas_click(&view, output, false);
        assert_eq!(editor.signal(0), Signal::Bits(1, 1));
        editor.canvas_click(&view, automatic_face, false);
        assert_eq!(editor.signal(1), Signal::Bits(1, 1));
        assert!(!editor.running);
        editor.advance_clocks(1.0);
        assert_eq!(editor.signal(1), Signal::Bits(1, 1));

        editor.toggle_run();
        editor.advance_clocks(1.0);
        editor.advance_clocks(1.051);
        assert_eq!(editor.signal(1), Signal::Bits(0, 1));
        assert_eq!(editor.signal(0), Signal::Bits(1, 1));
    }

    #[test]
    fn clock_labels_values_and_units_share_aligned_rows() {
        let context = Context::default();
        let mut clock = Node::new(Kind::Clock, Point(0, 0), "");
        clock.realtime = true;
        clock.frequency = 30;
        clock.duty = 50;
        let mut output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(310.0, 240.0))),
                ..Default::default()
            },
            |ui| {
                clock_controls(ui, &mut clock, Signal::Bits(0, 1), false, (0, 0));
            },
        );
        output.textures_delta.clear();
        let bounds = |name: &str| {
            output
                .shapes
                .iter()
                .find_map(|entry| match &entry.shape {
                    egui::Shape::Text(text) if text.galley.text() == name => {
                        Some(text.visual_bounding_rect())
                    }
                    _ => None,
                })
                .unwrap()
        };
        for (caption, value, unit) in [("Frequency", "30", "Hz"), ("High time", "50", "%")] {
            let y = bounds(caption).center().y;
            assert!((bounds(value).center().y - y).abs() < 2.0);
            assert!((bounds(unit).center().y - y).abs() < 2.0);
        }
        assert!((bounds("30").left() - bounds("50").left()).abs() < 1.0);
    }

    #[test]
    fn clock_frequency_accepts_typed_values_and_fast_status_stays_steady() {
        let ctx = Context::default();
        let mut clock = Node::new(Kind::Clock, Point(0, 0), "CLK");
        clock.realtime = true;
        clock.frequency = 30;
        let identity = (0, 0);
        let frame = |clock: &mut Node, running, level, events| {
            let mut fields = [egui::Id::NULL; 2];
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(213.0, 240.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    fields =
                        ["Frequency", "High time"].map(|name| ui.id().with((name, identity.0)));
                    clock_controls(ui, clock, Signal::Bits(level, 1), running, identity);
                },
            );
            output.textures_delta.clear();
            let labels: Vec<_> = output
                .shapes
                .into_iter()
                .filter_map(|shape| match shape.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .collect();
            (fields, labels)
        };
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let ([field, duty], labels) = frame(&mut clock, true, 0, vec![]);
        assert!(labels.iter().any(|label| label == "Low (0)"));
        ctx.memory_mut(|memory| memory.request_focus(field));
        frame(
            &mut clock,
            true,
            0,
            vec![
                key(Key::A, egui::Modifiers::COMMAND),
                egui::Event::Text("5000".into()),
            ],
        );
        assert_eq!(clock.frequency, 30);
        let (_, labels) = frame(
            &mut clock,
            true,
            0,
            vec![key(Key::Enter, egui::Modifiers::NONE)],
        );
        assert_eq!(clock.frequency, 5000);
        assert!(labels.iter().any(|label| label == "Toggling (5.00 kHz)"));
        let (_, labels) = frame(&mut clock, true, 1, vec![]);
        assert!(labels.iter().any(|label| label == "Toggling (5.00 kHz)"));
        let (_, labels) = frame(&mut clock, false, 1, vec![]);
        assert!(labels.iter().any(|label| label == "High (1)"));

        ctx.memory_mut(|memory| memory.request_focus(field));
        frame(
            &mut clock,
            true,
            1,
            vec![
                key(Key::A, egui::Modifiers::COMMAND),
                egui::Event::Text("0".into()),
            ],
        );
        frame(
            &mut clock,
            true,
            1,
            vec![key(Key::Enter, egui::Modifiers::NONE)],
        );
        assert_eq!(clock.frequency, 5000);

        ctx.memory_mut(|memory| memory.request_focus(duty));
        frame(
            &mut clock,
            true,
            1,
            vec![
                key(Key::A, egui::Modifiers::COMMAND),
                egui::Event::Text("25".into()),
            ],
        );
        assert_eq!(clock.duty, 50);
        frame(
            &mut clock,
            true,
            1,
            vec![key(Key::Enter, egui::Modifiers::NONE)],
        );
        assert_eq!(clock.duty, 25);
    }

    #[test]
    fn independent_clocks_respect_mode_frequency_and_single_edge_steps() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut circuit = Circuit::default();
        for (i, (automatic, frequency)) in
            [(true, 1), (true, 2), (false, 1)].into_iter().enumerate()
        {
            let mut clock = Node::new(Kind::Clock, Point(0, i as i32 * GRID), "");
            clock.realtime = automatic;
            clock.frequency = frequency;
            circuit.nodes.push(clock);
        }
        editor.load(circuit, "Clock test".into(), None);
        assert_eq!(editor.advance_clocks(0.0), Some(0.25));
        editor.advance_clocks(0.5);
        assert_eq!(editor.sample.updates, 2);
        assert_eq!(editor.signal(0), Signal::Bits(1, 1));
        assert_eq!(editor.signal(1), Signal::Bits(0, 1));
        assert_eq!(editor.signal(2), Signal::Bits(0, 1));

        editor.runtime.set_time(0.5);
        editor.toggle_run();
        editor.runtime.set_time(1.0);
        editor.pulse_clock(2);
        assert_eq!(editor.advance_clocks(50.0), None);
        assert_eq!(editor.signal(0), Signal::Bits(1, 1));
        assert_eq!(editor.signal(1), Signal::Bits(0, 1));
        assert_eq!(editor.signal(2), Signal::Bits(1, 1));
    }

    #[test]
    fn clocks_with_expensive_catch_up_stay_running() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        editor.perform(Action::Example(Example::AutomaticCounter), &ctx);
        editor.advance_clocks(0.0);
        assert_eq!(editor.advance_clocks(1000.0), Some(0.001));
        assert!(editor.running);
        assert!(editor.sample.clock_limited);
        assert_eq!(editor.sample.updates, 512);
        let next = editor.runtime.next_edge();
        editor.advance_clocks(next);
        assert_eq!(editor.sample.updates, 513);
    }

    #[test]
    fn grid_snap_rounds_both_half_grid_ties_toward_positive_infinity() {
        assert_eq!(paint::snap_offset(vec2(-10.0, 10.0)), Point(0, 20));
        assert_eq!(paint::snap_offset(vec2(-30.0, -10.01)), Point(-20, -20));
    }

    #[test]
    fn multi_bit_input_dialog_sets_a_runtime_value_without_editing_the_document() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut circuit = Circuit::default();
        let mut input = Node::new(Kind::Input, Point(0, 0), "BUS");
        input.bits = 8;
        circuit.nodes.push(input);
        editor.load(circuit, "Test".into(), None);
        editor.activate_source(0);
        assert_eq!(editor.signal(0), Signal::Bits(0, 8));
        editor.live_input.as_mut().unwrap().value = "0xA5".into();

        for events in [
            vec![],
            vec![],
            vec![egui::Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        ] {
            let mut frame = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960.0, 700.0))),
                    events,
                    ..Default::default()
                },
                |_| editor.live_input_dialog(&ctx),
            );
            frame.textures_delta.clear();
        }
        assert_eq!(editor.signal(0), Signal::Bits(0xA5, 8));
        assert!(editor.live_input.is_none());
        assert!(!editor.dirty());
    }

    #[test]
    fn chip_inspector_opens_the_datasheet_and_links_a_row_to_its_pin() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut circuit = Circuit::default();
        let index = chips::find("74245.dig").unwrap();
        let module = chips::definition(index);
        let node = subcircuit::component(module.clone(), Point(0, 0));
        let first = module
            .ports
            .iter()
            .position(|port| port.number == 2)
            .unwrap();
        let point = node.transform(node.pins()[first].offset);
        circuit.nodes.push(node);
        editor.load(circuit, "74245".into(), None);
        editor.select(Some(Selected::Node(0)));
        let mut frame = |events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960.0, 770.0))),
                    events,
                    ..Default::default()
                },
                |ui| editor.draw(ui),
            );
            output.textures_delta.clear();
            output
        };
        frame(Vec::new());
        let output = frame(Vec::new());
        let locate = |content: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == content => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Inspector did not render {content}"))
        };
        assert!(locate("DIR").y < locate("A1").y);
        assert!((locate("INOUT").y - locate("A1").y).abs() < 3.0);
        let link = locate("Open datasheet ↗");
        let click = |pressed| egui::Event::PointerButton {
            pos: link,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![egui::Event::PointerMoved(link), click(true)]);
        let activated = frame(vec![click(false)]);
        assert!(activated.platform_output.commands.iter().any(|command| {
            matches!(command, egui::OutputCommand::OpenUrl(url)
                if url.url == "https://www.ti.com/lit/ds/symlink/sn74ls245.pdf")
        }));
        frame(vec![egui::Event::PointerMoved(locate("A1"))]);
        assert_eq!(editor.inspector_pin, Some(point));
    }

    #[test]
    fn finder_selects_and_centers_a_matching_component() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let frame = |editor: &mut Workbench, mut events: Vec<egui::Event>, modifiers| {
            events.insert(0, egui::Event::ModifiersChanged(modifiers));
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960.0, 770.0))),
                    events,
                    ..Default::default()
                },
                |ui| editor.draw(ui),
            );
            output.textures_delta.clear();
        };
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        frame(
            &mut editor,
            vec![key(Key::F, egui::Modifiers::COMMAND)],
            egui::Modifiers::COMMAND,
        );
        assert!(editor.finder.is_some());
        frame(
            &mut editor,
            vec![egui::Event::Text("sUm OuTpUt".into())],
            egui::Modifiers::NONE,
        );
        frame(
            &mut editor,
            vec![key(Key::Enter, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        assert!(editor.finder.is_none());
        assert!(matches!(editor.selected, Some(Selected::Node(4))));
        let view = View {
            origin: Pos2::ZERO,
            zoom: 1.0,
        };
        let expected = paint::node_rect(&view, &editor.circuit.nodes[4]).center();
        assert_eq!(editor.pan, -expected.to_vec2() * editor.zoom);
    }

    #[test]
    fn conflict_navigation_cycles_visible_nets_and_highlights_tunnel_branches() {
        use crate::circuit::Wire;
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut circuit = Circuit::default();
        let mut wide = Node::new(Kind::Input, Point(0, 160), "BUS");
        wide.bits = 4;
        circuit.nodes = vec![
            Node::new(Kind::Ground, Point(0, 0), ""),
            Node::new(Kind::Power, Point(0, 20), ""),
            Node::new(Kind::Tunnel, Point(100, 0), "SHARED"),
            Node::new(Kind::Tunnel, Point(400, 0), "SHARED"),
            Node::new(Kind::Output, Point(500, 0), "OUT"),
            wide,
            Node::new(Kind::Output, Point(100, 160), "NARROW"),
        ];
        circuit.wires = vec![
            Wire(Point(0, 0), Point(60, 0)),
            Wire(Point(0, 20), Point(60, 0)),
            Wire(Point(60, 0), Point(100, 0)),
            Wire(Point(400, 0), Point(500, 0)),
            Wire(Point(0, 160), Point(100, 160)),
            Wire(Point(80, -20), Point(80, 40)),
        ];
        editor.load(circuit, "Conflicts".into(), None);
        assert_eq!(
            editor.sample.signals.visible_conflict_points(),
            [Point(0, 0), Point(0, 160)]
        );
        editor.next_conflict();
        assert_eq!(editor.conflict_cursor, Some(Point(0, 0)));
        assert_eq!(
            editor.highlighted_net(),
            editor.sample.signals.scoped_net(0, Point(400, 0))
        );
        assert_ne!(
            editor.highlighted_net(),
            editor.sample.signals.scoped_net(0, Point(80, -20))
        );
        editor.next_conflict();
        assert_eq!(editor.conflict_cursor, Some(Point(0, 160)));
        assert!(
            editor
                .notice
                .as_deref()
                .unwrap()
                .contains("different bit widths")
        );
        editor.next_conflict();
        assert_eq!(editor.conflict_cursor, Some(Point(0, 0)));
    }

    #[test]
    fn long_inspector_lists_keep_scroll_extent_without_building_hidden_rows() {
        let ctx = Context::default();
        let mut visible = Vec::new();
        let mut height = 0.0;
        let mut frame = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0))),
                ..Default::default()
            },
            |ui| {
                let scroll = egui::ScrollArea::vertical()
                    .max_height(120.0)
                    .vertical_scroll_offset(4_000.0)
                    .show(ui, |ui| {
                        panel_rows(ui, "long test list", 2_000, 28.0, |ui, index| {
                            visible.push(index);
                            ui.allocate_exact_size(vec2(100.0, 28.0), Sense::hover());
                        });
                    });
                height = scroll.content_size.y;
            },
        );
        frame.textures_delta.clear();
        assert!(height > 56_000.0);
        assert!((1..=8).contains(&visible.len()));
        assert!(visible[0] > 100 && visible[0] < 150);
    }

    #[test]
    fn overflow_keeps_the_active_view_visible_and_its_close_button_works() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        for _ in 1..40 {
            editor.duplicate_tab(0);
        }
        let frame = |editor: &mut Workbench, events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1010.0, 770.0))),
                    events,
                    ..Default::default()
                },
                |ui| editor.draw(ui),
            );
            output.textures_delta.clear();
            output
        };
        let locate = |frame: &egui::FullOutput, caption: &str| {
            frame.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == caption => {
                    Some(pos2(text.pos.x, text.visual_bounding_rect().center().y))
                }
                _ => None,
            })
        };
        frame(&mut editor, vec![]);
        let right = frame(&mut editor, vec![]);
        assert!(locate(&right, "Circuit").is_some());
        assert!(locate(&right, "View 38").is_none());
        let active = locate(&right, "View 40").unwrap();
        let close = right
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::LineSegment {
                    points: [a, b],
                    stroke,
                } if *stroke == Stroke::new(1.3, MUTED)
                    && (b.x - a.x).abs() == 6.0
                    && (b.y - a.y).abs() == 6.0
                    && a.x > active.x
                    && ((a.y + b.y) * 0.5 - active.y).abs() < 3.0 =>
                {
                    Some(a.lerp(*b, 0.5))
                }
                _ => None,
            })
            .unwrap();
        let click = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(
            &mut editor,
            vec![egui::Event::PointerMoved(close), click(close, true)],
        );
        let output = frame(&mut editor, vec![click(close, false)]);
        assert_eq!(editor.tabs.len(), 39);
        assert_eq!(editor.tabs[editor.active_tab].label(), "View 39");
        let more = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Circle(circle)
                    if (circle.radius - 16.0 * 0.085).abs() < 0.01
                        && circle.center.x > close.x
                        && (circle.center.y - active.y).abs() < 3.0 =>
                {
                    Some(circle.center)
                }
                _ => None,
            })
            .unwrap();
        frame(
            &mut editor,
            vec![egui::Event::PointerMoved(more), click(more, true)],
        );
        frame(&mut editor, vec![click(more, false)]);
        let popup = frame(&mut editor, vec![]);
        let hidden = locate(&popup, "View 8").unwrap() + vec2(14.0, 0.0);
        frame(
            &mut editor,
            vec![egui::Event::PointerMoved(hidden), click(hidden, true)],
        );
        frame(&mut editor, vec![click(hidden, false)]);
        assert_eq!(editor.tabs[editor.active_tab].label(), "View 8");
        let output = frame(&mut editor, vec![]);
        assert!(locate(&output, "View 8").is_some());
    }

    #[test]
    fn instances_of_one_definition_share_scene_geometry_but_keep_distinct_paths() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let module = chips::definition(chips::find("7404.dig").unwrap());
        let mut circuit = Circuit::default();
        circuit
            .nodes
            .push(subcircuit::component(module.clone(), Point(0, 0)));
        circuit
            .nodes
            .push(subcircuit::component(module, Point(400, 0)));
        editor.load(circuit, "Repeated instances".into(), None);
        editor.inspect_module_tab(0);
        let first = editor.module_view().unwrap().clone();
        editor.switch_tab(0);
        editor.inspect_module_tab(1);
        let second = editor.module_view().unwrap();
        assert!(Rc::ptr_eq(&first.scene, &second.scene));
        assert_ne!(
            editor.sample.signals.scope(&first.path),
            editor.sample.signals.scope(&second.path)
        );
    }

    #[test]
    fn viewport_tabs_share_live_simulation_but_keep_independent_cameras() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let definition = chips::definition(chips::find("7404.dig").unwrap());
        let device = subcircuit::component(definition.clone(), Point(100, 100));
        let pin = |number| {
            let index = definition
                .ports
                .iter()
                .position(|port| port.number == number)
                .unwrap();
            device.transform(device.pins()[index].offset)
        };
        let input = Node::new(Kind::Input, pin(1), "INPUT");
        let output = Node::new(Kind::Output, pin(2), "OUTPUT");
        let inside_output = definition
            .ports
            .iter()
            .find(|port| port.number == 2)
            .unwrap();
        let inside_point = definition.circuit.nodes[inside_output.node].pos;
        let circuit = Circuit {
            nodes: vec![input, output, device],
            ..Circuit::default()
        };
        editor.load(circuit, "View test".into(), None);
        editor.pan = vec2(12.0, 34.0);
        editor.zoom = 1.8;
        editor.fit = false;
        editor.duplicate_tab(0);
        assert_eq!((editor.pan, editor.zoom), (vec2(12.0, 34.0), 1.8));
        editor.pan = vec2(73.0, -19.0);
        editor.zoom = 0.91;
        editor.inspect_module_tab(2);
        assert_eq!(editor.module_view().unwrap().path, [2]);
        assert_eq!(editor.visible_signal(inside_point), Signal::Bits(1, 1));
        editor.command(Command::SetInput(0, Signal::Bits(1, 1)));
        assert_eq!(editor.visible_signal(inside_point), Signal::Bits(0, 1));
        editor.switch_tab(0);
        assert_eq!((editor.pan, editor.zoom), (vec2(12.0, 34.0), 1.8));
        assert_eq!(editor.signal(1), Signal::Bits(0, 1));
        editor.switch_tab(1);
        assert_eq!((editor.pan, editor.zoom), (vec2(73.0, -19.0), 0.91));
        editor.edit(|circuit| {
            circuit.nodes.remove(1);
        });
        editor.switch_tab(2);
        assert_eq!(editor.module_view().unwrap().path, [1]);
        editor.switch_tab(0);
        editor.edit(|circuit| {
            circuit.nodes.remove(1);
        });
        assert_eq!(editor.tabs.len(), 2);
    }

    #[test]
    fn wheel_scroll_pans_the_canvas_and_explicit_zoom_changes_scale() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let frame = |editor: &mut Workbench, events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1352.0, 816.0))),
                    events,
                    ..Default::default()
                },
                |ui| editor.draw(ui),
            );
            output.textures_delta.clear();
        };
        frame(&mut editor, vec![]);
        frame(
            &mut editor,
            vec![egui::Event::PointerMoved(pos2(550.0, 420.0))],
        );
        let (pan, zoom) = (editor.pan, editor.zoom);
        frame(
            &mut editor,
            vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(4.0, -5.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
            }],
        );
        assert_ne!(editor.pan, pan);
        assert_eq!(editor.zoom, zoom);
        frame(&mut editor, vec![egui::Event::Zoom(0.8)]);
        assert!(editor.zoom < zoom);
    }

    #[test]
    fn hovering_wire_segments_shows_live_details_and_connected_widths() {
        use crate::circuit::Wire;

        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        ctx.style_mut_of(egui::Theme::Dark, |style| {
            style.interaction.tooltip_delay = 0.0;
            style.interaction.show_tooltips_only_when_still = false;
        });
        let mut circuit = Circuit::default();
        for (y, input_width, output_width, initial, floating) in [
            (-90, 8, 8, 0xa5, false),
            (-30, 4, 64, 0, false),
            (30, 16, 16, 0, true),
        ] {
            let mut input = Node::new(Kind::Input, Point(-180, y), "A");
            input.bits = input_width;
            input.initial = initial;
            input.high_z = floating;
            let mut output = Node::new(Kind::Output, Point(180, y), "B");
            output.bits = output_width;
            circuit.nodes.extend([input, output]);
            circuit.wires.push(Wire(Point(-180, y), Point(180, y)));
        }
        circuit.wires.push(Wire(Point(-180, 90), Point(180, 90)));
        editor.load(circuit, "Hover details".into(), None);
        editor.panels.controls = false;
        editor.panels.map = false;
        editor.fit = false;
        editor.zoom = 1.0;
        let mut origin = Pos2::ZERO;
        let mut time = 0.0;
        let mut frame = |editor: &mut Workbench, y: Option<f32>| {
            let events = y
                .map(|y| egui::Event::PointerMoved(origin + vec2(0.0, y)))
                .into_iter()
                .collect();
            time += 0.5;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960.0, 700.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    origin = ui.available_rect_before_wrap().center();
                    editor.canvas(ui);
                },
            );
            output.textures_delta.clear();
            output
                .shapes
                .into_iter()
                .filter_map(|shape| match shape.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        frame(&mut editor, None);
        for (y, expected) in [
            (-90.0, &["Wire · 8 bits", "0xA5", "165", "0b10100101"][..]),
            (
                -30.0,
                &["Wire · Width mismatch", "Connected widths · 4, 64 bits"][..],
            ),
            (30.0, &["Wire · 16 bits", "High impedance (Z)"][..]),
            (
                90.0,
                &[
                    "Wire · Width unknown",
                    "No connected pin specifies a width.",
                ][..],
            ),
        ] {
            frame(&mut editor, Some(y));
            let labels = frame(&mut editor, Some(y));
            for label in expected {
                assert!(
                    labels.iter().any(|actual| actual == label),
                    "missing {label}: {labels:?}"
                );
            }
        }
    }

    #[test]
    fn map_click_recenters_and_status_has_a_hide_menu() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let frame = |editor: &mut Workbench, events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1352.0, 816.0))),
                    events,
                    ..Default::default()
                },
                |ui| editor.draw(ui),
            );
            output.textures_delta.clear();
            output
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
                .unwrap_or_else(|| panic!("Missing UI text {caption}"))
        };
        let click = |pos, button, pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut editor, vec![]);
        let first = frame(&mut editor, vec![]);
        let map = locate(&first, "Navigation map") + vec2(55.0, 35.0);
        let pan = editor.pan;
        frame(&mut editor, vec![egui::Event::PointerMoved(map)]);
        frame(&mut editor, vec![click(map, PointerButton::Primary, true)]);
        frame(&mut editor, vec![click(map, PointerButton::Primary, false)]);
        assert_ne!(editor.pan, pan);

        let status = pos2(100.0, 803.0);
        frame(&mut editor, vec![egui::Event::PointerMoved(status)]);
        frame(
            &mut editor,
            vec![click(status, PointerButton::Secondary, true)],
        );
        frame(
            &mut editor,
            vec![click(status, PointerButton::Secondary, false)],
        );
        let menu = frame(&mut editor, vec![]);
        let hide = locate(&menu, "Hide status bar");
        frame(&mut editor, vec![egui::Event::PointerMoved(hide)]);
        frame(&mut editor, vec![click(hide, PointerButton::Primary, true)]);
        frame(
            &mut editor,
            vec![click(hide, PointerButton::Primary, false)],
        );
        assert!(!editor.panels.status);
    }

    #[test]
    fn button_face_presses_immediately_and_releases_after_dragging_outside() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut circuit = Circuit::default();
        circuit.nodes.push(Node::new(Kind::Button, Point(0, 0), ""));
        editor.load(circuit, "Button".into(), None);
        editor.panels.controls = false;
        editor.panels.map = false;
        editor.fit = false;
        editor.zoom = 1.0;
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        let inside = screen.center() - vec2(30.0, 0.0);
        let outside = screen.center() + vec2(120.0, 100.0);
        let frame = |editor: &mut Workbench, events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default()
                        .frame(Frame::NONE)
                        .show(ui, |ui| editor.canvas(ui));
                },
            );
            output.textures_delta.clear();
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut editor, vec![]);
        frame(
            &mut editor,
            vec![egui::Event::PointerMoved(inside), button(inside, true)],
        );
        assert_eq!(editor.signal(0), Signal::Bits(1, 1));
        frame(&mut editor, vec![egui::Event::PointerMoved(outside)]);
        assert_eq!(editor.signal(0), Signal::Bits(1, 1));
        frame(&mut editor, vec![button(outside, false)]);
        assert_eq!(editor.signal(0), Signal::Bits(0, 1));
        assert_eq!(editor.circuit.nodes[0].pos, Point(0, 0));
        assert!(editor.undo.is_empty());
    }

    #[test]
    fn an_imported_circuit_is_untitled_and_a_native_one_keeps_its_path() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let folder = tempfile::tempdir().unwrap();
        let foreign = folder.path().join("Adder.dig");
        std::fs::write(
            &foreign,
            r#"<circuit><version>1</version><visualElements><visualElement>
            <elementName>And</elementName><elementAttributes>
            <entry><string>futureOption</string><boolean>true</boolean></entry>
            </elementAttributes><pos x="0" y="0"/></visualElement></visualElements><wires/></circuit>"#,
        )
        .unwrap();
        editor.open_path(foreign);
        assert_eq!(editor.title, "Adder");
        assert!(editor.path.is_none());
        assert_eq!(editor.circuit.nodes[0].kind, Kind::And);
        assert_eq!(
            editor.import_report,
            Some(("Digital", vec!["Dropped “futureOption” on And.".to_owned()]))
        );
        assert!(
            editor
                .notice
                .as_ref()
                .unwrap()
                .contains("Imported from Digital")
        );

        let native = folder.path().join("Adder.logicraft");
        editor.circuit.save(&native).unwrap();
        editor.import_report = None;
        editor.open_path(native.clone());
        assert_eq!(editor.path, Some(native));
        assert!(editor.import_report.is_none());
        assert_eq!(editor.circuit.nodes[0].kind, Kind::And);

        let broken = folder.path().join("Broken.logicraft");
        std::fs::write(&broken, "{\"format\": \"logicraft\", \"version\": 99}").unwrap();
        editor.open_path(broken);
        assert!(
            editor
                .notice
                .as_ref()
                .unwrap()
                .contains("newer file format")
        );
        assert_eq!(editor.title, "Adder");
    }

    #[test]
    fn keypad_bus_places_star_and_hash_on_independent_bits() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut circuit = Circuit::default();
        circuit
            .nodes
            .push(Node::new(Kind::DigitKeypad, Point(0, 0), ""));
        let keypad = |attributes: &str| {
            format!(
                "<circuit><visualElements><visualElement>\
                 <elementName>LogicraftDigitKeypad</elementName>\
                 <elementAttributes>{attributes}</elementAttributes>\
                 <pos x=\"0\" y=\"0\"/></visualElement></visualElements><wires/></circuit>"
            )
        };
        let mode = |mode: &str| {
            format!("<entry><string>logicraftKeypadMode</string><string>{mode}</string></entry>")
        };
        let saved = keypad(&mode("bus"));
        for legacy in [keypad(""), keypad(&mode("pins"))] {
            let old_keypad = &crate::import::digital::from_xml(&legacy).unwrap().nodes[0];
            assert_eq!(old_keypad.keypad_mode, KeypadMode::Bus);
            let pins = old_keypad.pins();
            assert_eq!(pins.len(), 1);
            assert_eq!(pins[0].bits, Some(12));
        }
        editor.load(
            crate::import::digital::from_xml(&saved).unwrap(),
            "Keypad".into(),
            None,
        );
        let view = View {
            origin: Pos2::ZERO,
            zoom: 1.0,
        };
        for (x, keys) in [(26.0, 0x400), (82.0, 0xc00), (26.0, 0x800)] {
            editor.canvas_click(&view, pos2(x, 42.0), false);
            assert_eq!(
                editor.sample.signals.at(Point(140, 0)),
                Signal::Bits(keys, 12)
            );
        }
    }

    #[test]
    fn keyboard_capture_drives_row_and_column_outputs() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut circuit = Circuit::default();
        let mut keyboard = Node::new(Kind::Keyboard, Point(100, 0), "");
        keyboard.terminal.keyboard_mode = KeyboardMode::Matrix;
        circuit.nodes = vec![keyboard];
        editor.load(circuit, "Keyboard".into(), None);
        let view = View {
            origin: Pos2::ZERO,
            zoom: 1.0,
        };
        editor.canvas_click(&view, pos2(180.0, 10.0), false);
        assert!(editor.keyboard_capture.is_some());
        let send = |editor: &mut Workbench, key, pressed, modifiers| {
            let mut result = ctx.run_ui(
                egui::RawInput {
                    events: vec![
                        egui::Event::WindowFocused(true),
                        egui::Event::Key {
                            key,
                            physical_key: Some(key),
                            pressed,
                            repeat: false,
                            modifiers,
                        },
                    ],
                    ..Default::default()
                },
                |_| {
                    assert!(editor.keyboard_input(&ctx));
                },
            );
            result.textures_delta.clear();
        };
        let matrix = |editor: &Workbench| {
            let signals = &editor.sample.signals;
            [signals.at(Point(240, 40)), signals.at(Point(240, 0))]
        };
        let levels = |row, column| [Signal::Bits(row, 8), Signal::Bits(column, 8)];
        assert_eq!(matrix(&editor), levels(0xff, 0xff));
        send(&mut editor, Key::A, true, egui::Modifiers::NONE);
        assert_eq!(matrix(&editor), levels(0xf7, 0xf7));
        send(&mut editor, Key::W, true, egui::Modifiers::NONE);
        assert_eq!(matrix(&editor), levels(0xf5, 0x77));
        send(&mut editor, Key::A, false, egui::Modifiers::NONE);
        assert_eq!(matrix(&editor), levels(0xfd, 0x7f));
        send(&mut editor, Key::Escape, true, egui::Modifiers::SHIFT);
        assert!(editor.keyboard_capture.is_none());
        assert_eq!(matrix(&editor), levels(0xff, 0xff));
    }

    #[test]
    fn shortcuts_rotate_the_placement_preview_and_toggle_analysis() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let press = |editor: &mut Workbench, key, modifiers| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events: vec![
                        egui::Event::ModifiersChanged(modifiers),
                        egui::Event::Key {
                            key,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers,
                        },
                    ],
                    ..Default::default()
                },
                |_| editor.shortcuts(&ctx),
            );
            output.textures_delta.clear();
        };
        let none = egui::Modifiers::NONE;
        let original = editor.circuit.nodes[2].rotation;
        editor.change_tool(Tool::Place(Kind::Not));
        press(&mut editor, Key::R, none);
        assert_eq!(editor.placement_rotation, 1);
        assert_eq!(editor.circuit.nodes[2].rotation, original);
        let view = View {
            origin: Pos2::ZERO,
            zoom: 1.0,
        };
        editor.canvas_click(&view, pos2(500.0, 100.0), false);
        assert_eq!(editor.circuit.nodes.last().unwrap().rotation, 1);
        press(&mut editor, Key::R, egui::Modifiers::SHIFT);
        assert_eq!(editor.circuit.nodes.last().unwrap().rotation, 0);
        assert_eq!(editor.placement_rotation, 0);

        press(&mut editor, Key::W, none);
        assert!(editor.tool == Tool::Wire);
        press(&mut editor, Key::V, none);
        assert!(editor.tool == Tool::Select);
        press(&mut editor, Key::F6, none);
        assert!(editor.analysis == Some(Analysis::Timing));
        press(&mut editor, Key::F9, none);
        assert!(editor.analysis == Some(Analysis::Truth));

        let zoom = editor.zoom;
        press(
            &mut editor,
            Key::Plus,
            egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        );
        assert!(editor.zoom > zoom);
        assert!(!editor.fit);
        press(&mut editor, Key::Minus, egui::Modifiers::COMMAND);
        assert!((editor.zoom - zoom).abs() < f32::EPSILON * 2.0);

        editor.load(Example::Counter.circuit(), "Counter".into(), None);
        let clock = editor
            .circuit
            .nodes
            .iter()
            .position(|node| node.kind == Kind::Clock)
            .unwrap();
        let before = editor.signal(clock);
        press(&mut editor, Key::C, none);
        assert_ne!(editor.signal(clock), before);
    }

    #[test]
    fn canvas_input_and_keyboard_shortcuts_work_together() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut time = 0.0;
        let mut frame = |events| {
            time += 1.0 / 60.0;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1352.0, 816.0))),
                    events,
                    time: Some(time),
                    ..Default::default()
                },
                |ui| editor.draw(ui),
            );
            output.textures_delta.clear();
            (
                editor.signal(1),
                editor.signal(4),
                editor.tool,
                editor.running,
            )
        };
        frame(Vec::new());
        frame(Vec::new());
        let pointer = pos2(335.0, 511.0);
        frame(vec![egui::Event::PointerMoved(pointer)]);
        let pointer_button = |pressed| egui::Event::PointerButton {
            pos: pointer,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![pointer_button(true)]);
        let (input, sum, _, _) = frame(vec![pointer_button(false)]);
        assert_eq!((input, sum), (Signal::Bits(1, 1), Signal::Bits(0, 1)));
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let (_, _, tool, _) = frame(vec![key(Key::W)]);
        assert!(tool == Tool::Wire);
        let (_, _, _, running) = frame(vec![key(Key::Space)]);
        assert!(!running);
    }
}
