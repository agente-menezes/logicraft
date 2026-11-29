# Numerical ringing in CircuitJS1 and Logicraft

At a 5 µs timestep, CircuitJS1 makes a capacitor overshoot its 5 V source
and makes an inductor's voltage reverse polarity. Both circuits have a
single 1 µs time constant and a monotonic response. Logicraft's **Hybrid**
mode matches their analytical responses at the same sample times.

![The analytical and Logicraft Hybrid samples agree for both circuits. CircuitJS1 rings above 5 V in the RC circuit and below 0 V in the RL circuit.](screenshots/circuitjs-ringing.png)

## The circuits

Both fixtures connect an ideal 5 V source through an initially open switch
and a 1 kΩ resistor to a grounded component. The replay runs ten open-switch
steps and closes the switch before the next step. The chart sets closure to
time zero.

| Circuit | Component and initial state | Analytical voltage after closure |
| --- | --- | --- |
| [RC step](../benches/fixtures/rc-step.txt) | 1 nF capacitor, initially uncharged | Rises from 0 V toward 5 V as `5(1 − exp(−t/τ))`. |
| [RL step](../benches/fixtures/rl-step.txt) | 1 mH ideal inductor, initially carrying zero current | Jumps to 5 V, then decreases toward 0 V as `5 exp(−t/τ)`. |

In either circuit, a sampled voltage outside 0–5 V is a numerical artifact.

| Method | RC peak error | RC maximum | RL peak error | RL minimum |
| --- | ---: | ---: | ---: | ---: |
| CircuitJS1, 5 µs | 1.395 V | 5.612 V | 1.395 V | −0.612 V |
| Logicraft Trapezoidal, 5 µs | 1.395 V | 5.612 V | 1.395 V | −0.612 V |
| Logicraft Hybrid, 5 µs | < 1 pV | Within bounds to numerical precision | < 1 pV | Within bounds to numerical precision |
| CircuitJS1, 0.1 µs | 0.238 V | ≤ 5 V | 0.238 V | ≥ 0 V |

Peak error is measured against the analytical voltage at every accepted
sample in the first 40 µs after closure. At 5 µs there are eight such samples.
At 0.1 µs the ringing disappears. The reported fine-step peak error occurs
on the first sample after switching.

## Why the traces differ

In a first-order system with time constant `τ`, the trapezoidal update
multiplies the remaining deviation from steady state by
`(1 − h/(2τ)) / (1 + h/(2τ))` on each step of duration `h` after the switching
transient begins. At `h = 5τ`, the multiplier is `−3/7`. Its negative sign
causes alternating overshoot and undershoot. The exact update used by
Hybrid multiplies the deviation by `exp(−h/τ)`, which stays positive.
[Logicraft's exact integration](analog.md#exact-linear-integration)

Logicraft's Trapezoidal mode reproduces the same ringing, which isolates
the integration method as the cause on these fixtures. CircuitJS1's
adaptive timestep option was enabled in both runs. Its headless engine
accepted every step at the configured maximum. The timestep reduction
in this path responds to convergence failure, and these linear circuits
converged at the coarse step. [CircuitJS1 simulation loop](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/ts/SimulationManager.ts)

The figure shows the accepted samples and the continuous analytical curve.
A 5 µs capture still gives only one point every 5 µs, even when the
integration is exact. The results apply to these ideal circuits with fixed
component values and the stated switch event.

## Reproduce

Run from the Logicraft repository root with CircuitJS1 checked out at
`602b43ac2c3b17ca7afcd6a2649ead84bec6054f`. Use the Node dependencies
listed in the [CircuitJS1 throughput comparison](performance.md#circuitjs1-vs-logicraft).
The runner invokes the upstream headless simulator and imports the same
fixtures into Logicraft. It checks the returned sample counts and timestamps
and reports the peak errors against the closed-form voltage. The optional chart requires Matplotlib.

```sh
python3 benches/circuitjs-fidelity.py /path/to/circuitjs1
python3 benches/circuitjs-fidelity.py /path/to/circuitjs1 --plot circuitjs-ringing.png
```

To inspect either circuit in the app, use **File → Import…** with its text
fixture. In the toolbar's **Solver** panel, choose **Hybrid** or
**Trapezoidal** under **Integration method**. Pause, right-click the wire
at the storage component's ungrounded terminal and choose **Plot voltage
in scope**. Close the switch and press **.** to advance the solver one 5 µs
step at a time. The scope records a time-dependent circuit every four steps
at this setting, so it can miss the overshoot or undershoot. Use the replay
for the per-step readings in the table.
[Replay script](../benches/circuitjs-fidelity.py) · [Scope sampling](oscilloscope.md#acquisition-limits)
