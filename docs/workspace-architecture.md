# Workspace architecture

Logicraft uses one Cargo workspace and lockfile. The root package remains
`logic-workbench` and owns the desktop executable. Each library has a single
responsibility and can be built and tested with `cargo test -p <package>`. Packages can
share a release cadence while their dependencies and public APIs stay explicit.

## Target dependency graph

| Package | Owns | Workspace dependencies |
| --- | --- | --- |
| `logicraft-circuit` | Schematic data, component settings and built-in presets, symbols, pins, subcircuit definitions, and structural connectivity. | None |
| `logicraft-formats` | Native JSON, bounded reads and atomic writes, file references, Digital, Logisim-evolution, and CircuitJS1 import. | Circuit |
| `logicraft-digital` | FullScan, Dirty, and Planned execution, digital device state, RAM, CPU integration, and digital signal snapshots. | Circuit |
| `logicraft-analog` | Device equations, analog topology and stamping, matrix kernels, integration, and numerical samples. | Circuit |
| `logicraft-runtime` | Real-time scheduling, commands and frames, trigger retention, audio output, and live peripheral I/O. | Circuit, Digital, Analog |
| `logic-workbench` | Desktop startup, editing, rendering, inspectors, scope controls, example browsing, and screenshots. | The libraries it uses |

Importers return an in-memory circuit and import diagnostics. Either engine can
run a circuit built in Rust without loading a file or starting a worker. The
runtime adapts engine inputs and results to a live session. The desktop app owns
egui, file dialogs, and rendering dependencies.

## Boundaries and compatibility

- Keep hierarchy expansion and bidirectional port inference with the circuit
  model. The digital engine adds width-conflict and pull-bias behavior to the
  shared pin and net topology. Preserve scope ordering, net representatives,
  tunnel locality, and pin numbering.
- The formats crate owns `encode`, `decode`, `load`, and `save`. Preserve
  native JSON versions, defaults, stable IDs, and external versus embedded
  module semantics. Preserve file-relative lookup, cycle and depth checks,
  import diagnostics, and atomic publication.
- Keep persisted analog parameters and built-in preset values with the model
  so file loading can validate them independently. Keep equations, stamping,
  and preview calculations with the analog engine. Keep user preset library
  storage above the model and use one source for built-in values.
- Keep analog samples independent of worker capture state. The runtime owns
  the retained trigger record and publishes it in its frame. Keep the SD card's
  SPI behavior in the digital engine and supply sector storage from the host.
  File-backed storage preserves the existing image locking and write behavior.
- Keep matrix algorithms, individual importers, and peripheral protocols as
  modules within their owning packages. Keep the existing desktop executable
  and root benchmark targets usable while their dependencies move.

## Macros and constants

Declare persisted enum spellings once. The codec-local `native_choices!` table
generates exhaustive encoding, decoding, and accepted-value diagnostics.
Display labels and UI choice order remain independent of those spellings.
Existing kind IDs use the same single-table approach. Use declarative macros
for repeated declarations whose fields have to agree. Preserve explicit types
and control flow at crate interfaces.

Name domain and resource limits at their owner. Derive limits from
representations where possible, such as the width of a `u64` signal.
Preserve accepted ranges and defaults during extraction.

## Migration

1. **Complete.** The circuit crate owns the schematic model, resolved
   subcircuits, persisted settings, bundled preset data, and shared topology.
   The root package re-exports circuit types for existing callers and benchmark
   comparisons. Op-amp and semiconductor evaluation run above the settings API.
2. **Complete.** The formats crate owns recursive references, native JSON,
   and the importers. Its tests cover nested circuits, legacy content, and
   native round trips. Tests that drive circuits through an engine run at the
   integration layer.
3. **Complete.** The digital crate owns all three
   execution kernels, digital device state, and the 6502 integration. An SD
   image factory opens a sector backend on demand. Integration tests retain
   coverage of file locking, sparse storage, and read/write behavior.
   The analog crate owns solver algorithms and numerical samples. The
   formats crate supplies example data for solver tests. The runtime frame
   owns trigger capture metadata.
4. **Extract the runtime and tighten the interfaces.** Move scheduling,
   capture, and live I/O with their tests. Build the desktop binary and verify
   screenshots and live input. Replace the broad `internals` feature as tests
   and benchmarks become consumers of purpose-built crate interfaces.

Every extraction runs workspace tests and Clippy. Build each extracted package
independently and inspect its dependency tree. Use the existing revision
comparison harness to check setup and per-update costs separately. For analog
changes, compare the waveform oracles as well as throughput. Keep third-party
fixtures and their attribution with the suites that use them.

## First extraction verification

Two release benchmark rounds on aarch64 macOS with Rust 1.99.0 alternated the
first extraction and the baseline commit `4324ab9`. All digital output checks passed,
and all nine analog RLC cases reported identical waveform errors at the
printed precision. The median change in update time across cases was +1.4%
for digital and +0.7% for analog RLC. The Planned 6502 fixtures were about 7%
slower across the two rounds. Recheck those fixtures during the digital
extraction.

[Development and benchmarks](development.md) · [Native file format](file-format.md)
