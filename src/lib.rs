//! Logicraft: a schematic editor and simulator for digital and analog circuits.
//!
//! The binary needs only [`workbench`] and [`snapshot`]. Every other module
//! is private in a normal build, so the compiler reports code that the
//! application no longer uses. The `internals` feature makes them public for
//! the integration tests and the benchmark; Cargo.toml enables it for those
//! targets through a development dependency on this crate.

/// Declares modules that are public only with the `internals` feature.
macro_rules! internal {
    ($($(#[$attribute:meta])* $name:ident;)*) => {
        $(
            $(#[$attribute])*
            #[cfg(feature = "internals")]
            pub mod $name;
            $(#[$attribute])*
            #[cfg(not(feature = "internals"))]
            mod $name;
        )*
    };
}

mod atomic_file;
#[cfg(test)]
mod format_integration;
mod bounded_file;
pub mod snapshot;
pub mod workbench;

use logicraft_circuit::numeric;

internal! {
    analog;
    audio;
    chips;
    circuit;
    circuitjs_examples;
    digital_examples;
    examples;
    format;
    #[allow(dead_code)] // Reusable transport for future I²C components.
    i2c;
    import;
    keycapture;
    keypad;
    matrix;
    model_library;
    paint;
    peripherals;
    runtime;
    scene;
    sdcard;
    sim;
    spi;
    subcircuit;
    terminal;
    timing;
    uart;
    ui;
}

#[cfg(feature = "internals")]
pub use logicraft_circuit::{bus, displays, package, rom};
#[cfg(not(feature = "internals"))]
use logicraft_circuit::{bus, displays, package, rom};
