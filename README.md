# Logicraft

A native schematic editor and simulator for digital and analog circuits, written in Rust on [egui](https://github.com/emilk/egui).

- **Digital**: gates, flip-flops, memories, buses, 74xx packages, subcircuits, a MOS 6502, and peripherals (terminal, keyboard, displays, speaker, SD card).
- **Analog**: a modified-nodal-analysis solver modelled on [CircuitJS1](https://github.com/pfalstad/circuitjs1), with passives, sources, diodes, transistors and op-amps.
- **Instruments**: a triggered oscilloscope with protocol decoding, truth tables, and VCD/CSV export.
- **Files**: one JSON format, `.logicraft`, for both domains. Imports [Digital](https://github.com/hneemann/Digital), Logisim-evolution and CircuitJS1 circuits.

## Quick start

Requires a recent stable Rust toolchain (edition 2024).

```sh
cargo run --release
```

Open a circuit directly:

```sh
cargo run --release -- path/to/circuit.logicraft
```

Then:

1. **File → Browse examples** opens the example browser. Analog examples ship in [`examples/analog`](examples/analog).
   **File → Import** converts a circuit from another application.
2. **Space** starts and pauses simulation. **C** pulses the clock.
3. **F6** opens the scope. **F9** opens the truth table for a digital circuit.
4. **View options → Keyboard shortcuts** lists the remaining bindings.

## Documentation

| Topic | Document |
| --- | --- |
| Digital component behaviour and its correspondence to Digital | [MECHANICS.md](MECHANICS.md) |
| Digital simulation kernels: full scan, dirty scheduling, combinational plan | [docs/simulation-kernels.md](docs/simulation-kernels.md) |
| Execute-mode constraints at subcircuit boundaries | [docs/execute-mode.md](docs/execute-mode.md) |
| Analog editor, solver, component library and verification | [docs/analog.md](docs/analog.md) |
| Configurable op-amp and semiconductor models and Inspector plots (specification) | [docs/op-amp-models.md](docs/op-amp-models.md) |
| Oscilloscope: current features and roadmap | [docs/oscilloscope.md](docs/oscilloscope.md) |
| Native file format and importers | [docs/file-format.md](docs/file-format.md) |
| Logisim-evolution 5.1.0 fixes and feature comparison | [docs/logisim-5.1-review.md](docs/logisim-5.1-review.md) |
| Paused-editor CPU and memory profile | [docs/editor-performance.md](docs/editor-performance.md) |
| Provenance and licence of the analog examples | [examples/analog/README.md](examples/analog/README.md) |

## Details

<details>
<summary><strong>File formats</strong></summary>

| Extension | Use |
| --- | --- |
| `.logicraft` | Native circuits, digital or analog, as JSON. Opened and saved. |
| `.dig`, `.fsm` | Digital circuits and state machines. Imported. |
| `.circ` | Logisim-evolution projects. Imported. |
| `.txt` | CircuitJS1 text exports. Imported. |
| `.vcd` | Timing export from the digital scope. |
| `.csv` | Timing, truth-table and analog-scope export. |
| any binary file | Import into 8-bit memories from the memory editor. Ranges export as `.bin` (8-bit) or `.hex` (other widths). |
| `.img`, `.bin`, `.raw` | Raw SD card images. |

An import opens as an untitled circuit and lists what was not carried over. Files are identified by content, so a circuit in the Digital-shaped encoding that earlier versions saved as `.logicraft` is imported as well. The schema and the coverage of each importer are in [docs/file-format.md](docs/file-format.md).

</details>

<details>
<summary><strong>Digital examples from a Digital installation</strong></summary>

The example browser offers a curated set of Digital's own examples when it finds them. It checks, in order:

1. the folder named by the `DIGITAL_EXAMPLES` environment variable
2. `/Applications/Digital/examples` on macOS

```sh
DIGITAL_EXAMPLES=/path/to/Digital/examples cargo run --release
```

See [Digital example imports](MECHANICS.md#digital-example-imports).

</details>

<details>
<summary><strong>Simulation kernels</strong></summary>

**View options → Execution kernel** selects how digital signals propagate between runtime events:

- **Full scan**: the default, and the reference for checking the other two.
- **Dirty scheduling**: evaluates only components whose input nets changed, with the same propagation steps as full scan.
- **Combinational plan**: dirty scheduling, plus regions of Boolean gates that run once in topological order.

Algorithms, shared netlist structure and verification are in [docs/simulation-kernels.md](docs/simulation-kernels.md). Subcircuit optimisation rules are in [docs/execute-mode.md](docs/execute-mode.md).

</details>

<details>
<summary><strong>MOS 6502 and peripherals</strong></summary>

The 6502 component uses the [`emu198x-mos-6502`](https://crates.io/crates/emu198x-mos-6502) core. [MECHANICS.md](MECHANICS.md#mos-6502) covers the pin model and two walkthroughs: a RAM and ROM system, and a ROM-only smoke test.

Related sections:

- [SD card and serial interfaces](MECHANICS.md#sd-card-and-serial-interfaces)
- [Pulse-width modulation and audio](MECHANICS.md#pulse-width-modulation-and-audio)
- [Chip packages](MECHANICS.md#chip-packages)

</details>

<details>
<summary><strong>Command line</strong></summary>

```
logic-workbench [FILE] [--screenshot OUT.png]
```

| Argument | Effect |
| --- | --- |
| `FILE` | Circuit to open at startup. |
| `--screenshot OUT.png` | Opens the window in the background and writes a PNG of it to `OUT.png`. |

</details>

<details>
<summary><strong>Tests and benchmarks</strong></summary>

```sh
cargo test
```

Tests that read other applications' installed circuits return early unless their folder is named:

```sh
DIGITAL_EXAMPLES=/path/to/Digital/examples \
CIRCUITJS_EXAMPLES=/path/to/circuitjs1/circuits \
LOGISIM_EXAMPLES=/path/to/folder/of/circ/files cargo test
```

Adding `LOGICRAFT_IMPORT_AUDIT=1` with `-- --nocapture` prints what each importer left out.

Headless simulation benchmark:

```sh
cargo bench --locked --bench execution               # digital fixtures
cargo bench --locked --bench execution -- --analog   # analog fixtures
```

[`benches/baseline.txt`](benches/baseline.txt) records a reference run and the conditions for comparing results across engines.

</details>

<details>
<summary><strong>Source layout</strong></summary>

| Path | Contents |
| --- | --- |
| `src/main.rs` | Argument parsing and window setup. |
| `src/lib.rs` | Library crate with every module. The binary uses `workbench` and `snapshot`; the other modules are public only with the `internals` feature, which Cargo enables for tests and benchmarks, so a normal build still reports unused code. |
| `src/workbench.rs`, `src/workbench/` | Editor application: menus, canvas interaction, example browser, memory editor. |
| `src/circuit.rs`, `src/circuit_connections.rs` | Circuit model and shared connectivity. |
| `src/format.rs`, `src/format/` | Native `.logicraft` reader and writer. |
| `src/import.rs`, `src/import/` | Format detection and the Digital, Logisim-evolution and CircuitJS1 importers. |
| `src/sim.rs`, `src/sim/` | Digital simulator and its three kernels, 6502 integration. |
| `src/runtime.rs` | Clock worker and real-time pacing. |
| `src/analog*.rs` | Analog solver, device models, parts and examples. |
| `src/timing.rs`, `src/timing/` | Scope acquisition, triggers, measurements and protocol decoding. |
| `src/chips.rs`, `src/package.rs`, `src/subcircuit.rs` | 74xx catalogue, DIL packages and subcircuits. |
| `src/terminal.rs`, `src/uart.rs`, `src/spi.rs`, `src/sdcard.rs`, `src/audio.rs`, `src/displays.rs` | Peripherals. |
| `src/paint.rs`, `src/scene.rs`, `src/ui.rs` | Rendering and shared widgets. |
| `tests/core.rs` | Integration tests. |
| `benches/execution.rs` | Benchmark harness. |

</details>

## Platform support

Development and profiling target macOS on Apple silicon. Rendering uses wgpu. X11, Wayland and Windows code paths are compiled in; no measurements for those platforms are recorded in this repository.

## Attribution

- Digital component behaviour follows [Digital](https://github.com/hneemann/Digital) by Helmut Neemann. [MECHANICS.md](MECHANICS.md) maps each rule to its source.
- The analog solver follows [CircuitJS1](https://github.com/pfalstad/circuitjs1) by Paul Falstad, Iain Sharp and contributors. The schematics in [`examples/analog`](examples/analog) are adapted from CircuitJS1, and their sources are test fixtures under `tests/fixtures/circuitjs/circuits`. Both are distributed under GPL v2; see [COPYING.txt](examples/analog/COPYING.txt).
- Pin geometry in the Logisim importer follows the [Logisim-evolution](https://github.com/logisim-evolution/logisim-evolution) sources.
