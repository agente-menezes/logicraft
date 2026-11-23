# Execute mode

The [simulation kernel reference](simulation-kernels.md) describes the three
implemented kernels.

## Subcircuit boundaries

Execute can optimize a subcircuit as one unit. For a closed box, preserve the
values, ordering, and simulation timing observable at its external ports.
Retain any device interactions that cross the box boundary, including devices
embedded inside it.

Internal wires and gates can be folded, fused, or eliminated when their effects
are represented in the compiled logic and state. An internal clock edge still
matters if it changes an output or advances state that later affects an output.
The compiled circuit can account for that edge without publishing the internal
signal or falling back to gate-by-gate simulation. UI snapshots need only the
values the current view displays.

In a keyboard → box → VT100 circuit, replay the same timed keyboard input in
Simulate and Execute. Compare the timestamped serial transitions at the VT100
connection and the resulting terminal output. Use that boundary check alongside
the headless execution benchmarks.
