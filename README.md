# Logicraft

Logicraft is a desktop schematic editor and simulator for learning, prototyping, and debugging circuits. Draw gates and buses, build a small computer around a MOS 6502, or study how a filter or amplifier responds to an input. Digital and analog projects share the editor and instrumentation, with a separate simulator for each circuit type.

A schematic shows how parts connect. When a circuit misbehaves, you also need to see which device drove a bus, when a signal changed, or what a peripheral received. Logicraft puts the schematic, live component state, and signal capture in the same workspace so you can follow those changes as you edit and run the circuit.

> **First public alpha.** Expect bugs, gaps in the component library, and changes to the UI and file format. Keep copies of original designs and verify imported circuits before relying on their results. Each circuit is digital or analog. Mixed-signal co-simulation is outside the alpha's scope.

> **AI development disclosure.** I use AI coding agents to develop Logicraft. I respect anyone who chooses to avoid software developed this way, and I want you to know how Logicraft was built before you decide whether to use it.

![Logicraft on macOS showing a half-adder with live logic values and the component Inspector](docs/screenshots/half-adder.png)

## How it compares

| Tool | Where it fits | Where Logicraft helps |
| --- | --- | --- |
| [Digital](https://github.com/hneemann/Digital) | Digital logic teaching and design, with circuit test cases and VHDL/Verilog export. | Build a small system around the built-in MOS 6502, inspect ROM and RAM, and follow CPU instructions and peripheral signals in the same editor. Import supported `.dig` circuits and `.fsm` state machines to get started. |
| [Logisim](https://www.cburch.com/logisim/) | The original teaching simulator for gates, truth tables, and hierarchical digital circuits. | Follow changes over time with triggered captures and VCD export. The `.circ` importer targets Logisim-evolution files. |
| [Logisim-evolution](https://github.com/logisim-evolution/logisim-evolution) | Digital logic education and design with a chronogram, test vectors, and FPGA workflows. | Debug supported UART, SPI, and I²C signals as decoded transactions alongside the waveforms. Move between separate digital and analog projects in the same editor. |
| [Falstad / CircuitJS1](https://github.com/pfalstad/circuitjs1) | In-browser circuit exploration with interactive examples, scopes, and a broad part library. | Use the same desktop workspace for analog measurements and hierarchical digital designs with buses, 74xx packages, and memory. Import supported analog text exports and save them as editable JSON schematics. |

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
| [Analog simulation](docs/analog.md) and [device models](docs/op-amp-models.md) | Supported components, model settings, solver behavior, and verification. |
| [File format and import coverage](docs/file-format.md) | Native JSON format, external file coverage, and known import gaps. |
| [Development](docs/development.md) | Build and test commands, screenshot capture, and source layout. |

## License and attribution

Logicraft’s original code is licensed under MIT. Bundled third-party material retains its upstream terms. The linked desktop application is subject to GPL distribution terms. [MIT license](LICENSE) · [Binary distribution](docs/development.md#binary-distribution)

- Digital component behavior follows Digital by Helmut Neemann. [Component reference and source mapping](MECHANICS.md)
- The analog solver follows CircuitJS1 by Paul Falstad, Iain Sharp, and contributors. The adapted analog examples and their upstream circuit fixtures are licensed under GPL-2.0-or-later. [Example provenance](examples/analog/README.md) · [GPL v2 text](examples/analog/COPYING.txt)
- Pin geometry in the Logisim importer follows the Logisim-evolution sources. [Import coverage](docs/file-format.md#logisim-evolution-circ)
- The MOS 6502 component uses the GPL-2.0-or-later `emu198x-mos-6502` core. [6502 implementation notes](MECHANICS.md#mos-6502)
