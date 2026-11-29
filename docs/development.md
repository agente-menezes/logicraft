# Development

Logicraft is written in Rust, with an egui interface rendered through wgpu. [Build and launch](../README.md#try-it)

## Simulation kernels

The toolbar’s **Solver** panel exposes the digital execution kernels. The app and benchmarks use these names. [Simulation settings](user-guide.md#configure-simulation)

- **Full scan** (`FullScan`) is the reference for checking the other two.
- **Changed signals** (`Dirty`) is the app default. It evaluates components whose input nets changed and preserves full-scan propagation steps.
- **Combinational plan** (`Planned`) adds Boolean gate regions that run once in topological order to dirty scheduling.

See the [simulation kernel reference](simulation-kernels.md) and [the subcircuit execution design](execute-mode.md) for architecture and verification. The [paused editor profile](editor-performance.md) records CPU and memory measurements. The [Logisim-evolution 5.1.0 review](logisim-5.1-review.md) documents importer and component work prompted by that release.

## Command line

```
cargo run --release --locked -- [FILE] [--screenshot OUT.png]
```

| Argument | Effect |
| --- | --- |
| `FILE` | Circuit to open at startup. |
| `--screenshot OUT.png` | Writes a PNG of the startup view to `OUT.png` and closes the window. Requires a graphical session. |

## Tests and benchmarks

```sh
cargo test --workspace --locked
```

The [testing guide](testing.md) covers named cases, reusable fixtures, property
tests, and coverage.

```sh
cargo clippy --workspace --locked --all-targets --all-features -- -D warnings
```

The workspace shares one lint policy. Use `name/mod.rs` for modules with
submodules and `name.rs` for leaf modules. Import production dependencies
explicitly, place local declarations before executable statements, and put
inline test modules after the code they exercise. Use the narrowest visibility
that covers an item's callers and give lint exceptions a reason.

Set these variables to include tests that read example circuits from other simulators. Leave a variable unset to skip its external corpus.

```sh
DIGITAL_EXAMPLES=/path/to/Digital/examples \
CIRCUITJS_EXAMPLES=/path/to/circuitjs1/ts/public/circuits \
LOGISIM_EXAMPLES=/path/to/folder/of/circ/files cargo test --workspace --locked
```

For the CircuitJS1 and Logisim-evolution corpora, set `LOGICRAFT_IMPORT_AUDIT=1` and pass `-- --nocapture` to print omitted items.

Run each solver's focused benchmark without compiling the desktop app.

```sh
cargo bench --locked -p logicraft-digital --bench kernels
cargo bench --locked -p logicraft-analog --bench transient
```

Run the full simulation benchmark suite from the repository root.

```sh
cargo bench --locked --bench execution               # digital fixtures
cargo bench --locked --bench execution -- --analog   # analog fixtures
```

[`benches/baseline.txt`](../benches/baseline.txt) records a reference run and the conditions for comparing results across engines.

From a Git checkout with a local `release` branch, compare that branch with `HEAD`. The script reads committed Git trees and uses the same host for both.

```sh
python3 benches/compare.py --offline --json > /tmp/logicraft-performance.json
python3 benches/compare.py --offline --suite analog-speed --rounds 1
```

The comparison builds committed snapshots and alternates their run order over
two rounds. It covers digital kernels, analog solver and worker throughput,
full and reduced Newton solves, and application workloads by default. The
application suite runs the same harness against both revisions for document
encoding and decoding, legacy imports, canvas geometry, and RAM patches.
Use `--baseline` and
`--candidate` to reproduce a comparison between exact Git revisions. The
JSON report records both commit IDs and each round's timing range so a later
review can distinguish a change from measurement noise. Lower ns/update and
higher steps/s are faster. A paced worker may stay near its configured target
even when the raw solver gets faster.
[Measured release checkpoints](../benches/release-performance.md)

## Source layout

The [workspace architecture spec](workspace-architecture.md) describes the crate boundaries and migration order.

| Path | Contents |
| --- | --- |
| `src/main.rs` | Argument parsing and window setup. |
| `src/lib.rs` | Declares desktop modules and preserves imports used by the root benchmark harnesses. |
| `src/workbench/` | Window layout, document state, canvas interaction, and digital and analog inspectors. |
| `crates/logicraft-circuit/` | Schematic model, component settings and presets, hierarchy expansion, and pin and net connectivity. |
| `crates/logicraft-formats/` | Native documents, file references, format detection, installed example catalogues, and Digital, Logisim-evolution and CircuitJS1 importers. |
| `crates/logicraft-digital/` | Digital simulator, three execution kernels, 6502 integration, and digital devices. |
| `crates/logicraft-runtime/` | Clock worker, pacing, frame publication, audio, and Telnet. |
| `crates/logicraft-analog/` | Analog solver, device equations, numerical kernels, and preview calculations. |
| `src/scope/` | Scope UI, acquisition, triggers, and presentation of measurements and decoded events. |
| `crates/logicraft-trace/` | Captured sample buffers, UART/I²C/SPI decoding, measurement algorithms, and VCD export. |
| `src/storage/` | Desktop storage for model libraries and file-backed SD images. |
| `src/render/`, `src/widgets/` | Schematic rendering, screenshot output, and shared controls. |
| `tests/core/`, `tests/formats/` | Cross-crate circuit and import-to-engine integration tests. |
| `benches/execution.rs` | Benchmark harness. |

## Binary distribution

The MIT license covers Logicraft’s original code. The source package includes GPL-2.0-or-later CircuitJS1 materials. Keep their license and attribution with the source. [MIT license](../LICENSE) · [CircuitJS1 example provenance](../crates/logicraft-formats/examples/analog/README.md)

The desktop build links the GPL-2.0-or-later 6502 core and Apache-2.0 dependencies, including winit. GPLv3 is compatible with both. Distributing the combined desktop binary under GPLv3 requires supplying its corresponding source or a source offer as allowed by GPLv3, and preserving the applicable third-party notices. [6502 dependency](../MECHANICS.md#mos-6502) · [GNU license compatibility](https://www.gnu.org/licenses/license-list.html#apache2) · [GPLv3 section 6](https://www.gnu.org/licenses/gpl-3.0.html#section6)
