# Logisim-evolution 5.1.0 review

This historical review compares Logisim-evolution 5.1.0 to the then-current Logicraft simulator, desktop editor, and component library. For current import support, see the [file format reference](file-format.md#logisim-evolution-circ). [Logisim-evolution 5.1.0 release notes](https://github.com/logisim-evolution/logisim-evolution/releases/tag/v5.1.0)

| Release issue | What applies to Logicraft |
| --- | --- |
| Mismatched bus widths repeatedly repaint | An 8-bit source connected to a 4-bit output reports a persistent conflict. The threaded runtime test verifies that it publishes once on startup and once per change, then goes quiet. |
| Signal colours turn black in dark mode | Digital values and conflicts use explicit colours. Logicraft has no simulation colour preset switch to trigger the reported failure. |
| Queue and subcircuit reset/edit overhead | The default scheduler already deduplicates queued components and indexes their connections. Reset builds a fresh simulator, and instances share immutable module definitions with separate simulation state. The existing nested-circuit tests cover wiring and state behavior. Memory growth across long edit sessions was not measured for this review. |
| Custom pin and anchor placement lost on save | Native files store custom pin offsets under `symbol.pins` and component positions under `at`. The format suite exercises round trips. [File format](file-format.md#native-format) |
| Scope history indexing failure | The shared scope reads bounded digital and analog histories. The existing history-depth test checks that trimming preserves sample and timestamp alignment. Logisim's ChronoPanel deduplication is a separate implementation. |
| Floating-point arithmetic, generated HDL, FPGA tracing, Nios-V and Java library loading | These reports concern components or workflows absent from the current Logicraft application. |
| 74173 clear | Logicraft's 74175 is a different component. The 74173 is not currently in the built-in catalog. |

## Added in Logicraft

- A seven-segment display can take a 7-bit or 8-bit bus on any side. Bit zero controls A, and bit seven controls the optional decimal point. The glyph stays in place when the bus changes sides. The Logisim importer handles both packed and separate pins using the upstream coordinates. [Seven-segment change](https://github.com/logisim-evolution/logisim-evolution/pull/3087), [5.1.0 component definition](https://github.com/logisim-evolution/logisim-evolution/blob/v5.1.0/src/main/java/com/cburch/logisim/std/io/SevenSegment.java)
- A DIP switch bank can remember its current position for Reset and for reopening a saved circuit. The option defaults to off. Live changes are undoable when the option is enabled. [DIP switch change](https://github.com/logisim-evolution/logisim-evolution/issues/3066)
- The 74594 joins the 74xx register library. Its shift and storage registers have independent clocks and active-low clears. The existing 74HC595 uses output enable in place of storage clear. [74594 datasheet](https://www.ti.com/lit/ds/symlink/sn74hc594.pdf)

The original review raised zoom persistence, more 74xx packages, and a 555
model. The analog library now includes a behavioural [555 timer](analog.md#flip-flops-and-the-555-timer).
The current [chip definitions](../crates/logicraft-circuit/src/chips.rs) and
[Logisim importer](../crates/logicraft-formats/src/import/logisim.rs) describe
today's catalog and import behavior.
