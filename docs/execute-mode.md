# Proposed subcircuit execution

This design note proposes an optimization across a whole subcircuit. The [simulation kernel reference](simulation-kernels.md) documents the controls and behavior available in the app today.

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

In a keyboard → box → VT100 circuit, replay the same timed keyboard input in the reference simulator and in the proposed executor. Compare the timestamped serial transitions at the VT100
connection and the resulting terminal output. Use that boundary check alongside
the headless execution benchmarks.
