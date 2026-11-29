//! The rows of the digital property card. Each function draws the controls
//! of one concept for every kind that has it.
use super::{
    AudioStatus, BORDER, ButtonMode, KeyboardMode, KeypadMode, Kind, Node, Property, PropertyDraft,
    RECTANGLE_SIZE, Response, Splitter, Ui, egui, entered, hint, keycapture, paint, terminal,
    warning,
};
use crate::circuit::{
    BUTTON_CYCLES, MAX_BIT_INDEX_BITS, MAX_DELAY_CYCLES, MAX_RECTANGLE_STROKE, MAX_SELECTOR_BITS,
    SPEAKER_BUFFER_MS, ShiftMode, SymbolLayout,
};
use crate::displays::BusSide;
use crate::matrix::{MAX_MATRIX_SIZE, MatrixProtocol, MatrixSettings};
use crate::package::MAX_PIN_SPACING;
use crate::terminal::TelnetStatus;

/// The level at which a signal is active. `low` holds the stored flag.
pub(super) fn active_level(ui: &mut Ui, title: &str, low: &mut bool) -> bool {
    Property::inspector(title).segments(
        ui,
        low,
        &[(false, "High", "High (1)"), (true, "Low", "Low (0)")],
    )
}

/// The distance between neighbouring pins in grid steps.
pub(super) fn pin_spacing<N: egui::emath::Numeric>(ui: &mut Ui, value: &mut N, max: N) -> Response {
    Property::inspector("Pin spacing")
        .hover("Distance between neighboring pins in grid steps")
        .count(ui, value, N::from_f64(1.0)..=max, " steps")
}

pub(super) fn bit_width(ui: &mut Ui, draft: &mut Node) {
    let title = match draft.kind {
        Kind::DipSwitch => "Switch count",
        Kind::LedArray => "LED count",
        _ => "Bit width",
    };
    let max = if draft.kind == Kind::Multiply { 32 } else { 64 };
    Property::inspector(title)
        .keep_out_of_range()
        .count(ui, &mut draft.bits, 1..=max, "");
    if draft.kind == Kind::Multiply && draft.bits > 32 {
        warning(ui, "Multipliers support up to 32 bits per input.");
    }
}

pub(super) fn output_width(ui: &mut Ui, draft: &mut Node) {
    Property::inspector("Output width")
        .keep_out_of_range()
        .count(ui, &mut draft.output_bits, 2..=64, "");
    if draft.output_bits <= draft.bits {
        warning(ui, "Output width must exceed input width.");
    }
}

pub(super) fn selector(ui: &mut Ui, draft: &mut Node) {
    let (title, max) = match draft.kind {
        Kind::PinPriorityEncoder => ("Index width", MAX_SELECTOR_BITS),
        Kind::BitSelect => ("Selector width", MAX_BIT_INDEX_BITS),
        _ => ("Selector width", MAX_SELECTOR_BITS),
    };
    Property::inspector(title).count(ui, &mut draft.selector_bits, 1..=max, "");
    if draft.kind != Kind::PinPriorityEncoder {
        Property::inspector("Selector on top").toggle(ui, &mut draft.flip_selector);
    }
}

/// The bit groups of a splitter. They are text fields, so they are applied
/// with the other text fields of the card. Returns whether Return was
/// pressed in one of them.
pub(super) fn splitter(ui: &mut Ui, fields: &mut PropertyDraft) -> bool {
    let Some(splitter) = &mut fields.splitter else {
        return false;
    };
    let input = Property::inspector("Input groups").text(ui, &mut splitter.inputs, "");
    let output = Property::inspector("Output groups").text(ui, &mut splitter.outputs, "");
    hint(
        ui,
        "Use 4,4 for two groups, 0-3 for a range, or 1*8 for eight single bits.",
    );
    let spacing = pin_spacing(ui, &mut splitter.spacing, 20).changed();
    let swap = ui.button("Swap inputs and outputs").clicked();
    if swap {
        std::mem::swap(&mut splitter.inputs, &mut splitter.outputs);
    }
    if input.changed() || output.changed() || spacing || swap {
        *splitter = Splitter::new(
            splitter.inputs.clone(),
            splitter.outputs.clone(),
            splitter.spacing,
        );
    }
    if let Err(message) = splitter.ports {
        warning(ui, message);
    }
    entered(ui, &input) || entered(ui, &output)
}

pub(super) fn button(ui: &mut Ui, draft: &mut Node) {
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
    active_level(ui, "Active level", &mut draft.button.active_low);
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
        Property::inspector("Cycles").count(ui, &mut draft.button.cycles, BUTTON_CYCLES, "");
        hint(
            ui,
            "Connect CLK. The pulse ends after the chosen number of rising edges.",
        );
    }
}

pub(super) fn display(ui: &mut Ui, draft: &mut Node) {
    Property::inspector("Display size").count(ui, &mut draft.display.size, 0..=5, "");
    if draft.kind != Kind::SevenSegment {
        return;
    }
    let mut packed = draft.display.bus_side.is_some();
    if Property::inspector("Segment bus")
        .hover("Drive the segments from one bus pin.")
        .toggle(ui, &mut packed)
    {
        draft.display.bus_side = packed.then_some(BusSide::Left);
    }
    if let Some(side) = &mut draft.display.bus_side {
        Property::inspector("Bus side").choice(
            ui,
            side,
            BusSide::ALL.map(|choice| (choice, choice.label())),
        );
    }
    Property::inspector("Decimal point").toggle(ui, &mut draft.display.decimal_point);
    Property::inspector("Common pin")
        .hover("Add the pin shared by every segment.")
        .toggle(ui, &mut draft.display.common);
    if draft.display.common {
        Property::inspector("Common type").segments(
            ui,
            &mut draft.display.anode,
            &[(false, "Cathode", ""), (true, "Anode", "")],
        );
    } else {
        active_level(ui, "Active level", &mut draft.display.active_low);
    }
}

pub(super) fn matrix(ui: &mut Ui, draft: &mut Node) {
    let size = 1..=MAX_MATRIX_SIZE;
    Property::inspector("Width").count(ui, &mut draft.matrix.width, size.clone(), " px");
    Property::inspector("Height").count(ui, &mut draft.matrix.height, size, " px");
    color_depth(ui, &mut draft.matrix.depth, MatrixSettings::DEPTHS);
    Property::inspector("Protocol").choice(
        ui,
        &mut draft.matrix.protocol,
        MatrixProtocol::ALL.map(|protocol| (protocol, protocol.name())),
    );
    hint(ui, draft.matrix.protocol.instructions());
}

/// Bits per pixel. A depth outside `options` shows as its bit count.
pub(super) fn color_depth<const N: usize>(ui: &mut Ui, depth: &mut u8, options: [(u8, &str); N]) {
    let placeholder = format!("{depth}-bit");
    Property::inspector("Color depth")
        .placeholder(&placeholder)
        .choice(ui, depth, options);
}

pub(super) fn terminal_rows(ui: &mut Ui, draft: &mut Node, status: TelnetStatus) {
    let settings = &mut draft.terminal;
    Property::inspector("Columns").count(ui, &mut settings.columns, terminal::COLUMNS, "");
    Property::inspector("Rows").count(ui, &mut settings.rows, terminal::ROWS, "");
    if draft.kind != Kind::Terminal {
        return;
    }
    color_depth(
        ui,
        &mut settings.depth,
        [(1, "Monochrome"), (4, "16 colors"), (8, "256 colors")],
    );
    Property::inspector("Receive text (RX)").toggle(ui, &mut settings.rx);
    Property::inspector("Send keys and replies (TX)")
        .hover("Add a TX pin for typed characters, Telnet input, and terminal replies.")
        .toggle(ui, &mut settings.tx);
    if settings.tx {
        Property::inspector("Local echo").toggle(ui, &mut settings.local_echo);
    }
    Property::inspector("Local Telnet")
        .hover("Accept one Telnet client on this computer.")
        .toggle(ui, &mut settings.telnet);
    if !settings.telnet {
        return;
    }
    Property::inspector("Telnet port").count(ui, &mut settings.port, 1..=u16::MAX, "");
    match status {
        TelnetStatus::Off => hint(ui, "Starting listener…"),
        TelnetStatus::Listening => hint(ui, "Listening"),
        TelnetStatus::Connected => hint(ui, "Client connected"),
        TelnetStatus::Unavailable => warning(ui, "Port unavailable"),
    }
    ui.monospace(format!("telnet 127.0.0.1 {}", settings.port));
    if !settings.tx {
        hint(ui, "Enable TX to forward what the Telnet client types.");
    }
}

pub(super) fn keyboard(ui: &mut Ui, draft: &mut Node) {
    Property::inspector("Output mode").choice(
        ui,
        &mut draft.terminal.keyboard_mode,
        KeyboardMode::ALL.map(|mode| (mode, mode.name())),
    );
    match draft.terminal.keyboard_mode {
        KeyboardMode::Ps2 => hint(
            ui,
            "Sends PS/2 Set 2 make and break codes on Data and Clock.",
        ),
        KeyboardMode::Matrix => hint(
            ui,
            "Rows and Columns are 8-bit outputs. Each held key pulls its row and column bits low.",
        ),
        KeyboardMode::Uart => {}
    }
}

/// The key at each row and column of the keyboard matrix.
pub(super) fn key_matrix(ui: &mut Ui) {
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

pub(super) fn keypad(ui: &mut Ui, draft: &mut Node) {
    Property::inspector("Output mode").choice(
        ui,
        &mut draft.keypad_mode,
        KeypadMode::ALL.map(|mode| (mode, mode.name())),
    );
    hint(
        ui,
        match draft.keypad_mode {
            KeypadMode::Bus => {
                "Click to toggle each key. Bits 0–9 are digits, bit 10 is *, and bit 11 is #."
            }
            KeypadMode::Tone => "Hold a key to dial. Connect PWM to a Speaker to hear the tone.",
        },
    );
}

pub(super) fn baud_rate(ui: &mut Ui, draft: &mut Node) {
    Property::inspector("Baud rate").count(ui, &mut draft.terminal.baud, terminal::BAUD_RANGE, "");
    hint(ui, "UART uses 8 data bits, no parity, and 1 stop bit.");
}

pub(super) fn speaker(ui: &mut Ui, draft: &mut Node, audio: AudioStatus) {
    Property::inspector("Audio buffer")
        .hover(
            "A larger buffer absorbs longer scheduling gaps and adds audio delay. Speakers share \
             the largest active buffer.",
        )
        .count(ui, &mut draft.speaker_buffer_ms, SPEAKER_BUFFER_MS, " ms");
    Property::inspector("Volume").count(ui, &mut draft.volume, 0..=100, "%");
    hint(
        ui,
        if draft.volume == 0 {
            "Muted"
        } else {
            match audio {
                AudioStatus::Unavailable => "Host audio unavailable",
                AudioStatus::Playing => "Default audio output",
                _ => "Audio idle",
            }
        },
    );
}

/// The delay of a buffer, in simulation steps or in clock cycles.
pub(super) fn delay(ui: &mut Ui, draft: &mut Node) {
    let (hover, max, unit) = if draft.kind == Kind::PropagationDelay {
        (
            "The output follows the input this many simulation steps later.",
            20,
            " steps",
        )
    } else {
        (
            "A sample is output this many rising clock edges after it is taken.",
            MAX_DELAY_CYCLES,
            " cycles",
        )
    };
    Property::inspector("Delay")
        .hover(hover)
        .count(ui, &mut draft.delay_cycles, 1..=max, unit);
}

pub(super) fn shift(ui: &mut Ui, draft: &mut Node) {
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
    hint(ui, format!("Shift input: {} bits", draft.shift_width()));
}

pub(super) fn signed(ui: &mut Ui, draft: &mut Node) {
    Property::inspector("Signed (two’s complement)").toggle(ui, &mut draft.signed);
    if draft.kind == Kind::DigitalDivide && draft.signed {
        Property::inspector("Nonnegative remainder").toggle(ui, &mut draft.remainder_positive);
    }
}

pub(super) fn count_limit(ui: &mut Ui, draft: &mut Node) {
    Property::inspector("Maximum count").count(ui, &mut draft.count_max, 0..=i32::MAX as u32, "");
    hint(
        ui,
        format!(
            "Wraps at {}. Set 0 for the width’s maximum.",
            draft.count_limit()
        ),
    );
}

pub(super) fn driver(ui: &mut Ui, draft: &mut Node) {
    active_level(ui, "Select active level", &mut draft.select_active_low);
    Property::inspector("Inverted output").toggle(ui, &mut draft.invert_output);
    Property::inspector("Select pin below").toggle(ui, &mut draft.flip_selector);
}

pub(super) fn rectangle(ui: &mut Ui, draft: &mut Node) {
    Property::inspector("Width").count(ui, &mut draft.dimensions.0, RECTANGLE_SIZE, "");
    Property::inspector("Height").count(ui, &mut draft.dimensions.1, RECTANGLE_SIZE, "");
    Property::inspector("Stroke color").show(ui, |ui| {
        let mut stroke = draft
            .rectangle
            .stroke
            .unwrap_or(BORDER.to_srgba_unmultiplied());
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

/// How an input pin behaves as a three-state or bidirectional pin.
/// `inferred_inout` is the bidirectional state of a pin that stores none.
pub(super) fn input_pin(ui: &mut Ui, draft: &mut Node, inferred_inout: bool) {
    let mut inout = draft.bidirectional.unwrap_or(inferred_inout);
    if Property::inspector("Bidirectional pin (INOUT)")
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
        Property::inspector("High impedance (Z)")
            .hover("Let the input be disconnected as well as low or high.")
            .toggle(ui, &mut draft.three_state);
    }
    Property::inspector("Start disconnected (Z)").toggle(ui, &mut draft.high_z);
    if draft.can_float() && draft.bits == 1 {
        Property::inspector("Skip low when cycling from Z").toggle(ui, &mut draft.avoid_active_low);
    }
}

pub(super) fn light_color(ui: &mut Ui, draft: &mut Node) {
    Property::inspector("Light color").show(ui, |ui| {
        let [r, g, b, _] = paint::component_color(draft).to_array();
        let mut rgb = [r, g, b];
        if ui.color_edit_button_srgb(&mut rgb).changed() {
            draft.display.color = Some(rgb);
        }
    });
}

/// Whether the component is drawn as a chip package. A subcircuit stores the
/// choice only where it differs from its definition.
pub(super) fn chip_view(ui: &mut Ui, draft: &mut Node) {
    let row = Property::inspector("Display as chip")
        .hover("Draw the component as a chip package with numbered pins.");
    let Some(inherited) = draft.module.as_ref().map(|module| module.chip_default) else {
        row.toggle(ui, &mut draft.chip_view);
        return;
    };
    let mut chip = draft.module_chip();
    if row.toggle(ui, &mut chip) {
        draft.module_layout = (chip != inherited).then_some(if chip {
            SymbolLayout::Dil
        } else {
            SymbolLayout::Simple
        });
    }
}

/// The pin spacing of a bus transceiver or of a chip package. A package
/// stores the spacing only where it differs from its default.
pub(super) fn node_pin_spacing(ui: &mut Ui, draft: &mut Node) {
    if draft.kind == Kind::BusTransceiver {
        pin_spacing(ui, &mut draft.bus_spacing, 16);
    }
    let Some(package) = draft.package() else {
        return;
    };
    let default = draft.default_chip_spacing();
    let mut spacing = package.spacing;
    if pin_spacing(ui, &mut spacing, MAX_PIN_SPACING).changed() {
        draft.chip_pin_spacing = (spacing != default).then_some(spacing);
    }
    if draft.chip_pin_spacing.is_some()
        && ui
            .button("Reset pin spacing")
            .on_hover_text(format!("Use {default} grid steps"))
            .clicked()
    {
        draft.chip_pin_spacing = None;
    }
}
