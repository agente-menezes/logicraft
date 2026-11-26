# File format unification

Status: plan. Sections are rewritten as reference material when each milestone lands.

## Goal

One native format, `.logicraft`, encoded as JSON, for digital and analog circuits. Digital (`.dig`, `.fsm`), Logisim-evolution (`.circ`) and CircuitJS1 text files are import-only. An import yields an untitled, unsaved circuit and a report of what was dropped or approximated.

## Starting point

- `.dig` and `.logicraft` share one encoding: Digital's XStream XML, written and parsed by hand in `src/circuit.rs`. Analog files add a `<logicraftAnalog>` root element and `Analog*` element names.
- About 30 `logicraft*` attribute keys and 17 `Logicraft*` element names extend Digital's schema.
- `Node.raw_attributes`, `Node.raw_children` and `Circuit.raw_children` hold unparsed XML fragments so unknown Digital content survives a save.
- Subcircuits are referenced by relative `.dig` path. `subcircuit::Loader` resolves them from sibling folders and a Digital installation.
- `.fsm` already opens as an untitled conversion.
- No CircuitJS1 or Logisim reader exists.
- A circuit is either digital or analog (`Circuit.analog`).

## Native format

```json
{
  "format": "logicraft",
  "version": 1,
  "domain": "analog",
  "simulation": { "stepNs": 5000, "integration": "trapezoidal" },
  "components": [
    { "kind": "analog.resistor", "at": [300, 60], "geometry": [[0, 0], [0, 200]], "value": 10000.0 }
  ],
  "wires": [[140, 60, 300, 60]],
  "definitions": {}
}
```

- One component or wire per line, stable key order.
- A component stores `kind`, `at`, and only the properties that differ from that kind's defaults. Changing a default therefore changes the meaning of existing files and requires a version bump with a migration. A test pins the defaults.
- `kind` is a native identifier, independent of Digital's element names.
- `definitions` holds embedded subcircuits keyed by name. A component may instead reference an external `.logicraft` file by relative path.
- ROM and RAM contents are stored as text. SD card images are stored as paths.
- An unknown `version` or an unknown key is an error.
- Mixed-signal circuits are out of scope. `domain` selects one simulator per circuit.

## Milestones

1. **Native codec.** `src/format.rs` reads and writes the JSON document. Round-trip test over every digital kind and analog part.
2. **Digital becomes an importer.** The XML reader moves to `src/import/digital.rs`; the XML writer is deleted. Subcircuit dependencies are embedded into `definitions`. `digital_fsm` moves under `src/import/`. Files in the previous Digital-shaped `.logicraft` encoding are detected by their `<circuit>` root and read by the same importer.
3. **Shipped content.** `examples/analog/*.logicraft`, the built-in 74xx catalogue and the code-built examples use the native codec.
4. **Workbench.** Open accepts `.logicraft`. **File → Import** accepts foreign formats and shows the import report. Save always writes `.logicraft`.
5. **CircuitJS1 importer.** Element lines map onto the endpoint geometry of analog parts. Coordinates scale from the 16-unit grid to the 20-unit grid.
6. **Logisim-evolution importer.** Each `<circuit>` in a `.circ` file becomes a definition. Original Logisim files are not supported.
7. **Hardening.** Malformed-input tests for every reader, size and recursion limits, atomic saves, documentation.

Milestones 1–4 leave the app fully working. 5 and 6 are independent additions.

## Decisions

| Decision | Choice | Reason |
| --- | --- | --- |
| Encoding | JSON | Requested. |
| Component schema | Difference from per-kind defaults | Small files, one generic codec, complete round-trip coverage. |
| Subcircuit storage | Embedded definitions plus external references | A Logisim file holds several circuits; an import must be self-contained. |
| Previous `.logicraft` files | Read through the Digital importer | The encodings are identical; detection is one root-element check. |
| `.dig` export | None | Legacy formats are import-only. |
| Logisim variant | Logisim-evolution only | Requested. |

## Consequences

- A circuit saved by Logicraft cannot be opened in Digital.
- Digital content that the model does not represent is listed in the import report and dropped.
