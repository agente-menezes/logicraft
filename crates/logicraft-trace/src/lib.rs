//! Storage and analysis for captured circuit signals.

pub mod decode;
pub mod measurements;
mod rows;

pub use rows::{TraceHistory, TraceRows};
