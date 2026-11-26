# Analog execution kernel

Choose **File → New analog circuit**. The canvas, component list, editing tools, view tabs, and Inspector are shared with the digital editor. Analog designs save as Logicraft circuits with the `.logicraft` extension. The **RC filter with live scope** under **File → Browse examples → Analog** starts with input and output voltage traces.

- Use the Inspector to configure a part and read its terminal voltages and signed branch current. Click **Plot**, or right-click a wire or terminal, to add a trace to the analog scope. The scope compares up to four signals, with shared time and separate voltage and current scales. Hover over a sample to read its values, or use **Export CSV** to save the visible recording.
- Choose **View options → Analog signal display** to switch between voltage colour and moving electrons. The speed control changes the animation from 0.25× to 4×. Dots follow electron direction along wires and component leads and freeze when simulation is paused. Enable **Also show voltage colours** to see voltage on branches that draw no current, such as ideal op-amp inputs. An ideal wire loop stays plain where its individual branch currents are indeterminate.
- Click a switch on the canvas to change its live state. **Start closed** sets the saved reset state for an on/off switch. For a **Multi-throw switch**, use **Throws** to choose 2–10 contacts and **Start position** to choose which one connects to common when the circuit opens. The **DC current source** is under **Supplies & ground**.
- Use **Solver** to change the fixed time step or integration method. Pause and step through one integration step at a time. Editing the circuit starts a fresh simulation, while a live switch event preserves charge, current and time.

## Solver and source

The Rust implementation follows [CircuitJS1's internals](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/INTERNALS.md), at revision `602b43ac2c3b17ca7afcd6a2649ead84bec6054f`.

| Behavior | Reference |
| --- | --- |
| Wire closure, 100 MΩ floating reference, conductance, current and voltage source stamps, and pivoted LU | [SimulationManager.ts](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/ts/SimulationManager.ts) |
| 1 kΩ resistor and conductance of 1/R | [ResistorElm.ts](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/ts/ResistorElm.ts) |
| 10 µF capacitor with Norton conductance of 2C/Δt for trapezoidal or C/Δt for backward Euler | [CapacitorElm.ts](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/ts/CapacitorElm.ts) |
| 1 H inductor with 1 Ω series resistance and Norton conductance of Δt/(2L) for trapezoidal or Δt/L for backward Euler, before accounting for series resistance | [InductorElm.ts](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/ts/InductorElm.ts), [Inductor.ts](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/ts/Inductor.ts) |
| 5 V DC or 5 V peak sine at 40 Hz, and 10 mA constant current | [VoltageElm.ts](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/ts/VoltageElm.ts), [CurrentElm.ts](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/ts/CurrentElm.ts) |
| Standard diode exponential, saturation current 1.7143528192808883 × 10⁻⁷ A, ideality 2, and thermal voltage 25.865 mV. Newton iterations constrain forward voltage changes before linearizing. | [Diode.ts](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/ts/Diode.ts), [DiodeModel.ts](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/ts/DiodeModel.ts) |
| Ideal open or closed switch | [SwitchElm.ts](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/ts/SwitchElm.ts) |

Logicraft uses a fixed time step (5 µs by default), dense LU up to 512 unknowns, and a bounded analog scope. Linear circuits reuse their factorization. The simulation worker batches integration steps independently of painting. CircuitJS1's broader part library, adaptive stepping, file import and mixed analog/digital circuits are outside this port's current coverage.

The solver scales pivot selection by equation and checks the residual of each solved equation against its own magnitude. It tries up to two correction solves before reporting an inaccurate result. Nonlinear steps also check the diode and transistor currents against the linearization that produced the candidate voltages. If an op-amp iteration crosses both saturation limits, the next iteration moves toward the linear region so feedback can settle.

On macOS, systems with at least 24 unknowns use Apple Accelerate LAPACK for LU factorization and triangular solves. Power-of-two row scaling preserves precision during equilibration, and the residual check uses the original equations. The portable solver handles smaller systems, other platforms, and any system the native kernel cannot factor or solve within the accuracy checks. Large systems store only nonzero coefficients for the residual check.

Run `cargo bench --locked --bench execution -- --analog` to reproduce the analog benchmark. On Apple silicon, the median times over nine runs were as follows, in microseconds per solver step. The measurement excludes drawing and UI work.

| Circuit fixture | Before | After |
| --- | ---: | ---: |
| Linear RC ladder, 24 stages | 3.22 | 0.98 |
| Linear RC ladder, 96 stages | 40.35 | 5.59 |
| Linear RC ladder, 384 stages | 583.77 | 50.70 |
| Diode-loaded RC ladder, 24 stages | 19.85 | 10.42 |
| Diode-loaded RC ladder, 96 stages | 272.93 | 105.94 |
| Diode-loaded RC ladder, 384 stages | 4,100.60 | 1,935.92 |
| Filtered full-wave rectifier | 1.11 | 1.11 |
| Summing amplifier | 0.81 | 0.86 |
| Common-emitter amplifier | 2.06 | 2.12 |

## Component library and example verification

**File → Browse examples → Analog** groups 28 CircuitJS1 ports across fundamentals, filters, diodes and rectifiers, amplifiers, switches and power, bipolar transistors, and MOSFETs. Each port opens with relevant scope channels already connected. The original RC scope example is still available. The ports retain the reference connections, source timing, and the saved capacitor and inductor states where used. Long legacy terminals load as compact symbols joined to their original contacts by editable wires. The minimap and selection use the symbol body bounds. The app draws its own schematic symbols.

| Models added | CircuitJS1 reference implementation |
| --- | --- |
| DC, AC, square and adjustable rails, square, triangle, sawtooth and pulse sources, and frequency sweep | `ts/VoltageElm.ts`, `ts/RailElm.ts`, `ts/VarRailElm.ts`, `ts/SweepElm.ts` |
| Potentiometer, photoresistor and NTC thermistor | `ts/PotElm.ts`, `ts/LDRElm.ts`, `ts/ThermistorNTCElm.ts` |
| Multi-throw, momentary and voltage-controlled switches | `ts/Switch2Elm.ts`, `ts/PushSwitchElm.ts`, `ts/AnalogSwitchElm.ts` |
| LED and Zener diode | `ts/LEDElm.ts`, `ts/ZenerElm.ts`, `ts/Diode.ts`, `ts/DiodeModel.ts` |
| NPN and PNP models with forward and reverse transport | `ts/TransistorElm.ts`, `ts/TransistorModel.ts` |
| N- and P-channel MOSFETs with cutoff, linear and saturation regions, channel-length modulation and a source-tied body diode | `ts/MosfetElm.ts`, `ts/MosfetModel.ts` |
| Ammeter and differential voltmeter | `ts/AmmeterElm.ts`, `ts/ProbeElm.ts` |
| Linear voltage-controlled voltage and current sources, and finite-gain op-amp with output limits | `ts/VCVSElm.ts`, `ts/VCCSElm.ts`, `ts/OpAmpElm.ts` |

The new models have electrical checks for source levels and phase, sweep turnaround, device laws, switch thresholds, meter loading, controlled-source gain and polarity, and amplifier clipping. The controlled sources use configurable linear gains. The meters report instantaneous readings. Transistors use the DC device equations and expose collector or drain current in the Inspector and scope. Transistor parasitic capacitance, custom SPICE model import, and a separate MOSFET bulk pin are outside this port.

`tests/fixtures/circuitjs/analog-observations.tsv` contains 4,104 reference voltages and currents from the original TypeScript solver at the pinned revision above. The reference run used the upstream `cxx/tools/simtrace.ts` harness, reading each original circuit from `ts/public/circuits` and recording each measured element's post voltages and branch current at steps 1, 10, 50, 200, 500, 1,000, 2,000, and 4,000. Five additional runs apply switch events with the harness's `TOGGLE` option (zero-based element and step): `resistors` uses `4:50,5:500,4:2000`, `cap` uses `1:200,1:1000`, `3way` uses `4:50,7:500,4:2000`, `transswitch` uses `4:200,4:1000`, and `mosswitch` uses `0:200,0:1000`. Values use the Rust terminal order and current orientation. Wire currents and meter readings that the reference harness does not report as branch current are excluded. The regression checks use 1 mV and 0.1 mA absolute tolerances at the recorded checkpoints. The bipolar switch allows 2 mV because CircuitJS1’s first Newton solve leaves its open base slightly above the settled bias. They exercise the analog solver and circuit files independently of Craft Anything's startup check.

CircuitJS1's example data is credited to Paul Falstad, Iain Sharp, and CircuitJS1 contributors. The original example names are the fixture file stems. Source and license are included by reference in the examples folder.

## Expanded analog library

The editor now has 79 analog part types. The 43 additions use the existing Rust solver, editable properties, saved pin layouts, terminal voltages, and wire current display. Packaged devices such as the Darlington pairs and 741 expand into internal electrical networks, so their intermediate nodes stay out of the editor.

| Additions | CircuitJS1 model in `ts/` |
| --- | --- |
| Polarized capacitor with reverse-voltage fault, incandescent lamp, fuse, spark gap, and memristor | `PolarCapacitorElm`, `LampElm`, `FuseElm`, `SparkGapElm`, `MemristorElm` |
| Coupled and center-tapped transformers, gyrator, quartz crystal, and transmission line | `TransformerElm`, `TappedTransformerElm`, `GyratorElm`, `CrystalElm`, `TransLineElm` |
| Analog clock, AM, FM, noise, antenna, and battery | `ClockElm`, `AMElm`, `FMElm`, `NoiseElm`, `AntennaElm`, `BatteryElm` |
| N- and P-channel JFETs, triode, tunnel diode, varactor, NPN and PNP Darlington pairs, and optocoupler | `JfetElm`, `TriodeElm`, `TunnelDiodeElm`, `VaractorElm`, `DarlingtonElm`, `OptocouplerElm` |
| Current-controlled current and voltage sources, CCII+ and CCII−, open-collector comparator, Norton amplifier, OTA, and 741 op-amp | `CCCSElm`, `CCVSElm`, `CC2Elm`, `ComparatorElm`, `NortonAmpElm`, `OTAElm`, `OpAmpRealElm` |
| DPDT, crossover, make-before-break and voltage-controlled SPDT switches, SPDT relay, both Schmitt triggers, analog delay buffer, and tri-state buffer | `DPDTSwitchElm`, `CrossSwitchElm`, `MBBSwitchElm`, `AnalogSwitch2Elm`, `RelayElm`, `SchmittElm`, `InvertingSchmittElm`, `DelayBufferElm`, `TriStateElm` |
| Analog output indicator and live ohmmeter | `OutputElm`, `OhmMeterElm` |

The battery uses the lithium-ion charge curve; its capacity and equivalent-circuit values are editable. The controlled sources have one linear sense pair. The relay has one pole and the tri-state buffer has one lane. The clocked models use the configured analog time step. Noise is reproducible per source and simulation time. The analog delay buffer rejects input changes shorter than its configured delay. The transmission line uses a bounded travelling-wave buffer and expects grounded return terminals.

Remaining CircuitJS1 coverage includes custom transformers, linked relay coils and contacts, motor and motor-protection models, DIACs, TRIACs, SCRs and unijunction transistors, the LM324 op-amp models, analog multiplexers, programmable sources, wattmeters and specialized instruments, audio and data file components, native external-voltage control, analog subcircuits and regulator packages, and the 555, phase comparator, ADC, DAC, VCO and monostable. The current settings format is Logicraft's own.

## Solver throughput and runtime pacing

Run `cargo bench --locked --bench execution -- --analog-speed` from the app
directory. Each raw result is the median of nine runs of 131,072 steps in a
release build on Apple silicon. Setup, window drawing, and worker sleep are
outside the timed loop. The benchmark checks the circuits' voltages and
currents before measuring them. The LED has a 1 kΩ series resistor.

| Circuit | Solver only (ns/step) | With trace recording (ns/step) | With scope snapshots (ns/step) | With current flow (ns/step) | Solver-only steps/s |
| --- | ---: | ---: | ---: | ---: | ---: |
| 5 V DC source | 47.6 | 58.2 | 92.1 | 93.4 | 21.0 million |
| 5 V DC source and 1 kΩ resistor | 54.7 | 66.0 | 98.8 | 101.4 | 18.3 million |
| 5 V DC source, resistor and LED | 411.4 | 420.1 | 455.7 | 459.2 | 2.43 million |
| AC source | 56.6 | 60.4 | 92.5 | 93.2 | 17.7 million |
| Inverting amplifier example | 552.7 | 567.6 | 601.6 | 605.3 | 1.81 million |

Trace recording uses the configured simulation-time sampling interval and
the example's scope channels for the amplifier. The snapshot columns also
include a snapshot every 128 steps, with current flow calculated in the final
mode. The amplifier's raw solver accounts for about 92% of the measured
per-step work with scope snapshots. A 128-step batch with snapshots takes
about 77 µs in this benchmark.

A second run uses the app's actual worker with trace channels enabled.
The old 128-steps-per-display-interval schedule capped the worker at 15,360
steps per second and measured about 12,300 on both the AC source and the
inverting amplifier. The worker now schedules analog batches independently
of display publication. It uses elapsed wall time to work out how many
fixed-size integration steps are due, so the default 5 µs time step targets
200,000 steps per second. The AC source measured 199,722 steps per second
and the inverting amplifier measured 198,639. The DC LED circuit still took
zero recurring steps.

The worker publishes snapshots at up to 120 Hz and checks its work budget
after each integration step. If a circuit needs more time, it falls behind
wall time while preserving the configured time step and the order of the
simulation steps.
