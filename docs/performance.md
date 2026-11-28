# Solver performance

The **Analog** and **Digital** sections record measurements from the public `v0.1.0-alpha.1` source on an Apple M1 Pro, macOS 27.2.1, and Rust 1.99.0. Each Logicraft timing is the median of nine optimized runs. The headless benchmarks time steady simulation separately from setup and omit UI drawing and wall-clock pacing.

## Analog

On supported topologies, **Hybrid** integrates the modeled response analytically, reduces nonlinear junctions to small load-line problems, and reuses factorizations across steps. The solver checks candidate solutions and falls back to numerical integration when the circuit or result requires it. [Solver design and supported cases](analog.md#hybrid-nonlinear-solving)

Each fixture below has 384 feed resistors. Both modes use the same circuit and time step.

| Fixture | Trapezoidal | Hybrid | Speedup | Peak voltage error, Trapezoidal → Hybrid |
| --- | ---: | ---: | ---: | ---: |
| Spark-gap switching circuit | 766.85 µs/step | 4.20 µs/step | 183× | 3.261 V → 0.879 pV |
| Varactor under AC drive | 1,970.66 µs/step | 11.00 µs/step | 179× | 1.349 nV → 0.801 pV |
| First-order RC response | 10.54 µs/step | 2.43 µs/step | 4.3× | 1.395 V → 2.363 pV |

The references are a closed-form RC response with the same sampled switching rules for the spark gap, independent scalar bisection with the same time discretization for the varactor, and a closed-form step response for the RC case. The RC fixture deliberately uses a 5 µs time step with a 1 µs time constant. The voltage errors quantify agreement with those reference equations. Real component tolerances and model-fit errors are separate. [Spark-gap fixture](analog.md#fuses-and-spark-gaps) · [Varactor fixture](analog.md#varactor-port-reduction) · [Exact linear integration](analog.md#exact-linear-integration)

| Fixture | Trapezoidal setup | Hybrid setup | Trapezoidal step range | Hybrid step range |
| --- | ---: | ---: | ---: | ---: |
| Spark gap | 155 µs | 152 µs | 765.82–768.51 µs | 4.18–4.22 µs |
| Varactor | 148 µs | 885 µs | 1,965.68–1,995.82 µs | 10.98–11.68 µs |
| RC | 965 µs | 1,070 µs | 10.47–10.65 µs | 2.38–2.63 µs |

The six-component inverting amplifier example ran at 1.72 million steps per second in the raw solver benchmark, or 1.58 million with recording and a scope snapshot every 128 steps. The normal worker, paced to a 200,000 steps/s target at a 5 µs step, measured 199,050 steps/s. [Runtime and pacing](analog.md#solver-throughput-and-runtime-pacing)

Run from the repository root.

```sh
cargo bench --locked --bench execution -- --analog-protection
cargo bench --locked --bench execution -- --analog-varactor
cargo bench --locked --bench execution -- --analog-one-pole
cargo bench --locked --bench execution -- --analog-speed
```

## Digital

Dirty scheduling propagates changes through affected components and nets. The optional combinational plan evaluates eligible logic regions in dependency order. In the Alpha 1 measurement on the imported **Crazy Small CPU** example, the Dirty kernel replayed a settled clock edge in 1.32 µs versus 23.41 µs with Full Scan, an approximately 18× speedup. The Dirty worker reached 338 kHz in the separate unpaced run with snapshot sampling. [Digital kernels and benchmark](simulation-kernels.md#crazy-small-cpu)

A headless run in Digital itself on the same host took 1.18 µs per settled edge. It used the installed Digital build `5e3e6e4` on OpenJDK 27.0.1.1. For each replay a fresh model was initialized, the clock output was set high and low for 729 cycles with one `Model.doStep()` call per edge, and an in-memory terminal checked that the result contained `6765`. The median uses nine runs after 30 JVM warm-up replays. The nine-run ranges were 1.16–1.99 µs for Digital and 1.31–1.42 µs for Logicraft Dirty. [Digital upstream](https://github.com/hneemann/Digital)

```sh
DIGITAL_EXAMPLES=/Applications/Digital/examples cargo bench --locked --bench execution -- --crazy-small-cpu
```

The analog ratios compare Logicraft’s own solver modes. The same-circuit comparison with Digital covers the CPU replay above.

## Head-to-head development measurements

The following runs used Apple M1 Pro, macOS 27.2.1, and Rust 1.99.0. The Logicraft development baseline is `fc58d35`. Comparisons time engine work without drawing or wall-clock pacing.

### Digital vs. Logicraft

The Dirty scheduler now resolves ordinary single-driver nets directly. Matching-width nets without pulls can take the sole driver's value as-is, and unchanged values skip scheduling a resolution. Publication still occurs after all evaluations for the delta. Shared buses, pulls, and width conflicts retain their general resolution rules.

| Circuit and measured work | Digital | Logicraft baseline | Logicraft with direct net resolution |
| --- | ---: | ---: | ---: |
| Crazy Small CPU, settled edge | 1.166 µs | 1.412 µs (Dirty) | 1.061 µs (Dirty) |
| 16 chains of 31 inverters, all inputs toggle | 9.001 µs | — | 2.903 µs (Planned) |
| 16 chains of 31 inverters, one input toggles | 0.697 µs | — | 0.648 µs (Planned) |
| 176 independent inverters, all inputs toggle | 2.970 µs | — | 10.384 µs (Planned) |

Crazy Small CPU times are the median of three run medians, each based on nine replays. The Java runner uses Digital `5e3e6e4` and OpenJDK 27.0.1.1. Both replay the original example’s 729 clock cycles and check the terminal result `6765`. A separate set of three paired runs against Digital v0.31 used the byte-identical example and measured 1.231 µs per edge for Digital and 1.103 µs for Logicraft Dirty. [Digital v0.31](https://github.com/hneemann/Digital/releases/tag/v0.31)

The chain tests check every output against the expected Boolean result before timing. Both engines change the same inputs, settle, and read every output for 4,096 updates per run. Digital uses prebound output values. Logicraft’s existing benchmark looks up each output by schematic coordinate, so this test includes that lookup cost. The headless harness runs each kernel directly. The equivalent app label for `Planned` is **Combinational plan**. [Simulation settings](user-guide.md#configure-simulation) · [Benchmark harness](../benches/execution.rs)

```sh
DIGITAL_EXAMPLES=/Applications/Digital/examples cargo bench --locked --bench execution -- --crazy-small-cpu
cargo bench --locked --bench execution

bench_classes=$(mktemp -d)
digital_jar=/Applications/Digital/Digital.jar
javac -cp "$digital_jar" -d "$bench_classes" benches/DigitalCpuBench.java benches/DigitalGateBench.java
java -Djava.awt.headless=true -cp "$digital_jar:$bench_classes" DigitalCpuBench /Applications/Digital/examples/74xx/CrazySmallCPU.dig
java -Djava.awt.headless=true -cp "$digital_jar:$bench_classes" DigitalGateBench
```

### CircuitJS1 vs. Logicraft

The [waveform accuracy comparison](circuitjs-fidelity.md) shows where the same 5 µs timestep produces numerical ringing in CircuitJS1 and remains accurate with Logicraft Hybrid.

These fixtures use the original CircuitJS1 example and its shipped Logicraft port. Both engines advance the fixture’s own fixed timestep for 131,072 accepted steps per sample. CircuitJS1 runs through its upstream headless harness with adaptive stepping disabled, using 2,048-step batches and computing wire currents once per batch. Logicraft advances its solver without recording scope traces or computing wire-current overlays. The median of nine timed samples excludes setup, loading, and terminal output. The comparison uses the pinned TypeScript engine under Node 26.13.1. [Upstream headless harness](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/cxx/tools/simtrace.ts) · [CircuitJS1 waveform verification](analog.md#component-library-and-example-verification)

| Matched circuit | CircuitJS1 | Logicraft Trapezoidal | Logicraft Hybrid | CircuitJS1 time / Hybrid time |
| --- | ---: | ---: | ---: | ---: |
| Inverting amplifier | 1,613 ns/step | 584 ns/step | 584 ns/step | 2.8× |
| Half-wave rectifier | 967 ns/step | 514 ns/step | 328 ns/step | 2.9× |
| Bridge rectifier with filter | 3,425 ns/step | 994 ns/step | 999 ns/step | 3.4× |
| RLC band-pass filter | 1,264 ns/step | 158 ns/step | 115 ns/step | 11.0× |

Use a writable CircuitJS1 checkout at `602b43ac2c3b17ca7afcd6a2649ead84bec6054f`.

```sh
circuitjs_checkout=/path/to/circuitjs1
(cd "$circuitjs_checkout" && npm install --no-save --ignore-scripts tsx@4.22.3 @xmldom/xmldom lz-string)
python3 benches/circuitjs-throughput.py "$circuitjs_checkout"
cargo bench --locked --bench execution -- --circuitjs-throughput
```
