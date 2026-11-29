# Logicraft

Logicraft is a desktop schematic editor and simulator for learning, prototyping, and debugging circuits. Draw gates and buses, build a small computer around a MOS 6502, or study how a filter or amplifier responds to an input. Digital and analog projects share the editor and instrumentation, with a separate simulator for each circuit type.

Logicraft is built for fast simulation and faithful waveforms. Its Hybrid analog solver uses closed-form updates on supported circuits to avoid numerical artifacts such as false ringing. On two benchmark circuits it ran **about 178× faster** than Logicraft’s Trapezoidal mode. The digital engine skips unchanged logic so you can run and inspect larger circuits without repeatedly evaluating the entire design.

> **Public alpha.** Expect bugs, gaps in the component library, and changes to the UI and file format. Keep copies of original designs and verify imported circuits before relying on their results. Each circuit is digital or analog. Mixed-signal co-simulation is outside the alpha's scope.

> **AI development disclosure.** I use AI coding agents to develop Logicraft. I respect anyone who chooses to avoid software developed this way, and I want you to know how Logicraft was built before you decide whether to use it.

![Logicraft on macOS showing a half-adder with live logic values and the component Inspector](docs/screenshots/half-adder.png)

## Waveform fidelity at the same timestep

These two ideal circuits have monotonic analytical responses. At a **5 µs timestep**, CircuitJS1 introduced ringing in both. Logicraft Hybrid matched both analytical waveforms within **1 pV** at the same sample times.

| Circuit | Analytical voltage | CircuitJS1 at 5 µs | Logicraft Hybrid at 5 µs |
| --- | --- | --- | --- |
| RC charging | Rises toward 5 V | Overshoots to **5.612 V** | Rises toward 5 V |
| RL step | Decays from 5 V toward 0 V | Dips to **−0.612 V** | Decays toward 0 V |

[![RC and RL step responses showing CircuitJS1 ringing and Logicraft Hybrid matching the analytical curves](docs/screenshots/circuitjs-ringing.png)](docs/circuitjs-fidelity.md)

Logicraft’s Trapezoidal mode reproduced the ringing. Reducing CircuitJS1’s timestep to **0.1 µs** removed it. [Circuit files, peak errors, and replay commands](docs/circuitjs-fidelity.md)

## Solver benchmarks

For analog projects, open the toolbar’s **Solver** panel and select **Hybrid** under **Integration method**. Hybrid uses closed-form stepping for supported dynamics and reduces selected nonlinear solves to smaller systems. It checks the results and falls back to numerical solving when needed. For digital projects, **Changed signals** is the default. Choose **Combinational plan** in the same panel to evaluate eligible gate regions in dependency order. [Analog solver](docs/analog.md#hybrid-nonlinear-solving) · [Simulation settings](docs/user-guide.md#configure-simulation)

| Analog benchmark | Trapezoidal | Hybrid | Speedup | Peak voltage error, Trapezoidal → Hybrid |
| --- | ---: | ---: | ---: | ---: |
| Spark-gap switching circuit | 767 µs/step | 4.30 µs/step | **178.5×** | 3.26 V → 0.88 pV |
| Varactor under AC drive | 1,965 µs/step | 11.06 µs/step | **177.6×** | 1.35 nV → 0.80 pV |
| First-order RC response | 10.55 µs/step | 2.53 µs/step | **4.18×** | 1.40 V → 2.36 pV |

These are headless comparisons of Logicraft solver modes on the same fixtures. In the Crazy Small CPU replay, Logicraft’s Changed signals kernel took **1.077 µs per settled edge** versus **1.164 µs** for Digital v0.31. The sample ranges overlapped. The separate Logicraft worker run reached a median of **409 kHz** with snapshot sampling. [Benchmark methodology and reproduction commands](docs/performance.md)

## Configurable device models

Set a datasheet-based preset and control each supported effect in the Inspector. The 1N4148 diode models junction capacitance, charge storage, reverse leakage, and temperature dependence. The 2N3904 BJT adds current-dependent gain and saturation recovery. The IRLZ44N MOSFET models voltage-dependent charge, the Miller plateau, and body-diode recovery. Characteristic curves use the same model equations as simulation and can overlay typical datasheet data at matching conditions. [Device models, fit errors, and screenshots](docs/op-amp-models.md#implemented-preset-fits)

[![Logicraft Inspector for an IRLZ44N MOSFET showing model-effect switches and the simulated gate-charge curve overlaid on the Infineon reference](docs/screenshots/irlz44n-mosfet.png)](docs/screenshots/irlz44n-mosfet.png)

## How it compares

| Tool | Where it fits | Where Logicraft helps |
| --- | --- | --- |
| [Digital](https://github.com/hneemann/Digital) | Digital logic teaching and design, with circuit test cases and VHDL/Verilog export. | Build around a MOS 6502 and inspect ROM, RAM, instructions, and peripheral signals in the same editor. Import supported `.dig` circuits and `.fsm` state machines to get started. |
| [Logisim](https://www.cburch.com/logisim/) | The original teaching simulator for gates, truth tables, and hierarchical digital circuits. | Follow changes over time with triggered captures and VCD export. The `.circ` importer targets Logisim-evolution files. |
| [Logisim-evolution](https://github.com/logisim-evolution/logisim-evolution) | Digital logic education and design with a chronogram, test vectors, and FPGA workflows. | Debug supported UART, SPI, and I²C signals as decoded transactions alongside the waveforms. Move between separate digital and analog projects in the same editor. |
| [Falstad / CircuitJS1](https://github.com/pfalstad/circuitjs1) | In-browser circuit exploration with interactive examples, scopes, and a broad part library. | Use Hybrid to preserve the expected waveform at the same timestep on supported circuits. Inspect per-device effects with datasheet overlays, or import supported analog text exports as editable schematics. [RC and RL comparison](docs/circuitjs-fidelity.md) |

Logicraft's focus is schematic simulation and debugging. HDL export and FPGA deployment are outside the alpha's scope. For details on which parts and settings transfer, see [File format and import coverage](docs/file-format.md#importers).

## Try it

From the repository root, with a recent stable Rust toolchain (verified on Rust 1.99.0):

```sh
cargo run --release --locked
```

The app opens a half-adder. Click either input to see the sum and carry update, or press **F9** to open the truth table. Press **F6** for the scope and **Space** to pause or resume simulation.

| Try this | Open it from **File → Browse examples** |
| --- | --- |
| Run a 6502 system with a changing value in RAM | **Digital → Processors → MOS 6502 with RAM and ROM** |
| Type into a serial terminal | **Digital → Displays → UART keyboard and terminal** |
| Compare a filter's input and output voltages | **Analog → RC filter with live scope** |

Use **File → Import…** to convert a supported Digital, Logisim-evolution, or CircuitJS1 file. Review any omissions, check the circuit against its original behavior, and save it as a new `.logicraft` file. [Import coverage](docs/file-format.md#importers)

Development and release checks focus on macOS on Apple silicon. The app uses wgpu and includes Linux and Windows support paths, with validation for those platforms still pending.

## Screenshots

| Digital system | Analog scope |
| --- | --- |
| ![MOS 6502 connected to RAM, ROM, and address decoding on the Logicraft schematic canvas](docs/screenshots/mos-6502.png) | ![RC low-pass circuit and oscilloscope showing its input and output voltage traces](docs/screenshots/rc-filter.png) |
| The built-in 6502 system exposes the address and data buses between the CPU and memory. | The scope compares the filter’s input with its attenuated, phase-shifted output. |

## Documentation

| Start here | What it covers |
| --- | --- |
| [User guide](docs/user-guide.md) | Editing, running the example circuits, and importing existing designs. |
| [Oscilloscope guide](docs/oscilloscope.md) | Trigger modes, measurements, protocol decoding, and acquisition limits. |
| [Digital component reference](MECHANICS.md) | Gates, buses, chip packages, peripherals, and the 6502 memory map. |
| [CircuitJS1 waveform fidelity](docs/circuitjs-fidelity.md) | Same-timestep comparisons against analytical RC and RL responses. |
| [Solver benchmarks](docs/performance.md) | Measured speed, numerical error, setup cost, and reproduction commands. |
| [Analog simulation](docs/analog.md) and [device models](docs/op-amp-models.md) | Supported components, model settings, solver behavior, and verification. |
| [File format and import coverage](docs/file-format.md) | Native JSON format, external file coverage, and known import gaps. |
| [Development](docs/development.md) | Build and test commands, screenshot capture, and source layout. |
| [Workspace architecture](docs/workspace-architecture.md) | Crate boundaries, migration order, and compatibility checks. |

## License and attribution

Logicraft’s original code is licensed under MIT. Bundled third-party material retains its upstream terms. The linked desktop application is subject to GPL distribution terms. [MIT license](LICENSE) · [Binary distribution](docs/development.md#binary-distribution)

- Digital component behavior follows Digital by Helmut Neemann. [Component reference and source mapping](MECHANICS.md)
- The analog solver follows CircuitJS1 by Paul Falstad, Iain Sharp, and contributors. The adapted analog examples and their upstream circuit fixtures are licensed under GPL-2.0-or-later. [Example provenance](crates/logicraft-formats/examples/analog/README.md) · [GPL v2 text](crates/logicraft-formats/examples/analog/COPYING.txt)
- Pin geometry in the Logisim importer follows the Logisim-evolution sources. [Import coverage](docs/file-format.md#logisim-evolution-circ)
- The MOS 6502 component uses the GPL-2.0-or-later `emu198x-mos-6502` core. [6502 implementation notes](MECHANICS.md#mos-6502)
