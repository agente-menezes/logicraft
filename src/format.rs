//! Native `.logicraft` documents: one JSON encoding for digital and analog
//! circuits. `docs/file-format.md` is the reference for the schema.
use crate::analog::{Part as AnalogPart, Settings as AnalogSettings};
use crate::bus::Splitter;
use crate::circuit::{
    BUTTON_CYCLES, ButtonMode, Circuit, Kind, MAX_DELAY_CYCLES, MAX_RECTANGLE_STROKE,
    MAX_SELECTOR_BITS, Node, NumberFormat, PinLayout, Point, RECTANGLE_SIZE, SPEAKER_BUFFER_MS,
    ShiftMode, Symbol, SymbolLayout, Wire,
};
use crate::displays::BusSide;
use crate::keypad::KeypadMode;
use crate::matrix::{MAX_MATRIX_SIZE, MatrixProtocol, MatrixSettings};
use crate::package::{MAX_PACKAGE_PINS, MAX_PIN_SPACING};
use crate::rom::{MAX_ADDRESS_BITS, RomImage};
use crate::sdcard::MAX_SIZE_MIB;
use crate::subcircuit::Module;
use crate::terminal::{BAUD_RANGE, COLUMNS, KeyboardMode, ROWS};
use serde_json::{Map, Value};
use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
    io::Write as _,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
};

pub const FORMAT: &str = "logicraft";
pub const VERSION: u64 = 1;
pub const EXTENSION: &str = "logicraft";
/// Largest document, in bytes, that a reader accepts.
pub const MAX_FILE_BYTES: u64 = 64 << 20;
/// Deepest chain of subcircuits, counting files and embedded definitions.
const MAX_DEPTH: usize = 32;
const MAX_COORDINATE: i64 = 10_000_000;
/// Integers above this value are written as hexadecimal strings, because
/// other JSON tools read numbers as IEEE doubles.
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

type Object = Vec<(&'static str, Value)>;

// ---------------------------------------------------------------------------
// Kind identifiers
// ---------------------------------------------------------------------------

fn lower_first(name: &str) -> String {
    let mut text = String::with_capacity(name.len());
    let mut chars = name.chars();
    if let Some(first) = chars.next() {
        text.extend(first.to_lowercase());
    }
    text.push_str(chars.as_str());
    text
}

/// The native identifier of a component kind, such as `and`, `jkFlipFlop` or
/// `analog.resistor`.
pub fn kind_id(kind: Kind) -> String {
    match kind {
        Kind::Analog(part) => format!("analog.{}", lower_first(&format!("{part:?}"))),
        other => lower_first(&format!("{other:?}")),
    }
}

pub(crate) fn all_kinds() -> impl Iterator<Item = Kind> {
    Kind::IO
        .iter()
        .chain(Kind::GATES)
        .chain(Kind::ADVANCED)
        .chain(Kind::MORE)
        .copied()
        .chain([Kind::Test, Kind::Subcircuit, Kind::Other])
        .chain(AnalogPart::ALL.iter().copied().map(Kind::Analog))
}

fn kind_from_id(id: &str) -> Option<Kind> {
    static KINDS: LazyLock<HashMap<String, Kind>> =
        LazyLock::new(|| all_kinds().map(|kind| (kind_id(kind), kind)).collect());
    KINDS.get(id).copied()
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

fn integer(value: u64) -> Value {
    if value > MAX_SAFE_INTEGER {
        Value::from(format!("0x{value:x}"))
    } else {
        Value::from(value)
    }
}

fn point(Point(x, y): Point) -> Value {
    Value::from(vec![x, y])
}

fn rgb([r, g, b]: [u8; 3]) -> Value {
    Value::from(format!("#{r:02x}{g:02x}{b:02x}"))
}

fn rgba(color: [u8; 4]) -> Value {
    Value::from(format!("#{:08x}", u32::from_be_bytes(color)))
}

fn number_format_id(format: NumberFormat) -> &'static str {
    match format {
        NumberFormat::Automatic => "automatic",
        NumberFormat::Decimal => "decimal",
        NumberFormat::Binary => "binary",
        NumberFormat::Hexadecimal => "hexadecimal",
        NumberFormat::Octal => "octal",
    }
}

fn shift_mode_id(mode: ShiftMode) -> &'static str {
    match mode {
        ShiftMode::Logical => "logical",
        ShiftMode::Arithmetic => "arithmetic",
        ShiftMode::Rotate => "rotate",
    }
}

fn matrix_protocol_id(protocol: MatrixProtocol) -> &'static str {
    match protocol {
        MatrixProtocol::Parallel => "parallel",
        MatrixProtocol::Serial => "serial",
        MatrixProtocol::Ili9341 => "ili9341",
    }
}

fn keyboard_mode_id(mode: KeyboardMode) -> &'static str {
    match mode {
        KeyboardMode::Uart => "uart",
        KeyboardMode::Ps2 => "ps2",
        KeyboardMode::Matrix => "matrix",
    }
}

fn button_mode_id(mode: ButtonMode) -> &'static str {
    match mode {
        ButtonMode::Hold => "hold",
        ButtonMode::Toggle => "toggle",
        ButtonMode::Clocked => "clocked",
    }
}

fn keypad_mode_id(mode: KeypadMode) -> &'static str {
    match mode {
        KeypadMode::Bus => "bus",
        KeypadMode::Tone => "tone",
    }
}

/// Embedded definitions gathered while a document is written.
struct Writer<'a> {
    directory: Option<&'a Path>,
    /// Writes every property, including those at their default.
    explicit: bool,
    definitions: Vec<(String, Arc<Module>)>,
}

impl Writer<'_> {
    fn definition(&mut self, module: &Arc<Module>, hint: &str) -> String {
        if let Some((name, _)) = self
            .definitions
            .iter()
            .find(|(_, known)| Arc::ptr_eq(known, module) || **known == **module)
        {
            return name.clone();
        }
        let stem = |text: &str| {
            Path::new(text)
                .file_stem()
                .map(|stem| stem.to_string_lossy().trim().to_owned())
                .filter(|stem| !stem.is_empty())
        };
        let base = stem(hint)
            .or_else(|| stem(&module.path.to_string_lossy()))
            .unwrap_or_else(|| "Subcircuit".into());
        let mut name = base.clone();
        let mut copy = 2;
        while self.definitions.iter().any(|(used, _)| *used == name) {
            name = format!("{base} {copy}");
            copy += 1;
        }
        self.definitions.push((name.clone(), Arc::clone(module)));
        name
    }

    fn node(&mut self, node: &Node) -> Object {
        let default = Node::new(node.kind, node.pos, "");
        // Naming every field makes a new one a compile error until it is stored.
        let Node {
            analog,
            kind,
            original_id,
            label,
            pos,
            rotation,
            bits,
            inputs,
            bus_spacing,
            selector_bits,
            splitter,
            display,
            matrix,
            terminal,
            number_format,
            module,
            module_error: _,
            module_layout,
            chip_view,
            chip_pin_spacing,
            pin_number,
            async_invert,
            with_enable,
            flip_selector,
            select_active_low,
            signed,
            remainder_positive,
            count_max,
            address_bits,
            output_bits,
            shift_right,
            shift_mode,
            rom,
            ram_image,
            sd_card,
            pin_layout,
            invert_output,
            initial,
            remember_dip,
            high_z,
            three_state,
            bidirectional,
            avoid_active_low,
            frequency,
            duty,
            delay_cycles,
            volume,
            speaker_buffer_ms,
            realtime,
            wide,
            mirrored,
            dimensions,
            rectangle,
            button,
            keypad_mode,
            unsupported_options,
            test_data,
        } = node;
        let explicit = self.explicit;
        let mut object: Object = vec![("kind", kind_id(*kind).into()), ("at", point(*pos))];
        macro_rules! put {
            ($key:literal, $value:expr, $default:expr) => {
                if explicit || $value != $default {
                    object.push(($key, Value::from($value)));
                }
            };
            ($key:literal, $value:expr, $default:expr, $encode:expr) => {
                if explicit || $value != $default {
                    object.push(($key, ($encode)($value)));
                }
            };
        }
        if *kind == Kind::Subcircuit {
            match module {
                Some(module) if module.built_in => {
                    let chip = module
                        .path
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    object.push(("builtin", chip.into()));
                }
                Some(module) if module.embedded => {
                    object.push(("definition", self.definition(module, original_id).into()));
                }
                Some(module) => {
                    let reference = match self.directory {
                        Some(directory) => {
                            crate::subcircuit::reference_from(directory, &module.path)
                        }
                        None => original_id.clone(),
                    };
                    object.push(("file", reference.into()));
                }
                None => object.push(("file", original_id.clone().into())),
            }
        } else {
            if *kind == Kind::Other && !original_id.is_empty() {
                object.push(("element", original_id.as_str().into()));
            }
        }
        put!("label", label.as_str(), "");
        put!("rotation", *rotation, default.rotation);
        put!("mirrored", *mirrored, default.mirrored);
        if let Kind::Analog(part) = *kind {
            let fresh = default.analog;
            // Bit patterns are compared so that a negative zero is stored.
            let differs = |a: f64, b: f64| explicit || a.to_bits() != b.to_bits();
            if part.parameter().is_some() && differs(analog.value(), fresh.value()) {
                object.push(("value", analog.value().into()));
            }
            if part.periodic() && differs(analog.frequency(), fresh.frequency()) {
                object.push(("frequency", analog.frequency().into()));
            }
            if part.has_series_resistance()
                && differs(analog.series_resistance(), fresh.series_resistance())
            {
                object.push(("seriesResistance", analog.series_resistance().into()));
            }
            let extras = part.extras().len();
            if (0..extras).any(|index| differs(analog.extra(index), fresh.extra(index))) {
                let values: Vec<f64> = (0..extras).map(|index| analog.extra(index)).collect();
                object.push(("extra", values.into()));
            }
            if explicit && part == AnalogPart::Spdt || analog.throw_count() != fresh.throw_count() {
                object.push(("throws", analog.throw_count().into()));
            }
            if let Some(pins) = analog.geometry() {
                let pins: Vec<Value> = pins[..analog.pins(part).len()]
                    .iter()
                    .copied()
                    .map(point)
                    .collect();
                object.push(("geometry", pins.into()));
            }
        } else {
            put!("frequency", *frequency, default.frequency);
        }
        put!("bits", *bits, default.bits);
        put!("outputBits", *output_bits, default.output_bits);
        put!("inputs", *inputs, default.inputs);
        put!("selectorBits", *selector_bits, default.selector_bits);
        put!("flipSelector", *flip_selector, default.flip_selector);
        put!(
            "selectActiveLow",
            *select_active_low,
            default.select_active_low
        );
        put!("addressBits", *address_bits, default.address_bits);
        put!("busSpacing", *bus_spacing, default.bus_spacing);
        if let Some(splitter) = splitter
            && (explicit || Some(splitter) != default.splitter.as_ref())
        {
            let mut value = Map::new();
            value.insert("inputs".into(), splitter.inputs.clone().into());
            value.insert("outputs".into(), splitter.outputs.clone().into());
            value.insert("spacing".into(), splitter.spacing.into());
            object.push(("splitter", value.into()));
        }
        put!("initial", *initial, default.initial, integer);
        put!("rememberSwitches", *remember_dip, default.remember_dip);
        put!("highZ", *high_z, default.high_z);
        put!("threeState", *three_state, default.three_state);
        if let Some(bidirectional) = bidirectional {
            object.push(("bidirectional", (*bidirectional).into()));
        }
        put!(
            "avoidActiveLow",
            *avoid_active_low,
            default.avoid_active_low
        );
        put!("invertedPins", *async_invert, default.async_invert, integer);
        put!("invertOutput", *invert_output, default.invert_output);
        put!("enable", *with_enable, default.with_enable);
        put!("signed", *signed, default.signed);
        put!(
            "remainderPositive",
            *remainder_positive,
            default.remainder_positive
        );
        put!("countMax", *count_max, default.count_max);
        put!("shiftRight", *shift_right, default.shift_right);
        put!("shiftMode", *shift_mode, default.shift_mode, |mode| {
            Value::from(shift_mode_id(mode))
        });
        put!("duty", *duty, default.duty);
        put!("realtime", *realtime, default.realtime);
        put!("delayCycles", *delay_cycles, default.delay_cycles);
        put!("wide", *wide, default.wide);
        put!(
            "numberFormat",
            *number_format,
            default.number_format,
            |format| Value::from(number_format_id(format))
        );
        put!(
            "pinLayout",
            *pin_layout,
            default.pin_layout,
            |layout: PinLayout| { Value::from(layout.id()) }
        );
        if let Some(number) = pin_number {
            object.push(("pinNumber", (*number).into()));
        }
        if let Some(layout) = module_layout {
            object.push(("symbol", layout.id().into()));
        }
        put!("chipView", *chip_view, default.chip_view);
        if let Some(spacing) = chip_pin_spacing {
            object.push(("pinSpacing", (*spacing).into()));
        }
        put!("size", display.size, default.display.size);
        put!("commonPin", display.common, default.display.common);
        put!("commonAnode", display.anode, default.display.anode);
        if let Some(side) = display.bus_side {
            object.push(("segmentBus", side.id().into()));
        }
        put!(
            "decimalPoint",
            display.decimal_point,
            default.display.decimal_point
        );
        put!(
            "segmentsActiveLow",
            display.active_low,
            default.display.active_low
        );
        if let Some(color) = display.color {
            object.push(("color", rgb(color)));
        }
        if explicit && *kind == Kind::MatrixDisplay || *matrix != default.matrix {
            let fresh = default.matrix;
            let mut value = Map::new();
            if explicit || matrix.width != fresh.width {
                value.insert("width".into(), matrix.width.into());
            }
            if explicit || matrix.height != fresh.height {
                value.insert("height".into(), matrix.height.into());
            }
            if explicit || matrix.depth != fresh.depth {
                value.insert("depth".into(), matrix.depth.into());
            }
            if explicit || matrix.protocol != fresh.protocol {
                value.insert(
                    "protocol".into(),
                    matrix_protocol_id(matrix.protocol).into(),
                );
            }
            object.push(("matrix", value.into()));
        }
        if explicit
            && matches!(
                kind,
                Kind::Terminal | Kind::Keyboard | Kind::ParallelTerminal
            )
            || *terminal != default.terminal
        {
            let fresh = default.terminal;
            let mut value = Map::new();
            macro_rules! member {
                ($key:literal, $field:ident) => {
                    if explicit || terminal.$field != fresh.$field {
                        value.insert($key.into(), terminal.$field.into());
                    }
                };
            }
            member!("baud", baud);
            member!("columns", columns);
            member!("rows", rows);
            member!("depth", depth);
            member!("rx", rx);
            member!("tx", tx);
            member!("localEcho", local_echo);
            member!("telnet", telnet);
            member!("port", port);
            if explicit || terminal.keyboard_mode != fresh.keyboard_mode {
                value.insert(
                    "keyboardMode".into(),
                    keyboard_mode_id(terminal.keyboard_mode).into(),
                );
            }
            object.push(("terminal", value.into()));
        }
        put!("keypadMode", *keypad_mode, default.keypad_mode, |mode| {
            Value::from(keypad_mode_id(mode))
        });
        put!("buttonMode", button.mode, default.button.mode, |mode| {
            Value::from(button_mode_id(mode))
        });
        put!("activeLow", button.active_low, default.button.active_low);
        put!("buttonCycles", button.cycles, default.button.cycles);
        put!("volume", *volume, default.volume);
        put!(
            "speakerBufferMs",
            *speaker_buffer_ms,
            default.speaker_buffer_ms
        );
        if let Some(image) = rom {
            object.push(("rom", image.to_text().into()));
        }
        if let Some(image) = ram_image {
            object.push(("ram", image.to_text().into()));
        }
        if !sd_card.image.is_empty() {
            let image = self
                .directory
                .and_then(|directory| directory.canonicalize().ok())
                .and_then(|directory| {
                    Path::new(&sd_card.image)
                        .strip_prefix(directory)
                        .ok()
                        .map(|relative| relative.to_string_lossy().replace('\\', "/"))
                })
                .unwrap_or_else(|| sd_card.image.clone());
            object.push(("sdImage", image.into()));
        }
        put!("sdSizeMiB", sd_card.size_mib, default.sd_card.size_mib);
        put!("dimensions", *dimensions, default.dimensions, point);
        if let Some(stroke) = rectangle.stroke {
            object.push(("stroke", rgba(stroke)));
        }
        put!(
            "strokeWidth",
            rectangle.stroke_width,
            default.rectangle.stroke_width
        );
        put!("fill", rectangle.fill, default.rectangle.fill, rgba);
        put!(
            "unsupportedOptions",
            *unsupported_options,
            default.unsupported_options
        );
        if let Some(data) = test_data {
            object.push(("testData", data.to_string().into()));
        }
        object
    }

    /// The members of one circuit body, without document or definition framing.
    fn circuit(&mut self, circuit: &Circuit, top: bool) -> Body {
        let mut head = Vec::new();
        if top || circuit.analog.is_some() {
            let domain = if circuit.analog.is_some() {
                "analog"
            } else {
                "digital"
            };
            head.push(("domain", format!("\"{domain}\"")));
        }
        if let Some(settings) = circuit.analog {
            let integration = if settings.trapezoidal {
                "trapezoidal"
            } else {
                "backwardEuler"
            };
            let mut text = String::new();
            inline_object(
                &mut text,
                &vec![
                    ("stepNs", settings.step_ns.into()),
                    ("integration", integration.into()),
                ],
            );
            head.push(("simulation", text));
        }
        let fresh = Symbol::default();
        let symbol = &circuit.symbol;
        if *symbol != fresh {
            let mut value: Object = Vec::new();
            if symbol.generic {
                value.push(("generic", true.into()));
            }
            if symbol.layout != fresh.layout {
                value.push(("layout", symbol.layout.id().into()));
            }
            if symbol.width != fresh.width {
                value.push(("width", symbol.width.into()));
            }
            if symbol.pin_count != fresh.pin_count {
                value.push(("pinCount", symbol.pin_count.into()));
            }
            if symbol.pin_spacing != fresh.pin_spacing {
                value.push(("pinSpacing", symbol.pin_spacing.into()));
            }
            if !symbol.custom_pins.is_empty() {
                let pins: Map<String, Value> = symbol
                    .custom_pins
                    .iter()
                    .map(|(name, position)| (name.clone(), point(*position)))
                    .collect();
                value.push(("pins", pins.into()));
            }
            let mut text = String::new();
            inline_object(&mut text, &value);
            head.push(("symbol", text));
        }
        Body {
            head,
            components: circuit.nodes.iter().map(|node| self.node(node)).collect(),
            wires: circuit.wires.clone(),
        }
    }
}

struct Body {
    /// Leading members, already rendered as JSON text.
    head: Vec<(&'static str, String)>,
    components: Vec<Object>,
    wires: Vec<Wire>,
}

fn inline_object(out: &mut String, object: &Object) {
    out.push('{');
    for (index, (key, value)) in object.iter().enumerate() {
        out.push_str(if index == 0 { " " } else { ", " });
        let _ = write!(out, "\"{key}\": ");
        inline(out, value);
    }
    out.push_str(if object.is_empty() { "}" } else { " }" });
}

fn inline(out: &mut String, value: &Value) {
    match value {
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index != 0 {
                    out.push_str(", ");
                }
                inline(out, item);
            }
            out.push(']');
        }
        Value::Object(members) => {
            out.push('{');
            for (index, (key, item)) in members.iter().enumerate() {
                out.push_str(if index == 0 { " " } else { ", " });
                inline(out, &Value::from(key.as_str()));
                out.push_str(": ");
                inline(out, item);
            }
            out.push_str(if members.is_empty() { "}" } else { " }" });
        }
        scalar => out.push_str(&scalar.to_string()),
    }
}

fn write_body(out: &mut String, body: Body, indent: &str, trailing: bool) {
    for (key, value) in &body.head {
        let _ = writeln!(out, "{indent}\"{key}\": {value},");
    }
    let _ = write!(out, "{indent}\"components\": [");
    for (index, component) in body.components.into_iter().enumerate() {
        out.push_str(if index == 0 { "\n" } else { ",\n" });
        let _ = write!(out, "{indent}  ");
        inline_object(out, &component);
    }
    if out.ends_with('[') {
        out.push_str("],\n");
    } else {
        let _ = writeln!(out, "\n{indent}],");
    }
    let _ = write!(out, "{indent}\"wires\": [");
    for (index, Wire(Point(ax, ay), Point(bx, by))) in body.wires.into_iter().enumerate() {
        out.push_str(if index == 0 { "\n" } else { ",\n" });
        let _ = write!(out, "{indent}  [{ax}, {ay}, {bx}, {by}]");
    }
    if out.ends_with('[') {
        out.push(']');
    } else {
        let _ = write!(out, "\n{indent}]");
    }
    out.push_str(if trailing { ",\n" } else { "\n" });
}

fn write_document(circuit: &Circuit, directory: Option<&Path>) -> String {
    let mut writer = Writer {
        directory,
        explicit: false,
        definitions: Vec::new(),
    };
    let top = writer.circuit(circuit, true);
    // Writing a definition can register the definitions it uses in turn.
    let mut bodies = Vec::new();
    let mut next = 0;
    while next < writer.definitions.len() {
        let (name, module) = writer.definitions[next].clone();
        bodies.push((name, writer.circuit(&module.circuit, false)));
        next += 1;
    }
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{{\n  \"format\": \"{FORMAT}\",\n  \"version\": {VERSION},"
    );
    write_body(&mut out, top, "  ", !bodies.is_empty());
    if !bodies.is_empty() {
        out.push_str("  \"definitions\": {\n");
        let last = bodies.len() - 1;
        for (index, (name, body)) in bodies.into_iter().enumerate() {
            out.push_str("    ");
            inline(&mut out, &Value::from(name));
            out.push_str(": {\n");
            write_body(&mut out, body, "      ", false);
            out.push_str(if index == last { "    }\n" } else { "    },\n" });
        }
        out.push_str("  }\n");
    }
    out.push_str("}\n");
    out
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// The members of one JSON object, consumed as they are read so leftovers can
/// be reported as unknown keys.
struct Members<'a> {
    map: Map<String, Value>,
    owner: &'a str,
}

impl Members<'_> {
    fn fail<T>(&self, key: &str, expected: &str) -> Result<T, String> {
        Err(format!("“{key}” on {} must be {expected}.", self.owner))
    }

    fn take(&mut self, key: &str) -> Option<Value> {
        self.map.remove(key)
    }

    fn boolean(&mut self, key: &str) -> Result<Option<bool>, String> {
        match self.take(key) {
            None => Ok(None),
            Some(Value::Bool(value)) => Ok(Some(value)),
            Some(_) => self.fail(key, "true or false"),
        }
    }

    fn text(&mut self, key: &str) -> Result<Option<String>, String> {
        match self.take(key) {
            None => Ok(None),
            Some(Value::String(value)) => Ok(Some(value)),
            Some(_) => self.fail(key, "a string"),
        }
    }

    /// An unsigned integer, written as a number or as a `0x` string.
    fn unsigned(&mut self, key: &str) -> Result<Option<u64>, String> {
        match self.take(key) {
            None => Ok(None),
            Some(Value::Number(value)) => match value.as_u64() {
                Some(value) => Ok(Some(value)),
                None => self.fail(key, "a non-negative integer"),
            },
            Some(Value::String(text)) => match crate::circuit::number(&text) {
                Some(value) => Ok(Some(value)),
                None => self.fail(key, "a non-negative integer"),
            },
            Some(_) => self.fail(key, "a non-negative integer"),
        }
    }

    /// An integer clamped into `low..=high`.
    fn clamped(&mut self, key: &str, low: u64, high: u64) -> Result<Option<u64>, String> {
        Ok(self.unsigned(key)?.map(|value| value.clamp(low, high)))
    }

    fn real(&mut self, key: &str) -> Result<Option<f64>, String> {
        match self.take(key) {
            None => Ok(None),
            Some(Value::Number(value)) => match value.as_f64().filter(|value| value.is_finite()) {
                Some(value) => Ok(Some(value)),
                None => self.fail(key, "a finite number"),
            },
            Some(_) => self.fail(key, "a number"),
        }
    }

    fn choice<T: Copy>(
        &mut self,
        key: &str,
        options: &[T],
        id: impl Fn(T) -> &'static str,
    ) -> Result<Option<T>, String> {
        let Some(text) = self.text(key)? else {
            return Ok(None);
        };
        match options.iter().copied().find(|&option| id(option) == text) {
            Some(option) => Ok(Some(option)),
            None => {
                let names: Vec<_> = options.iter().map(|&option| id(option)).collect();
                self.fail(key, &format!("one of {}", names.join(", ")))
            }
        }
    }

    fn point(&mut self, key: &str) -> Result<Option<Point>, String> {
        match self.take(key) {
            None => Ok(None),
            Some(value) => match read_point(&value) {
                Some(point) => Ok(Some(point)),
                None => self.fail(key, "a pair of integer coordinates"),
            },
        }
    }

    fn object(&mut self, key: &str) -> Result<Option<Map<String, Value>>, String> {
        match self.take(key) {
            None => Ok(None),
            Some(Value::Object(map)) => Ok(Some(map)),
            Some(_) => self.fail(key, "an object"),
        }
    }

    fn finish(self) -> Result<(), String> {
        match self.map.keys().next() {
            None => Ok(()),
            Some(key) => Err(format!("Unknown property “{key}” on {}.", self.owner)),
        }
    }
}

fn coordinate(value: &Value) -> Option<i32> {
    value
        .as_i64()
        .filter(|value| (-MAX_COORDINATE..=MAX_COORDINATE).contains(value))
        .map(|value| value as i32)
}

fn read_point(value: &Value) -> Option<Point> {
    match value.as_array()?.as_slice() {
        [x, y] => Some(Point(coordinate(x)?, coordinate(y)?)),
        _ => None,
    }
}

pub(crate) fn read_rgb(text: &str) -> Option<[u8; 3]> {
    let hex = text.strip_prefix('#').filter(|hex| hex.len() == 6)?;
    let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
    Some([r, g, b])
}

fn read_rgba(text: &str) -> Option<[u8; 4]> {
    let hex = text.strip_prefix('#').filter(|hex| hex.len() == 8)?;
    u32::from_str_radix(hex, 16).ok().map(u32::to_be_bytes)
}

enum Definition {
    Pending(Value),
    Active,
    Ready(Result<Arc<Module>, String>),
}

/// State shared by every document opened for one top-level circuit.
#[derive(Default)]
struct Files {
    active: HashSet<PathBuf>,
    cache: HashMap<PathBuf, Result<Arc<Module>, String>>,
    depth: usize,
}

/// One document: its embedded definitions and the folder that relative
/// references start from.
struct Scope<'a> {
    files: &'a mut Files,
    directory: Option<PathBuf>,
    definitions: HashMap<String, Definition>,
}

impl Scope<'_> {
    fn definition(&mut self, name: &str) -> Result<Arc<Module>, String> {
        match self.definitions.get_mut(name) {
            None => return Err(format!("The definition “{name}” is missing.")),
            Some(Definition::Ready(result)) => return result.clone(),
            Some(Definition::Active) => {
                return Err(format!("The definition “{name}” contains itself."));
            }
            Some(slot @ Definition::Pending(_)) => {
                let Definition::Pending(value) = std::mem::replace(slot, Definition::Active) else {
                    unreachable!()
                };
                let result = self.nested(|scope| {
                    let circuit = scope.circuit(value, &format!("definition “{name}”"), false)?;
                    let mut module = Module::from_circuit(PathBuf::from(name), circuit)?;
                    module.embedded = true;
                    Ok(Arc::new(module))
                });
                self.definitions
                    .insert(name.into(), Definition::Ready(result.clone()));
                result
            }
        }
    }

    fn nested<T>(
        &mut self,
        read: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        if self.files.depth >= MAX_DEPTH {
            return Err("Subcircuits are nested too deeply.".into());
        }
        self.files.depth += 1;
        let result = read(self);
        self.files.depth -= 1;
        result
    }

    fn file(&mut self, reference: &str) -> Result<Arc<Module>, String> {
        let missing = || format!("Could not find subcircuit {reference}.");
        let directory = self.directory.clone().ok_or_else(missing)?;
        let path = directory
            .join(reference.replace('\\', "/"))
            .canonicalize()
            .map_err(|_| missing())?;
        if let Some(result) = self.files.cache.get(&path) {
            return result.clone();
        }
        if !self.files.active.insert(path.clone()) {
            return Err("A subcircuit file refers back to itself.".into());
        }
        let result = self.nested(|scope| {
            let text = read_text(&path)?;
            let circuit = read_document(&text, path.parent(), scope.files)?;
            Module::from_circuit(path.clone(), circuit).map(Arc::new)
        });
        self.files.active.remove(&path);
        self.files.cache.insert(path, result.clone());
        result
    }

    fn node(&mut self, value: Value, index: usize) -> Result<Node, String> {
        let Value::Object(map) = value else {
            return Err(format!("Component {} must be an object.", index + 1));
        };
        let kind_name = match map.get("kind") {
            Some(Value::String(name)) => name.clone(),
            _ => return Err(format!("Component {} needs a “kind”.", index + 1)),
        };
        let owner = format!("component {} ({kind_name})", index + 1);
        let kind = kind_from_id(&kind_name)
            .ok_or_else(|| format!("Unknown component kind “{kind_name}”."))?;
        let mut members = Members { map, owner: &owner };
        members.take("kind");
        let pos = members
            .point("at")?
            .ok_or_else(|| format!("“at” is missing on {owner}."))?;
        let mut node = Node::new(kind, pos, "");

        if kind == Kind::Subcircuit {
            let builtin = members.text("builtin")?;
            let definition = members.text("definition")?;
            let file = members.text("file")?;
            let resolved = match (builtin, definition, file) {
                (Some(chip), None, None) => {
                    node.original_id = format!("{chip}.dig");
                    crate::chips::find(&node.original_id)
                        .map(crate::chips::definition)
                        .ok_or_else(|| format!("Could not find the built-in chip {chip}."))
                }
                (None, Some(name), None) => {
                    node.original_id = name.clone();
                    self.definition(&name)
                }
                (None, None, Some(reference)) => {
                    let resolved = self.file(&reference);
                    // A resolved reference is rewritten from the module's path
                    // on save. An unresolved one is kept as written.
                    node.original_id = match &resolved {
                        Ok(module) => module
                            .path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                        Err(_) => reference,
                    };
                    resolved
                }
                _ => {
                    return Err(format!(
                        "The {owner} needs exactly one of “builtin”, “definition” and “file”."
                    ));
                }
            };
            match resolved {
                Ok(module) => node.module = Some(module),
                Err(error) => node.module_error = Some(error),
            }
        } else if let Some(element) = members.text("element")? {
            if kind == Kind::Other {
                node.original_id = element;
            } else if element == "DriverInvSel" {
                // Written by the first builds of this format.
                node.select_active_low = true;
            }
        }
        if let Some(label) = members.text("label")? {
            node.label = label;
        }
        macro_rules! number {
            (@in $members:ident, $key:literal, $field:expr, $low:expr, $high:expr) => {
                if let Some(value) = $members.clamped($key, u64::from($low), u64::from($high))? {
                    $field = value as _;
                }
            };
            ($key:literal, $field:expr, $low:expr, $high:expr) => {
                number!(@in members, $key, $field, $low, $high)
            };
        }
        macro_rules! flag {
            ($key:literal, $field:expr) => {
                if let Some(value) = members.boolean($key)? {
                    $field = value;
                }
            };
        }
        if let Some(rotation) = members.unsigned("rotation")? {
            node.rotation = (rotation % 4) as u8;
        }
        flag!("mirrored", node.mirrored);
        if let Kind::Analog(part) = kind {
            if let Some(value) = members.real("value")? {
                node.analog.set_value(part, value);
            }
            if let Some(value) = members.real("frequency")? {
                node.analog.set_frequency(value);
            }
            if let Some(value) = members.real("seriesResistance")? {
                node.analog.set_series_resistance(value);
            }
            // The throw count sets how many terminals the geometry describes.
            if let Some(throws) = members.clamped("throws", 2, 255)?
                && part == AnalogPart::Spdt
            {
                node.analog.set_throw_count(throws as u8);
            }
            if let Some(extra) = members.take("extra") {
                let values = extra
                    .as_array()
                    .map(|items| items.iter().map(Value::as_f64).collect::<Option<Vec<_>>>());
                let Some(Some(values)) = values else {
                    return members.fail("extra", "a list of numbers");
                };
                for (slot, value) in values.into_iter().enumerate() {
                    if value.is_finite() {
                        node.analog.set_extra(part, slot, value);
                    }
                }
            }
            if let Some(geometry) = members.take("geometry") {
                let pins = geometry
                    .as_array()
                    .map(|items| items.iter().map(read_point).collect::<Option<Vec<_>>>());
                let Some(Some(pins)) = pins else {
                    return members.fail("geometry", "a list of coordinate pairs");
                };
                node.analog.set_geometry(part, &pins);
            }
            if let Some(position) = members.unsigned("initial")? {
                node.initial = if part.mechanical() {
                    position.min(node.analog.max_switch_position(part))
                } else if part == AnalogPart::Switch {
                    position.min(1)
                } else {
                    position
                };
            }
        } else {
            number!("frequency", node.frequency, 1u32, i32::MAX as u32);
        }
        number!("bits", node.bits, 1u8, 64u8);
        number!("outputBits", node.output_bits, 1u8, 64u8);
        number!("inputs", node.inputs, 2u8, 62u8);
        number!("selectorBits", node.selector_bits, 1u8, MAX_SELECTOR_BITS);
        flag!("flipSelector", node.flip_selector);
        flag!("selectActiveLow", node.select_active_low);
        if kind == Kind::LookupTable {
            number!("addressBits", node.address_bits, 2u8, 20u8);
        } else {
            number!("addressBits", node.address_bits, 1u8, MAX_ADDRESS_BITS);
        }
        number!("busSpacing", node.bus_spacing, 1u8, 16u8);
        if let Some(map) = members.object("splitter")? {
            let mut splitter = Members { map, owner: &owner };
            let fresh = Splitter::default();
            let inputs = splitter.text("inputs")?.unwrap_or(fresh.inputs);
            let outputs = splitter.text("outputs")?.unwrap_or(fresh.outputs);
            let spacing = splitter.clamped("spacing", 1, 20)?.unwrap_or(1) as u8;
            splitter.finish()?;
            if kind == Kind::Splitter {
                node.splitter = Some(Box::new(Splitter::new(inputs, outputs, spacing)));
            }
        }
        if let Some(initial) = members.unsigned("initial")? {
            node.initial = initial;
        }
        flag!("rememberSwitches", node.remember_dip);
        flag!("highZ", node.high_z);
        flag!("threeState", node.three_state);
        node.bidirectional = members.boolean("bidirectional")?;
        flag!("avoidActiveLow", node.avoid_active_low);
        if let Some(pins) = members.unsigned("invertedPins")? {
            node.async_invert = pins;
        }
        flag!("invertOutput", node.invert_output);
        flag!("enable", node.with_enable);
        flag!("signed", node.signed);
        flag!("remainderPositive", node.remainder_positive);
        number!("countMax", node.count_max, 0u32, u32::MAX);
        flag!("shiftRight", node.shift_right);
        if let Some(mode) = members.choice("shiftMode", &ShiftMode::ALL, shift_mode_id)? {
            node.shift_mode = mode;
        }
        number!("duty", node.duty, 1u8, 99u8);
        flag!("realtime", node.realtime);
        if kind == Kind::PropagationDelay {
            number!("delayCycles", node.delay_cycles, 1u16, 20u16);
        } else {
            number!("delayCycles", node.delay_cycles, 1u16, MAX_DELAY_CYCLES);
        }
        flag!("wide", node.wide);
        if let Some(format) =
            members.choice("numberFormat", &NumberFormat::ALL, number_format_id)?
        {
            node.number_format = format;
        }
        if let Some(layout) = members.choice("pinLayout", &PinLayout::ALL, PinLayout::id)? {
            node.pin_layout = layout;
        }
        node.pin_number = members
            .clamped("pinNumber", 1, u64::from(MAX_PACKAGE_PINS))?
            .map(|number| number as u16);
        node.module_layout = members
            .text("symbol")?
            .map(|layout| SymbolLayout::from_id(&layout));
        flag!("chipView", node.chip_view);
        node.chip_pin_spacing = members
            .clamped("pinSpacing", 1, u64::from(MAX_PIN_SPACING))?
            .map(|spacing| spacing as u16);
        number!("size", node.display.size, 1u8, 5u8);
        flag!("commonPin", node.display.common);
        flag!("commonAnode", node.display.anode);
        node.display.bus_side = members.choice("segmentBus", &BusSide::ALL, BusSide::id)?;
        flag!("decimalPoint", node.display.decimal_point);
        flag!("segmentsActiveLow", node.display.active_low);
        if let Some(color) = members.text("color")? {
            match read_rgb(&color) {
                Some(color) => node.display.color = Some(color),
                None => return members.fail("color", "a colour such as #ff8800"),
            }
        }
        if let Some(map) = members.object("matrix")? {
            let mut matrix = Members { map, owner: &owner };
            number!(@in matrix, "width", node.matrix.width, 1u16, MAX_MATRIX_SIZE);
            number!(@in matrix, "height", node.matrix.height, 1u16, MAX_MATRIX_SIZE);
            if let Some(depth) = matrix.unsigned("depth")? {
                if !MatrixSettings::DEPTHS
                    .iter()
                    .any(|&(supported, _)| u64::from(supported) == depth)
                {
                    return matrix.fail("depth", "a supported colour depth");
                }
                node.matrix.depth = depth as u8;
            }
            if let Some(protocol) =
                matrix.choice("protocol", &MatrixProtocol::ALL, matrix_protocol_id)?
            {
                node.matrix.protocol = protocol;
            }
            matrix.finish()?;
        }
        if let Some(map) = members.object("terminal")? {
            let mut terminal = Members { map, owner: &owner };
            let settings = &mut node.terminal;
            number!(@in terminal, "baud", settings.baud, *BAUD_RANGE.start(), *BAUD_RANGE.end());
            number!(@in terminal, "columns", settings.columns, *COLUMNS.start(), *COLUMNS.end());
            number!(@in terminal, "rows", settings.rows, *ROWS.start(), *ROWS.end());
            if let Some(depth) = terminal.unsigned("depth")? {
                settings.depth = match depth {
                    1 => 1,
                    8 => 8,
                    _ => 4,
                };
            }
            if let Some(value) = terminal.boolean("rx")? {
                settings.rx = value;
            }
            if let Some(value) = terminal.boolean("tx")? {
                settings.tx = value;
            }
            if let Some(value) = terminal.boolean("localEcho")? {
                settings.local_echo = value;
            }
            if let Some(value) = terminal.boolean("telnet")? {
                settings.telnet = value;
            }
            number!(@in terminal, "port", settings.port, 1u16, u16::MAX);
            if let Some(mode) =
                terminal.choice("keyboardMode", &KeyboardMode::ALL, keyboard_mode_id)?
            {
                settings.keyboard_mode = mode;
            }
            terminal.finish()?;
        }
        if let Some(mode) = members.choice(
            "keypadMode",
            &[KeypadMode::Bus, KeypadMode::Tone],
            keypad_mode_id,
        )? {
            node.keypad_mode = mode;
        }
        if let Some(mode) = members.choice(
            "buttonMode",
            &[ButtonMode::Hold, ButtonMode::Toggle, ButtonMode::Clocked],
            button_mode_id,
        )? {
            node.button.mode = mode;
        }
        flag!("activeLow", node.button.active_low);
        number!(
            "buttonCycles",
            node.button.cycles,
            *BUTTON_CYCLES.start(),
            *BUTTON_CYCLES.end()
        );
        number!("volume", node.volume, 0u8, 100u8);
        number!(
            "speakerBufferMs",
            node.speaker_buffer_ms,
            *SPEAKER_BUFFER_MS.start(),
            *SPEAKER_BUFFER_MS.end()
        );
        for (key, slot) in [("rom", &mut node.rom), ("ram", &mut node.ram_image)] {
            if let Some(text) = members.text(key)? {
                let image = RomImage::from_text(&text)
                    .map_err(|error| format!("“{key}” on {owner}: {error}"))?;
                *slot = Some(Arc::new(image));
            }
        }
        if let Some(image) = members.text("sdImage")? {
            node.sd_card.image = match &self.directory {
                Some(directory) if Path::new(&image).is_relative() => {
                    directory.join(&image).to_string_lossy().into_owned()
                }
                _ => image,
            };
        }
        number!("sdSizeMiB", node.sd_card.size_mib, 1u32, MAX_SIZE_MIB);
        if let Some(Point(width, height)) = members.point("dimensions")? {
            let clamp = |side: i32| side.clamp(*RECTANGLE_SIZE.start(), *RECTANGLE_SIZE.end());
            node.dimensions = Point(clamp(width), clamp(height));
        }
        if let Some(stroke) = members.text("stroke")? {
            match read_rgba(&stroke) {
                Some(stroke) => node.rectangle.stroke = Some(stroke),
                None => return members.fail("stroke", "a colour such as #ff8800ff"),
            }
        }
        number!(
            "strokeWidth",
            node.rectangle.stroke_width,
            0u8,
            MAX_RECTANGLE_STROKE
        );
        if let Some(fill) = members.text("fill")? {
            match read_rgba(&fill) {
                Some(fill) => node.rectangle.fill = fill,
                None => return members.fail("fill", "a colour such as #ff8800ff"),
            }
        }
        flag!("unsupportedOptions", node.unsupported_options);
        node.test_data = members.text("testData")?.map(Arc::from);
        members.finish()?;
        Ok(node)
    }

    fn circuit(&mut self, value: Value, owner: &str, top: bool) -> Result<Circuit, String> {
        let Value::Object(map) = value else {
            return Err(format!("The {owner} must be an object."));
        };
        let mut members = Members { map, owner };
        let mut circuit = Circuit::default();
        let domain = members.text("domain")?;
        let simulation = members.object("simulation")?;
        match domain.as_deref() {
            Some("analog") => {
                let mut settings = AnalogSettings::default();
                if let Some(map) = simulation {
                    let mut simulation = Members { map, owner };
                    if let Some(step) = simulation.clamped(
                        "stepNs",
                        u64::from(*AnalogSettings::STEP_RANGE.start()),
                        u64::from(*AnalogSettings::STEP_RANGE.end()),
                    )? {
                        settings.step_ns = step as u32;
                    }
                    if let Some(trapezoidal) =
                        simulation.choice("integration", &[true, false], |trapezoidal| {
                            if trapezoidal {
                                "trapezoidal"
                            } else {
                                "backwardEuler"
                            }
                        })?
                    {
                        settings.trapezoidal = trapezoidal;
                    }
                    simulation.finish()?;
                }
                circuit.analog = Some(settings);
            }
            Some("digital") | None if simulation.is_none() => {}
            Some("digital") | None => {
                return members.fail("simulation", "omitted for a digital circuit");
            }
            Some(_) => return members.fail("domain", "digital or analog"),
        }
        if top && domain.is_none() {
            return Err("The document needs a “domain”.".into());
        }
        if let Some(map) = members.object("symbol")? {
            let mut symbol = Members { map, owner };
            let target = &mut circuit.symbol;
            if let Some(generic) = symbol.boolean("generic")? {
                target.generic = generic;
            }
            if let Some(layout) = symbol.text("layout")? {
                target.layout = SymbolLayout::from_id(&layout);
            }
            if let Some(width) = symbol.clamped(
                "width",
                u64::from(*Symbol::WIDTH.start()),
                u64::from(*Symbol::WIDTH.end()),
            )? {
                target.width = width as u16;
            }
            if let Some(count) = symbol.clamped("pinCount", 0, u64::from(MAX_PACKAGE_PINS))? {
                target.pin_count = count as u16;
            }
            if let Some(spacing) = symbol.clamped("pinSpacing", 1, u64::from(MAX_PIN_SPACING))? {
                target.pin_spacing = spacing as u16;
            }
            if let Some(pins) = symbol.object("pins")? {
                for (name, position) in pins {
                    let Some(position) = read_point(&position) else {
                        return symbol.fail("pins", "a map from pin label to coordinates");
                    };
                    target.custom_pins.insert(name, position);
                }
            }
            symbol.finish()?;
        }
        match members.take("components") {
            Some(Value::Array(components)) => {
                circuit.nodes.reserve(components.len());
                for (index, component) in components.into_iter().enumerate() {
                    circuit.nodes.push(self.node(component, index)?);
                }
            }
            None => {}
            Some(_) => return members.fail("components", "a list"),
        }
        match members.take("wires") {
            Some(Value::Array(wires)) => {
                circuit.wires.reserve(wires.len());
                for wire in wires {
                    let ends = wire.as_array().and_then(|ends| match ends.as_slice() {
                        [ax, ay, bx, by] => Some((
                            Point(coordinate(ax)?, coordinate(ay)?),
                            Point(coordinate(bx)?, coordinate(by)?),
                        )),
                        _ => None,
                    });
                    let Some((a, b)) = ends else {
                        return members.fail("wires", "a list of [x1, y1, x2, y2] segments");
                    };
                    if a != b {
                        circuit.wires.push(Wire(a, b));
                    }
                }
            }
            None => {}
            Some(_) => return members.fail("wires", "a list"),
        }
        members.finish()?;
        for node in &circuit.nodes {
            let analog_part = matches!(node.kind, Kind::Analog(_));
            let shared = matches!(node.kind, Kind::Note | Kind::Rectangle);
            if !shared && analog_part != circuit.analog.is_some() {
                return Err("The circuit contains a part from another execution kernel.".into());
            }
        }
        Ok(circuit)
    }
}

fn read_document(
    text: &str,
    directory: Option<&Path>,
    files: &mut Files,
) -> Result<Circuit, String> {
    let value: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|error| format!("The file is not valid JSON: {error}."))?;
    let Value::Object(mut map) = value else {
        return Err("This file is not a Logicraft circuit.".into());
    };
    if map.remove("format").as_ref().and_then(Value::as_str) != Some(FORMAT) {
        return Err("This file is not a Logicraft circuit.".into());
    }
    match map.remove("version").as_ref().and_then(Value::as_u64) {
        Some(1..=VERSION) => {}
        Some(version) if version > VERSION => {
            return Err("This circuit uses a newer file format.".into());
        }
        _ => return Err("The document has no valid format version.".into()),
    }
    let definitions = match map.remove("definitions") {
        None => HashMap::new(),
        Some(Value::Object(definitions)) => definitions
            .into_iter()
            .map(|(name, value)| (name, Definition::Pending(value)))
            .collect(),
        Some(_) => return Err("“definitions” must be an object.".into()),
    };
    let mut scope = Scope {
        files,
        directory: directory.map(Path::to_owned),
        definitions,
    };
    let circuit = scope.circuit(Value::Object(map), "document", true)?;
    Ok(circuit)
}

/// Reads a text file, rejecting files that are too large or not UTF-8.
pub fn read_text(path: &Path) -> Result<String, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_FILE_BYTES {
        return Err("The file is too large to be a circuit.".into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    String::from_utf8(bytes).map_err(|_| "The file is not UTF-8 text.".into())
}

impl Circuit {
    /// The native document for this circuit. External subcircuit references
    /// keep the text they were loaded with.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn to_json(&self) -> String {
        write_document(self, None)
    }

    /// Reads a native document. References to other files stay unresolved.
    pub fn from_json(text: &str) -> Result<Self, String> {
        read_document(text, None, &mut Files::default())
    }

    /// Opens a native `.logicraft` file and the files it references.
    pub fn load(path: &Path) -> Result<Self, String> {
        let canonical = path.canonicalize().map_err(|e| e.to_string())?;
        let mut files = Files::default();
        files.active.insert(canonical.clone());
        read_document(&read_text(&canonical)?, canonical.parent(), &mut files)
    }

    /// Saves the native document, replacing `path` atomically.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let directory = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let target = path.canonicalize().ok().or_else(|| {
            directory
                .canonicalize()
                .ok()
                .zip(path.file_name())
                .map(|(dir, name)| dir.join(name))
        });
        if let Some(target) = target
            && self
                .nodes
                .iter()
                .filter_map(|node| node.module.as_ref())
                .any(|module| module.depends_on(&target))
        {
            return Err("Saving here would make a subcircuit reference itself.".into());
        }
        let text = write_document(self, Some(directory));
        let result = (|| {
            let mut temp = tempfile::NamedTempFile::new_in(directory)?;
            temp.write_all(text.as_bytes())?;
            temp.as_file().sync_all()?;
            temp.persist(path).map_err(|e| e.error)?;
            Ok::<_, std::io::Error>(())
        })();
        result.map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subcircuit;

    fn domain_of(kind: Kind) -> Circuit {
        if matches!(kind, Kind::Analog(_)) {
            Circuit::analog_circuit()
        } else {
            Circuit::default()
        }
    }

    fn reread(circuit: &Circuit) -> Circuit {
        let text = circuit.to_json();
        let reread = Circuit::from_json(&text).unwrap_or_else(|error| panic!("{error}\n{text}"));
        assert_eq!(reread.to_json(), text, "writing is not stable");
        reread
    }

    #[test]
    fn kind_identifiers_are_unique_and_pinned() {
        let ids: Vec<String> = all_kinds().map(kind_id).collect();
        let unique: HashSet<&String> = ids.iter().collect();
        assert_eq!(unique.len(), ids.len());
        for kind in all_kinds() {
            assert_eq!(kind_from_id(&kind_id(kind)), Some(kind));
        }
        // Renaming a `Kind` variant renames it in every saved file. Bump
        // `VERSION` and migrate before changing an entry here.
        for (kind, id) in [
            (Kind::Input, "input"),
            (Kind::And, "and"),
            (Kind::JkFlipFlop, "jkFlipFlop"),
            (Kind::SevenSegment, "sevenSegment"),
            (Kind::Mos6502, "mos6502"),
            (Kind::SdCard, "sdCard"),
            (Kind::Subcircuit, "subcircuit"),
            (Kind::Other, "other"),
            (Kind::Analog(AnalogPart::Resistor), "analog.resistor"),
            (Kind::Analog(AnalogPart::DcVoltage), "analog.dcVoltage"),
        ] {
            assert_eq!(kind_id(kind), id);
        }
    }

    /// Every property of every kind at its default, one kind per line.
    fn explicit_defaults() -> Vec<String> {
        let mut writer = Writer {
            directory: None,
            explicit: true,
            definitions: Vec::new(),
        };
        all_kinds()
            .filter(|&kind| kind != Kind::Subcircuit)
            .map(|kind| {
                let mut line = String::new();
                inline_object(&mut line, &writer.node(&Node::new(kind, Point(0, 0), "")));
                line
            })
            .collect()
    }

    #[test]
    fn defaults_and_kind_identifiers_match_the_pinned_schema() {
        // A component stores only what differs from its kind's defaults, so
        // a changed default, a renamed kind or a renamed property silently
        // changes existing files. Each needs a `VERSION` bump with a
        // migration. New kinds and new properties only extend the fixture:
        // run the tests once with LOGICRAFT_UPDATE_FIXTURES=1.
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/format/defaults-v1.jsonl"
        );
        let current = explicit_defaults();
        let pinned = std::fs::read_to_string(path).unwrap_or_default();
        for line in pinned.lines() {
            let pinned: Map<String, Value> = serde_json::from_str(line).unwrap();
            let kind = pinned["kind"].as_str().unwrap();
            let now = current
                .iter()
                .map(|line| serde_json::from_str::<Map<String, Value>>(line).unwrap())
                .find(|now| now["kind"] == pinned["kind"])
                .unwrap_or_else(|| panic!("the kind {kind} was renamed or removed"));
            for (property, value) in &pinned {
                assert_eq!(
                    now.get(property),
                    Some(value),
                    "the default of {property} on {kind} changed"
                );
            }
        }
        let extended = pinned.lines().count() != current.len()
            || pinned
                .lines()
                .zip(&current)
                .any(|(pinned, now)| pinned != now);
        if extended {
            if std::env::var_os("LOGICRAFT_UPDATE_FIXTURES").is_some() {
                std::fs::write(path, current.join("\n") + "\n").unwrap();
            } else {
                panic!("kinds or properties were added; rerun with LOGICRAFT_UPDATE_FIXTURES=1");
            }
        }
    }

    #[test]
    fn every_default_component_is_written_as_kind_and_position() {
        for kind in all_kinds().filter(|&kind| kind != Kind::Subcircuit) {
            let mut circuit = domain_of(kind);
            circuit.nodes.push(Node::new(kind, Point(-40, 60), ""));
            let text = circuit.to_json();
            let line = text.lines().find(|line| line.contains("\"kind\"")).unwrap();
            assert_eq!(
                line.trim(),
                format!("{{ \"kind\": \"{}\", \"at\": [-40, 60] }}", kind_id(kind))
            );
            assert_eq!(reread(&circuit), circuit);
        }
    }

    fn exercised(kind: Kind) -> Node {
        let mut node = Node::new(kind, Point(120, -80), "Lábel \"quoted\"\n");
        node.rotation = 3;
        node.mirrored = true;
        if let Kind::Analog(part) = kind {
            if let Some((_, value, range)) = part.parameter() {
                node.analog
                    .set_value(part, (value * 1.37).clamp(*range.start(), *range.end()));
            }
            if part.periodic() {
                node.analog.set_frequency(123.456);
            }
            if part.has_series_resistance() {
                node.analog.set_series_resistance(0.1 + 0.2);
            }
            for (index, field) in part.extras().iter().enumerate() {
                node.analog
                    .set_extra(part, index, (field.min + field.max) / 3.0);
            }
            if part == AnalogPart::Spdt {
                node.analog.set_throw_count(5);
            }
            let pins: Vec<Point> = (0..node.analog.pins(part).len() as i32)
                .map(|index| Point(index * 40, index * -20))
                .collect();
            node.analog.set_geometry(part, &pins);
            node.initial = node.analog.max_switch_position(part).min(1);
            return node;
        }
        node.bits = 13;
        node.output_bits = 31;
        node.inputs = 5;
        node.selector_bits = 3;
        node.flip_selector = true;
        node.address_bits = 9;
        node.bus_spacing = 4;
        if kind == Kind::Splitter {
            node.splitter = Some(Box::new(Splitter::new("1*8".into(), "0-3,4-7".into(), 2)));
        }
        node.initial = u64::MAX - 5;
        node.high_z = true;
        node.three_state = true;
        node.bidirectional = Some(false);
        node.avoid_active_low = true;
        node.async_invert = 0b1011;
        node.invert_output = !node.invert_output;
        node.with_enable = false;
        node.signed = true;
        node.remainder_positive = false;
        node.count_max = 77;
        node.shift_right = true;
        node.shift_mode = ShiftMode::Rotate;
        node.frequency = 44_100;
        node.duty = 25;
        node.realtime = true;
        node.delay_cycles = 7;
        node.wide = true;
        node.number_format = NumberFormat::Hexadecimal;
        node.pin_layout = PinLayout::Split;
        node.pin_number = Some(14);
        node.module_layout = Some(SymbolLayout::Simple);
        node.select_active_low = true;
        node.chip_view = true;
        node.chip_pin_spacing = Some(3);
        node.display.size = 4;
        node.display.common = true;
        node.display.anode = true;
        node.display.color = Some([1, 2, 255]);
        node.matrix.width = 64;
        node.matrix.height = 48;
        node.matrix.depth = MatrixSettings::DEPTHS[1].0;
        node.matrix.protocol = MatrixProtocol::Ili9341;
        node.terminal.baud = 19_200;
        node.terminal.columns = 40;
        node.terminal.rows = 12;
        node.terminal.depth = 8;
        node.terminal.rx = !node.terminal.rx;
        node.terminal.tx = !node.terminal.tx;
        node.terminal.local_echo = !node.terminal.local_echo;
        node.terminal.telnet = !node.terminal.telnet;
        node.terminal.port = 2323;
        node.terminal.keyboard_mode = KeyboardMode::Ps2;
        node.keypad_mode = KeypadMode::Tone;
        node.button.mode = ButtonMode::Clocked;
        node.button.active_low = !node.button.active_low;
        node.button.cycles = 9;
        node.volume = 80;
        node.speaker_buffer_ms = 120;
        node.rom = Some(Arc::new(RomImage::from_text("3*ff,0,1234").unwrap()));
        node.ram_image = Some(Arc::new(RomImage::from_text("1,2,3").unwrap()));
        node.sd_card.image = "/tmp/card.img".into();
        node.sd_card.size_mib = 64;
        node.dimensions = Point(12, 7);
        node.rectangle.stroke = Some([1, 2, 3, 4]);
        node.rectangle.stroke_width = 3;
        node.rectangle.fill = [9, 8, 7, 6];
        node.unsupported_options = true;
        node.test_data = Some("A B Y\n0 0 0\n".into());
        if kind == Kind::Other {
            node.original_id = "ForeignPart".into();
        }
        node
    }

    #[test]
    fn every_property_of_every_kind_round_trips() {
        for kind in all_kinds().filter(|&kind| kind != Kind::Subcircuit) {
            let mut circuit = domain_of(kind);
            circuit.nodes.push(exercised(kind));
            circuit.wires.push(Wire(Point(0, 0), Point(0, 40)));
            assert_eq!(reread(&circuit), circuit, "{}", kind_id(kind));
        }
    }

    #[test]
    fn negative_zero_and_extreme_analog_values_round_trip() {
        let part = AnalogPart::Capacitor;
        let mut circuit = Circuit::analog_circuit();
        let mut node = Node::new(Kind::Analog(part), Point(0, 0), "");
        node.analog.set_extra(part, 0, -0.0);
        node.analog.set_value(part, 1.000_000_000_000_000_2e-6);
        circuit.nodes.push(node);
        assert_eq!(reread(&circuit), circuit);
        assert!(circuit.to_json().contains("-0.0"));
    }

    #[test]
    fn symbol_and_simulation_settings_round_trip() {
        let mut circuit = Circuit::default();
        circuit.symbol = Symbol {
            generic: true,
            layout: SymbolLayout::Custom,
            width: 7,
            pin_count: 16,
            pin_spacing: 3,
            custom_pins: [
                ("A".to_owned(), Point(0, 20)),
                ("Q".to_owned(), Point(80, 0)),
            ]
            .into(),
        };
        assert_eq!(reread(&circuit), circuit);
        circuit.symbol.layout = SymbolLayout::Unsupported("LAYOUT".into());
        assert_eq!(reread(&circuit), circuit);

        let mut analog = Circuit::analog_circuit();
        analog.analog = Some(AnalogSettings {
            step_ns: 400,
            trapezoidal: false,
        });
        assert_eq!(reread(&analog), analog);
    }

    fn inverter(label: &str) -> Circuit {
        let mut circuit = Circuit::default();
        circuit.nodes = vec![
            Node::new(Kind::Input, Point(0, 0), "A"),
            Node::new(Kind::Not, Point(0, 0), ""),
            Node::new(Kind::Output, Point(40, 0), label),
        ];
        circuit
    }

    fn embedded(name: &str, circuit: Circuit) -> Arc<Module> {
        let mut module = Module::from_circuit(name.into(), circuit).unwrap();
        module.embedded = true;
        Arc::new(module)
    }

    #[test]
    fn embedded_definitions_are_shared_nested_and_renamed_on_collision() {
        let inner = embedded("Inverter", inverter("Y"));
        let mut middle = inverter("Y");
        middle.nodes[1] = subcircuit::component(Arc::clone(&inner), Point(0, 0));
        let middle = embedded("Wrapper", middle);
        let other = embedded("Inverter", inverter("Z"));
        let mut circuit = Circuit::default();
        circuit.nodes = vec![
            subcircuit::component(Arc::clone(&inner), Point(0, 0)),
            subcircuit::component(Arc::clone(&inner), Point(0, 100)),
            subcircuit::component(middle, Point(0, 200)),
            subcircuit::component(other, Point(0, 300)),
            subcircuit::component(crate::chips::definition(0), Point(0, 400)),
        ];
        let text = circuit.to_json();
        assert_eq!(text.matches("\"Inverter\": {").count(), 1);
        assert_eq!(text.matches("\"Inverter 2\": {").count(), 1);
        assert_eq!(text.matches("\"Wrapper\": {").count(), 1);
        assert!(text.contains("\"builtin\": \"7400\""));
        let reread = reread(&circuit);
        assert_eq!(reread.unsupported(), 0);
        let modules: Vec<_> = reread
            .nodes
            .iter()
            .map(|node| node.module.clone().unwrap())
            .collect();
        assert!(Arc::ptr_eq(&modules[0], &modules[1]));
        assert_eq!(modules[0].circuit, inner.circuit);
        assert_eq!(modules[3].circuit.nodes[2].label, "Z");
        assert!(modules[4].built_in);
        let nested = modules[2].circuit.nodes[1].module.as_ref().unwrap();
        assert_eq!(nested.circuit, inner.circuit);
    }

    fn document(body: &str) -> String {
        format!("{{\"format\":\"logicraft\",\"version\":1,\"domain\":\"digital\",{body}}}")
    }

    #[test]
    fn a_definition_that_contains_itself_is_reported_on_the_component() {
        let text = document(
            r#""components":[{"kind":"subcircuit","at":[0,0],"definition":"Loop"},
                             {"kind":"subcircuit","at":[0,80],"definition":"Absent"}],
               "definitions":{"Loop":{"components":[
                   {"kind":"input","at":[0,0],"label":"A"},
                   {"kind":"subcircuit","at":[0,40],"definition":"Loop"}]}}"#,
        );
        let circuit = Circuit::from_json(&text).unwrap();
        assert_eq!(circuit.unsupported(), 2);
        let inner = circuit.nodes[0].module.as_ref().unwrap();
        assert!(
            inner.circuit.nodes[1]
                .module_error
                .as_ref()
                .unwrap()
                .contains("contains itself")
        );
        assert!(
            circuit.nodes[1]
                .module_error
                .as_ref()
                .unwrap()
                .contains("missing")
        );
        // The references survive a save, so the file can be repaired.
        assert!(circuit.to_json().contains("\"file\": \"Absent\""));
    }

    #[test]
    fn external_files_resolve_relative_to_the_referring_file_and_detect_cycles() {
        let folder = tempfile::tempdir().unwrap();
        let parts = folder.path().join("parts");
        std::fs::create_dir(&parts).unwrap();
        let leaf = parts.join("Leaf.logicraft");
        inverter("Y").save(&leaf).unwrap();
        let mut top = Circuit::default();
        top.nodes.push(subcircuit::component(
            crate::import::module(&leaf).unwrap(),
            Point(0, 0),
        ));
        let top_path = folder.path().join("Top.logicraft");
        top.save(&top_path).unwrap();
        let text = std::fs::read_to_string(&top_path).unwrap();
        assert!(
            text.contains("\"file\": \"parts/Leaf.logicraft\""),
            "{text}"
        );
        assert!(!text.contains("definitions"));
        let reopened = Circuit::load(&top_path).unwrap();
        assert_eq!(reopened.unsupported(), 0);
        assert_eq!(reopened, top);

        std::fs::write(
            &leaf,
            document(
                r#""components":[{"kind":"subcircuit","at":[0,0],"file":"../Top.logicraft"}]"#,
            ),
        )
        .unwrap();
        let cyclic = Circuit::load(&top_path).unwrap();
        assert_eq!(cyclic.unsupported(), 1);
    }

    #[test]
    fn malformed_documents_are_rejected_with_a_reason() {
        for (text, reason) in [
            ("".to_owned(), "not valid JSON"),
            ("[]".to_owned(), "not a Logicraft circuit"),
            (
                "{\"format\":\"other\",\"version\":1}".to_owned(),
                "not a Logicraft circuit",
            ),
            (
                "{\"format\":\"logicraft\"}".to_owned(),
                "no valid format version",
            ),
            (
                "{\"format\":\"logicraft\",\"version\":0}".to_owned(),
                "no valid format version",
            ),
            (
                "{\"format\":\"logicraft\",\"version\":2}".to_owned(),
                "newer file format",
            ),
            (
                "{\"format\":\"logicraft\",\"version\":1}".to_owned(),
                "needs a “domain”",
            ),
            (document("\"extra\":1"), "Unknown property “extra”"),
            (document("\"components\":{}"), "“components”"),
            (document("\"components\":[1]"), "must be an object"),
            (document("\"components\":[{}]"), "needs a “kind”"),
            (
                document("\"components\":[{\"kind\":\"warp\",\"at\":[0,0]}]"),
                "Unknown component kind",
            ),
            (
                document("\"components\":[{\"kind\":\"and\"}]"),
                "“at” is missing",
            ),
            (
                document("\"components\":[{\"kind\":\"and\",\"at\":[0]}]"),
                "“at”",
            ),
            (
                document("\"components\":[{\"kind\":\"and\",\"at\":[0,1e9]}]"),
                "“at”",
            ),
            (
                document("\"components\":[{\"kind\":\"and\",\"at\":[0,0],\"bitz\":2}]"),
                "Unknown property “bitz”",
            ),
            (
                document("\"components\":[{\"kind\":\"and\",\"at\":[0,0],\"bits\":\"x\"}]"),
                "“bits”",
            ),
            (
                document("\"components\":[{\"kind\":\"and\",\"at\":[0,0],\"bits\":-1}]"),
                "“bits”",
            ),
            (
                document("\"components\":[{\"kind\":\"and\",\"at\":[0,0],\"wide\":1}]"),
                "“wide”",
            ),
            (
                document("\"components\":[{\"kind\":\"and\",\"at\":[0,0],\"shiftMode\":\"up\"}]"),
                "“shiftMode”",
            ),
            (
                document("\"components\":[{\"kind\":\"rom\",\"at\":[0,0],\"rom\":\"zz\"}]"),
                "“rom”",
            ),
            (
                document("\"components\":[{\"kind\":\"subcircuit\",\"at\":[0,0]}]"),
                "exactly one of",
            ),
            (
                document("\"components\":[{\"kind\":\"analog.resistor\",\"at\":[0,0]}]"),
                "another execution kernel",
            ),
            (document("\"wires\":[[0,0,1]]"), "“wires”"),
            (document("\"wires\":[[0,0,1,\"2\"]]"), "“wires”"),
            (document("\"simulation\":{}"), "“simulation”"),
            (
                document("\"symbol\":{\"shape\":1}"),
                "Unknown property “shape”",
            ),
        ] {
            let error = Circuit::from_json(&text).expect_err(&text);
            assert!(error.contains(reason), "{text}\n→ {error}");
        }
    }

    #[test]
    fn out_of_range_numbers_are_clamped_and_large_integers_keep_every_bit() {
        let circuit = Circuit::from_json(&document(
            r#""components":[
                {"kind":"and","at":[0,0],"bits":900,"inputs":1,"rotation":7},
                {"kind":"constant","at":[0,80],"bits":64,"initial":"0xfedcba9876543210"},
                {"kind":"constant","at":[0,160],"bits":64,"initial":18446744073709551615}],
               "wires":[[0,0,0,0],[0,0,20,0]]"#,
        ))
        .unwrap();
        assert_eq!(
            (
                circuit.nodes[0].bits,
                circuit.nodes[0].inputs,
                circuit.nodes[0].rotation
            ),
            (64, 2, 3)
        );
        assert_eq!(circuit.nodes[1].initial, 0xfedc_ba98_7654_3210);
        assert_eq!(circuit.nodes[2].initial, u64::MAX);
        assert_eq!(circuit.wires, [Wire(Point(0, 0), Point(20, 0))]);
        assert!(
            circuit
                .to_json()
                .contains("\"initial\": \"0xfedcba9876543210\"")
        );
    }

    #[test]
    fn a_saved_document_has_one_component_per_line() {
        let text = Circuit::half_adder().to_json();
        assert!(text.starts_with(
            "{\n  \"format\": \"logicraft\",\n  \"version\": 1,\n  \"domain\": \"digital\",\n  \"components\": [\n    { \"kind\": \"input\", \"at\": [0, 0], \"label\": \"A\", \"initial\": 1 },\n"
        ), "{text}");
        assert!(
            text.ends_with("    [260, 140, 380, 140]\n  ]\n}\n"),
            "{text}"
        );
        let empty = Circuit::default().to_json();
        assert!(
            empty.ends_with("  \"components\": [],\n  \"wires\": []\n}\n"),
            "{empty}"
        );
        assert!(serde_json::from_str::<Value>(&text).is_ok());
    }
}
