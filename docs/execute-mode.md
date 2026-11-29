# Proposed subcircuit execution

**Status.** Proposed. The current simulator expands subcircuit instances into
its netlist. Combinational plan optimizes eligible gate regions and retains
their internal net values for inspection. [Simulation kernel reference](simulation-kernels.md#combinational-plan)

## Subcircuit boundaries

The proposed executor would optimize a subcircuit as one unit. For a closed box, preserve the
values, ordering, and simulation timing observable at its external ports.
Retain any device interactions that cross the box boundary, including devices
embedded inside it.

Internal wires and gates can be folded, fused, or eliminated when their effects
are represented in the compiled logic and state. An internal clock edge still
matters if it changes an output or advances state that later affects an output.
The compiled circuit can account for that edge without publishing the internal
signal or falling back to gate-by-gate simulation. UI snapshots need only the
values the current view displays.

Use the existing keyboard → subcircuit → terminal regression as a starting
point. It replays keyboard input and compares timestamped transitions and
terminal bytes across the shipped kernels. A whole-subcircuit executor
should pass that same boundary check, including fixtures with internal state,
feedback, and device interactions. Measure startup and steady-state cost
separately. [Runtime regression](../crates/logicraft-runtime/src/runtime/mod.rs) ·
[Execution benchmarks](simulation-kernels.md#verification)
