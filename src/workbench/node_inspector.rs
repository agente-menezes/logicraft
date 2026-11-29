//! The Inspector of a selected digital component.
//!
//! Every kind shows the same sections in the same order: header, property
//! card, groups, actions, live value. The property card is built from
//! [`Row`]: a kind shows the rows that apply to it, in the order of
//! [`Row::ORDER`], and each row is written once.
use super::clock_inspector::{clock_settings, clock_status};
use super::memory_inspector::{address_width, rom_contents, sd_image_choice, sd_image_status};
use super::*;
use crate::circuit::PinLayout;
use crate::terminal::TelnetStatus;
use crate::ui::Form;

#[path = "node_rows.rs"]
mod rows;
use rows::*;

/// One row, or one run of rows that belong together, of the property card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::workbench) enum Row {
    Label,
    // The shape of the data the component handles.
    BitWidth,
    OutputWidth,
    Inputs,
    Selector,
    AddressWidth,
    Splitter,
    // The behaviour of one family.
    Clock,
    Button,
    Display,
    Matrix,
    Terminal,
    Keyboard,
    Keypad,
    BaudRate,
    Speaker,
    Delay,
    Shift,
    ToggleInput,
    Signed,
    CountLimit,
    Driver,
    ResetLevel,
    Blown,
    SdCapacity,
    Rectangle,
    // The value the component shows or stores.
    NumberFormat,
    Value,
    InputPin,
    SwitchMemory,
    // The symbol on the canvas.
    LightColor,
    ChipView,
    PinLayout,
    PinSpacing,
}

impl Row {
    /// The order of the rows in the property card of every kind.
    pub(in crate::workbench) const ORDER: [Self; 34] = [
        Self::Label,
        Self::BitWidth,
        Self::OutputWidth,
        Self::Inputs,
        Self::Selector,
        Self::AddressWidth,
        Self::Splitter,
        Self::Clock,
        Self::Button,
        Self::Display,
        Self::Matrix,
        Self::Terminal,
        Self::Keyboard,
        Self::Keypad,
        Self::BaudRate,
        Self::Speaker,
        Self::Delay,
        Self::Shift,
        Self::ToggleInput,
        Self::Signed,
        Self::CountLimit,
        Self::Driver,
        Self::ResetLevel,
        Self::Blown,
        Self::SdCapacity,
        Self::Rectangle,
        Self::NumberFormat,
        Self::Value,
        Self::InputPin,
        Self::SwitchMemory,
        Self::LightColor,
        Self::ChipView,
        Self::PinLayout,
        Self::PinSpacing,
    ];

    /// Whether the property card of `node` has this row.
    pub(in crate::workbench) fn applies(self, node: &Node) -> bool {
        let kind = node.kind;
        match self {
            Self::Label => true,
            Self::BitWidth => kind.width_editable(),
            Self::OutputWidth => kind == Kind::BitExtend,
            Self::Inputs => kind.fan_in(),
            Self::Selector => {
                kind.has_selector() || matches!(kind, Kind::BitSelect | Kind::PinPriorityEncoder)
            }
            Self::AddressWidth => kind.writable_memory() || kind.read_only_memory(),
            Self::Splitter => node.splitter.is_some(),
            Self::Clock => kind == Kind::Clock,
            Self::Button => kind.button(),
            Self::Display => kind.display(),
            Self::Matrix => kind == Kind::MatrixDisplay,
            Self::Terminal => matches!(kind, Kind::Terminal | Kind::ParallelTerminal),
            Self::Keyboard => kind == Kind::Keyboard,
            Self::Keypad => kind == Kind::DigitKeypad,
            Self::BaudRate => {
                kind == Kind::Terminal
                    || kind == Kind::Keyboard && node.terminal.keyboard_mode == KeyboardMode::Uart
            }
            Self::Speaker => kind == Kind::Speaker,
            Self::Delay => matches!(kind, Kind::PropagationDelay | Kind::DelayedBuffer),
            Self::Shift => kind == Kind::Shift,
            Self::ToggleInput => kind == Kind::TFlipFlop,
            Self::Signed => kind.signed_arithmetic(),
            Self::CountLimit => kind == Kind::CounterPreset,
            Self::Driver => kind == Kind::Driver,
            Self::ResetLevel => kind == Kind::StartupReset,
            Self::Blown => kind.can_blow(),
            Self::SdCapacity => kind == Kind::SdCard,
            Self::Rectangle => kind == Kind::Rectangle,
            Self::NumberFormat => kind.number_format(),
            Self::Value => has_value_field(node),
            Self::InputPin => kind == Kind::Input,
            Self::SwitchMemory => kind == Kind::DipSwitch,
            Self::LightColor => kind.light_color(),
            Self::ChipView => node.supports_chip_view() || node.module.is_some(),
            Self::PinLayout => node.supports_pin_layout(),
            Self::PinSpacing => kind == Kind::BusTransceiver || node.package().is_some(),
        }
    }
}

/// A block below the property card that only some kinds have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    RomContents,
    KeyMatrix,
    SdImage,
}

impl Group {
    const ORDER: [Self; 3] = [Self::RomContents, Self::KeyMatrix, Self::SdImage];

    fn applies(self, node: &Node) -> bool {
        match self {
            Self::RomContents => node.kind.read_only_memory() && !node.unsupported_options,
            Self::KeyMatrix => {
                node.kind == Kind::Keyboard && node.terminal.keyboard_mode == KeyboardMode::Matrix
            }
            Self::SdImage => node.kind == Kind::SdCard,
        }
    }
}

/// Something a button of the Inspector asks the workbench to do once the
/// form is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::workbench) enum Request {
    InspectModule,
    OpenModule,
    TraceInstructions,
    BrowseMemory,
    SaveAudio,
    MountSdImage,
    PulseClock,
}

/// A button of the actions row.
pub(in crate::workbench) struct ActionButton {
    pub request: Request,
    pub title: &'static str,
    pub hover: &'static str,
    pub enabled: bool,
}

/// The actions of `node`, in the order of their buttons. `editable` is false
/// in a subcircuit view.
pub(in crate::workbench) fn actions(
    node: &Node,
    editable: bool,
    has_audio: bool,
) -> Vec<ActionButton> {
    let mut actions = Vec::new();
    let mut add = |request, title, hover, enabled| {
        actions.push(ActionButton {
            request,
            title,
            hover,
            enabled,
        });
    };
    if let Some(module) = &node.module {
        add(
            Request::InspectModule,
            "Inspect in new view",
            "Open this instance with its live signals.",
            node.module_usable(),
        );
        if editable && !module.built_in {
            add(
                Request::OpenModule,
                "Open definition",
                "Use File → Chip pin layout to edit the package.",
                true,
            );
        }
    }
    if node.kind == Kind::Mos6502 {
        add(
            Request::TraceInstructions,
            "Instruction trace…",
            "List the instructions the processor runs.",
            true,
        );
    }
    if node.kind.writable_memory() || node.kind.read_only_memory() {
        add(
            Request::BrowseMemory,
            "Browse memory…",
            "Show the stored words.",
            true,
        );
    }
    if editable && node.kind == Kind::Speaker {
        add(
            Request::SaveAudio,
            "Save recent audio…",
            "Save up to the last 30 seconds of the speaker mix as a WAV file.",
            has_audio,
        );
    }
    actions
}

const STORED_VALUE: &str = "Stored value";

/// The title of the live value of `node`. `None` for kinds whose state is
/// shown elsewhere or that carry no signal.
pub(in crate::workbench) fn live_value_title(node: &Node) -> Option<&'static str> {
    match node.kind {
        kind if kind.passive() => None,
        Kind::Subcircuit
        | Kind::MatrixDisplay
        | Kind::Terminal
        | Kind::Keyboard
        | Kind::DigitKeypad
        | Kind::RegisterBank
        | Kind::Sram => None,
        Kind::Register | Kind::ShiftRegister => Some(STORED_VALUE),
        _ => Some("Signal"),
    }
}

/// The component being edited by one frame of the property card.
struct Edit<'a> {
    index: usize,
    /// The working copy. It replaces the stored node when it differs.
    draft: Node,
    fields: &'a mut PropertyDraft,
    /// Return was pressed in a text field or Apply was clicked.
    apply: bool,
    request: Option<Request>,
}

impl Workbench {
    pub(in crate::workbench) fn node_inspector(&mut self, ui: &mut Ui, index: usize) {
        let original = self.circuit.nodes[index].clone();
        let mut fields = self.take_property_draft(index);
        let mut edit = Edit {
            index,
            draft: original.clone(),
            fields: &mut fields,
            apply: false,
            request: None,
        };

        digital_header(ui, &original);
        module_status(ui, &original);

        inspector_section(ui, PROPERTIES);
        inspector_card(ui, |ui| {
            for row in Row::ORDER {
                if row.applies(&edit.draft) {
                    self.property_row(ui, row, &mut edit);
                }
            }
            edit.apply |= edit.fields.apply_row(ui, &original);
        });
        for group in Group::ORDER {
            if group.applies(&edit.draft) {
                ui.add_space(5.0);
                self.property_group(ui, group, &mut edit);
            }
        }
        let has_audio = original.kind == Kind::Speaker && self.runtime.audio_monitor().has_audio();
        let action = action_row(ui, &actions(&original, true, has_audio));
        let pulse = self.live_value(ui, index, &original);

        let Edit {
            mut draft,
            apply,
            request,
            ..
        } = edit;
        if apply {
            fields.apply(&mut draft);
        }
        self.property = Some(fields);
        self.commit_node(ui, index, &original, draft);
        let request = request.or(action).or(pulse.then_some(Request::PulseClock));
        if let Some(request) = request {
            self.run_request(ui, request, index, &original);
        }
    }

    /// The Inspector of a component in a subcircuit view. Nothing is
    /// editable there.
    pub(super) fn module_node_inspector(&mut self, ui: &mut Ui, index: usize, node: &Node) {
        digital_header(ui, node);
        let mount = node.kind == Kind::SdCard
            && self.view_scope().is_some_and(|scope| {
                inspector_section(ui, "SD IMAGE");
                sd_image_status(&self.sample.signals, ui, &node.sd_card.image, scope, index)
            });
        let request =
            action_row(ui, &actions(node, false, false)).or(mount.then_some(Request::MountSdImage));

        inspector_section(ui, LIVE_SIGNALS);
        signal_list(ui, |ui| {
            if self.view_scope().is_some()
                && let Some(title) = live_value_title(node)
                && title == STORED_VALUE
            {
                let value = node
                    .pins()
                    .into_iter()
                    .find(|pin| pin.output)
                    .map_or(Signal::Unknown, |pin| {
                        self.visible_signal(node.transform(pin.offset))
                    });
                self.level_row(ui, title, None, value, node.number_format);
            }
            for pin in node.pins() {
                let point = node.transform(pin.offset);
                let signal = self.visible_signal(point);
                self.level_row(
                    ui,
                    &node.pin_name(&pin),
                    Some(point),
                    signal,
                    node.number_format,
                );
            }
        });
        if let Some(request) = request {
            self.run_request(ui, request, index, node);
        }
    }

    /// Draw one row of the property card.
    fn property_row(&self, ui: &mut Ui, row: Row, edit: &mut Edit) {
        let draft = &mut edit.draft;
        match row {
            Row::Label => edit.apply |= edit.fields.label_row(ui, draft),
            Row::BitWidth => bit_width(ui, draft),
            Row::OutputWidth => output_width(ui, draft),
            Row::Inputs => {
                Property::inspector("Inputs").count(ui, &mut draft.inputs, 2..=62, "");
            }
            Row::Selector => selector(ui, draft),
            Row::AddressWidth => address_width(ui, draft),
            Row::Splitter => edit.apply |= splitter(ui, edit.fields),
            Row::Clock => clock_settings(
                ui,
                Form::Inspector,
                draft,
                (edit.index, self.runtime.revision()),
            ),
            Row::Button => button(ui, draft),
            Row::Display => display(ui, draft),
            Row::Matrix => matrix(ui, draft),
            Row::Terminal => {
                let status = self
                    .sample
                    .signals
                    .terminal(0, edit.index)
                    .map_or(TelnetStatus::Off, |terminal| terminal.telnet);
                terminal_rows(ui, draft, status);
            }
            Row::Keyboard => keyboard(ui, draft),
            Row::Keypad => keypad(ui, draft),
            Row::BaudRate => baud_rate(ui, draft),
            Row::Speaker => speaker(ui, draft, self.sample.audio_status),
            Row::Delay => delay(ui, draft),
            Row::Shift => shift(ui, draft),
            Row::ToggleInput => {
                Property::inspector("T input")
                    .hover("Add the T pin. Without it, every rising edge toggles Q.")
                    .toggle(ui, &mut draft.with_enable);
            }
            Row::Signed => signed(ui, draft),
            Row::CountLimit => count_limit(ui, draft),
            Row::Driver => driver(ui, draft),
            Row::ResetLevel => {
                active_level(ui, "Active level", &mut draft.invert_output);
            }
            Row::Blown => {
                let mut blown = draft.initial != 0;
                if Property::inspector("Blown").toggle(ui, &mut blown) {
                    draft.initial = u64::from(blown);
                }
            }
            Row::SdCapacity => {
                Property::inspector("Capacity").count(
                    ui,
                    &mut draft.sd_card.size_mib,
                    1..=crate::sdcard::MAX_SIZE_MIB,
                    " MiB",
                );
            }
            Row::Rectangle => rectangle(ui, draft),
            Row::NumberFormat => {
                let mut format = draft.number_format;
                if Property::inspector("Number format").choice(
                    ui,
                    &mut format,
                    NumberFormat::ALL.map(|choice| (choice, choice.name())),
                ) {
                    draft.set_number_format(format);
                }
            }
            Row::Value => {
                let title = match draft.kind {
                    Kind::Constant => "Value",
                    Kind::Demux => "Unselected output value",
                    _ => "Initial value",
                };
                let field = Property::inspector(title)
                    .hover("Decimal, 0x hexadecimal or 0b binary.")
                    .text(ui, &mut edit.fields.value, "");
                edit.apply |= entered(ui, &field);
            }
            Row::InputPin => input_pin(ui, draft, edit.fields.inferred_inout),
            Row::SwitchMemory => {
                if Property::inspector("Remember switch positions")
                    .hover(
                        "Use the current positions when resetting or after saving and reopening.",
                    )
                    .toggle(ui, &mut draft.remember_dip)
                    && draft.remember_dip
                    && let Signal::Bits(value, _) = self.sample.signals.source_value(edit.index)
                {
                    draft.initial = value;
                    edit.fields.value = format!("0x{value:X}");
                }
            }
            Row::LightColor => light_color(ui, draft),
            Row::ChipView => chip_view(ui, draft),
            Row::PinLayout => {
                Property::inspector("Pin layout").choice(
                    ui,
                    &mut draft.pin_layout,
                    PinLayout::ALL.map(|layout| (layout, layout.name())),
                );
            }
            Row::PinSpacing => node_pin_spacing(ui, draft),
        }
    }

    /// Draw one group below the property card.
    fn property_group(&self, ui: &mut Ui, group: Group, edit: &mut Edit) {
        match group {
            Group::RomContents => rom_contents(ui, &mut edit.draft, edit.fields),
            Group::KeyMatrix => key_matrix(ui),
            Group::SdImage => {
                inspector_section(ui, "SD IMAGE");
                let mut mount = false;
                inspector_card(ui, |ui| {
                    ui.set_width(ui.available_width());
                    mount = sd_image_status(
                        &self.sample.signals,
                        ui,
                        &edit.draft.sd_card.image,
                        0,
                        edit.index,
                    );
                    mount |= sd_image_choice(ui, &mut edit.draft);
                });
                if mount {
                    edit.request = Some(Request::MountSdImage);
                }
            }
        }
    }

    /// The live value of a top-level component. Returns whether the clock's
    /// step button was clicked.
    fn live_value(&mut self, ui: &mut Ui, index: usize, node: &Node) -> bool {
        let signal = self.signal(index);
        if node.kind == Kind::Clock {
            inspector_section(ui, LIVE_SIGNALS);
            return clock_status(ui, node, signal, self.running);
        }
        if let Some(module) = &node.module {
            // The pins of a subcircuit are its live values.
            inspector_section(ui, LIVE_SIGNALS);
            self.inspector_pin =
                chip_inspector::subcircuit_pin_table(ui, node, module, &self.sample.signals);
            if module.built_in {
                hint(
                    ui,
                    "VCC and GND are shown for reference in these digital models.",
                );
            }
        } else if let Some(title) = live_value_title(node) {
            inspector_section(ui, LIVE_SIGNALS);
            let pins = node.pins();
            signal_list(ui, |ui| {
                // A part with one pin, and a stored value, has a row of
                // its own. Every other part lists its pins.
                if pins.len() < 2 || title == STORED_VALUE {
                    self.level_row(ui, title, None, signal, node.number_format);
                }
                if pins.len() >= 2 {
                    // Pins that share a name are numbered in pin order.
                    let names: Vec<String> = pins.iter().map(|pin| node.pin_name(pin)).collect();
                    for (index, pin) in pins.iter().enumerate() {
                        let point = node.transform(pin.offset);
                        let level = self.visible_signal(point);
                        let name = &names[index];
                        let repeated = names.iter().filter(|other| *other == name).count() > 1;
                        let name = if repeated {
                            let number = names[..=index].iter().filter(|other| *other == name).count();
                            format!("{name} {number}")
                        } else {
                            name.clone()
                        };
                        self.level_row(ui, &name, Some(point), level, node.number_format);
                    }
                }
            });
        }
        false
    }

    /// Store an edited component through the edit path that records undo.
    fn commit_node(&mut self, ui: &Ui, index: usize, original: &Node, mut draft: Node) {
        if draft == *original {
            return;
        }
        if draft.kind == Kind::DipSwitch && draft.bits > 1 {
            // An imported one-bit switch that was widened is saved as a bank.
            draft.original_id = Kind::DipSwitch.id().into();
        }
        if draft.kind == Kind::Rectangle {
            self.edit_rectangle(index, draft);
        } else {
            self.edit_node(index, draft);
        }
        ui.ctx().request_repaint();
    }

    /// Run the request of a clicked button. `node` is the component at
    /// `index` of the visible circuit.
    fn run_request(&mut self, ui: &Ui, request: Request, index: usize, node: &Node) {
        match request {
            Request::InspectModule => {
                self.inspect_module_tab(index);
                ui.ctx().request_repaint();
            }
            Request::OpenModule => self.action(Action::OpenModule(index), ui.ctx()),
            Request::TraceInstructions => self.trace_instructions(index, node),
            Request::BrowseMemory => self.browse_memory(index, node),
            Request::SaveAudio => {
                if let Some(wav) = self.runtime.audio_monitor().recent_wav() {
                    self.save_analysis_file("speaker audio", "WAV audio", "wav", |_, output| {
                        output.write_all(&wav)
                    });
                }
            }
            Request::MountSdImage => {
                let image = self.visible_circuit().nodes[index].sd_card.image.clone();
                self.command(Command::MountSdImage {
                    image,
                    open: crate::sdcard::image_factory(),
                });
            }
            Request::PulseClock => self.pulse_clock(index),
        }
    }
}

/// The header of a digital component. A 74xx chip adds its operation and a
/// link to its datasheet.
fn digital_header(ui: &mut Ui, node: &Node) {
    let chip = node
        .module
        .as_ref()
        .filter(|module| module.built_in)
        .and_then(|_| chips::find(&node.original_id))
        .map(|index| &chips::CATALOG[index]);
    let description = chip.map_or(node.kind.description(), |chip| chip.description);
    node_header(
        ui,
        node.kind,
        node.name(),
        family(node),
        description,
        |ui| {
            if let Some(chip) = chip {
                ui.add_space(5.0);
                section(ui, "OPERATION");
                text(ui, chip.operation(), 12.0, TEXT);
                ui.hyperlink_to("Open datasheet ↗", chip.datasheet())
                    .on_hover_text("Open the Texas Instruments PDF in your browser");
            }
        },
    );
}

/// Problems with the definition of a subcircuit instance.
fn module_status(ui: &mut Ui, node: &Node) {
    if let Some(error) = &node.module_error {
        warning(ui, error);
    }
    let Some(module) = &node.module else {
        return;
    };
    if module.generic {
        warning(
            ui,
            "This definition requires Digital’s generic circuit scripts.",
        );
    } else if !node.module_usable() {
        warning(ui, "This subcircuit uses an unsupported pin layout.");
    } else if module.circuit.unsupported() > 0 {
        warning(ui, "The definition contains unsupported parts or settings.");
    }
}

/// One wrapped row of action buttons. Returns the request of a clicked one.
fn action_row(ui: &mut Ui, actions: &[ActionButton]) -> Option<Request> {
    if actions.is_empty() {
        return None;
    }
    ui.add_space(5.0);
    ui.horizontal_wrapped(|ui| {
        let mut clicked = None;
        for action in actions {
            if ui
                .add_enabled(action.enabled, egui::Button::new(action.title))
                .on_hover_text(action.hover)
                .clicked()
            {
                clicked = Some(action.request);
            }
        }
        clicked
    })
    .inner
}
