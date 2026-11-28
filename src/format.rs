//! Native `.logicraft` documents: one JSON encoding for digital and analog
//! circuits. `docs/file-format.md` is the reference for the schema.
use crate::analog::{Integration, Part as AnalogPart, Settings as AnalogSettings};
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
use crate::subcircuit::{Module, REFERENCE_LIMIT, ReferenceError, References};
use crate::terminal::{BAUD_RANGE, COLUMNS, KeyboardMode, ROWS};
use serde_json::{Map, Value};
use std::{
    collections::HashMap,
    fmt::Write as _,
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
};

pub const FORMAT: &str = "logicraft";
pub const VERSION: u64 = 1;
pub const EXTENSION: &str = "logicraft";
/// Largest document, in bytes, that a reader accepts.
pub const MAX_FILE_BYTES: u64 = 64 << 20;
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
// Names of enumerated values
// ---------------------------------------------------------------------------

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

/// Reads a text file, rejecting files that are too large or not UTF-8.
pub fn read_text(path: &Path) -> Result<String, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let too_large = "The file is too large to be a circuit.";
    if size > MAX_FILE_BYTES {
        return Err(too_large.into());
    }
    let mut bytes = Vec::with_capacity((size + 1) as usize);
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(too_large.into());
    }
    String::from_utf8(bytes).map_err(|_| "The file is not UTF-8 text.".into())
}

/// Text and its canonical origin, kept together through detection and decoding.
pub(crate) struct Source {
    pub(crate) path: PathBuf,
    pub(crate) text: String,
}

impl Source {
    pub(crate) fn open(path: &Path) -> Result<Self, String> {
        let path = path.canonicalize().map_err(|e| e.to_string())?;
        let text = read_text(&path)?;
        Ok(Self { path, text })
    }

    pub(crate) fn native(&self) -> Result<Circuit, String> {
        let references = References::root(Some(&self.path), REFERENCE_LIMIT);
        read_document(
            &self.text,
            self.path.parent(),
            &mut Files::default(),
            &references,
        )
    }
}

impl Circuit {
    /// The native document for this circuit. External subcircuit references
    /// keep the text they were loaded with.
    pub fn to_json(&self) -> String {
        write_document(self, paths::Destination::Memory)
    }

    /// Reads a native document. References to other files stay unresolved.
    pub fn from_json(text: &str) -> Result<Self, String> {
        let references = References::root(None, REFERENCE_LIMIT);
        read_document(text, None, &mut Files::default(), &references)
    }

    /// Opens a native `.logicraft` file and the files it references.
    #[cfg(any(test, feature = "internals"))]
    pub fn load(path: &Path) -> Result<Self, String> {
        Source::open(path)?.native()
    }

    /// Saves the native document, replacing `path` atomically.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let directory = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let canonical_directory = directory.canonicalize().ok();
        let target = path.canonicalize().ok().or_else(|| {
            canonical_directory
                .as_ref()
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
        let text = write_document(
            self,
            paths::Destination::File {
                canonical_directory: canonical_directory.as_deref(),
            },
        );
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

pub(crate) mod paths;
mod read;
mod write;

pub(crate) use read::read_rgb;
use read::{Files, read_document};
use write::write_document;

#[cfg(test)]
mod tests;
