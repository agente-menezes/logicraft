//! Storage and analysis for captured circuit signals.

pub mod decode;
pub mod measurements;
mod rows;
pub mod vcd;

pub use rows::{TraceHistory, TraceRows};
