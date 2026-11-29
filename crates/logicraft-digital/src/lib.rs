//! Headless digital execution kernels and device state.

pub mod i2c;
pub mod matrix;
pub mod sdcard;
pub mod sim;
mod spi;
pub mod terminal;
pub mod uart;

#[cfg(test)]
use logicraft_circuit::examples;
use logicraft_circuit::{circuit, keypad, rom};
