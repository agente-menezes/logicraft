"""Compare switched RC and RL responses with the pinned CircuitJS1 engine."""

import argparse
import math
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory


BENCHES = Path(__file__).resolve().parent
SWITCH_STEP = 10
RECORD_STEPS = 8
TAU = 1e-6
SUPPLY = 5.0


def reference(name, time):
    if name == "rc":
        return -SUPPLY * math.expm1(-time / TAU)
    return SUPPLY * math.exp(-time / TAU)


def circuitjs(checked_out, fixture, step, count):
    result = subprocess.run(
        ["node", "--import", "tsx", "cxx/tools/simtrace.ts", str(fixture),
         str(SWITCH_STEP + count)],
        cwd=checked_out,
        env={**os.environ, "BATCH": "1", "TOGGLE": f"1:{SWITCH_STEP}"},
        capture_output=True,
        text=True,
        check=True,
    )
    # In these fixtures the capacitor/inductor's ungrounded post is the
    # last node listed by simtrace, immediately to the left of '|'.
    samples = []
    for line in result.stdout.splitlines():
        voltages, separator, _ = line.partition("|")
        if separator:
            time, *nodes = map(float, voltages.split())
            samples.append((time, nodes[-1]))
        elif line.startswith("stop "):
            raise RuntimeError(line)
    if len(samples) != SWITCH_STEP + count:
        raise ValueError("CircuitJS1 did not return one row per sample")
    if any(not math.isclose(time, index * step, rel_tol=0, abs_tol=1e-12)
           for index, (time, _) in enumerate(samples, 1)):
        raise ValueError("CircuitJS1 changed its timestep during the replay")
    origin = samples[SWITCH_STEP - 1][0]
    return [(time - origin, voltage) for time, voltage in samples[SWITCH_STEP:]]


def logicraft(fixture):
    result = subprocess.run(
        ["cargo", "bench", "--locked", "--bench", "execution", "--",
         "--circuitjs-fidelity", str(fixture)],
        cwd=BENCHES.parent,
        stdout=subprocess.PIPE,
        text=True,
        check=True,
    )
    traces = {"trapezoidal": [], "hybrid": []}
    for row in result.stdout.splitlines():
        mode, time, voltage = row.split(",")
        traces[mode].append((float(time), float(voltage)))
    if any(len(samples) != RECORD_STEPS for samples in traces.values()):
        raise ValueError("Logicraft did not return one row per sample")
    if any(not math.isclose(time, index * 5e-6, rel_tol=0, abs_tol=1e-12)
           for samples in traces.values() for index, (time, _) in enumerate(samples, 1)):
        raise ValueError("Logicraft emitted an unexpected timestamp")
    return traces


def statistics(name, samples):
    peak_error = max(abs(voltage - reference(name, time)) for time, voltage in samples)
    excursion = max([0.0] + [max(voltage - SUPPLY, -voltage) for _, voltage in samples])
    return peak_error, excursion


def plot(results, output):
    import matplotlib

    matplotlib.use("Agg")
    import matplotlib.pyplot as plt

    fig, axes = plt.subplots(1, 2, figsize=(10, 3.7), sharey=True, layout="constrained")
    for ax, (name, traces) in zip(axes, results.items()):
        times = [i * 0.1e-6 for i in range(401)]
        ax.plot([t * 1e6 for t in times], [reference(name, t) for t in times],
                color="#272a31", label="Analytical response", linewidth=1.8)
        for mode, color, label, style in [
            ("CircuitJS1", "#ba3828", "CircuitJS1 · 5 µs", "o--"),
            ("hybrid", "#087a80", "Logicraft Hybrid · 5 µs", "D"),
        ]:
            times, volts = zip(*traces[mode])
            ax.plot([t * 1e6 for t in times], volts, style, color=color,
                    label=label, markersize=4.8, markerfacecolor="white", markeredgewidth=1.5)
        ax.set(title="RC · Capacitor voltage" if name == "rc" else "RL · Inductor voltage",
               xlabel="Time after switch closes (µs)", xlim=(0, 41), ylim=(-0.9, 5.9),
               xticks=range(0, 41, 5))
        ax.grid(axis="y", alpha=0.22)
        ax.legend(loc="center right", bbox_to_anchor=(1, 0.46), frameon=False)
    axes[0].set_ylabel("Voltage (V)")
    fig.savefig(output, dpi=180)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("circuitjs", type=Path, help="pinned CircuitJS1 checkout with tsx installed")
    parser.add_argument("--plot", type=Path, help="write a comparison chart (requires matplotlib)")
    args = parser.parse_args()
    checkout = args.circuitjs.resolve()
    results = {}
    with TemporaryDirectory() as folder:
        for name in ("rc", "rl"):
            fixture = BENCHES / "fixtures" / f"{name}-step.txt"
            fine = Path(folder) / fixture.name
            fine.write_text(fixture.read_text().replace("$ 65 0.000005 ", "$ 65 0.0000001 ", 1))
            traces = {
                "CircuitJS1": circuitjs(checkout, fixture, 5e-6, RECORD_STEPS),
                "CircuitJS1 fine": circuitjs(checkout, fine, 0.1e-6, 400),
                **logicraft(fixture),
            }
            results[name] = traces
            for mode, samples in traces.items():
                error, excursion = statistics(name, samples)
                print(f"{name.upper()} {mode:17} peak error {error:.9g} V, "
                      f"outside [0, 5] V by {excursion:.9g} V", flush=True)
            hybrid_error, _ = statistics(name, traces["hybrid"])
            if hybrid_error > 1e-12 or statistics(name, traces["CircuitJS1"])[1] < 0.6:
                raise ValueError(f"{name}: expected Hybrid agreement and CircuitJS1 ringing")
            if statistics(name, traces["CircuitJS1 fine"])[1] > 1e-12:
                raise ValueError(f"{name}: unexpected ringing at the smaller step")
    if args.plot:
        plot(results, args.plot)


if __name__ == "__main__":
    main()
