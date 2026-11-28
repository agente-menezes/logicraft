# Performance since the public release

The baseline is the `release` branch, pinned here to `0ec0866745ef`. These
checkpoints were collected on Apple silicon with macOS 27.2.1 and Rust 1.99.0.
Each revision ran twice in alternating order. Each table entry is the median
of the two run medians. Negative changes are improvements for elapsed time.

## Application checkpoint

Candidate `aa7fa2f292b1` includes the single-node edit and RAM patch changes.
Both revisions used the same application benchmark source.

| Fixture | Release | Candidate | Time change |
| --- | ---: | ---: | ---: |
| Native decode | 673.24 µs | 652.88 µs | −3.0% |
| Native encode | 365.65 µs | 351.12 µs | −4.0% |
| Legacy circuit import | 72.49 µs | 71.12 µs | −1.9% |
| Canvas scene construction | 313.76 µs | 298.84 µs | −4.8% |
| Canvas candidate query | 306.55 ns | 305.85 ns | −0.2% |
| Patch 16,384 RAM words | 495.81 µs | 185.49 µs | −62.6% |

The canvas figures cover headless scene work. They exclude GPU rendering and
native window interaction.

## Simulator checkpoint

The initial comparison used `7c70310be00c` for the candidate. The Dirty and
Planned fixtures stayed close to the release, as did full and reduced Newton
solving. The largest elapsed-time changes in Full Scan and short analog
fixtures overlapped broad sample ranges in at least one run. Interpret those
as noisy until they repeat. The analog worker retained its 200,000 steps/s
target.

| Fixture | Release | Candidate | Time change |
| --- | ---: | ---: | ---: |
| Dirty deep dense | 13.21 µs | 13.23 µs | +0.2% |
| Dirty deep sparse | 1.270 µs | 1.255 µs | −1.1% |
| Dirty 6502 with tracing | 246.25 ns | 246.15 ns | 0.0% |
| Planned deep dense | 2.834 µs | 2.848 µs | +0.5% |
| Planned deep sparse | 601.00 ns | 613.85 ns | +2.1% |
| Full Newton, 384-stage MOSFET and Zener | 2.397 ms | 2.430 ms | +1.3% |
| Reduced Newton, same fixture | 48.99 µs | 48.92 µs | −0.1% |

The first profiling pass used macOS `sample` on `7c70310be00c` for four
seconds per workload at 1 ms intervals. The digital profile concentrated in
Full Scan delta propagation and gate evaluation. The analog profile showed
point hashing and lookup inside scope recording, alongside Newton
factorization, convergence, and allocation work.

## Profile-guided scope optimization

The paired run compared `b3ff98e` with only the analog probe change from
`81cf1a435cd8` applied. Three alternating pairs ran nine measured samples
per fixture. Probe points now resolve when the trace channels or circuit
topology change, and untraced runs skip the trace cache entirely.

| Fixture | Before | After | Time change |
| --- | ---: | ---: | ---: |
| DC source, trace | 62.3 ns | 52.2 ns | −16.2% |
| DC resistor, trace | 70.3 ns | 60.3 ns | −14.2% |
| DC source, scope snapshots | 96.9 ns | 86.2 ns | −11.0% |
| AC source, trace | 62.9 ns | 59.3 ns | −5.7% |
| Inverting amplifier, scope snapshots | 633.2 ns | 620.7 ns | −2.0% |

All 20 raw fixture medians improved in this run. The paced worker
measurements remained within 0.1% of the pre-change rates.

## Reproduce the release comparisons

```sh
python3 benches/compare.py --offline --baseline 0ec0866745ef --candidate 7c70310be00c \
  --suite digital --suite analog-speed --suite analog-newton --json
python3 benches/compare.py --offline --baseline 0ec0866745ef --candidate aa7fa2f292b1 \
  --suite application --json
```
