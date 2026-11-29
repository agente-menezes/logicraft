#!/usr/bin/env python3
"""Rebuilds the reference solutions and the generated fixtures of the agent
evaluations by driving `logic-workbench --mcp`, as an agent would.

    cargo build -p logic-workbench -p logicraft-probe
    python3 evals/make_references.py

Each digital reference is laid out from a netlist: every part gets its own
row and every net its own vertical channel, so no wire turns on another net.
"""

import json
import pathlib
import shutil
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
EVALS = ROOT / "evals"
SERVER = ROOT / "target" / "debug" / "logic-workbench"
PROBE = ROOT / "target" / "debug" / "logicraft-probe"
COLUMN, ROW, CHANNEL = 400, 100, 20


class Session:
    def __init__(self):
        self.process = subprocess.Popen([SERVER, "--mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        stderr=subprocess.DEVNULL, text=True)
        self.count = 0
        self.request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                    "clientInfo": {"name": "references", "version": "0"}})

    def request(self, method, params):
        self.count += 1
        message = {"jsonrpc": "2.0", "id": self.count, "method": method, "params": params}
        self.process.stdin.write(json.dumps(message) + "\n")
        self.process.stdin.flush()
        return json.loads(self.process.stdout.readline())

    def call(self, tool, arguments=None):
        reply = self.request("tools/call", {"name": tool, "arguments": arguments or {}})
        if "error" in reply:
            sys.exit(f"{tool}: {reply['error']['message']}")
        text = reply["result"]["content"][0]["text"]
        if reply["result"].get("isError"):
            sys.exit(f"{tool}: {text}")
        return json.loads(text)


def probe(*arguments):
    return json.loads(subprocess.run([PROBE, *map(str, arguments)], capture_output=True, text=True).stdout)


def digital(session, path, inputs, parts, outputs, clock=None):
    """Builds a netlist. `parts` are (net, kind, column, {pin: net}) and a
    flip-flop also drives the net named `net + "_n"` from its inverted output.
    `outputs` maps a label to a net."""
    session.call("new_circuit", {"discard_changes": True})
    components, source = [], {}
    row = 0
    for label in inputs:
        source[label] = (len(components), 0)
        components.append({"kind": "input", "at": [0, -ROW * (len(components) + 1)], "label": label})
    if clock:
        source[clock] = (len(components), 0)
        components.append({"kind": "clock", "at": [0, -ROW * (len(components) + 1)], "label": clock})
    for net, kind, column, _ in parts:
        source[net] = (len(components), "Q" if kind == "dff" else "Out")
        if kind == "dff":
            source[net + "_n"] = (len(components), "¬Q")
        components.append({"kind": kind, "at": [COLUMN * column, ROW * row]})
        row += 1
    last = max(column for _, _, column, _ in parts) + 1
    sinks = []
    for label, net in outputs.items():
        sinks.append((net, (len(components), 0)))
        components.append({"kind": "output", "at": [COLUMN * last, ROW * row], "label": label})
        row += 1
    for index, (_, kind, _, pins) in enumerate(parts, start=len(inputs) + bool(clock)):
        for position, (pin, net) in enumerate(pins.items()):
            sinks.append((net, (index, pin if kind == "dff" else position)))

    added = session.call("add_components", {"components": components})["added"]
    at = {}
    for component in added:
        for pin in component["pins"]:
            at[(component["index"], pin["pin"])] = pin["at"]
            at.setdefault((component["index"], pin["name"]), pin["at"])
    channel, used, entries, links = {}, {}, {}, []
    for net, sink in sinks:
        start, end = at[source[net]], at[sink]
        if net not in channel:
            column = start[0] // COLUMN
            used[column] = used.get(column, 0) + 1
            channel[net] = start[0] + 80 + CHANNEL * used[column]
        x = channel[net]
        if start[0] < end[0]:
            via = [[x, start[1]], [x, end[1]]]
        else:
            # Feedback: go under the circuit and enter the pin from its left.
            column = end[0] // COLUMN
            entries[column] = entries.get(column, 0) + 1
            left = end[0] - CHANNEL * entries[column]
            under = ROW * row + CHANNEL * len(links)
            via = [[x, start[1]], [x, under], [left, under], [left, end[1]]]
        links.append({"from": start, "to": end, "via": via})
    wired = session.call("connect", {"links": links})
    if wired.get("warnings"):
        sys.exit(f"{path.name}: {wired['warnings']}")
    session.call("save_circuit", {"path": str(path)})
    return len(components)


def gates(*rows):
    """(net, kind, column, input nets...) rows as netlist parts."""
    return [(net, kind, column, dict(enumerate(nets))) for net, kind, column, *nets in rows]


def adder_subtractor(faulty=False):
    parts = [(f"x{i}", "xor", 1, f"B{i}", "SUB") for i in range(4)]
    carry = "SUB"
    for i in range(4):
        column = 2 + 2 * i
        parts += [
            (f"p{i}", "xor", column, f"A{i}", f"x{i}"),
            (f"g{i}", "and", column, f"A{i}", f"x{i}"),
            (f"s{i}", "xor", column + 1, f"p{i}", carry),
            (f"t{i}", "and", column + 1, f"p{i}", carry),
            (f"c{i}", "and" if faulty and i == 2 else "or", column + 2, f"g{i}", f"t{i}"),
        ]
        carry = f"c{i}"
    inputs = [f"A{i}" for i in reversed(range(4))] + [f"B{i}" for i in reversed(range(4))] + ["SUB"]
    outputs = {f"S{i}": f"s{i}" for i in reversed(range(4))} | {"COUT": "c3"}
    return inputs, gates(*parts), outputs


def analog(session, path, components, routes):
    session.call("new_circuit", {"domain": "analog", "discard_changes": True})
    session.call("add_components", {"components": components})
    wired = session.call("add_wires", {"paths": routes})
    if wired.get("warnings"):
        sys.exit(f"{path.name}: {wired['warnings']}")
    issues = session.call("list_issues")
    if issues["count"]:
        sys.exit(f"{path.name}: {issues['issues']}")
    session.call("save_circuit", {"path": str(path)})
    return len(components)


def inverting_amplifier(feedback):
    """A 1 V source into an inverting amplifier with a 1 kΩ input resistor."""
    return [
        {"kind": "analog.dcVoltage", "at": [0, 0], "rotation": 3, "value": 1, "label": "VIN"},
        {"kind": "analog.resistor", "at": [100, 0], "value": 1000, "label": "RIN"},
        {"kind": "analog.opAmp", "at": [300, 20]},
        {"kind": "analog.resistor", "at": [300, -100], "value": feedback, "label": "RF"},
        {"kind": "analog.ground", "at": [0, 200]},
        {"kind": "analog.ground", "at": [260, 200]},
        {"kind": "analog.probe", "at": [480, 20], "label": "OUT"},
    ], [
        [[0, 0], [100, 0]],
        [[180, 0], [300, 0]],
        [[240, 0], [240, -100], [300, -100]],
        [[380, 20], [480, 20]],
        [[380, -100], [420, -100], [420, 20]],
        [[300, 40], [260, 40], [260, 200]],
        [[0, 80], [0, 200]],
    ]


def main():
    session = Session()
    references, fixtures = EVALS / "references", EVALS / "fixtures"
    sizes = {}

    sizes["build-xor-from-nand"] = digital(
        session, references / "build-xor-from-nand.logicraft", ["A", "B"],
        gates(("n1", "nand", 1, "A", "B"), ("n2", "nand", 2, "A", "n1"), ("n3", "nand", 2, "n1", "B"),
              ("y", "nand", 3, "n2", "n3")), {"Y": "y"})
    sizes["build-full-adder"] = digital(
        session, references / "build-full-adder.logicraft", ["A", "B", "CIN"],
        gates(("p", "xor", 1, "A", "B"), ("g", "and", 1, "A", "B"), ("s", "xor", 2, "p", "CIN"),
              ("t", "and", 2, "p", "CIN"), ("c", "or", 3, "g", "t")), {"SUM": "s", "COUT": "c"})
    sizes["build-multiplier"] = digital(
        session, references / "build-multiplier.logicraft", ["A1", "A0", "B1", "B0"],
        gates(("p0", "and", 1, "A0", "B0"), ("a", "and", 1, "A1", "B0"), ("b", "and", 1, "A0", "B1"),
              ("c", "and", 1, "A1", "B1"), ("p1", "xor", 2, "a", "b"), ("k", "and", 2, "a", "b"),
              ("p2", "xor", 3, "c", "k"), ("p3", "and", 3, "c", "k")),
        {"P3": "p3", "P2": "p2", "P1": "p1", "P0": "p0"})
    sizes["build-counter"] = digital(
        session, references / "build-counter.logicraft", [],
        [("q0", "dff", 2, {"D": "q0_n", "Clock": "CLK"}), ("q1", "dff", 2, {"D": "d1", "Clock": "CLK"}),
         ("q2", "dff", 2, {"D": "d2", "Clock": "CLK"}), ("d1", "xor", 1, {0: "q1", 1: "q0"}),
         ("k", "and", 0, {0: "q1", 1: "q0"}), ("d2", "xor", 1, {0: "q2", 1: "k"})],
        {"Q2": "q2", "Q1": "q1", "Q0": "q0"}, clock="CLK")
    sizes["build-adder-subtractor"] = digital(
        session, references / "build-adder-subtractor.logicraft", *adder_subtractor())
    shutil.copy(references / "build-adder-subtractor.logicraft", references / "fix-adder-subtractor.logicraft")
    sizes["fix-adder-subtractor"] = digital(
        session, fixtures / "faulty-adder-subtractor.logicraft", *adder_subtractor(faulty=True))
    # A four-bit shift register fed by the XNOR of its two last stages.
    sizes["analyse-shift-register"] = digital(
        session, fixtures / "shift-register.logicraft", [],
        [("f", "xnor", 0, {0: "q3", 1: "q2"}), ("q0", "dff", 1, {"D": "f", "Clock": "CLK"}),
         ("q1", "dff", 2, {"D": "q0", "Clock": "CLK"}), ("q2", "dff", 3, {"D": "q1", "Clock": "CLK"}),
         ("q3", "dff", 4, {"D": "q2", "Clock": "CLK"})],
        {"Q3": "q3", "Q2": "q2", "Q1": "q1", "Q0": "q0"}, clock="CLK")

    sizes["build-inverting-amplifier"] = analog(
        session, references / "build-inverting-amplifier.logicraft", *inverting_amplifier(4700))
    shutil.copy(references / "build-inverting-amplifier.logicraft", references / "fix-inverting-amplifier.logicraft")
    sizes["fix-inverting-amplifier"] = analog(
        session, fixtures / "wrong-gain-amplifier.logicraft", *inverting_amplifier(47000))
    # Bridge rectifier, smoothing capacitor, series resistor, Zener and load.
    sizes["build-regulated-supply"] = analog(session, references / "build-regulated-supply.logicraft", [
        {"kind": "analog.acVoltage", "at": [0, 0], "rotation": 1, "value": 12, "frequency": 50},
        {"kind": "analog.diode", "at": [200, -200]},
        {"kind": "analog.diode", "at": [200, -100]},
        {"kind": "analog.diode", "at": [200, 100]},
        {"kind": "analog.diode", "at": [200, 200]},
        {"kind": "analog.capacitor", "at": [500, -100], "rotation": 1, "value": 470},
        {"kind": "analog.resistor", "at": [600, -200], "value": 220},
        {"kind": "analog.zener", "at": [800, -100], "rotation": 1, "value": 5.6},
        {"kind": "analog.resistor", "at": [900, -100], "rotation": 1, "value": 1000},
        {"kind": "analog.ground", "at": [500, 300]},
        {"kind": "analog.probe", "at": [1000, -200], "label": "OUT"},
    ], [
        # The source's two ends: each feeds one diode toward the positive
        # rail and is fed by one diode from the negative rail.
        [[0, 0], [100, 0], [100, -200], [200, -200]],
        [[100, 0], [100, 100]],
        [[100, 100], [140, 100], [140, 140], [320, 140], [320, 100], [280, 100]],
        [[0, -80], [60, -80], [60, -100], [200, -100]],
        [[60, -80], [60, 200]],
        [[60, 200], [160, 200], [160, 240], [360, 240], [360, 200], [280, 200]],
        # Positive rail.
        [[280, -200], [600, -200]],
        [[280, -100], [400, -100], [400, -200]],
        [[500, -180], [500, -200]],
        # Regulated node.
        [[680, -200], [1000, -200]],
        [[800, -180], [800, -200]],
        [[900, -180], [900, -200]],
        # Negative rail and ground.
        [[200, 100], [180, 100], [180, 300], [500, 300]],
        [[200, 200], [200, 300]],
        [[500, -100], [500, 300]],
        [[800, -100], [800, 300], [500, 300]],
        [[900, -100], [900, 300], [800, 300]],
    ])
    sizes["analyse-resistor-network"] = analog(session, fixtures / "resistor-network.logicraft", [
        {"kind": "analog.dcVoltage", "at": [0, 0], "rotation": 3, "value": 12, "label": "V1"},
        {"kind": "analog.resistor", "at": [100, 0], "value": 1000, "label": "R1"},
        {"kind": "analog.resistor", "at": [300, 20], "rotation": 3, "value": 2200, "label": "R2"},
        {"kind": "analog.resistor", "at": [400, 0], "value": 3300, "label": "R3"},
        {"kind": "analog.resistor", "at": [600, 20], "rotation": 3, "value": 4700, "label": "R4"},
        {"kind": "analog.resistor", "at": [700, 0], "value": 1000, "label": "R5"},
        {"kind": "analog.resistor", "at": [900, 20], "rotation": 3, "value": 10000, "label": "R6"},
        {"kind": "analog.ground", "at": [0, 200]},
    ], [
        [[0, 0], [100, 0]],
        [[180, 0], [400, 0]],
        [[300, 0], [300, 20]],
        [[480, 0], [700, 0]],
        [[600, 0], [600, 20]],
        [[780, 0], [900, 0], [900, 20]],
        [[0, 80], [0, 200]],
        [[300, 100], [300, 200], [0, 200]],
        [[600, 100], [600, 200], [300, 200]],
        [[900, 100], [900, 200], [600, 200]],
    ])
    shutil.copy(ROOT / "crates/logicraft-formats/examples/analog/ceamp.logicraft", fixtures / "common-emitter.logicraft")
    sizes["analyse-common-emitter"] = 13

    print(json.dumps(sizes, indent=1))
    print("shift register:", probe("clocked", fixtures / "shift-register.logicraft", "CLK", 9, "Q3", "Q2", "Q1", "Q0"))
    print("counter:", probe("clocked", references / "build-counter.logicraft", "CLK", 9, "Q2", "Q1", "Q0"))
    print("amplifier:", [(p["label"], p.get("reading")) for p in probe("analog", references / "build-inverting-amplifier.logicraft", 2000)["parts"]])
    print("wrong amplifier:", [(p["label"], p.get("reading")) for p in probe("analog", fixtures / "wrong-gain-amplifier.logicraft", 2000)["parts"]])
    print("supply:", probe("window", references / "build-regulated-supply.logicraft", "OUT", 0.2, 0.4))
    print("network:", [(p["label"], [round(pin["voltage"], 4) for pin in p["pins"]]) for p in probe("analog", fixtures / "resistor-network.logicraft", 200)["parts"]])
    for start in (0.2, 1.0, 2.0):
        print("common emitter collector:", start, probe("window", fixtures / "common-emitter.logicraft", "420,240", start, start + 0.2))


if __name__ == "__main__":
    main()
