"""Time the pinned CircuitJS1 headless engine on Logicraft's matched fixtures."""

import argparse
from pathlib import Path
import subprocess
from tempfile import NamedTemporaryFile


FIXTURES = ("amp-invert", "rectify", "fullrectf", "bandpass")
# The upstream prelude supplies its original headless UI stubs and circuit loader.
PRELUDE_END = "const app = makeApp();"
RUNNER = r'''
const BATCH = 2_048;
const STEPS = 131_072;
const source = fs.readFileSync(file, "utf8");

Date.now = () => 1e12;
SimulationManager.testHooks = {
    fixedStepsPerFrame: () => BATCH,
    batchesPerFrame: () => 1,
    clampTimeStep: (_time: number, step: number) => step,
    checkTime: () => false,
    recordSwitchToggle: () => {},
};

function setup() {
    const app = makeApp();
    app.ui.getCircuitBounds = UIManager.prototype.getCircuitBounds;
    UIManager.theUI = app.ui;
    app.scopeManager.canDelayWireProcessing = () => true;
    const sim = new SimulationManager(app);
    app.sim = sim;
    CircuitElm.app = app;
    CircuitElm.sim = sim;
    CircuitElm.initClass(app, sim);
    CirSim.theApp = app;
    CircuitElm.positiveColor ??= Color.green;
    return { app, sim };
}

setup();
registerElements();
await ElementFactory.ensureLoaded(ElementFactory.lazyClassNames());
registerLastElements();

function replay(): number {
    const { app, sim } = setup();
    loadCircuit(app, sim, source, false);
    sim.lastIterTime = 1;
    sim.adjustTimeStep = false;
    sim.analyzeCircuit();
    sim.preStampAndStampCircuit();
    const expectedTime = sim.t + STEPS * sim.maxTimeStep;
    const firstStep = sim.stepsSinceReset;
    const start = process.hrtime.bigint();
    for (let batch = 0; batch < STEPS / BATCH; batch++) {
        sim.runCircuit(true);
    }
    const elapsed = Number(process.hrtime.bigint() - start);
    if (app.stopMessage != null) throw new Error(app.stopMessage);
    if (sim.stepsSinceReset - firstStep !== STEPS || Math.abs(sim.t - expectedTime) > 1e-9) {
        throw new Error(`unexpected work: ${sim.stepsSinceReset - firstStep} steps, t=${sim.t}, expected ${expectedTime}`);
    }
    return elapsed / STEPS;
}

for (let sample = 0; sample < 3; sample++) replay();
const samples = Array.from({ length: 9 }, replay).sort((a, b) => a - b);
out(`${file}: ${samples[4].toFixed(1)} ns/step [${samples[0].toFixed(1)}, ${samples[8].toFixed(1)}]`);
'''


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("circuitjs", type=Path, help="CircuitJS1 checkout with tsx installed")
    args = parser.parse_args()
    circuitjs = args.circuitjs.resolve()
    trace = circuitjs / "cxx/tools/simtrace.ts"
    prelude, marker, _ = trace.read_text().partition(PRELUDE_END)
    if not marker:
        parser.error("the CircuitJS1 harness differs from the pinned revision")
    circuits = Path(__file__).resolve().parents[1] / "tests/fixtures/circuitjs/circuits"
    with NamedTemporaryFile(mode="w", suffix=".mts", dir=trace.parent) as script:
        script.write(prelude)
        script.write(RUNNER)
        script.flush()
        for name in FIXTURES:
            subprocess.run(
                ["node", "--import", "tsx", script.name, str(circuits / f"{name}.txt")],
                cwd=circuitjs,
                check=True,
            )


if __name__ == "__main__":
    main()
