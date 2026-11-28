# File format

Logicraft saves digital and analog circuits in one JSON format with the `.logicraft` extension. Circuits from Digital, Logisim-evolution and CircuitJS1 are imported: an import opens as an untitled circuit with a report of what was not carried over, and is saved in the native format.

- Reader and writer: [`src/format.rs`](../src/format.rs), [`src/format/`](../src/format)
- Format detection and importers: [`src/import.rs`](../src/import.rs), [`src/import/`](../src/import)

## Native format

```json
{
  "format": "logicraft",
  "version": 1,
  "domain": "digital",
  "components": [
    { "kind": "input", "at": [0, 0], "label": "A", "initial": 1 },
    { "kind": "and", "at": [200, 120], "inputs": 3 },
    { "kind": "subcircuit", "at": [400, 0], "definition": "Counter" }
  ],
  "wires": [
    [0, 0, 60, 0]
  ],
  "definitions": {
    "Counter": {
      "symbol": { "layout": "dil", "width": 5, "pinCount": 16 },
      "components": [],
      "wires": []
    }
  }
}
```

### Document

| Member | Meaning |
| --- | --- |
| `format` | Always `"logicraft"`. |
| `version` | Schema version, currently `1`. A higher version is rejected. |
| `domain` | `"digital"` or `"analog"`. One simulator runs each circuit; mixed-signal circuits are not supported. |
| `simulation` | Analog only. Stores `stepNs` (1 to 10,000,000 ns, default 5,000 ns) and `integration` (`"trapezoidal"`, `"backwardEuler"`, or `"exactRcRl"`). |
| `symbol` | How the circuit is drawn as a subcircuit: `generic`, `layout` (`default`, `simple`, `dil`, `custom`), `width`, `pinCount`, `pinSpacing`, and `pins` (label → offset) for the custom layout. |
| `components` | One object per line. |
| `wires` | One `[x1, y1, x2, y2]` segment per line. |
| `definitions` | Embedded subcircuits by name. Each has `symbol`, `components` and `wires`. Definitions refer to each other by name. |

### Components

A component stores `kind`, `at`, and the properties that differ from the defaults of its kind. A default component is `{ "kind": "and", "at": [0, 0] }`.

- `kind` is the lower-camel-case name of the component, such as `jkFlipFlop`, `sevenSegment` or `analog.resistor`.
- Coordinates are integers on a 20-unit grid, within ±10 000 000.
- A subcircuit has exactly one of `builtin` (a 74xx chip number), `definition` (a name in `definitions`) or `file` (a `.logicraft` path relative to the referring file).
- A multi-throw analog switch stores its contact count as `throws` when it is not 2.
- A configurable op-amp with settings beyond the Ideal default stores its
  effective settings in `opAmp`. Model encoding
  `version` 1 records the source preset ID (1 for Ideal, 2 for Generic), its
  `revision`, the `custom` flag and an `effects` bitmask for finite gain,
  output swing, current limiting, input common-mode range, small-signal
  bandwidth and slew-rate limiting in that order.
  The `values` array contains
  gain in V/V, high and low headroom in V, and source and sink limits in A.
  `commonModeHeadroom` stores the high and low input headroom in V when the
  effect is enabled or either value differs from its 2 V default.
  `dynamics` stores the unity-gain bandwidth in Hz and then positive and
  negative slew rates in V/µs. It is present if either dynamic effect is
  enabled or a value differs from the defaults of 1 MHz and 0.5 V/µs.
  Values are saved even when an effect is disabled. A reader rejects invalid
  model values or unsupported model encodings and preserves unknown preset IDs.
- A configurable diode, BJT, or MOSFET with nondefault settings stores a
  `semiconductor` model object. Encoding `version` 1 records the source
  preset ID, revision, enabled-effect bitmask, custom flag, polarity and
  effective parameter values in the family's codec order. The part kind
  selects the family. A missing model object selects that family's Generic
  preset. The reader validates the complete payload before applying it
  and supplies the original behavior for earlier semiconductor payloads
  that omit appended fit parameters.
- A seven-segment display can put its packed input on one edge with `segmentBus` set to `left`, `right`, `top`, or `bottom`. `decimalPoint: false` removes the eighth bit. `segmentsActiveLow: true` selects active-low inputs when the common pin is disabled.
- A DIP switch bank with `rememberSwitches: true` writes its current positions as `initial` when saved.
- Memory contents (`rom`, `ram`) are comma-separated hexadecimal words with `count*word` runs.
- Integers above 2⁵³ − 1 are written as `"0x…"` strings, because other JSON tools read numbers as doubles. Both forms are accepted.
- An SD card image is a path, relative to the file when the image is in the same folder tree.

### Reading rules

| Input | Result |
| --- | --- |
| Unknown member or component kind | Error naming the member and component. |
| Wrong value type, unknown enumeration value | Error. |
| Number outside a property's range | Clamped into the range. |
| Subcircuit that is missing, cyclic or invalid | The component stays, marked unsupported, and keeps its reference when saved. |
| File over 64 MiB, or not UTF-8 | Error. |
| Nesting deeper than 32 subcircuits | Error on the component. |

Saving writes a temporary file in the target folder, syncs it, and renames it over the target.

### Compatibility

`tests/fixtures/format/defaults-v1.jsonl` lists every property of every kind at its default. The test `defaults_and_kind_identifiers_match_the_pinned_schema` in `src/format/tests.rs` compares it with the current build:

- A changed default, a renamed or removed kind, or a renamed or removed property fails. Omitted properties mean "default", so each of these changes the meaning of existing files and needs a `version` bump with a migration.
- A new kind or property asks for the fixture to be extended: run the tests once with `LOGICRAFT_UPDATE_FIXTURES=1`.

Spellings written by earlier builds of version 1 are still read: `"element": "DriverInvSel"` on a driver (now `selectActiveLow`) and upper-case layout names in a subcircuit's `symbol`.

## Importers

Files are identified by content: a JSON object is native, an XML root of `circuit`, `fsm` or `project` selects Digital, a Digital state machine or Logisim-evolution, and a first line starting with `$ ` selects CircuitJS1. The extension decides only when the content is empty or ambiguous.

### Digital (`.dig`, `.fsm`)

- Reads the version-1 and version-2 XML structure. [MECHANICS.md](../MECHANICS.md) lists the component rules.
- Referenced `.dig` files, including those of a Digital installation, become embedded definitions.
- Test-case vectors are kept as `testData`.
- Dropped and reported: properties the model does not represent, custom symbol drawings (pin positions are kept), and unknown components, which stay as inert placeholders.
- Circuits that earlier Logicraft versions saved in this encoding, digital or analog, are read by the same importer.

### Logisim-evolution (`.circ`)

- The main circuit is imported. Circuits it uses become embedded definitions.
- Covered: pins, clocks, constants, tunnels, pull resistors, power, ground, probes, text, LEDs, buttons, seven-segment displays with separate or packed inputs, AND/OR/NAND/NOR/XOR/XNOR gates with negated inputs, NOT gates, buffers, D, T, J-K and S-R flip-flops, and subcircuits with the current, classic or custom symbol.
- Coordinates scale from the 10-unit grid by 2. Pin locations follow Logisim-evolution's sources. A component whose native pins differ is aligned on one pin; each other connected pin is joined by a wire, or by a pair of tunnels named `import N` where a wire would touch another net.
- Unconnected gate inputs are removed, as Logisim ignores them. Unconnected preset and reset inputs are tied low.
- Reported: every other component (splitters, plexers, arithmetic, registers, memories), level-triggered flip-flops, exclusive-or gates with more than two inputs in "exactly one" mode, and clocks inside subcircuits.
- Files saved by original Logisim (2.7.x and earlier) are rejected.

### CircuitJS1 (text export)

- Covered: wires, grounds, resistors, capacitors, inductors, voltage sources and rails (DC, AC, square; triangle, sawtooth and pulse for two-terminal sources), adjustable rails, sweeps, current sources, switches, switches with 2 to 10 throws, diodes, Zener diodes, LEDs, bipolar transistors, MOSFETs, op-amps, potentiometers, outputs, probes and text.
- Coordinates scale from the 16-unit grid by 1.25. Long component spans are shortened to native symbols and the remainder becomes wire.
- The 28 shipped analog examples are reproduced component for component from their CircuitJS1 sources.
- Reported: logic elements, named diode models (replaced by the default diode), and all other element types. Of the 337 text circuits shipped with CircuitJS1, 138 import with an empty report.
- XML exports (`<cir>`) are rejected.

## Decisions

| Decision | Choice | Reason |
| --- | --- | --- |
| Encoding | JSON | Requested. |
| Component schema | Difference from per-kind defaults | Small files, one generic codec, a round-trip test over every property of every kind. |
| Out-of-range numbers | Clamp | The editor's ranges can widen without making saved files unreadable. |
| Subcircuit storage | Embedded definitions plus external `.logicraft` references | A Logisim project holds several circuits; an import must be self-contained. |
| Embedded definition editing | **Open definition** opens an untitled copy | Editing in place is not implemented. |
| Previous `.logicraft` files | Read through the Digital importer | The encodings are identical; detection is one root-element check. |
| Export to other formats | None | Other formats are import-only. |
| Logisim variant | Logisim-evolution only | Requested. |

## Limits

- A circuit saved by Logicraft cannot be opened in Digital, Logisim-evolution or CircuitJS1.
- The Logisim importer was verified against circuits written from Logisim-evolution's sources and against the two sample projects in its repository. No Logisim-evolution installation was available to compare simulation results.
- An imported circuit is not marked as modified. Closing it without saving discards the conversion, not the source file.
