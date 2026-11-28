use crate::analog::{Part as AnalogPart, TraceTarget as AnalogTraceTarget, format_quantity};
use crate::audio::AudioStatus;
use crate::bus::Splitter;
use crate::chips;
use crate::circuit::{
    BUTTON_CYCLES, ButtonMode, Circuit, CircuitEdit, GRID, Kind, MAX_DELAY_CYCLES,
    MAX_PACED_CLOCK_HZ, MAX_RECTANGLE_STROKE, Node, NumberFormat, Point, RECTANGLE_SIZE, ShiftMode,
    Signal, mask, number,
};
use crate::examples::Example;
use crate::keycapture;
use crate::keypad::KeypadMode;
use crate::matrix::{MAX_MATRIX_SIZE, MatrixProtocol, MatrixSettings};
use crate::package::{MAX_PACKAGE_PINS, MAX_PIN_SPACING, Package};
use crate::paint::{
    self, BG, BLUE, BORDER, CanvasBackground, DIM, Icon, MINT, MINT_BG, MUTED, ORANGE, PANEL, RED,
    SURFACE, TEXT, TOP, View, icon, label, mono, signal_color,
};
use crate::rom::{MAX_ADDRESS_BITS, RomImage};
use crate::runtime::{
    Command, DEFAULT_DIGITAL_KERNEL, Runtime, SAMPLE_INTERVAL, SimulationFrame, TruthTask,
};
use crate::scene::{Scene, world_pos};
use crate::sim::{Kernel, SignalView, TruthTable};
use crate::snapshot;
use crate::subcircuit::{self, Module};
use crate::terminal::{self, KeyboardMode, TelnetStatus};
use crate::timing::{self, TimingView};
use crate::ui::{
    TabStrip, bar_button, bar_button_sized, card_frame, divider, focus_outline, icon_button,
    panel_frame, property_row, section, segments, settings_card, settings_row, settings_window,
    text, visible_rows,
};
use eframe::egui::{
    self, Align, Align2, Color32, Context, FontId, Frame, Key, Layout, Margin, Painter,
    PointerButton, Pos2, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Weak};
use std::time::{Duration, Instant};

#[path = "workbench/analog.rs"]
mod analog_ui;

#[path = "workbench/example_browser.rs"]
mod example_browser;
#[path = "workbench/model_inspector.rs"]
mod model_inspector;
#[path = "workbench/memory.rs"]
mod memory;
#[path = "workbench/region.rs"]
mod region;
use region::{Motion, Region, Transform};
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

#[derive(Clone, Copy)]
enum Action {
    New,
    NewAnalog,
    RcExample,
    AnalogExample(crate::analog::examples::Example),
    Open,
    Import,
    Example(Example),
    InstalledExample(usize),
    OpenModule(usize),
    Quit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Analysis {
    Truth,
    Timing,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Library {
    All,
    Io,
    Gates,
    More,
    Chips,
}

const DIGITAL_COMPONENT_GROUPS: &[(&str, &[Kind], Library)] = {
    use Kind::*;
    &[
        (
            "Inputs & sources",
            &[
                Input,
                Button,
                ResetButton,
                StartupReset,
                DipSwitch,
                DigitKeypad,
                Keyboard,
                Clock,
                Constant,
            ],
            Library::Io,
        ),
        (
            "Outputs & displays",
            &[
                Led,
                RgbLed,
                PolarityLed,
                LightBulb,
                LedArray,
                MatrixDisplay,
                Probe,
                SevenSegment,
                HexDisplay,
                SixteenSegment,
                Output,
            ],
            Library::Io,
        ),
        (
            "Interfaces & audio",
            &[Terminal, ParallelTerminal, Speaker],
            Library::Io,
        ),
        ("Logic gates", Kind::GATES, Library::Gates),
        (
            "Buffers & drivers",
            &[Buffer, DelayedBuffer, PropagationDelay, Driver],
            Library::Gates,
        ),
        (
            "Signal routing",
            &[
                Mux,
                PriorityEncoder,
                PinPriorityEncoder,
                Demux,
                Decoder,
                Splitter,
                BusTransceiver,
                Tunnel,
                BitSelect,
            ],
            Library::More,
        ),
        (
            "Arithmetic & bits",
            &[
                Add,
                Subtract,
                Multiply,
                Divide,
                DigitalDivide,
                Compare,
                Negate,
                BitCount,
                BitExtend,
                Shift,
                Prng,
            ],
            Library::More,
        ),
        (
            "Flip-flops & latches",
            &[
                Dff, DffAsync, JkFlipFlop, JkAsync, TFlipFlop, DLatch, SrLatch, SrFlipFlop,
            ],
            Library::More,
        ),
        (
            "Registers & counters",
            &[Register, ShiftRegister, Counter, CounterPreset],
            Library::More,
        ),
        (
            "Processors & memory",
            &[
                Mos6502,
                RegisterBank,
                Sram,
                RamAsync,
                RamDual,
                RamBlock,
                RamDualAccess,
                RamSingle,
                RamSelected,
                Eeprom,
                Rom,
                RomDual,
                LookupTable,
                SdCard,
            ],
            Library::More,
        ),
        (
            "Power & pulls",
            &[Ground, Power, PowerCheck, PullUp, PullDown],
            Library::More,
        ),
        (
            "Diodes & links",
            &[DiodeForward, DiodeBackward, Fuse],
            Library::More,
        ),
        ("Annotations", &[Note, Rectangle, NoConnect], Library::More),
    ]
};

static ANALOG_COMPONENT_GROUPS: LazyLock<Vec<(&str, Vec<Kind>)>> = LazyLock::new(|| {
    AnalogPart::GROUPS
        .iter()
        .map(|&(title, parts)| (title, parts.iter().copied().map(Kind::Analog).collect()))
        .chain([("Annotations", vec![Kind::Note, Kind::Rectangle])])
        .collect()
});

struct LibraryResults {
    analog: bool,
    category: Option<&'static str>,
    filter: Library,
    query: String,
    groups: Arc<[LibraryGroup]>,
}

enum LibraryGroup {
    Parts(&'static str, Library, Vec<Kind>),
    Chips(&'static str, Vec<usize>),
}

impl LibraryResults {
    fn new(analog: bool, category: Option<&'static str>, filter: Library, query: &str) -> Self {
        let key = query.to_lowercase();
        let sections = DIGITAL_COMPONENT_GROUPS
            .iter()
            .copied()
            .filter(|_| !analog)
            .chain(
                ANALOG_COMPONENT_GROUPS
                    .iter()
                    .filter(|_| analog)
                    .map(|(title, parts)| (*title, parts.as_slice(), Library::All)),
            );
        let mut groups = Vec::new();
        for (name, parts, section_filter) in sections {
            if if analog {
                category.is_some_and(|category| category != name)
            } else {
                filter != Library::All && filter != section_filter
            } {
                continue;
            }
            let category_matches = key.is_empty() || name.to_lowercase().contains(&key);
            let rows: Vec<_> = parts
                .iter()
                .copied()
                .filter(|kind| {
                    category_matches
                        || kind.name().to_lowercase().contains(&key)
                        || kind.id().to_lowercase().contains(&key)
                        || matches!(kind, Kind::Analog(part) if part.search_aliases().contains(&key))
                })
                .collect();
            if !rows.is_empty() {
                groups.push(LibraryGroup::Parts(name, section_filter, rows));
            }
        }
        if !analog && (filter == Library::Chips || filter == Library::All && !key.is_empty()) {
            for &name in chips::Chip::CATEGORIES {
                let category_matches = key.is_empty() || name.to_lowercase().contains(&key);
                let rows: Vec<_> = chips::CATALOG
                    .iter()
                    .enumerate()
                    .filter_map(|(index, chip)| {
                        (chip.category() == name
                            && (category_matches
                                || chip.number.contains(&key)
                                || chip.description.to_lowercase().contains(&key)))
                        .then_some(index)
                    })
                    .collect();
                if !rows.is_empty() {
                    groups.push(LibraryGroup::Chips(name, rows));
                }
            }
        }
        Self {
            analog,
            category,
            filter,
            query: query.to_owned(),
            groups: groups.into(),
        }
    }
}

struct Drag {
    press: Pos2,
    single_node: Option<usize>,
    region: Region,
    motion: Option<Motion>,
    delta: Point,
}

struct Marquee {
    start: Pos2,
    end: Pos2,
    extend: bool,
}

struct RectangleResize {
    index: usize,
    corner: [bool; 2],
    press: Pos2,
    delta: Point,
}

struct MatrixTexture {
    pixels: Weak<Vec<u32>>,
    handle: egui::TextureHandle,
}

const RECTANGLE_CORNERS: [[bool; 2]; 4] =
    [[false, false], [true, false], [false, true], [true, true]];

fn rectangle_corner(node: &Node, [right, bottom]: [bool; 2]) -> Point {
    node.transform(Point(
        i32::from(right) * node.dimensions.0 * GRID,
        i32::from(bottom) * node.dimensions.1 * GRID,
    ))
}

impl RectangleResize {
    fn draft(&self, node: &Node) -> Node {
        let x = node.transform(Point(1, 0)).sub(node.pos);
        let y = node.transform(Point(0, 1)).sub(node.pos);
        let local_delta = |axis: Point| (axis.0 * self.delta.0 + axis.1 * self.delta.1) / GRID;
        let resize = |size: i32, axis, high| {
            let change = local_delta(axis) * if high { 1 } else { -1 };
            (size + change).clamp(*RECTANGLE_SIZE.start(), *RECTANGLE_SIZE.end())
        };
        let [right, bottom] = self.corner;
        let width = resize(node.dimensions.0, x, right);
        let height = resize(node.dimensions.1, y, bottom);
        let mut draft = node.clone();
        draft.dimensions = Point(width, height);
        draft.pos = node.transform(Point(
            i32::from(!right) * (node.dimensions.0 - width) * GRID,
            i32::from(!bottom) * (node.dimensions.1 - height) * GRID,
        ));
        draft
    }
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
        if self.package.count % 2 != 0 {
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
    scene: Arc<Scene>,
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
    library: Library,
    analog_category: Option<&'static str>,
    search: String,
    library_results: Option<LibraryResults>,
    property: Option<PropertyDraft>,
    placing_module: Option<Arc<Module>>,
    placement_rotation: u8,
    wire_start: Option<Point>,
    wire_flip: bool,
    drag: Option<Drag>,
    marquee: Option<Marquee>,
    canvas_bounds: Option<Rect>,
    rectangle_resize: Option<RectangleResize>,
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
            library: Library::All,
            analog_category: None,
            search: String::new(),
            library_results: None,
            property: None,
            placing_module: None,
            placement_rotation: 0,
            wire_start: None,
            wire_flip: false,
            drag: None,
            marquee: None,
            canvas_bounds: None,
            rectangle_resize: None,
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

    fn dirty(&self) -> bool {
        if let Some(dirty) = self.dirty_cache.get() {
            return dirty;
        }
        let dirty = self.circuit != self.saved;
        self.dirty_cache.set(Some(dirty));
        dirty
    }
    fn displayed_title(&self) -> &str {
        &self.title
    }

    fn load(&mut self, circuit: Circuit, title: String, path: Option<PathBuf>) {
        self.release_keyboard();
        self.release_control();
        self.set_analysis_mode(None);
        if self.circuit.analog.is_some() != circuit.analog.is_some() {
            self.search.clear();
            self.library = Library::All;
        }
        self.simulation_settings = simulation_settings::Panel::default();
        self.circuit = circuit;
        self.saved = self.circuit.clone();
        self.dirty_cache.set(Some(false));
        self.title = title;
        self.example = None;
        self.path = path;
        self.live_input = None;
        self.memory_viewer = None;
        self.instruction_window = None;
        self.chip_editor = None;
        self.finder = None;
        self.tabs = vec![CanvasTab::new(1, "Circuit", None)];
        self.active_tab = 0;
        self.next_view_id = 2;
        self.select(None);
        self.canvas_bounds = None;
        self.change_tool(Tool::Select);
        self.undo.clear();
        self.redo.clear();
        self.fit = true;
        self.rebuild(false, None);
        let unsupported = self.circuit.unsupported();
        self.notice = (unsupported > 0).then(|| {
            format!("{unsupported} unsupported part(s) or settings. Results may be incomplete.")
        });
    }

    fn open_path(&mut self, path: PathBuf) {
        match crate::import::open(&path) {
            Ok(opened) => {
                let title = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let native = opened.format == crate::import::Format::Native;
                self.load(opened.circuit, title, native.then_some(path));
                if !native {
                    self.imported(opened.format, opened.report);
                }
            }
            Err(message) => self.notice = Some(format!("Could not open circuit. {message}")),
        }
    }

    /// Reports the outcome of an import. The circuit stays untitled so the
    /// first save asks for a native file name.
    fn imported(&mut self, format: crate::import::Format, report: crate::import::Report) {
        let lines = report.lines();
        self.notice = Some(format!(
            "Imported from {}. Save to keep it as a Logicraft circuit.",
            format.name()
        ));
        self.import_report = (!lines.is_empty()).then(|| (format.name(), lines));
    }

    fn import_report_dialog(&mut self, ctx: &Context) {
        let Some((format, lines)) = &self.import_report else {
            return;
        };
        let mut close = false;
        let dialog = egui::Modal::new(egui::Id::new("import report")).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.heading(format!("Imported from {format}"));
            ui.label(format!(
                "{} item(s) have no counterpart and were not carried over.",
                lines.len()
            ));
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for line in lines {
                        ui.label(line);
                    }
                });
            ui.add_space(9.0);
            ui.horizontal(|ui| {
                if ui.button("Close").clicked() {
                    close = true;
                }
                if ui.button("Copy report").clicked() {
                    ui.ctx().copy_text(lines.join("\n"));
                }
            });
        });
        if close || dialog.should_close() {
            self.import_report = None;
        }
    }

    fn action(&mut self, action: Action, ctx: &Context) {
        if self.dirty() {
            self.pending = Some(action);
        } else {
            self.perform(action, ctx);
        }
    }

    fn perform(&mut self, action: Action, ctx: &Context) {
        self.pending = None;
        match action {
            Action::New => self.load(Circuit::default(), "Untitled".into(), None),
            Action::NewAnalog => {
                self.load(Circuit::analog_circuit(), "Untitled analog".into(), None)
            }
            Action::RcExample => {
                let (circuit, input, output) = analog_ui::rc_example();
                self.load(circuit, "RC low-pass filter".into(), None);
                if !self.running {
                    self.toggle_run();
                }
                self.trace_analog(AnalogTraceTarget::Voltage(input), "Vin".into());
                self.trace_analog(AnalogTraceTarget::Voltage(output), "Vout".into());
            }
            Action::AnalogExample(example) => match example.circuit() {
                Ok(circuit) => {
                    let traces = example.traces(&circuit);
                    self.load(circuit, example.title.into(), None);
                    if !self.running {
                        self.toggle_run();
                    }
                    for channel in traces {
                        self.trace_analog(channel.target, channel.label);
                    }
                }
                Err(error) => self.notice = Some(format!("Could not open {}. {error}", example.id)),
            },
            Action::Example(example) => {
                self.load(example.circuit(), example.title().into(), None);
                self.example = Some(example);
                if !self.running {
                    self.running = true;
                    self.command(Command::Run(true));
                }
                self.signals_tab = false;
                if example == Example::HalfAdder {
                    self.selected = Some(Selected::Node(2));
                }
                ctx.request_repaint();
            }
            Action::InstalledExample(index) => {
                if let Some(catalog) = &self.example_browser.catalog {
                    let title = catalog.entries[index].display_title.clone();
                    match catalog.load(index) {
                        Ok(circuit) => self.load(circuit, title, None),
                        Err(error) => {
                            self.notice = Some(format!("Could not open {title}. {error}"))
                        }
                    }
                }
            }
            Action::OpenModule(i) => {
                if let Some(module) = self
                    .circuit
                    .nodes
                    .get(i)
                    .and_then(|node| node.module.as_ref())
                {
                    if module.embedded {
                        // An embedded definition has no file of its own.
                        let title = self.circuit.nodes[i].name().to_owned();
                        self.load(module.circuit.clone(), title, None);
                        self.notice = Some(
                            "Opened a copy of the embedded definition. Save it to a file to reuse it."
                                .into(),
                        );
                    } else {
                        self.open_path(module.path.clone());
                    }
                }
            }
            Action::Open => {
                if let Some(file) = rfd::FileDialog::new()
                    .add_filter("Logicraft circuits", &[crate::format::EXTENSION])
                    .pick_file()
                {
                    self.open_path(file);
                }
            }
            Action::Import => {
                if let Some(file) = rfd::FileDialog::new()
                    .add_filter(
                        "Circuits from other applications",
                        crate::import::EXTENSIONS,
                    )
                    .pick_file()
                {
                    self.open_path(file);
                }
            }
            Action::Quit => {
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn save(&mut self, as_new: bool) -> bool {
        let (format, extension) = ("Logicraft circuit", crate::format::EXTENSION);
        let path = if as_new || self.path.is_none() {
            rfd::FileDialog::new()
                .add_filter(format, &[extension])
                .set_file_name(format!("{}.{extension}", self.title))
                .save_file()
                .map(|path| {
                    if path.extension().is_none() {
                        path.with_extension(extension)
                    } else {
                        path
                    }
                })
        } else {
            self.path.clone()
        };
        let Some(path) = path else {
            return false;
        };
        match self.circuit.save(&path) {
            Ok(()) => {
                self.title = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                self.path = Some(path);
                self.example = None;
                self.saved = self.circuit.clone();
                self.dirty_cache.set(Some(false));
                self.notice = Some("Circuit saved.".into());
                true
            }
            Err(message) => {
                self.notice = Some(format!("Could not save circuit. {message}"));
                false
            }
        }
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
        self.rectangle_resize = None;
        self.drag = None;
        self.marquee = None;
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
            self.drag = None;
            self.marquee = None;
            self.wire_start = None;
            self.rebuild(false, None);
        }
    }

    fn select(&mut self, sel: Option<Selected>) {
        if !matches!((self.selected, sel), (Some(Selected::Node(a)), Some(Selected::Node(b))) if a == b)
        {
            self.property = None;
            self.rectangle_resize = None;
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
                || Arc::new(Scene::new(&module.circuit)),
                |target| target.scene.clone(),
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
        self.drag = None;
        self.marquee = None;
        self.rectangle_resize = None;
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
                        circuit.move_node(index, node.pos.add(delta), node.rotation);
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

    fn set_analysis(&mut self, action: Analysis) {
        self.set_analysis_mode((self.analysis != Some(action)).then_some(action));
    }

    fn set_analysis_mode(&mut self, mode: Option<Analysis>) {
        let trace = mode == Some(Analysis::Timing);
        if trace != (self.analysis == Some(Analysis::Timing)) {
            if !trace {
                self.scope_expanded = false;
            }
            if self.circuit.analog.is_none() {
                if !trace {
                    self.timing_view.channels_changed();
                }
                self.command(Command::ShowTrace(trace));
            } else if !trace {
                self.analog_timing_view = timing::ScopeView::default();
                self.command(Command::ClearAnalogTraces);
            }
        }
        self.analysis = mode;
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
        if let Some(action) = self.pending {
            egui::Modal::new(egui::Id::new("save changes")).show(&ctx, |ui| {
                ui.heading("Save changes?");
                ui.label(format!("“{}” has unsaved edits.", self.title));
                ui.add_space(9.0);
                ui.horizontal(|ui| {
                    if ui.button("Save").clicked() && self.save(false) {
                        self.perform(action, &ctx);
                    }
                    if ui.button("Discard changes").clicked() {
                        self.perform(action, &ctx);
                    }
                    if ui.button("Cancel").clicked() {
                        self.pending = None;
                    }
                });
            });
        }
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
    fn file_controls(&mut self, ui: &mut Ui, compact: bool) {
        let file = toolbar_button(
            ui,
            Icon::Open,
            "File",
            57.0,
            false,
            true,
            "Open, save, or browse example circuits",
        );
        const FILE_MENU_WIDTH: f32 = 172.0;
        egui::Popup::menu(&file).width(FILE_MENU_WIDTH).show(|ui| {
            let item = |ui: &mut Ui, symbol, title, tip| {
                bar_button(ui, symbol, title, FILE_MENU_WIDTH, false, true, tip).clicked()
            };
            if item(
                ui,
                Icon::New,
                "New digital circuit",
                "Create an empty digital circuit",
            ) {
                self.action(Action::New, ui.ctx());
                ui.close();
            }
            if item(
                ui,
                Icon::Scope,
                "New analog circuit",
                "Create an empty analog circuit",
            ) {
                self.action(Action::NewAnalog, ui.ctx());
                ui.close();
            }
            if item(ui, Icon::Open, "Open…", "Open an analog or digital circuit") {
                self.action(Action::Open, ui.ctx());
                ui.close();
            }
            if item(
                ui,
                Icon::Open,
                "Import…",
                "Convert a circuit saved by another application",
            ) {
                self.action(Action::Import, ui.ctx());
                ui.close();
            }
            let examples = bar_button(
                ui,
                Icon::Open,
                "Browse examples",
                FILE_MENU_WIDTH,
                false,
                true,
                "Open a built-in analog or digital example",
            );
            icon(
                ui.painter(),
                examples.rect.right_center() - vec2(13.0, 0.0),
                12.0,
                MUTED,
                Icon::Next,
            );
            let chosen = egui::containers::menu::SubMenu::new()
                .show(ui, &examples, |ui| self.example_menu(ui));
            if let Some(action) = chosen.and_then(|submenu| submenu.inner) {
                self.action(action, ui.ctx());
                ui.close();
            }
            ui.separator();
            if item(ui, Icon::Save, "Save", "Save circuit") {
                self.save(false);
                ui.close();
            }
            if item(
                ui,
                Icon::Save,
                "Save as…",
                "Choose where to save the circuit",
            ) {
                self.save(true);
                ui.close();
            }
            ui.separator();
            if item(
                ui,
                Icon::Search,
                "Find component…",
                "Find a component in the circuit",
            ) {
                self.open_finder();
                ui.close();
            }
            if self.module_view().is_none()
                && item(
                    ui,
                    Icon::Chip,
                    "Chip pin layout…",
                    "Edit the chip pin layout",
                )
            {
                self.chip_editor = Some(ChipEditor::new(&self.circuit));
                ui.close();
            }
        });
        divider(ui);
        let title = self.displayed_title();
        if self.circuit.analog.is_some() {
            ui.label(RichText::new("Analog").size(11.5).strong().color(MINT))
                .on_hover_text("CircuitJS1-based analog kernel");
        }
        let dirty = self.dirty();
        let caption = if dirty {
            format!("{title} *")
        } else {
            title.to_owned()
        };
        let tooltip = if dirty {
            format!("{title} (unsaved changes)")
        } else if self.example.is_some() {
            format!("{title} (example)")
        } else {
            title.to_owned()
        };
        let title_width = if compact { 104.0 } else { 148.0 };
        ui.add_sized(
            [title_width, 24.0],
            egui::Label::new(RichText::new(caption).size(13.0).strong()).truncate(),
        )
        .on_hover_text(tooltip);
        divider(ui);
    }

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

    fn library(&mut self, ui: &mut Ui) {
        let analog = self.circuit.analog.is_some();
        ui.add(
            egui::Label::new(RichText::new("Components").size(17.0).strong()).sense(Sense::click()),
        )
        .context_menu(|ui| {
            if ui.button("Hide component library").clicked() {
                self.panels.library = false;
                ui.close();
            }
        });
        ui.add_space(4.0);
        card_frame(BG, 6, Margin::symmetric(9, 1)).show(ui, |ui| {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(16., 28.), Sense::hover());
                icon(ui.painter(), rect.center(), 16.0, DIM, Icon::Search);
                ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .hint_text(if analog {
                            "Find an analog component"
                        } else if self.library == Library::Chips {
                            "Find a 74xx chip"
                        } else {
                            "Find a component"
                        })
                        .frame(Frame::NONE)
                        .desired_width(f32::INFINITY),
                );
            });
        });
        ui.add_space(3.0);
        if analog && ui.small_button("Model libraries…").clicked() {
            self.model_libraries.open();
        }
        if !analog {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                let filters = [
                    ("All", Library::All),
                    ("I/O", Library::Io),
                    ("Gates", Library::Gates),
                    ("Circuits", Library::More),
                    ("74xx", Library::Chips),
                ];
                for (title, filter) in filters {
                    let selected = self.library == filter;
                    if ui
                        .add(
                            egui::Button::new(RichText::new(title).size(11.5).color(if selected {
                                MINT
                            } else {
                                MUTED
                            }))
                            .frame(selected)
                            .fill(if selected {
                                MINT_BG
                            } else {
                                Color32::TRANSPARENT
                            })
                            .min_size(vec2(33.0, 24.0)),
                        )
                        .clicked()
                    {
                        self.library = filter;
                    }
                }
            });
        } else {
            egui::ComboBox::from_id_salt("analog_component_category")
                .selected_text(self.analog_category.unwrap_or("All categories"))
                .width((ui.available_width() - 8.0).max(0.0))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.analog_category, None, "All categories");
                    for &(title, _) in AnalogPart::GROUPS {
                        ui.selectable_value(&mut self.analog_category, Some(title), title);
                    }
                    ui.selectable_value(
                        &mut self.analog_category,
                        Some("Annotations"),
                        "Annotations",
                    );
                });
        }
        ui.add_space(4.0);
        let footer_height = if analog { 0.0 } else { 44.0 };
        let full = ui.available_height();
        let query = self.search.trim();
        if self.library_results.as_ref().is_none_or(|results| {
            results.analog != analog
                || results.category != self.analog_category
                || results.filter != self.library
                || results.query != query
        }) {
            self.library_results = Some(LibraryResults::new(
                analog,
                self.analog_category,
                self.library,
                query,
            ));
        }
        let groups = Arc::clone(&self.library_results.as_ref().unwrap().groups);
        egui::ScrollArea::vertical()
            .max_height((full - footer_height).max(50.0))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for group in &*groups {
                    ui.add_space(4.0);
                    match group {
                        LibraryGroup::Parts(name, filter, parts) => {
                            section(ui, name);
                            ui.add_space(1.0);
                            ui.scope(|ui| {
                                ui.spacing_mut().item_spacing.y = 3.0;
                                visible_rows(ui, 29.0, parts.len(), |ui, row| {
                                    let kind = parts[row];
                                    let (rect, response) = ui.allocate_exact_size(
                                        vec2(ui.available_width(), 29.0),
                                        Sense::click(),
                                    );
                                    let selected = self.tool == Tool::Place(kind);
                                    let tint = if selected || *filter == Library::Io {
                                        MINT
                                    } else {
                                        BLUE
                                    };
                                    let painter = library_row(
                                        ui,
                                        rect,
                                        kind,
                                        tint,
                                        selected,
                                        response.hovered(),
                                    );
                                    let title = paint::one_line(
                                        &painter,
                                        kind.name(),
                                        FontId::proportional(13.0),
                                        TEXT,
                                        (rect.width() - 42.0).max(1.0),
                                    );
                                    painter.galley(
                                        pos2(
                                            rect.left() + LIBRARY_LABEL_X,
                                            rect.center().y - title.size().y / 2.0,
                                        ),
                                        title,
                                        TEXT,
                                    );
                                    response.widget_info(|| {
                                        egui::WidgetInfo::labeled(
                                            egui::WidgetType::Button,
                                            true,
                                            kind.name(),
                                        )
                                    });
                                    if response
                                        .on_hover_ui(|ui| {
                                            ui.strong(kind.name());
                                            ui.label(kind.description());
                                        })
                                        .clicked()
                                    {
                                        self.change_tool(Tool::Place(kind));
                                    }
                                });
                            });
                            ui.add_space(5.0);
                        }
                        LibraryGroup::Chips(name, entries) => {
                            section(ui, name);
                            visible_rows(ui, 36.0, entries.len(), |ui, row| {
                                let index = entries[row];
                                let chip = &chips::CATALOG[index];
                                let placing = self.placing_module.as_ref().is_some_and(|module| {
                                    module.built_in
                                        && module.path.file_stem().and_then(|part| part.to_str())
                                            == Some(chip.number)
                                });
                                if chip_library_item(ui, chip, placing).clicked() {
                                    self.change_tool(Tool::Place(Kind::Subcircuit));
                                    self.placing_module = Some(chips::definition(index));
                                }
                            });
                        }
                    }
                }
                if groups.is_empty() {
                    text(ui, "No matching components.", 13.0, MUTED);
                }
            });
        if analog {
            return;
        }
        ui.separator();
        if bar_button(
            ui,
            Icon::Plus,
            "Insert subcircuit…",
            ui.available_width(),
            self.placing_module
                .as_ref()
                .is_some_and(|module| !module.built_in),
            true,
            "Choose a saved circuit to use as a component",
        )
        .clicked()
        {
            self.choose_subcircuit();
        }
    }

    fn example_menu(&mut self, ui: &mut Ui) -> Option<Action> {
        let mut chosen = None;
        if ui.button("Digital example library…").clicked() {
            self.example_browser.open();
            ui.close();
        }
        ui.separator();
        ui.menu_button("Digital", |ui| {
            for &(category, examples) in Example::GROUPS {
                ui.menu_button(category, |ui| {
                    for &example in examples {
                        if ui
                            .selectable_label(self.example == Some(example), example.title())
                            .on_hover_text(example.hint())
                            .clicked()
                        {
                            chosen = Some(Action::Example(example));
                            ui.close();
                        }
                    }
                });
            }
            if chosen.is_some() {
                ui.close();
            }
        });
        ui.menu_button("Analog", |ui| {
            if ui.button("RC filter with live scope").clicked() {
                chosen = Some(Action::RcExample);
                ui.close();
            }
            ui.separator();
            for &(category, examples) in crate::analog::examples::Example::GROUPS {
                ui.menu_button(category, |ui| {
                    for &example in examples {
                        if ui.button(example.title).clicked() {
                            chosen = Some(Action::AnalogExample(example));
                            ui.close();
                        }
                    }
                });
            }
            if chosen.is_some() {
                ui.close();
            }
        });
        if chosen.is_some() {
            ui.close();
        }
        chosen
    }

    fn choose_subcircuit(&mut self) {
        let mut dialog = rfd::FileDialog::new()
            .add_filter("Logicraft circuits", &[crate::format::EXTENSION])
            .add_filter(
                "Circuits from other applications",
                crate::import::EXTENSIONS,
            );
        if let Some(directory) = self.path.as_deref().and_then(std::path::Path::parent) {
            dialog = dialog.set_directory(directory);
        }
        let Some(path) = dialog.pick_file() else {
            return;
        };
        match crate::import::module(&path) {
            Ok(module) => {
                if let Some(parent) = self.path.as_ref().and_then(|path| path.canonicalize().ok())
                    && module.depends_on(&parent)
                {
                    self.notice = Some("A circuit cannot contain itself.".into());
                    return;
                }
                self.change_tool(Tool::Place(Kind::Subcircuit));
                self.placing_module = Some(module);
            }
            Err(error) => self.notice = Some(format!("Could not insert subcircuit. {error}")),
        }
    }

    fn inspector(&mut self, ui: &mut Ui) {
        if self.circuit.analog.is_some() {
            self.analog_inspector(ui);
            return;
        }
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

    fn module_inspector(&mut self, ui: &mut Ui) {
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

    fn node_inspector(&mut self, ui: &mut Ui, index: usize) {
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
        if let Some(splitter) = &mut fields.splitter {
            if splitter_editor(ui, splitter) {
                draft.splitter = Some(Box::new(splitter.clone()));
            }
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
                                draft.rom = (image.len() != 0).then(|| Arc::new(image));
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

    fn instruction_dialog(&mut self, ctx: &Context) {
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

    fn memory_dialog(&mut self, ctx: &Context) {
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

    fn chip_layout_dialog(&mut self, ctx: &Context) {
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

    fn live_input_dialog(&mut self, ctx: &Context) {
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

// The Inspector already scrolls as a whole. Reserve the full row area and
// only create widgets inside its clip so large lists keep one scrollbar.
fn panel_rows(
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

fn csv_row(csv: &mut String, cells: impl IntoIterator<Item = impl AsRef<str>>) {
    for (index, cell) in cells.into_iter().enumerate() {
        if index != 0 {
            csv.push(',');
        }
        let cell = cell.as_ref();
        if cell.contains([',', '"', '\r', '\n']) {
            csv.push('"');
            csv.push_str(&cell.replace('"', "\"\""));
            csv.push('"');
        } else {
            csv.push_str(cell);
        }
    }
    csv.push_str("\r\n");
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

const LIBRARY_LABEL_X: f32 = 39.0;

fn library_row(
    ui: &Ui,
    rect: Rect,
    kind: Kind,
    tint: Color32,
    selected: bool,
    hovered: bool,
) -> egui::Painter {
    let painter = ui.painter().with_clip_rect(rect);
    if selected || hovered {
        painter.rect_filled(rect, 5.0, if selected { MINT_BG } else { SURFACE });
    }
    let tile = Rect::from_center_size(pos2(rect.left() + 15.0, rect.center().y), vec2(26.0, 25.0));
    painter.rect_filled(tile, 5.0, if selected { MINT_BG } else { SURFACE });
    paint::component_icon(&painter.with_clip_rect(tile), tile.center(), kind, tint);
    painter
}

fn chip_library_item(ui: &mut Ui, chip: &chips::Chip, selected: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = library_row(
        ui,
        rect,
        chip.palette_kind(),
        if selected { MINT } else { BLUE },
        selected,
        response.hovered(),
    );
    let x = rect.left() + LIBRARY_LABEL_X;
    mono(
        &painter,
        pos2(x, rect.top() + 10.0),
        Align2::LEFT_CENTER,
        chip.number,
        13.0,
        TEXT,
    );
    let description = paint::one_line(
        &painter,
        chip.description,
        FontId::proportional(11.0),
        MUTED,
        (rect.right() - x - 3.0).max(1.0),
    );
    painter.galley(
        pos2(x, rect.top() + 26.0 - description.size().y / 2.0),
        description,
        MUTED,
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, chip.number));
    response.on_hover_text(format!("{} · {}", chip.number, chip.description))
}

fn fast_clock(clock: &Node, running: bool) -> bool {
    clock.kind == Kind::Clock && clock.realtime && running && clock.frequency > 30
}

fn toggling_label(clock: &Node) -> String {
    if clock.clock_unpaced() {
        "Toggling (maximum speed)".to_owned()
    } else {
        format!(
            "Toggling ({})",
            format_quantity(f64::from(clock.frequency), "Hz")
        )
    }
}

fn clock_controls(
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

impl Workbench {
    fn fit_canvas(&mut self, rect: Rect) {
        let bounds = self.visible_scene().bounds;
        self.fit = false;
        if !bounds.is_finite() || bounds.is_negative() {
            self.zoom = 1.25;
            self.pan = Vec2::ZERO;
            return;
        }
        self.zoom = ((rect.width() - 108.0) / bounds.width().max(1.0))
            .min((rect.height() - 112.0) / bounds.height().max(1.0))
            .clamp(0.10, 1.45);
        self.pan = -bounds.center().to_vec2() * self.zoom - vec2(0.0, 12.0);
    }

    fn zoom_at(&mut self, at: Pos2, center: Pos2, factor: f32) {
        let new = (self.zoom * factor).clamp(0.10, 4.0);
        let origin = center + self.pan;
        self.pan = (at + (origin - at) * (new / self.zoom)) - center;
        self.zoom = new;
    }

    fn zoom_centered(&mut self, factor: f32) {
        self.fit = false;
        self.zoom_at(Pos2::ZERO, Pos2::ZERO, factor);
    }

    fn hit_node(&self, view: &View, pos: Pos2) -> Option<usize> {
        let point = view.world(pos);
        let margin = 5.0 / view.zoom;
        let nodes = &self.visible_circuit().nodes;
        let scene = self.visible_scene();
        scene
            .parts_in(Rect::from_pos(point).expand(margin))
            .rfind(|&index| {
                let part = &scene.parts[index];
                part.body.expand(margin).contains(point)
                    && (nodes[index].kind != Kind::Rectangle
                        || !part
                            .body
                            .shrink(margin.max(f32::from(nodes[index].rectangle.stroke_width)))
                            .contains(point))
            })
    }

    fn resize_handle_at(&self, view: &View, pointer: Pos2) -> Option<(usize, [bool; 2])> {
        let Some(Selected::Node(index)) = self.selected else {
            return None;
        };
        let node = &self.circuit.nodes[index];
        if node.kind != Kind::Rectangle {
            return None;
        }
        RECTANGLE_CORNERS
            .into_iter()
            .map(|corner| {
                (
                    corner,
                    view.at(rectangle_corner(node, corner)).distance_sq(pointer),
                )
            })
            .filter(|&(_, distance)| distance <= 11.0 * 11.0)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(corner, _)| (index, corner))
    }

    fn pin_at_pointer(
        &self,
        view: &View,
        pos: Pos2,
    ) -> Option<(usize, crate::circuit::Pin, Point)> {
        let point = view.world(pos);
        let radius = 10.0 / view.zoom;
        let scene = self.visible_scene();
        scene
            .parts_in(Rect::from_pos(point).expand(radius))
            .filter(|&index| scene.parts[index].extent.expand(radius).contains(point))
            .flat_map(|index| {
                scene.parts[index]
                    .pins
                    .iter()
                    .map(move |&(pin, position)| (index, pin, position))
            })
            .map(|entry| (world_pos(entry.2).distance_sq(point), entry))
            .filter(|(distance, _)| *distance <= radius * radius)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, entry)| entry)
    }

    fn hit_pin(&self, view: &View, pos: Pos2) -> Option<Point> {
        self.pin_at_pointer(view, pos).map(|(_, _, point)| point)
    }

    fn hit_wire(&self, view: &View, pos: Pos2) -> Option<usize> {
        let point = view.world(pos);
        let radius = 8.0 / view.zoom;
        let circuit = self.visible_circuit();
        let scene = self.visible_scene();
        scene
            .wires_in(Rect::from_pos(point).expand(radius))
            .filter(|&index| scene.wires[index].expand(radius).contains(point))
            .map(|index| {
                let wire = circuit.wires[index];
                (
                    index,
                    paint::segment_distance(point, world_pos(wire.0), world_pos(wire.1)),
                )
            })
            .filter(|(_, distance)| *distance <= radius)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index)
    }

    fn aim_wire(&self, view: &View, pos: Pos2) -> (Point, bool) {
        if let Some(point) = self.hit_pin(view, pos) {
            return (point, true);
        }
        if let Some(index) = self.hit_wire(view, pos) {
            let wire = self.circuit.wires[index];
            let snapped = view.snap(pos);
            if wire.contains(snapped) {
                return (snapped, true);
            }
            let a = view.at(wire.0);
            let b = view.at(wire.1);
            let vector = b - a;
            let t = ((pos - a).dot(vector) / vector.length_sq()).clamp(0.0, 1.0);
            let Point(dx, dy) = wire.1.sub(wire.0);
            let mut step_count = dx.abs();
            let mut rest = dy.abs();
            while rest != 0 {
                (step_count, rest) = (rest, step_count % rest);
            }
            if step_count > 0 {
                let i = (t * step_count as f32).round() as i32;
                return (
                    wire.0
                        .add(Point(i * (dx / step_count), i * (dy / step_count))),
                    true,
                );
            }
        }
        (view.snap(pos), false)
    }

    fn wire_route(&self, start: Point, end: Point) -> [Point; 3] {
        let bend = if self.wire_flip {
            Point(start.0, end.1)
        } else {
            Point(end.0, start.1)
        };
        [start, bend, end]
    }

    fn item_at(&self, view: &View, pointer: Pos2, body: Option<usize>) -> Option<Selected> {
        body.map(Selected::Node)
            .or_else(|| {
                self.pin_at_pointer(view, pointer)
                    .and_then(|(_, _, p)| {
                        let scene = self.visible_scene();
                        let position = world_pos(p);
                        scene.parts_in(Rect::from_pos(position)).rfind(|&index| {
                            let part = &scene.parts[index];
                            part.extent.contains(position)
                                && part.pins.iter().any(|(_, pin)| *pin == p)
                        })
                    })
                    .map(Selected::Node)
            })
            .or_else(|| self.hit_wire(view, pointer).map(Selected::Wire))
    }

    fn canvas_click(&mut self, view: &View, pointer: Pos2, double: bool) {
        let editable = self.module_view().is_none();
        if !editable && self.tool != Tool::Select {
            return;
        }
        match self.tool {
            Tool::Select => {
                let body = self.hit_node(view, pointer);
                let selected = self.item_at(view, pointer, body);
                self.select(selected);
                if let Some(Selected::Node(index)) = selected {
                    let node = &self.visible_circuit().nodes[index];
                    if double && node.module_usable() {
                        self.inspect_module_tab(index);
                        return;
                    }
                    if editable
                        && node.kind == Kind::DipSwitch
                        && let Some(bit) = paint::dip_bit_at(view, node, pointer)
                    {
                        if node.remember_dip {
                            let value = (node.initial ^ (1 << bit)) & mask(node.bits);
                            self.set_live_input(index, Signal::Bits(value, node.bits));
                        } else {
                            self.command(Command::ToggleBit(index, bit));
                        }
                        return;
                    }
                    if editable
                        && node.kind == Kind::DigitKeypad
                        && node.keypad_mode != KeypadMode::Tone
                        && let Some(digit) = paint::keypad_digit_at(view, node, pointer)
                    {
                        self.command(Command::ToggleBit(index, digit));
                        return;
                    }
                    if editable
                        && (node.kind == Kind::Keyboard
                            || node.kind == Kind::Terminal && node.terminal.tx)
                        && self.keyboard_capture.is_none()
                    {
                        let mode = if node.kind == Kind::Terminal {
                            KeyboardMode::Uart
                        } else {
                            node.terminal.keyboard_mode
                        };
                        self.keyboard_capture = Some(keycapture::Capture::new(
                            index,
                            mode,
                            paint::node_rect(view, node),
                        ));
                        return;
                    }
                    if editable
                        && matches!(node.kind, Kind::Analog(part) if node.analog.toggle_positions(part) > 0)
                        && body == Some(index)
                    {
                        self.command(Command::ToggleAnalogSwitch(index));
                    } else if editable && node.kind == Kind::Clock && body == Some(index) {
                        self.pulse_clock(index);
                    } else if editable && self.running && node.kind == Kind::Input {
                        self.activate_source(index);
                    }
                }
            }
            Tool::Wire => {
                let (point, attached) = self.aim_wire(view, pointer);
                if let Some(start) = self.wire_start {
                    if start == point {
                        if double {
                            self.wire_start = None;
                        }
                        return;
                    }
                    let path = self.wire_route(start, point);
                    self.edit(|c| c.wire_path(&path));
                    self.wire_start = if attached || double {
                        None
                    } else {
                        Some(point)
                    };
                } else if !double {
                    self.select(None);
                    self.wire_start = Some(point);
                }
            }
            Tool::Place(kind) => {
                let point = view.snap(pointer);
                let name = match kind {
                    Kind::DipSwitch => "DIP".into(),
                    Kind::LedArray => "LEDs".into(),
                    Kind::Input => format!(
                        "I{}",
                        self.circuit.nodes.iter().filter(|n| n.kind == kind).count() + 1
                    ),
                    Kind::Output => format!(
                        "O{}",
                        self.circuit.nodes.iter().filter(|n| n.kind == kind).count() + 1
                    ),
                    Kind::Clock => format!(
                        "CLK{}",
                        self.circuit.nodes.iter().filter(|n| n.kind == kind).count() + 1
                    ),
                    Kind::Note => "Note".into(),
                    _ => String::new(),
                };
                let mut node = if kind == Kind::Subcircuit {
                    let Some(definition) = self.placing_module.as_ref() else {
                        return;
                    };
                    subcircuit::component(Arc::clone(definition), point)
                } else {
                    Node::new(kind, point, name)
                };
                node.rotation = self.placement_rotation;
                node.realtime = kind == Kind::Clock;
                self.edit(|circuit| circuit.nodes.push(node));
                self.select(Some(Selected::Node(self.circuit.nodes.len() - 1)));
                if !double {
                    self.change_tool(Tool::Select);
                }
            }
            Tool::Pan => {}
        }
    }

    fn canvas(&mut self, ui: &mut Ui) {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        self.canvas_bounds = Some(rect);
        if self.fit {
            self.fit_canvas(rect);
        }
        let center = rect.center();
        let editable = self.module_view().is_none();
        let view = View {
            origin: center + self.pan,
            zoom: self.zoom,
        };
        let pointer = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|p| rect.contains(*p));
        let nav = Rect::from_min_size(
            pos2(rect.right() - 176.0, rect.bottom() - 52.0),
            vec2(158.0, 34.0),
        );
        let map = (self.panels.map && rect.width() >= 345.0 && rect.height() >= 210.0).then(|| {
            Rect::from_min_size(
                pos2(rect.right() - 184.0, rect.top() + 15.0),
                vec2(168.0, 110.0),
            )
        });
        let show_controls = self.panels.controls;
        let over_overlay =
            |p| show_controls && nav.contains(p) || map.is_some_and(|map| map.contains(p));
        let over_nav = pointer.is_some_and(over_overlay);
        let can_resize = editable && self.tool == Tool::Select;
        let shift = ui.input(|i| i.modifiers.shift);
        let mut button_gesture = self.held_control.is_some();
        if can_resize {
            let events = ui.input(|input| {
                input
                    .events
                    .iter()
                    .filter_map(|event| match event {
                        egui::Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            ..
                        } => Some((*pos, *pressed)),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            });
            for (pos, pressed) in events {
                if pressed
                    && self.held_control.is_none()
                    && !shift
                    && rect.contains(pos)
                    && !over_overlay(pos)
                    && (response.contains_pointer() || response.is_pointer_button_down_on())
                    && let Some(index) = self.hit_node(&view, pos)
                    && !self.region.contains(Selected::Node(index))
                {
                    let node = &self.circuit.nodes[index];
                    let control = if node.kind.button()
                        && paint::button_face(&view, node).contains(pos)
                    {
                        Some((
                            HeldControl::Button(index),
                            Command::ButtonPressed(index, true),
                        ))
                    } else if node.kind == Kind::Analog(AnalogPart::PushSwitch) {
                        Some((
                            HeldControl::AnalogButton(index),
                            Command::AnalogSwitchPressed(index, true),
                        ))
                    } else if node.kind == Kind::DigitKeypad && node.keypad_mode == KeypadMode::Tone
                    {
                        paint::keypad_digit_at(&view, node, pos).map(|key| {
                            (
                                HeldControl::ToneKey(index),
                                Command::KeypadTone(index, Some(key)),
                            )
                        })
                    } else {
                        None
                    };
                    if let Some((held, command)) = control {
                        self.select(Some(Selected::Node(index)));
                        self.held_control = Some(held);
                        button_gesture = true;
                        self.command(command);
                    }
                } else if !pressed {
                    self.release_control();
                }
            }
        }
        if self.held_control.is_some() && !ui.input(|input| input.pointer.primary_down()) {
            self.release_control();
        }
        let handle = pointer
            .filter(|_| can_resize && !over_nav)
            .and_then(|p| self.resize_handle_at(&view, p));
        if response.hovered() && !over_nav && self.drag.is_none() && self.marquee.is_none() {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
            if let Some(at) = pointer {
                if pinch != 1.0 {
                    self.zoom_at(at, center, pinch);
                } else {
                    self.pan += scroll;
                }
            }
            ui.ctx().set_cursor_icon(match self.tool {
                Tool::Pan => egui::CursorIcon::Grab,
                Tool::Select if pointer.is_some_and(|p| self.hit_node(&view, p).is_some()) => {
                    egui::CursorIcon::PointingHand
                }
                Tool::Select => egui::CursorIcon::Default,
                _ => egui::CursorIcon::Crosshair,
            });
        }
        if can_resize
            && !shift
            && !button_gesture
            && response.drag_started_by(PointerButton::Primary)
            && let Some(press) = ui
                .input(|i| i.pointer.press_origin())
                .filter(|&p| !over_overlay(p))
            && let Some((index, corner)) = self.resize_handle_at(&view, press)
        {
            self.rectangle_resize = Some(RectangleResize {
                index,
                corner,
                press,
                delta: Point::default(),
            });
        }
        let resize_handle = self
            .rectangle_resize
            .as_ref()
            .map(|resize| (resize.index, resize.corner))
            .or(handle);
        if let Some((index, [right, bottom])) = resize_handle {
            let node = &self.circuit.nodes[index];
            let corner = rectangle_corner(node, [right, bottom]);
            let anchor = rectangle_corner(node, [!right, !bottom]);
            ui.ctx()
                .set_cursor_icon(if (corner.0 < anchor.0) == (corner.1 < anchor.1) {
                    egui::CursorIcon::ResizeNwSe
                } else {
                    egui::CursorIcon::ResizeNeSw
                });
        }
        if let Some(resize) = &mut self.rectangle_resize {
            if let Some(at) = ui.input(|i| i.pointer.interact_pos()) {
                resize.delta = paint::snap_offset((at - resize.press) / self.zoom);
            }
            if response.drag_stopped_by(PointerButton::Primary) {
                let resize = self.rectangle_resize.take().unwrap();
                let draft = resize.draft(&self.circuit.nodes[resize.index]);
                self.edit_rectangle(resize.index, draft);
            }
        } else if response.dragged_by(PointerButton::Middle)
            || response.dragged_by(PointerButton::Secondary)
            || self.tool == Tool::Pan && response.dragged_by(PointerButton::Primary)
        {
            self.pan += response.drag_delta();
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if self.tool == Tool::Select && !button_gesture {
            if response.drag_started_by(PointerButton::Primary)
                && let Some(press) = ui.input(|i| i.pointer.press_origin())
                && rect.contains(press)
                && !over_overlay(press)
            {
                let hit = self.item_at(&view, press, self.hit_node(&view, press));
                let in_region = !self.region.is_empty()
                    && hit.map_or_else(
                        || {
                            self.region
                                .bounds(self.visible_scene())
                                .contains(view.world(press))
                        },
                        |item| self.region.contains(item),
                    );
                if shift || hit.is_none() && !in_region {
                    self.marquee = Some(Marquee {
                        start: press,
                        end: press,
                        extend: shift,
                    });
                } else if editable {
                    if !in_region {
                        self.select(hit);
                    }
                    let region = self.selection();
                    let single_node = match self.selected {
                        Some(Selected::Node(index)) => Some(index),
                        _ => None,
                    };
                    let motion = single_node
                        .is_none()
                        .then(|| Motion::new(&self.circuit, &self.scene, &region));
                    self.drag = Some(Drag {
                        press,
                        single_node,
                        region,
                        motion,
                        delta: Point::default(),
                    });
                }
            }
            if let Some(drag) = &mut self.drag
                && let Some(at) = ui.input(|i| i.pointer.interact_pos())
            {
                drag.delta = paint::snap_offset((at - drag.press) / self.zoom);
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            }
            if let Some(marquee) = &mut self.marquee {
                if let Some(at) = ui.input(|i| i.pointer.interact_pos()) {
                    marquee.end = rect.clamp(at);
                }
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            }
        }
        if response.drag_stopped_by(PointerButton::Primary) {
            if let Some(marquee) = self.marquee.take() {
                let bounds = Rect::from_two_pos(view.world(marquee.start), view.world(marquee.end));
                let mut region = Region::boxed(self.visible_scene(), bounds);
                if marquee.extend {
                    region.extend(self.selection());
                }
                self.select_region(region);
            }
            if let Some(drag) = self.drag.take()
                && drag.delta != Point::default()
            {
                if let Some(index) = drag.single_node {
                    self.edit(|circuit| {
                        let node = &circuit.nodes[index];
                        circuit.move_node(index, node.pos.add(drag.delta), node.rotation);
                    });
                } else if let Some(motion) = drag.motion {
                    self.apply_region_motion(
                        drag.region,
                        &motion,
                        Transform::Translate(drag.delta),
                    );
                }
            }
        } else if !ui.input(|i| i.pointer.primary_down()) {
            self.marquee = None;
            self.drag = None;
        }
        let double = response.double_clicked_by(PointerButton::Primary);
        if (double || response.clicked_by(PointerButton::Primary))
            && !over_nav
            && !button_gesture
            && (shift || handle.is_none())
            && let Some(p) = response.interact_pointer_pos()
        {
            if shift && self.tool == Tool::Select {
                if let Some(item) = self.item_at(&view, p, self.hit_node(&view, p)) {
                    let mut selection = self.selection();
                    selection.toggle(item);
                    self.select_region(selection);
                }
            } else {
                self.canvas_click(&view, p, double);
            }
            ui.ctx().request_repaint();
        }
        if response.secondary_clicked() && !over_nav {
            if self.wire_start.is_some() {
                self.wire_start = None;
            } else if matches!(self.tool, Tool::Place(_)) {
                self.change_tool(Tool::Select);
            } else if self.tool == Tool::Select
                && let Some(p) = response.interact_pointer_pos()
            {
                let hit = self.item_at(&view, p, self.hit_node(&view, p));
                let keep_region = !self.region.is_empty()
                    && hit.map_or_else(
                        || {
                            self.region
                                .bounds(self.visible_scene())
                                .contains(view.world(p))
                        },
                        |item| self.region.contains(item),
                    );
                if !keep_region {
                    self.select(hit);
                }
            }
        }
        if self.tool == Tool::Select {
            let trace_point = response
                .interact_pointer_pos()
                .filter(|_| response.secondary_clicked())
                .and_then(|pointer| {
                    self.pin_at_pointer(&view, pointer)
                        .map(|(index, pin, point)| {
                            let node = &self.visible_circuit().nodes[index];
                            (
                                point,
                                format!("{} {}", node.display_label(), node.pin_name(&pin)),
                            )
                        })
                        .or_else(|| {
                            self.hit_wire(&view, pointer).map(|index| {
                                let point = self.visible_circuit().wires[index].0;
                                (point, format!("Wire {},{}", point.0, point.1))
                            })
                        })
                });
            let trace_id = response.id.with("timing target");
            if response.secondary_clicked() {
                ui.data_mut(|data| {
                    if let Some(point) = trace_point {
                        data.insert_temp(trace_id, point);
                    } else {
                        data.remove::<(Point, String)>(trace_id);
                    }
                });
            }
            response.context_menu(|ui| {
                let trace_point = ui.data_mut(|data| data.get_temp::<(Point, String)>(trace_id));
                if self.circuit.analog.is_some() {
                    if let Some((point, label)) = &trace_point
                        && ui.button("Plot voltage in scope").clicked()
                    {
                        self.trace_analog(AnalogTraceTarget::Voltage(*point), label.clone());
                        ui.close();
                    }
                } else if let Some((point, label)) = trace_point
                    && ui.button("Add to timing view").clicked()
                {
                    let (instance, label) = if let Some(view) = self.module_view() {
                        (
                            view.path.clone(),
                            format!(
                                "{} {:?} · {label}",
                                self.tabs[self.active_tab].label(),
                                view.path
                            ),
                        )
                    } else {
                        (Vec::new(), label)
                    };
                    self.timing_view = TimingView::default();
                    self.set_analysis_mode(Some(Analysis::Timing));
                    self.command(Command::TraceNet {
                        instance,
                        point,
                        label,
                    });
                    ui.close();
                }
                if let Some(Selected::Node(i)) = self.selected {
                    if self
                        .visible_circuit()
                        .nodes
                        .get(i)
                        .is_some_and(Node::module_usable)
                        && ui.button("Inspect in new view").clicked()
                    {
                        self.inspect_module_tab(i);
                        ui.close();
                    }
                }
                if self.has_selection() {
                    ui.separator();
                    if ui.button("Copy").clicked() {
                        self.copy_selection(ui.ctx());
                        ui.close();
                    }
                    if editable {
                        if ui.button("Cut").clicked() {
                            if self.copy_selection(ui.ctx()) {
                                self.delete();
                            }
                            ui.close();
                        }
                        if ui.button("Rotate").clicked() {
                            self.rotate(false);
                            ui.close();
                        }
                        if ui.button("Duplicate").clicked() {
                            self.duplicate_selection();
                            ui.close();
                        }
                        if ui.button("Delete").clicked() {
                            self.delete();
                            ui.close();
                        }
                    }
                }
                if editable && ui.button("Paste").clicked() {
                    ui.ctx()
                        .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                    ui.close();
                }
                if ui.button("Select all").clicked() {
                    self.select_region(Region::all(self.visible_circuit()));
                    ui.close();
                }
                ui.separator();
                if ui.button("Find component…").clicked() {
                    self.open_finder();
                    ui.close();
                }
                if !self.panels.map && ui.button("Show navigation map").clicked() {
                    self.panels.map = true;
                    ui.close();
                }
                if !self.panels.controls && ui.button("Show canvas controls").clicked() {
                    self.panels.controls = true;
                    ui.close();
                }
                if ui.button("Fit to circuit").clicked() {
                    self.fit = true;
                    ui.close();
                }
            });
        }

        let view = View {
            origin: center + self.pan,
            zoom: self.zoom,
        };
        let painter = ui.painter().with_clip_rect(rect);
        paint::canvas_background(&painter, rect, &view, self.panels.background);
        let selected_rectangle = self.selected.and_then(|selected| {
            let Selected::Node(index) = selected else {
                return None;
            };
            let node = self.visible_circuit().nodes.get(index)?;
            (node.kind == Kind::Rectangle).then_some((index, node))
        });
        let preview = selected_rectangle.and_then(|(index, node)| {
            if let Some(resize) = &self.rectangle_resize {
                Some((index, resize.draft(node)))
            } else {
                self.drag
                    .as_ref()
                    .filter(|drag| drag.region.contains(Selected::Node(index)))
                    .map(|drag| {
                        let mut moved = node.clone();
                        moved.pos = moved.pos.add(drag.delta);
                        (index, moved)
                    })
            }
        });
        let preview = preview.as_ref().map(|(index, node)| (*index, node));
        self.paint_circuit(&painter, &view, preview);
        if !self.region.is_empty() {
            let mut bounds = self.region.bounds(self.visible_scene());
            if let Some(drag) = &self.drag {
                bounds = bounds.translate(world_pos(drag.delta).to_vec2());
            }
            painter.rect_stroke(
                view.project_rect(bounds).expand(5.0),
                4.0,
                Stroke::new(1.2, MINT.gamma_multiply(0.65)),
                StrokeKind::Outside,
            );
        }
        if let Some(marquee) = &self.marquee {
            painter.rect(
                Rect::from_two_pos(marquee.start, marquee.end),
                1.0,
                MINT.gamma_multiply(0.10),
                Stroke::new(1.1, MINT),
                StrokeKind::Inside,
            );
        }
        if let Some((index, node)) = preview.or(selected_rectangle) {
            painter.rect_stroke(
                paint::node_rect(&view, node).expand(2.0),
                5.0,
                Stroke::new(1.0, MINT.gamma_multiply(0.6)),
                StrokeKind::Outside,
            );
            if can_resize {
                for corner in RECTANGLE_CORNERS {
                    let at = view.at(rectangle_corner(node, corner));
                    let handle = Rect::from_center_size(at, Vec2::splat(8.0));
                    let fill = if resize_handle == Some((index, corner)) {
                        MINT
                    } else {
                        TOP
                    };
                    painter.rect(
                        handle,
                        2.0,
                        fill,
                        Stroke::new(1.5, MINT),
                        StrokeKind::Inside,
                    );
                }
            }
        }
        if let Some(capture) = &mut self.keyboard_capture {
            let bounds = paint::node_rect(&view, &self.circuit.nodes[capture.index]);
            capture.bounds = bounds;
            painter.rect_stroke(
                bounds.expand(2.0),
                5.0,
                Stroke::new(2.0, ORANGE),
                StrokeKind::Outside,
            );
            label(
                &painter,
                bounds.center_bottom() + vec2(0.0, 6.0),
                Align2::CENTER_TOP,
                "Keyboard captured · Shift+Esc to release",
                11.0,
                ORANGE,
            );
        }
        if let Some(point) = self.inspector_pin.or(self
            .conflict_cursor
            .filter(|&point| self.sample.signals.issue_at(point).is_some()))
        {
            let center = view.at(point);
            painter.circle_filled(center, 10.0, MINT.gamma_multiply(0.20));
            painter.circle_stroke(center, 8.0, Stroke::new(1.5, MINT));
        }
        if let Some(pos) = pointer.filter(|_| !over_nav) {
            if let Tool::Place(kind) = self.tool {
                let point = view.snap(pos);
                let mut node = match (kind, self.placing_module.as_ref()) {
                    (Kind::Subcircuit, Some(definition)) => {
                        subcircuit::component(Arc::clone(definition), point)
                    }
                    _ => Node::new(kind, point, ""),
                };
                node.rotation = self.placement_rotation;
                paint::node(&painter, &view, &node, Signal::Z, true, true, |_| Signal::Z);
            } else if self.tool == Tool::Wire {
                let (aim, attached) = self.aim_wire(&view, pos);
                if let Some(start) = self.wire_start {
                    let route = self.wire_route(start, aim).map(|p| view.at(p));
                    painter.add(egui::Shape::line(
                        route.to_vec(),
                        Stroke::new(2.0, MINT.gamma_multiply(0.8)),
                    ));
                }
                painter.circle_stroke(
                    view.at(aim),
                    if attached { 7.0 } else { 4.0 },
                    Stroke::new(1.5, MINT),
                );
            }
        }
        let tooltip_pointer = pointer.filter(|_| {
            response.hovered()
                && !over_nav
                && self.marquee.is_none()
                && self.drag.is_none()
                && matches!(self.tool, Tool::Select | Tool::Wire)
        });
        let hovered_pin = tooltip_pointer.and_then(|pos| self.pin_at_pointer(&view, pos));
        let hovered_wire = tooltip_pointer
            .filter(|_| hovered_pin.is_none())
            .and_then(|pos| self.hit_wire(&view, pos))
            .map(|index| self.visible_circuit().wires[index]);
        self.update_analog_flow_sampling(hovered_wire.is_some());
        if let Some(pos) = tooltip_pointer {
            let control = (editable && self.tool == Tool::Select)
                .then(|| self.hit_node(&view, pos))
                .flatten()
                .map(|index| &self.circuit.nodes[index]);
            let dip_bit = control
                .filter(|node| node.kind == Kind::DipSwitch)
                .and_then(|node| paint::dip_bit_at(&view, node, pos));
            let clock = control.filter(|node| node.kind == Kind::Clock);
            if hovered_pin.is_some()
                || hovered_wire.is_some()
                || dip_bit.is_some()
                || clock.is_some()
            {
                egui::Tooltip::for_enabled(&response)
                    .at_pointer()
                    .gap(14.0)
                    .width(260.0)
                    .show(|ui| {
                        if let Some(wire) = hovered_wire {
                            self.wire_tooltip(ui, wire, &view, pos);
                        }
                        if let Some((index, pin, point)) = hovered_pin {
                            let node = &self.visible_circuit().nodes[index];
                            ui.label(RichText::new(node.pin_name(&pin)).strong());
                            if self.circuit.analog.is_some() {
                                ui.label(self.voltage_at(point));
                                return;
                            }
                            let signal = self.visible_signal(point);
                            ui.horizontal(|ui| {
                                text(ui, node.format_signal(signal), 13.0, signal_color(signal));
                                if let Some(width) = pin.bits.or_else(|| {
                                    self.view_scope().and_then(|scope| {
                                        self.sample.signals.scoped_width(scope, point)
                                    })
                                }) {
                                    text(
                                        ui,
                                        format!("{width} bit{}", if width == 1 { "" } else { "s" }),
                                        12.0,
                                        MUTED,
                                    );
                                }
                            });
                        }
                        if let Some(bit) = dip_bit {
                            text(ui, format!("Bit {bit} · Click to toggle"), 12.0, MUTED);
                        }
                        if let Some(clock) = clock {
                            ui.strong(clock.display_label());
                            if fast_clock(clock, self.running) {
                                text(ui, toggling_label(clock), 12.0, MINT);
                            }
                            text(ui, "Click to step one edge", 12.0, MUTED);
                        }
                        if let Some(issue) =
                            hovered_pin.and_then(|(_, _, point)| self.visible_issue(point))
                        {
                            text(ui, issue, 12.0, ORANGE);
                        }
                    });
            }
        }
        if !editable {
            label(
                &painter,
                rect.min + vec2(21.0, 22.0),
                Align2::LEFT_TOP,
                "Subcircuit · live view",
                16.0,
                TEXT,
            );
        }
        if self.visible_circuit().nodes.is_empty()
            && self.visible_circuit().wires.is_empty()
            && !matches!(self.tool, Tool::Place(_))
        {
            label(
                &painter,
                center - vec2(0.0, 8.0),
                Align2::CENTER_CENTER,
                "Start with a component",
                21.0,
                TEXT,
            );
            label(
                &painter,
                center + vec2(0.0, 21.0),
                Align2::CENTER_CENTER,
                "Choose a part from the library, then click the canvas to place it.",
                13.0,
                MUTED,
            );
        }
        if self.panels.controls {
            self.canvas_footer(ui, &painter, rect, nav);
        }
        if let Some(map) = map {
            self.navigation_map(ui, &painter, rect, map);
        }
    }

    fn paint_circuit(
        &self,
        painter: &Painter,
        view: &View,
        rectangle_preview: Option<(usize, &Node)>,
    ) {
        let circuit = self.visible_circuit();
        let scene = self.visible_scene();
        let scope = self.view_scope();
        let at = |point| {
            scope.map_or(Signal::Unknown, |scope| {
                self.sample.signals.scoped_at(scope, point)
            })
        };
        let clip = painter.clip_rect();
        let world_clip = Rect::from_min_max(view.world(clip.min), view.world(clip.max));
        let wire_clip = world_clip.expand(9.0 / view.zoom);
        let drag = self.drag.as_ref();
        let parts = scene.drawn_parts(world_clip, view.zoom);
        let mut parts: Vec<_> = parts.collect();
        if let Some(drag) = drag {
            parts.extend(&drag.region.nodes);
            parts.sort_unstable();
            parts.dedup();
        }
        if let Some((index, _)) = rectangle_preview
            && let Err(at) = parts.binary_search(&index)
        {
            parts.insert(at, index);
        }
        let dragged_pins: HashSet<_> = drag
            .and_then(|drag| drag.single_node)
            .into_iter()
            .flat_map(|index| scene.parts[index].pins.iter().map(|&(_, pin)| pin))
            .collect();
        let delta_for = |index| {
            drag.filter(|drag| drag.region.contains(Selected::Node(index)))
                .map_or(Point::default(), |drag| drag.delta)
        };
        let group_motion = drag.and_then(|drag| {
            let motion = drag.motion.as_ref()?;
            (drag.delta != Point::default()).then_some((
                drag,
                motion,
                Transform::Translate(drag.delta),
            ))
        });
        let shifted = |point: Point| {
            if let Some(drag) = drag
                && dragged_pins.contains(&point)
            {
                point.add(drag.delta)
            } else {
                point
            }
        };

        for &index in &parts {
            let (node, part) = (&circuit.nodes[index], &scene.parts[index]);
            if node.kind == Kind::Rectangle {
                if let Some((_, draft)) = rectangle_preview.filter(|(active, _)| *active == index) {
                    paint::node(painter, view, draft, Signal::Z, false, false, |_| Signal::Z);
                } else {
                    let offset = world_pos(delta_for(index)).to_vec2();
                    if part.visible(view, clip, offset, true) {
                        let shifted = View {
                            origin: view.origin + offset * view.zoom,
                            zoom: view.zoom,
                        };
                        paint::node(painter, &shifted, node, Signal::Z, false, false, |_| {
                            Signal::Z
                        });
                    }
                }
            }
        }

        let electrons = self.electron_display.enabled && circuit.analog.is_some();
        let highlighted_net = self.highlighted_net();
        let wire_color = |point, signal| {
            if electrons && !self.electron_display.show_voltage {
                DIM
            } else if self.circuit.analog.is_some() {
                self.sample
                    .analog
                    .as_ref()
                    .and_then(|sample| sample.voltage(point))
                    .map_or(DIM, analog_ui::voltage_color)
            } else {
                signal_color(signal)
            }
        };
        let mut layers: [Vec<_>; 5] = std::array::from_fn(|_| Vec::new());
        let wires = if drag.is_some() {
            crate::scene::Candidates::All(0..circuit.wires.len())
        } else {
            scene.wires_in(wire_clip)
        };
        let mut queue_wire = |point, wire: crate::circuit::Wire, selected| {
            if !wire_clip.intersects(Rect::from_two_pos(world_pos(wire.0), world_pos(wire.1))) {
                return;
            }
            let signal = at(point);
            let layer = match signal {
                Signal::Z => 0,
                Signal::Unknown | Signal::PartialBus { .. } => 1,
                Signal::Bits(0, _) => 2,
                Signal::Bits(_, _) => 3,
                Signal::Conflict => 4,
            };
            layers[layer].push((selected, point, [view.at(wire.0), view.at(wire.1)], signal));
        };
        for index in wires {
            let wire = circuit.wires[index];
            let selected = self.region.contains(Selected::Wire(index))
                || matches!(self.selected, Some(Selected::Wire(i)) if i == index);
            if let Some((drag, motion, transform)) = group_motion {
                motion.segments(&drag.region, index, wire, transform, |segment| {
                    queue_wire(wire.0, segment, selected);
                });
            } else {
                queue_wire(
                    wire.0,
                    crate::circuit::Wire(shifted(wire.0), shifted(wire.1)),
                    selected,
                );
            }
        }
        if let Some((_, motion, transform)) = group_motion {
            motion.bridge_segments(transform, |point, wire| queue_wire(point, wire, false));
        }
        let width = (2.0 * view.zoom).clamp(1.3, 4.4);
        for (selected, point, points, signal) in layers.into_iter().flatten() {
            let highlighted = highlighted_net.is_some()
                && scope.and_then(|scope| self.sample.signals.scoped_net(scope, point))
                    == highlighted_net;
            painter.line_segment(
                points,
                Stroke::new(
                    width + if highlighted || selected { 7.0 } else { 4.0 },
                    if highlighted || selected {
                        MINT.gamma_multiply(0.36)
                    } else {
                        BG
                    },
                ),
            );
            painter.line_segment(
                points,
                Stroke::new(
                    if selected { width + 1.3 } else { width },
                    wire_color(point, signal),
                ),
            );
        }
        if electrons
            && group_motion.is_none()
            && let Some(sample) = &self.sample.analog
        {
            for wire in &sample.wire_flow {
                if !crate::analog::wire_flow::moving(wire.current) {
                    continue;
                }
                let a = shifted(wire.start);
                let b = shifted(wire.end);
                if wire_clip.intersects(Rect::from_two_pos(world_pos(a), world_pos(b))) {
                    paint::electron_dots(
                        painter,
                        [view.at(a), view.at(b)],
                        self.electron_display.wire_phase(wire.start, wire.end),
                    );
                }
            }
        }
        let junctions = if drag.is_some() {
            crate::scene::Candidates::All(0..scene.junctions.len())
        } else {
            scene.junctions_in(wire_clip)
        };
        for index in junctions.filter(|_| group_motion.is_none()) {
            let (point, count) = scene.junctions[index];
            let shifted = shifted(point);
            if wire_clip.contains(world_pos(shifted)) {
                let radius = if count >= 3 {
                    (3.0 * view.zoom).clamp(1.5, 6.0)
                } else {
                    width / 2.0
                };
                painter.circle_filled(view.at(shifted), radius, wire_color(point, at(point)));
            }
        }

        for index in parts {
            let (node, part) = (&circuit.nodes[index], &scene.parts[index]);
            let selected = self.region.contains(Selected::Node(index))
                || matches!(self.selected, Some(Selected::Node(i)) if i == index);
            if node.kind == Kind::Rectangle {
                continue;
            }
            let delta = delta_for(index);
            let offset = world_pos(delta).to_vec2();
            let overview = view.zoom < 0.30 && !selected;
            if !part.visible(view, clip, offset, !overview) {
                continue;
            }
            let signal = if scope == Some(0) && node.kind == Kind::DigitKeypad {
                self.sample.signals.source_value(index)
            } else if scope == Some(0) {
                self.signal(index)
            } else {
                part.primary_pin.map_or(Signal::Z, at)
            };
            if overview {
                let body = view.project_rect(part.body.translate(offset));
                let fill = if node.kind.source() || node.kind.sink() {
                    signal_color(signal).gamma_multiply(0.60)
                } else {
                    DIM.gamma_multiply(0.80)
                };
                painter.rect_filled(body.expand(0.7), 1.2, fill);
            } else if matches!(node.kind, Kind::Analog(_)) {
                let shifted = View {
                    origin: view.origin + offset * view.zoom,
                    zoom: view.zoom,
                };
                let sample = self.sample.analog.as_ref();
                let position = sample
                    .and_then(|sample| sample.switches.get(index))
                    .copied()
                    .flatten()
                    .unwrap_or(node.initial);
                let measurement = sample
                    .and_then(|sample| sample.part_reading(index, node))
                    .map(|(_, value)| value);
                paint::analog_node(
                    painter,
                    &shifted,
                    node,
                    selected,
                    position,
                    measurement,
                    |pin, point| {
                        let phase = if electrons {
                            sample.and_then(|sample| {
                                self.electron_display.pin_phase(sample, index, pin)
                            })
                        } else {
                            None
                        };
                        (wire_color(point, Signal::Z), phase)
                    },
                );
            } else if delta != Point::default() {
                let mut moved = node.clone();
                moved.pos = moved.pos.add(delta);
                paint::node(painter, view, &moved, signal, selected, false, |point| {
                    at(point.sub(delta))
                });
                if node.kind == Kind::MatrixDisplay
                    && let Some(scope) = scope
                {
                    self.paint_matrix(painter, view, &moved, scope, index);
                }
            } else {
                paint::node(painter, view, node, signal, selected, false, at);
                if matches!(node.kind, Kind::Terminal | Kind::ParallelTerminal)
                    && let Some(terminal) =
                        scope.and_then(|scope| self.sample.signals.terminal(scope, index))
                {
                    paint::terminal_content(painter, view, node, &terminal.screen);
                }
                if node.kind == Kind::MatrixDisplay
                    && let Some(scope) = scope
                {
                    self.paint_matrix(painter, view, node, scope, index);
                }
                if node.kind.register_view() && node.package().is_none() && view.zoom >= 0.65 {
                    let value = if node.kind.writable_memory() {
                        scope
                            .and_then(|scope| self.sample.signals.register_words(scope, index))
                            .map(|words| {
                                if let Some(address) = words.last_write {
                                    format!("R{address} {}", node.format_signal(words.get(address)))
                                } else {
                                    format!("{} words", words.len())
                                }
                            })
                    } else {
                        Some(node.format_signal(signal))
                    };
                    if let Some(value) = value {
                        paint::register_badge(painter, view, node, &value);
                    }
                }
            }
        }
    }

    fn paint_matrix(
        &self,
        painter: &Painter,
        view: &View,
        node: &Node,
        scope: usize,
        index: usize,
    ) {
        let Some(pixels) = self.sample.signals.matrix_pixels(scope, index) else {
            return;
        };
        let size = [
            usize::from(node.matrix.width),
            usize::from(node.matrix.height),
        ];
        if pixels.len() != size[0] * size[1] {
            return;
        }
        let image = || {
            egui::ColorImage::new(
                size,
                pixels
                    .iter()
                    .map(|&pixel| {
                        let [_, r, g, b] = pixel.to_be_bytes();
                        Color32::from_rgb(r, g, b)
                    })
                    .collect(),
            )
        };
        let mut textures = self.matrix_textures.borrow_mut();
        let texture = textures
            .entry((scope, index))
            .or_insert_with(|| MatrixTexture {
                pixels: Arc::downgrade(pixels),
                handle: painter.ctx().load_texture(
                    "LCD pixels",
                    image(),
                    egui::TextureOptions::NEAREST,
                ),
            });
        if texture.pixels.as_ptr() != Arc::as_ptr(pixels) {
            texture.handle.set(image(), egui::TextureOptions::NEAREST);
            texture.pixels = Arc::downgrade(pixels);
        }
        paint::matrix_screen(painter, view, node, texture.handle.id());
    }

    fn navigation_map(&mut self, ui: &mut Ui, painter: &Painter, canvas: Rect, map: Rect) {
        let bounds = self.visible_scene().bounds;
        if !bounds.is_finite() || bounds.is_negative() {
            return;
        }
        let bounds = bounds.expand(16.0);
        let inner = Rect::from_min_max(map.min + vec2(8.0, 25.0), map.max - vec2(8.0, 8.0));
        let scale = (inner.width() / bounds.width()).min(inner.height() / bounds.height());
        let origin = inner.center() - bounds.center().to_vec2() * scale;
        let map_view = View {
            origin,
            zoom: scale,
        };
        let response = ui.interact(map, ui.id().with("navigation map"), Sense::click_and_drag());
        if let Some(pointer) = response
            .interact_pointer_pos()
            .filter(|p| inner.contains(*p))
            && (response.clicked_by(PointerButton::Primary)
                || response.dragged_by(PointerButton::Primary))
        {
            self.fit = false;
            self.pan = -((pointer - origin) / scale) * self.zoom;
            ui.ctx().request_repaint();
        }
        response
            .on_hover_text("Click or drag to move the viewport")
            .context_menu(|ui| {
                if ui.button("Fit to circuit").clicked() {
                    self.fit = true;
                    ui.close();
                }
                if ui.button("Hide navigation map").clicked() {
                    self.panels.map = false;
                    ui.close();
                }
            });
        painter.rect(map, 8.0, TOP, Stroke::new(1.0, BORDER), StrokeKind::Inside);
        label(
            painter,
            map.min + vec2(9.0, 7.0),
            Align2::LEFT_TOP,
            "Navigation map",
            10.5,
            MUTED,
        );
        let map_painter = painter.with_clip_rect(inner);
        let scene = self.visible_scene();
        let mesh = scene.map_mesh(&map_painter, self.visible_circuit(), &map_view);
        let half = canvas.size() / self.zoom * scale / 2.0;
        let current = Rect::from_center_size(origin - self.pan / self.zoom * scale, half * 2.0);
        let clipped = current.intersect(inner);
        if !clipped.is_negative() {
            map_painter.rect_filled(clipped, 2.0, MINT.gamma_multiply(0.11));
        }
        if !mesh.is_empty() {
            map_painter.add(egui::Shape::Mesh(mesh));
        }
        if !clipped.is_negative() {
            painter.rect_stroke(
                clipped,
                2.0,
                Stroke::new(1.0, MINT.gamma_multiply(0.78)),
                StrokeKind::Inside,
            );
        } else {
            let nearest = current.center().clamp(inner.min, inner.max);
            map_painter.circle_filled(
                nearest.clamp(inner.min + vec2(3.0, 3.0), inner.max - vec2(3.0, 3.0)),
                2.8,
                MINT,
            );
        }
    }

    fn canvas_controls_menu(&mut self, ui: &mut Ui) {
        if self.circuit.analog.is_some() {
            self.analog_signal_display(ui);
            ui.separator();
        }
        if ui.button("Hide canvas controls").clicked() {
            self.panels.controls = false;
            ui.close();
        }
    }

    fn canvas_footer(&mut self, ui: &mut Ui, painter: &Painter, rect: Rect, nav: Rect) {
        ui.interact(nav, ui.id().with("canvas controls options"), Sense::click())
            .context_menu(|ui| self.canvas_controls_menu(ui));
        let legend_left = rect.left() + 17.0;
        let legend = Rect::from_min_size(pos2(legend_left, nav.top()), vec2(244.0, nav.height()));
        if legend.right() + 8.0 < nav.left() {
            ui.interact(legend, ui.id().with("legend options"), Sense::click())
                .context_menu(|ui| self.canvas_controls_menu(ui));
            painter.rect(
                legend,
                7.0,
                TOP,
                Stroke::new(1.0, BORDER),
                StrokeKind::Inside,
            );
            let analog = self.circuit.analog.is_some();
            let electrons = analog && self.electron_display.enabled;
            let entries: &[(f32, Color32, &str)] =
                if electrons && self.electron_display.show_voltage {
                    &[
                        (13.0, ORANGE, "Negative"),
                        (78.0, DIM, "0 V"),
                        (121.0, MINT, "Positive"),
                        (184.0, BLUE, "Flow"),
                    ]
                } else if electrons {
                    &[(13.0, BLUE, "Dots show current")]
                } else if analog {
                    &[
                        (13.0, ORANGE, "Negative"),
                        (93.0, DIM, "0 V"),
                        (152.0, MINT, "Positive"),
                    ]
                } else {
                    &[
                        (13.0, MINT, "1 High"),
                        (77.0, BLUE, "0 Low"),
                        (135.0, DIM, "Z Floating"),
                        (213.0, RED, "!"),
                    ]
                };
            for &(x, tint, title) in entries {
                let point = pos2(legend.left() + x, legend.center().y);
                if electrons && tint == BLUE {
                    painter.circle_filled(point + vec2(5.0, 0.0), 2.2, tint);
                } else {
                    painter.line_segment([point, point + vec2(10.0, 0.0)], Stroke::new(2.0, tint));
                }
                label(
                    painter,
                    point + vec2(15.0, 0.0),
                    Align2::LEFT_CENTER,
                    title,
                    11.5,
                    MUTED,
                );
            }
        }
        painter.rect(nav, 7.0, TOP, Stroke::new(1.0, BORDER), StrokeKind::Inside);
        mono(
            painter,
            pos2(nav.left() + 71.0, nav.center().y),
            Align2::CENTER_CENTER,
            &format!("{}%", (self.zoom * 100.0).round() as u32),
            12.5,
            TEXT,
        );
        let (zoom_out, zoom_in) = if cfg!(target_os = "macos") {
            ("Zoom out (⌘−)", "Zoom in (⌘+)")
        } else {
            ("Zoom out (Ctrl+−)", "Zoom in (Ctrl++)")
        };
        for (offset, symbol, tip) in [
            (19.0, Icon::Minus, zoom_out),
            (114.0, Icon::Plus, zoom_in),
            (141.0, Icon::Fit, "Fit to circuit (0)"),
        ] {
            let center = pos2(nav.left() + offset, nav.center().y);
            let rect_button = Rect::from_center_size(center, vec2(25.0, 26.0));
            let res = ui.interact(rect_button, ui.id().with(tip), Sense::click());
            if res.hovered() {
                painter.rect_filled(rect_button, 4.0, SURFACE);
            }
            icon(painter, center, 16.0, MUTED, symbol);
            let res = res.on_hover_text(tip);
            if res.clicked() {
                match symbol {
                    Icon::Minus => self.zoom_centered(1.0 / 1.2),
                    Icon::Plus => self.zoom_centered(1.2),
                    Icon::Fit => self.fit = true,
                    _ => {}
                }
            }
            res.context_menu(|ui| self.canvas_controls_menu(ui));
        }
    }

    fn analysis_csv(&self, analysis: Analysis) -> Option<String> {
        let mut csv = String::new();
        match analysis {
            Analysis::Truth => {
                let table = self.table.as_ref()?.as_ref().ok()?;
                csv_row(&mut csv, table.inputs.iter().chain(&table.outputs));
                for (inputs, outputs) in &table.rows {
                    csv_row(
                        &mut csv,
                        inputs.iter().chain(outputs).map(|signal| signal.display()),
                    );
                }
            }
            Analysis::Timing => {
                let frame = self.timing_view.frame(&self.sample);
                if frame.trace_channels.is_empty() || frame.trace.is_empty() {
                    return None;
                }
                csv_row(
                    &mut csv,
                    std::iter::once("Update").chain(
                        frame
                            .trace_channels
                            .iter()
                            .map(|channel| channel.label.as_str()),
                    ),
                );
                let range = self.timing_view.export_range(frame.trace.len());
                let first_update = timing::first_update(frame) + range.start as u64;
                for (row, sample) in frame.trace.range(range).enumerate() {
                    csv_row(
                        &mut csv,
                        std::iter::once((first_update + row as u64).to_string())
                            .chain(sample.iter().map(|signal| signal.display())),
                    );
                }
            }
        }
        Some(csv)
    }

    fn save_analysis_csv(&mut self, analysis: Analysis) {
        let Some(csv) = self.analysis_csv(analysis) else {
            return;
        };
        let label = if analysis == Analysis::Truth {
            "truth table"
        } else {
            "timing"
        };
        self.save_analysis_file(csv, label, "CSV spreadsheet", "csv");
    }

    fn save_timing_vcd(&mut self) {
        let frame = self.timing_view.frame(&self.sample);
        let range = self.timing_view.export_range(frame.trace.len());
        if let Some(contents) = timing::vcd(frame, range) {
            self.save_analysis_file(contents, "timing", "VCD waveform", "vcd");
        }
    }

    fn save_analysis_file(
        &mut self,
        contents: impl AsRef<[u8]>,
        label: &str,
        filter: &str,
        extension: &str,
    ) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter(filter, &[extension])
            .set_file_name(format!("{} - {label}.{extension}", self.title))
            .save_file()
        else {
            return;
        };
        let path = if path.extension().is_none() {
            path.with_extension(extension)
        } else {
            path
        };
        let result = (|| -> std::io::Result<()> {
            use std::io::Write;
            let directory = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| std::path::Path::new("."));
            let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
            temporary.write_all(contents.as_ref())?;
            temporary.persist(&path).map_err(|error| error.error)?;
            Ok(())
        })();
        self.notice = Some(match result {
            Ok(()) => format!("{} exported.", extension.to_ascii_uppercase()),
            Err(error) => format!("Could not export {label}. {error}"),
        });
    }

    fn truth_panel(&mut self, ui: &mut Ui) {
        if self.table.is_none() {
            self.table = self.truth_task.poll(self.runtime.revision(), &self.circuit);
            if self.table.is_none() {
                ui.ctx().request_repaint_after(SAMPLE_INTERVAL);
            }
        }
        let can_export = self.table.as_ref().is_some_and(Result::is_ok);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Truth table").size(16.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.small_button("Close").clicked() {
                    self.set_analysis_mode(None);
                }
                if ui
                    .add_enabled(can_export, egui::Button::new("Export CSV…").small())
                    .clicked()
                {
                    self.save_analysis_csv(Analysis::Truth);
                }
            });
        });
        ui.separator();
        match self.table.as_ref() {
            Some(Ok(table)) => {
                egui::ScrollArea::both()
                    .show(ui, |ui| {
                        egui::Grid::new("truth values")
                            .striped(true)
                            .min_col_width(51.0)
                            .show(ui, |ui| {
                                for name in &table.inputs {
                                    text(ui, name, 13.0, BLUE);
                                }
                                for name in &table.outputs {
                                    text(ui, name, 13.0, MINT);
                                }
                                ui.end_row();
                                for (inputs, outputs) in &table.rows {
                                    for signal in inputs.iter().chain(outputs) {
                                        ui.label(
                                            RichText::new(signal.display())
                                                .monospace()
                                                .color(signal_color(*signal)),
                                        );
                                    }
                                    ui.end_row();
                                }
                            });
                    })
                    .inner
            }
            Some(Err(message)) => text(ui, *message, 13.0, MUTED),
            None => text(ui, "Generating truth table…", 13.0, MUTED),
        }
    }

    fn scope_panel(&mut self, ui: &mut Ui) {
        let height = ui.available_height().max(0.0);
        let max = height * 0.75;
        let min = 205.0_f32.min(height * 0.45);
        let panel = if self.scope_expanded {
            egui::Panel::bottom("scope expanded")
                .exact_size(max)
                .resizable(false)
        } else {
            egui::Panel::bottom("scope")
                .default_size((height * 0.44).clamp(min, max))
                .size_range(min..=max)
                .resizable(true)
        };
        panel.frame(panel_frame(PANEL, 13, 5)).show(ui, |ui| {
            // Keep the chosen height even before the first sample arrives.
            ui.take_available_space();
            self.scope_toolbar(ui);
            if self.circuit.analog.is_some() {
                self.analog_scope(ui);
            } else {
                self.timing_view.show(ui, &self.sample);
            }
        });
    }

    fn scope_toolbar(&mut self, ui: &mut Ui) {
        use timing::ScopeAction;

        let analog = self.circuit.analog.is_some();
        let action = if analog {
            let live = self.sample.analog.clone().unwrap_or_default();
            self.analog_timing_view
                .toolbar(ui, &live, &mut self.scope_expanded)
        } else {
            self.timing_view
                .toolbar(ui, &self.sample, &mut self.scope_expanded)
        };
        match action {
            Some(ScopeAction::Close) => self.set_analysis_mode(None),
            Some(ScopeAction::ExportCsv) if analog => self.save_analog_scope_csv(),
            Some(ScopeAction::ExportCsv) => self.save_analysis_csv(Analysis::Timing),
            Some(ScopeAction::ExportVcd) => self.save_timing_vcd(),
            Some(ScopeAction::TraceDepth(depth)) => {
                self.timing_view.maintain_history_depth(depth);
                self.command(Command::TraceDepth(depth));
            }
            None => {}
        }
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
    fn csv_exports_quote_labels_and_keep_the_retained_update_numbers() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut circuit = editor.circuit.clone();
        circuit.nodes[0].label = r#"A,"left""#.into();
        editor.load(circuit, "CSV test".into(), None);
        editor.table = Some(TruthTable::analyze(&editor.circuit));
        let mut header = String::new();
        csv_row(&mut header, [r#"A,"left""#, "B", "SUM", "CARRY"]);
        assert_eq!(header, concat!(r#""A,""left""",B,SUM,CARRY"#, "\r\n"));
        assert_eq!(
            editor.analysis_csv(Analysis::Truth).unwrap(),
            format!("{header}0,0,0,0\r\n0,1,1,0\r\n1,0,1,0\r\n1,1,0,1\r\n")
        );

        editor.set_analysis_mode(Some(Analysis::Timing));
        for _ in 0..98 {
            editor.command(Command::SetInput(1, Signal::Bits(1, 1)));
        }
        let timing = editor.analysis_csv(Analysis::Timing).unwrap();
        assert!(timing.starts_with(&format!("Update,{header}3,1,1,0,1\r\n")));
        assert!(timing.ends_with("98,1,1,0,1\r\n"));
        assert_eq!(timing.lines().count(), 97);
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
        assert!(Arc::ptr_eq(&first.scene, &second.scene));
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
        let mut circuit = Circuit::default();
        circuit.nodes = vec![input, output, device];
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
    fn rotated_rectangle_resizes_from_a_corner_and_keeps_its_style() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut circuit = Circuit::default();
        let mut rectangle = Node::new(Kind::Rectangle, Point(0, 0), "");
        rectangle.rotation = 1;
        rectangle.rectangle.stroke = Some([240, 80, 30, 200]);
        rectangle.rectangle.stroke_width = 4;
        rectangle.rectangle.fill = [20, 100, 160, 96];
        circuit.nodes.push(rectangle.clone());
        let loaded = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(loaded.nodes[0], rectangle);
        editor.load(loaded, "Rectangle".into(), None);
        editor.panels.controls = false;
        editor.panels.map = false;
        editor.fit = false;
        editor.zoom = 1.0;
        editor.select(Some(Selected::Node(0)));
        let revision = editor.runtime.revision();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        let press = screen.center() + vec2(60.0, -60.0);
        let moved = press + vec2(40.0, -20.0);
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
            vec![egui::Event::PointerMoved(press), button(press, true)],
        );
        frame(&mut editor, vec![egui::Event::PointerMoved(moved)]);
        assert_eq!(editor.circuit.nodes[0], rectangle);
        assert!(editor.rectangle_resize.is_some());
        frame(&mut editor, vec![button(moved, false)]);
        assert_eq!(editor.circuit.nodes[0].dimensions, Point(4, 5));
        assert_eq!(editor.circuit.nodes[0].pos, rectangle.pos);
        assert_eq!(editor.circuit.nodes[0].rectangle, rectangle.rectangle);
        assert_eq!(editor.runtime.revision(), revision);
        assert_eq!(editor.undo.len(), 1);
        editor.undo(false);
        assert_eq!(editor.circuit.nodes[0], rectangle);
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
    fn canvas_marquee_moves_connected_parts_and_supports_clipboard_edits() {
        use crate::circuit::Wire;

        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut source = Node::new(Kind::Input, Point(-160, 0), "A");
        source.initial = 1;
        let buffer = Node::new(Kind::Buffer, Point(-40, 0), "");
        let output = Node::new(Kind::Output, Point(200, 0), "Y");
        let buffer_in = buffer
            .positioned_pins()
            .find(|(pin, _)| !pin.output)
            .unwrap()
            .1;
        let buffer_out = buffer
            .positioned_pins()
            .find(|(pin, _)| pin.output)
            .unwrap()
            .1;
        let circuit = Circuit {
            wires: vec![Wire(source.pos, buffer_in), Wire(buffer_out, output.pos)],
            nodes: vec![source, buffer, output],
            ..Circuit::default()
        };
        editor.load(circuit.clone(), "Region test".into(), None);
        editor.fit = false;
        editor.zoom = 1.0;
        editor.pan = Vec2::ZERO;
        editor.panels.map = false;
        editor.panels.controls = false;

        let screen = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 650.0));
        let mut time = 0.0;
        let mut render = |editor: &mut Workbench, mut events: Vec<_>, modifiers| {
            time += 1.0 / 60.0;
            events.insert(0, egui::Event::ModifiersChanged(modifiers));
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    editor.shortcuts(&ctx);
                    editor.canvas(ui);
                },
            );
            output.textures_delta.clear();
            output
        };
        let none = egui::Modifiers::NONE;
        render(&mut editor, Vec::new(), none);
        let origin = editor.canvas_bounds.unwrap().center();
        let pointer_with = |pos, pressed, modifiers| egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers,
        };
        let pointer = |pos, pressed| pointer_with(pos, pressed, none);
        let from = origin + vec2(editor.scene.parts[0].body.left() - 30.0, -100.0);
        let to = origin + vec2(70.0, 70.0);
        render(
            &mut editor,
            vec![egui::Event::PointerMoved(from), pointer(from, true)],
            none,
        );
        render(&mut editor, vec![egui::Event::PointerMoved(to)], none);
        assert!(editor.marquee.is_some());
        render(&mut editor, vec![pointer(to, false)], none);
        assert_eq!(editor.region.nodes, [0, 1]);
        assert_eq!(editor.region.wires, [0]);
        assert_eq!(editor.circuit, circuit);

        let shift = egui::Modifiers::SHIFT;
        let output_pos = origin + editor.scene.parts[2].body.center().to_vec2();
        for expected in [&[0, 1, 2][..], &[0, 1][..]] {
            render(
                &mut editor,
                vec![
                    egui::Event::PointerMoved(output_pos),
                    pointer_with(output_pos, true, shift),
                ],
                shift,
            );
            render(
                &mut editor,
                vec![pointer_with(output_pos, false, shift)],
                shift,
            );
            assert_eq!(editor.region.nodes, expected);
        }

        let from = origin + editor.scene.parts[1].body.center().to_vec2();
        let to = from + vec2(40.0, 80.0);
        render(
            &mut editor,
            vec![egui::Event::PointerMoved(from), pointer(from, true)],
            none,
        );
        render(&mut editor, vec![egui::Event::PointerMoved(to)], none);
        assert_eq!(editor.drag.as_ref().unwrap().delta, Point(40, 80));
        assert_eq!(editor.circuit, circuit);
        render(&mut editor, vec![pointer(to, false)], none);
        assert_eq!(editor.circuit.nodes[0].pos, Point(-120, 80));
        assert_eq!(editor.circuit.nodes[1].pos, Point(0, 80));
        assert_eq!(editor.circuit.nodes[2], circuit.nodes[2]);
        assert_eq!(editor.signal(2), Signal::Bits(1, 1));
        assert_eq!(editor.undo.len(), 1);

        let moved = editor.circuit.clone();
        let command = egui::Modifiers::COMMAND;
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        render(&mut editor, vec![key(Key::R, none)], none);
        assert_eq!(editor.circuit.nodes[1].rotation, 1);
        assert_eq!(editor.signal(2), Signal::Bits(1, 1));
        render(&mut editor, vec![key(Key::Z, command)], command);
        assert_eq!(editor.circuit, moved);
        render(&mut editor, vec![key(Key::Z, command)], command);
        assert_eq!(editor.circuit, circuit);

        render(&mut editor, vec![key(Key::A, command)], command);
        let output = render(&mut editor, vec![egui::Event::Copy], command);
        let text = output
            .platform_output
            .commands
            .into_iter()
            .find_map(|command| match command {
                egui::OutputCommand::CopyText(text) => Some(text),
                _ => None,
            })
            .expect("selection copied to the clipboard");
        render(
            &mut editor,
            vec![egui::Event::PointerGone, egui::Event::Paste(text)],
            command,
        );
        assert_eq!(editor.region.nodes, [3, 4, 5]);
        assert_eq!(editor.region.wires, [2, 3]);
        assert_eq!(editor.circuit.nodes[3].pos, Point(-160 + GRID, GRID));
        render(&mut editor, vec![egui::Event::Cut], command);
        assert_eq!(editor.circuit, circuit);
        assert!(!editor.has_selection());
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
#[test]
fn analog_library_search_finds_current_sources_and_multi_throw_switches() {
    for (query, expected) in [
        ("current source", AnalogPart::Current),
        ("spdt", AnalogPart::Spdt),
        ("rotary switch", AnalogPart::Spdt),
        ("multi throw switches", AnalogPart::Spdt),
        ("dpdt", AnalogPart::Dpdt),
    ] {
        let results = LibraryResults::new(true, None, Library::All, query);
        assert!(
            results.groups.iter().any(|group| matches!(
                group,
                LibraryGroup::Parts(_, _, parts) if parts.contains(&Kind::Analog(expected))
            )),
            "{query}"
        );
    }
}

#[test]
fn every_component_appears_in_one_library_category() {
    let analog: Vec<_> = ANALOG_COMPONENT_GROUPS
        .iter()
        .flat_map(|(_, kinds)| kinds)
        .copied()
        .collect();
    assert_eq!(analog.len(), AnalogPart::ALL.len() + 2);
    let expected = AnalogPart::ALL
        .iter()
        .copied()
        .map(Kind::Analog)
        .chain([Kind::Note, Kind::Rectangle]);
    for kind in expected {
        assert_eq!(
            analog.iter().filter(|&&entry| entry == kind).count(),
            1,
            "{kind:?}"
        );
    }

    let digital: Vec<_> = DIGITAL_COMPONENT_GROUPS
        .iter()
        .flat_map(|(_, kinds, _)| *kinds)
        .copied()
        .collect();
    let expected = [Kind::IO, Kind::GATES, Kind::ADVANCED, Kind::MORE];
    assert_eq!(
        digital.len(),
        expected.iter().map(|group| group.len()).sum::<usize>()
    );
    for &kind in expected.into_iter().flatten() {
        assert_eq!(
            digital.iter().filter(|&&entry| entry == kind).count(),
            1,
            "{kind:?}"
        );
    }
    for chip in chips::CATALOG {
        assert!(chips::Chip::CATEGORIES.contains(&chip.category()));
    }
}
