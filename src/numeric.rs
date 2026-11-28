//! Numeric input syntax shared by the editor and document readers.

pub(crate) fn hex_digits(text: &str) -> Option<&str> {
    text.strip_prefix("0x").or_else(|| text.strip_prefix("0X"))
}

/// Parse a circuit word. Decimal negative values use their two's-complement bits.
pub fn number(text: &str) -> Option<u64> {
    let text = text.trim();
    if let Some(hex) = hex_digits(text) {
        u64::from_str_radix(hex, 16).ok()
    } else if let Some(binary) = text.strip_prefix("0b").or_else(|| text.strip_prefix("0B")) {
        u64::from_str_radix(binary, 2).ok()
    } else if let Some(octal) = text.strip_prefix("0o").or_else(|| text.strip_prefix("0O")) {
        u64::from_str_radix(octal, 8).ok()
    } else {
        text.parse()
            .ok()
            .or_else(|| text.parse::<i64>().ok().map(|v| v as u64))
    }
}
