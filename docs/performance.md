# Solver performance

These measurements use the public `v0.1.0-alpha.1` source on an Apple M1 Pro, macOS 27.2.1, and Rust 1.99.0. Each Logicraft timing is the median of nine optimized runs. The headless benchmarks time steady simulation separately from setup and omit UI drawing and wall-clock pacing.

## Analog

On supported topologies, **Solver → Hybrid** integrates the modeled response analytically, reduces nonlinear junctions to small load-line problems, and reuses factorizations across steps. The solver checks candidate solutions and falls back to numerical integration when the circuit or result requires it. [Solver design and supported cases](analog.md#hybrid-nonlinear-solving)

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

Dirty scheduling propagates changes through affected components and nets. The optional combinational plan evaluates eligible logic regions in dependency order. On the imported **Crazy Small CPU** example, the Dirty kernel replayed a settled clock edge in 1.32 µs versus 23.41 µs with Full Scan, an approximately 18× speedup. The Dirty worker reached 338 kHz in the separate unpaced run with snapshot sampling. [Digital kernels and benchmark](simulation-kernels.md#crazy-small-cpu)

A headless run in Digital itself on the same host took 1.18 µs per settled edge. It used the installed Digital build `5e3e6e4` on OpenJDK 27.0.1.1. For each replay a fresh model was initialized, the clock output was set high and low for 729 cycles with one `Model.doStep()` call per edge, and an in-memory terminal checked that the result contained `6765`. The median uses nine runs after 30 JVM warm-up replays. The nine-run ranges were 1.16–1.99 µs for Digital and 1.31–1.42 µs for Logicraft Dirty. [Digital upstream](https://github.com/hneemann/Digital)

```sh
DIGITAL_EXAMPLES=/Applications/Digital/examples cargo bench --locked --bench execution -- --crazy-small-cpu
```

The analog ratios compare Logicraft’s own solver modes. The same-circuit comparison with Digital covers the CPU replay above.
