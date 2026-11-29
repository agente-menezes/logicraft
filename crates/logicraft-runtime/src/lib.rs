//! Real-time execution, frame publication, and host audio and terminal I/O.

pub mod audio;
pub mod keypad;
pub mod peripherals;
pub mod runtime;
pub mod terminal;

use logicraft_analog::analog;
#[cfg(test)]
use logicraft_circuit::{chips, examples, subcircuit};
use logicraft_circuit::{circuit, rom};
use logicraft_digital::{sim, uart};
#[cfg(test)]
use logicraft_formats::{format, import};
