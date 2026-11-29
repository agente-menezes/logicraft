LOGICRAFT CIRCUIT LABS · EVIDENCE

Logicraft public release: 7ab098ccaf24cf942dfb9a791588d3ce0cca3444
https://github.com/hugoferreira/logicraft/tree/7ab098ccaf24cf942dfb9a791588d3ce0cca3444

Half-adder and MOS 6502 circuit files were exported from Example::HalfAdder
and Example::Mos6502System using logicraft_formats::encode. The steady-state
RC file is the release's evals/fixtures/rc-filter.logicraft. Its 1 kΩ resistor,
10 µF capacitor, and 5 V peak / 40 Hz source use the component defaults of
the public release. The cropped scope capture is from its docs/screenshots.

6502-BUS.CSV
The capture program drives the built-in clock high, records address, R/W,
and the selected data pin, then drives it low. It reads RAM at $0200 on both
sides of that falling edge and records the latest instruction trace row.
The interactive view selects cycles 20–23. The CSV includes 48 cycles
starting at power-on. To reproduce, save capture-6502.rs as
crates/logicraft-digital/examples/pages-capture.rs in a disposable checkout
of the pinned release. From its root, run:

  cargo run --locked -p logicraft-digital --example pages-capture

RC-SAMPLES.CSV
The switched fixture is benches/fixtures/rc-step.txt from the pinned
release. It uses 5 V, 1 kΩ, 1 nF, and a 1 µs time constant. Time is in seconds
relative to switch closure. Voltage is sampled across the capacitor.
The analytical curve is 5 × (1 − exp(−t/1 µs)).
Logicraft Trapezoidal and Hybrid contribute eight samples each at 5 µs.
CircuitJS1 contributes eight samples at 5 µs and 400 at 0.1 µs. The upstream
engine is pinned to 602b43ac2c3b17ca7afcd6a2649ead84bec6054f.

Reproduction and comparison methodology:
https://github.com/hugoferreira/logicraft/blob/7ab098ccaf24cf942dfb9a791588d3ce0cca3444/docs/circuitjs-fidelity.md#reproduce

The web plot consumes the accepted solver samples. The desktop scope uses
a separate acquisition rate, so playback can omit an early excursion.
