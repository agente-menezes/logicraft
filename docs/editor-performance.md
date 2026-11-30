# Paused editor profile

The Alpha 5 report includes headless scene construction, hit testing, and
edit rebuild measurements. [Alpha 5 application measurements](performance.md#alpha-5-versus-alpha-4)

This historical profile compares two optimized native macOS builds on Apple
silicon with simulation paused, around the editor changes in `53ed3f9`. A temporary driver panned the canvas or requested frames at the same
cadence in both builds. The large fixture had 4,096 gates, 4,096 wires, and one
rectangle. The tab case kept 40 views of that same design open. The library
case displayed the 74xx list, and the scope case displayed a paused digital
capture. Neither case changed its selection during sampling.

Each CPU value is the median of three 1.5-second measurements after warmup,
reported as a percentage of one core for the app process. Memory is the
app's physical footprint from `proc_pid_rusage`. These figures exclude
WindowServer and GPU activity. Separate two-second native stack samples were
collected for the large canvas, library, and paused scope.

| Scenario | CPU before | CPU after | MiB before | MiB after |
| --- | ---: | ---: | ---: | ---: |
| Default circuit at rest | <0.01% | <0.01% | 72.7 | 72.8 |
| Panning the default circuit | 0.330% | 0.340% | 81.9 | 82.0 |
| Panning the large circuit | 0.680% | 0.448% | 104.4 | 100.9 |
| Panning the large circuit with 40 tabs | 0.693% | 0.457% | 107.4 | 100.7 |
| Repainting the 74xx library | 0.321% | 0.327% | 84.4 | 80.9 |
| Repainting the paused scope | 0.339% | 0.339% | 81.2 | 81.1 |
| At rest after 100 rectangle style edits | <0.01% | <0.01% | 281.5 | 93.0 |

The large-canvas runs sustained about 120 frame callbacks per second in
both builds. The original stacks showed repeated whole-circuit comparisons
just to display the unsaved indicator. The measured build compares on demand
after an edit or undo and caches that result until the next change. Large
scenes also use indexed bounds for hit testing and drawing, and keep one
mesh for the stationary portion of the navigation map. The library caches
filtered results and creates row widgets only for the visible list area.

In the measured build, undo retained up to 100 edits and stored changed spans of components, wires, and document properties. The rectangle-only path created an undo entry from the previous rectangle. In the 100-edit fixture, the
time to apply the local changes and submit the worker commands fell from
29.5 ms to 0.053 ms. That timing excludes the worker's processing and the
next paint. Scope and library repaint CPU remained close to their original
measurements. The post-change large-canvas stacks spent much of their wall
time waiting for the Metal drawable.

For the current code paths, see [document and dirty-state handling](../src/workbench/document.rs),
[undo history](../src/workbench/history.rs), [scene indexing and minimap caching](../src/render/scene.rs),
and [component library](../src/workbench/library.rs). The
[application benchmarks](development.md#tests-and-benchmarks) cover headless
workloads such as scene construction. The native-window figures above came
from the profiling driver.
