#!/usr/bin/env python3
"""Runs agent evaluations of the Logicraft MCP server.

Each task starts a headless `claude` session whose only tools are the
Logicraft MCP tools, then grades the saved circuit or the final answer with
`logicraft-probe`, which reads the file with the simulation crates and not
through the editor.

    python3 evals/run.py --self-check          # grade the references, no agent
    python3 evals/run.py                       # every task, one trial each
    python3 evals/run.py build-counter --trials 3 --model opus
"""

import argparse
import collections
import datetime
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
EVALS = ROOT / "evals"
SERVER = ROOT / "target" / "debug" / "logic-workbench"
PROBE = ROOT / "target" / "debug" / "logicraft-probe"
OUTPUT_NAME = "result.logicraft"
# Variables that would make `claude` bill an API account instead of using
# the login of the command line.
API_VARIABLES = ("ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN")


def probe(*arguments):
    """Facts from logicraft-probe, or {"error": ...}."""
    done = subprocess.run([PROBE, *map(str, arguments)], capture_output=True, text=True)
    try:
        return json.loads(done.stdout)
    except json.JSONDecodeError:
        return {"error": (done.stderr or done.stdout or "no output").strip()}


def find(names, wanted):
    """Positions of `wanted` labels in `names`, compared without case."""
    lowered = [name.strip().lower() for name in names]
    return [lowered.index(name.lower()) if name.lower() in lowered else None for name in wanted]


def check_truth_table(check, context):
    facts = probe("truth", context["file"])
    if "error" in facts:
        return facts["error"]
    inputs = find(facts["inputs"], check["inputs"])
    outputs = find(facts["outputs"], check["outputs"])
    if None in inputs or None in outputs:
        return f"expected inputs {check['inputs']} and outputs {check['outputs']}, found {facts['inputs']} and {facts['outputs']}"
    if len(facts["inputs"]) != len(inputs):
        return f"extra inputs: {facts['inputs']}"
    if len(facts["rows"]) != 2 ** len(inputs):
        return f"{len(facts['rows'])} rows for {len(inputs)} inputs"
    for row_inputs, row_outputs in facts["rows"]:
        values = {name: row_inputs[at] for name, at in zip(check["inputs"], inputs)}
        expected = list(eval(check["function"], {"__builtins__": {}, "int": int}, values))
        actual = [row_outputs[at] for at in outputs]
        if actual != expected:
            return f"for {values} expected {expected}, got {actual}"
    return None


def check_only_kinds(check, context):
    facts = probe("summary", context["file"])
    if "error" in facts:
        return facts["error"]
    extra = sorted(set(facts["kinds"]) - set(check["allowed"]))
    return f"uses {extra}, allowed are {check['allowed']}" if extra else None


def check_clocked(check, context):
    facts = probe("clocked", context["file"], check["clock"], check["edges"], *check["watch"])
    if "error" in facts:
        return facts["error"]
    rows = facts["after_rising_edges"]
    if not all(isinstance(bit, int) for row in rows for bit in row):
        return f"undefined values after clock edges: {rows}"
    # Several watched labels are the bits of one number, high bit first.
    values = [row[0] if len(row) == 1 else int("".join(map(str, row)), 2) for row in rows]
    modulus = check["modulus"]
    steps = [(b - a) % modulus for a, b in zip(values, values[1:])]
    if any(value >= modulus for value in values) or steps != [1] * len(steps):
        return f"expected a count modulo {modulus}, got {values}"
    return None


def check_analog_reading(check, context):
    facts = probe("analog", context["file"], check["steps"])
    if facts.get("error"):
        return facts["error"]
    parts = [part for part in facts["parts"] if part["label"].lower() == check["label"].lower()]
    if len(parts) != 1:
        return f"expected one part labelled {check['label']}, found {len(parts)}"
    reading = parts[0].get("reading") or {}
    value = reading.get("value")
    if value is None:
        voltages = [pin["voltage"] for pin in parts[0]["pins"] if pin["voltage"] is not None]
        value = voltages[0] if voltages else None
    if value is None:
        return f"{check['label']} has no reading"
    if abs(value - check["value"]) > check["tolerance"] * abs(check["value"]):
        return f"{check['label']} reads {value:.4g}, expected {check['value']} ± {check['tolerance']:.0%}"
    return None


def check_analog_window(check, context):
    facts = probe("window", context["file"], check["target"], check["start"], check["end"])
    if "error" in facts:
        return facts["error"]
    if facts["min"] < check["min"] or facts["max"] > check["max"]:
        return f"{check['target']} ranges from {facts['min']:.3g} to {facts['max']:.3g}, allowed is {check['min']} to {check['max']}"
    if facts["peak_to_peak"] > check["ripple"]:
        return f"{check['target']} has {facts['peak_to_peak']:.3g} of ripple, allowed is {check['ripple']}"
    return None


def check_has_kinds(check, context):
    facts = probe("summary", context["file"])
    if "error" in facts:
        return facts["error"]
    for kinds, count in check["kinds"].items():
        found = sum(facts["kinds"].get(kind, 0) for kind in kinds.split("|"))
        if found < count:
            return f"needs {count} of {kinds}, has {found}"
    return None


def check_size(check, context):
    facts = probe("summary", context["file"])
    if "error" in facts:
        return facts["error"]
    if facts["components"] > check["max"]:
        return f"{facts['components']} components, at most {check['max']} allowed"
    return None


def answer(context):
    """The last ANSWER line: its words, without markup, separated by spaces."""
    found = re.findall(r"ANSWER:[ \t]*([^\n]*)", context["reply"] or "")
    if not found:
        return None
    words = re.sub(r"[`*$,;]|0x", " ", found[-1]).split()
    return " ".join(word.strip(".") for word in words) or None


def check_answer_number(check, context):
    given = answer(context)
    number = re.match(r"-?\d+(\.\d+)?([eE]-?\d+)?", given or "")
    value = float(number.group()) if number else None
    if value is None:
        return f"no numeric ANSWER line (got {given!r})"
    if abs(value - check["value"]) > check["tolerance"] * abs(check["value"]):
        return f"answered {value:g}, expected {check['value']:g} ± {check['tolerance']:.0%}"
    return None


def check_answer_text(check, context):
    given = (answer(context) or "").lower()
    return None if given == check["value"].lower() else f"answered {given!r}, expected {check['value']!r}"


CHECKS = {
    "truth_table": check_truth_table,
    "only_kinds": check_only_kinds,
    "clocked": check_clocked,
    "analog_reading": check_analog_reading,
    "analog_window": check_analog_window,
    "has_kinds": check_has_kinds,
    "size": check_size,
    "answer_number": check_answer_number,
    "answer_text": check_answer_text,
}
FILE_CHECKS = {"truth_table", "only_kinds", "clocked", "analog_reading", "analog_window", "has_kinds", "size"}


def grade(task, file, reply):
    """Reasons the result fails; empty when it passes."""
    failures = []
    for check in task["checks"]:
        if check["check"] in FILE_CHECKS and not pathlib.Path(file).is_file():
            failures.append("no circuit was saved to the requested path")
            break
        failure = CHECKS[check["check"]](check, {"file": file, "reply": reply})
        if failure:
            failures.append(f"{check['check']}: {failure}")
    return failures


ACTIVITIES = ("build", "analyse", "repair")
DOMAINS = ("digital", "analog")
TIERS = (1, 2, 3)


def load_tasks(options):
    tasks = [json.loads(path.read_text()) for path in sorted((EVALS / "tasks").glob("*.json"))]
    if options.tasks:
        unknown = set(options.tasks) - {task["id"] for task in tasks}
        if unknown:
            sys.exit(f"unknown tasks: {', '.join(sorted(unknown))}")
        tasks = [task for task in tasks if task["id"] in options.tasks]
    for field in ("domain", "activity", "tier"):
        wanted = getattr(options, field)
        if wanted:
            tasks = [task for task in tasks if task[field] in wanted]
    order = lambda task: (DOMAINS.index(task["domain"]), ACTIVITIES.index(task["activity"]), task["tier"], task["id"])
    return sorted(tasks, key=order)


def self_check(tasks):
    """Grades each task's reference, which has to pass, and its fixture or a
    wrong answer, which has to fail. Starts no agent."""
    wrong = 0
    for task in tasks:
        reference = EVALS / "references" / f"{task['id']}.logicraft"
        reply = task.get("reference_answer")
        passes = grade(task, reference, f"ANSWER: {reply}" if reply else None)
        fixture = EVALS / "fixtures" / task.get("fixture", "missing")
        rejects = grade(task, fixture, "ANSWER: 0" if reply else None)
        ok = not passes and bool(rejects)
        wrong += not ok
        print(f"{'ok  ' if ok else 'FAIL'} {task['id']}")
        if passes:
            print(f"     the reference fails: {passes}")
        if not rejects:
            print("     the unsolved input passes")
    return wrong


def run_trial(task, folder, options):
    folder.mkdir(parents=True)
    out = folder / OUTPUT_NAME
    prompt = task["prompt"].replace("{out}", str(out))
    if "fixture" in task:
        fixture = folder / task["fixture"]
        shutil.copy(EVALS / "fixtures" / task["fixture"], fixture)
        prompt = prompt.replace("{fixture}", str(fixture))
    config = folder / "mcp.json"
    config.write_text(json.dumps({"mcpServers": {"logicraft": {"command": str(SERVER), "args": ["--mcp"]}}}))
    command = [
        "claude", "-p", prompt,
        "--mcp-config", str(config), "--strict-mcp-config",
        "--tools", "", "--allowedTools", "mcp__logicraft",
        "--setting-sources", "project", "--no-session-persistence",
        "--output-format", "stream-json", "--verbose",
        "--model", options.model, "--max-budget-usd", str(options.budget),
    ]
    environment = {name: value for name, value in os.environ.items() if name not in API_VARIABLES}
    transcript = folder / "transcript.jsonl"
    with transcript.open("w") as output:
        try:
            subprocess.run(command, cwd=folder, env=environment, stdin=subprocess.DEVNULL,
                           stdout=output, stderr=subprocess.DEVNULL, timeout=options.timeout)
            timed_out = False
        except subprocess.TimeoutExpired:
            timed_out = True
    record = read_transcript(transcript)
    record.update(task=task["id"], domain=task["domain"], activity=task["activity"], tier=task["tier"],
                  size=task["size"], timed_out=timed_out)
    record["failures"] = grade(task, out, record["reply"])
    if timed_out:
        record["failures"].append(f"no result within {options.timeout} s")
    record["passed"] = not record["failures"]
    (folder / "result.json").write_text(json.dumps(record, indent=2) + "\n")
    return record


def regrade(folder, tasks):
    """Grades the saved results of an earlier run again, without an agent."""
    by_id = {task["id"]: task for task in tasks}
    records = []
    for path in sorted(folder.glob("*/*/result.json")):
        record = json.loads(path.read_text())
        task = by_id.get(record["task"])
        if task is None:
            continue
        record["failures"] = grade(task, path.parent / OUTPUT_NAME, record["reply"])
        if record.get("timed_out"):
            record["failures"].append("no result within the time limit")
        record["passed"] = not record["failures"]
        path.write_text(json.dumps(record, indent=2) + "\n")
        records.append(record)
    return records


def read_transcript(path):
    """Tool use and the final result of a stream-json transcript."""
    names = {}
    calls = collections.Counter()
    errors = []
    record = {"reply": None, "turns": None, "cost_usd": None, "seconds": None, "stop": "no result"}
    for line in path.read_text().splitlines():
        try:
            event = json.loads(line)
        except json.JSONDecodeError:
            continue
        content = event.get("message", {}).get("content")
        blocks = [block for block in content if isinstance(block, dict)] if isinstance(content, list) else []
        if event.get("type") == "assistant":
            for block in blocks:
                if block.get("type") == "tool_use":
                    tool = block["name"].removeprefix("mcp__logicraft__")
                    names[block["id"]] = tool
                    calls[tool] += 1
        elif event.get("type") == "user":
            for block in blocks:
                if block.get("type") == "tool_result" and block.get("is_error"):
                    text = block.get("content")
                    if isinstance(text, list):
                        text = " ".join(part.get("text", "") for part in text if isinstance(part, dict))
                    errors.append({"tool": names.get(block.get("tool_use_id"), "?"), "message": str(text)[:300]})
        elif event.get("type") == "result":
            if event.get("api_key_source") not in (None, "none"):
                record["api_key_source"] = event["api_key_source"]
            record.update(
                reply=event.get("result"), turns=event.get("num_turns"), cost_usd=event.get("total_cost_usd"),
                seconds=round(event.get("duration_ms", 0) / 1000), stop=event.get("subtype"),
            )
    record["tool_calls"] = dict(calls)
    record["tool_errors"] = errors
    return record


def report(records, folder):
    by_task = collections.defaultdict(list)
    for record in records:
        by_task[record["task"]].append(record)
    rate = lambda trials: f"{sum(trial['passed'] for trial in trials)}/{len(trials)}" if trials else "–"
    lines = ["Trials passed, by tier:", "", "| Domain | Activity | Tier 1 | Tier 2 | Tier 3 |", "| --- | --- | ---: | ---: | ---: |"]
    for domain in DOMAINS:
        for activity in ACTIVITIES:
            cells = [[r for r in records if (r["domain"], r["activity"], r["tier"]) == (domain, activity, tier)] for tier in TIERS]
            if any(cells):
                lines.append(f"| {domain} | {activity} | " + " | ".join(map(rate, cells)) + " |")
    lines.append("| all | all | " + " | ".join(rate([r for r in records if r["tier"] == tier]) for tier in TIERS) + " |")
    lines += ["", "| Task | Tier | Size | Passed | Tool calls | Tool errors | Turns | Seconds | Estimated cost |",
              "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |"]
    mean = lambda values: sum(values) / len(values) if values else 0
    for task, trials in by_task.items():
        lines.append("| {} | {} | {} | {}/{} | {:.0f} | {:.1f} | {:.0f} | {:.0f} | ${:.2f} |".format(
            task, trials[0]["tier"], trials[0]["size"], sum(trial["passed"] for trial in trials), len(trials),
            mean([sum(trial["tool_calls"].values()) for trial in trials]),
            mean([len(trial["tool_errors"]) for trial in trials]),
            mean([trial["turns"] or 0 for trial in trials]),
            mean([trial["seconds"] or 0 for trial in trials]),
            mean([trial["cost_usd"] or 0 for trial in trials])))
    passed = sum(record["passed"] for record in records)
    lines += ["", f"Passed {passed} of {len(records)} trials. Estimated cost ${sum(r['cost_usd'] or 0 for r in records):.2f} at API prices."]
    failed = [record for record in records if not record["passed"]]
    if failed:
        lines += ["", "Failures:"] + [f"- {record['task']}: {'; '.join(record['failures'])} (stop: {record['stop']})" for record in failed]
    errors = collections.Counter((error["tool"], error["message"][:160]) for record in records for error in record["tool_errors"])
    if errors:
        lines += ["", "Tool errors, most frequent first:"] + [f"- {count} × `{tool}`: {message}" for (tool, message), count in errors.most_common(25)]
    text = "\n".join(lines) + "\n"
    (folder / "summary.md").write_text(text)
    (folder / "summary.json").write_text(json.dumps(records, indent=2) + "\n")
    print(text)
    print(f"Transcripts and results: {folder}")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("tasks", nargs="*", help="task ids (default: all)")
    parser.add_argument("--tier", type=int, action="append", choices=TIERS, help="only tasks of this tier (repeatable)")
    parser.add_argument("--domain", action="append", choices=DOMAINS, help="only tasks of this domain (repeatable)")
    parser.add_argument("--activity", action="append", choices=ACTIVITIES, help="only tasks of this activity (repeatable)")
    parser.add_argument("--trials", type=int, default=1, help="runs of each task (default 1)")
    parser.add_argument("--model", default="sonnet", help="model alias or id for `claude --model` (default sonnet)")
    parser.add_argument("--budget", type=float, default=2.0, help="limit per trial in estimated US dollars (default 2)")
    parser.add_argument("--timeout", type=int, default=900, help="seconds per trial (default 900)")
    parser.add_argument("--self-check", action="store_true", help="grade the references and fixtures without an agent")
    parser.add_argument("--regrade", metavar="FOLDER", help="grade the saved results of an earlier run again")
    parser.add_argument("--list", action="store_true", help="list the tasks and exit")
    parser.add_argument("--no-build", action="store_true", help="use the binaries already in target/debug")
    options = parser.parse_args()

    tasks = load_tasks(options)
    if options.list:
        for task in tasks:
            print(f"{task['domain']:8} {task['activity']:8} tier {task['tier']}  {task['size']:3} parts  {task['id']}")
        return 0
    if not options.no_build:
        subprocess.run(["cargo", "build", "--locked", "-p", "logic-workbench", "-p", "logicraft-probe"], cwd=ROOT, check=True)
    if options.self_check:
        return 1 if self_check(tasks) else 0
    if options.regrade:
        folder = pathlib.Path(options.regrade).resolve()
        records = regrade(folder, tasks)
        report(records, folder)
        return 0 if all(record["passed"] for record in records) else 1
    if shutil.which("claude") is None:
        sys.exit("the `claude` command line is not installed")

    stamp = datetime.datetime.now().strftime("%Y%m%d-%H%M%S")
    folder = EVALS / "results" / f"{stamp}-{options.model}"
    records = []
    for task in tasks:
        for trial in range(options.trials):
            record = run_trial(task, folder / task["id"] / str(trial + 1), options)
            records.append(record)
            print(f"{'pass' if record['passed'] else 'FAIL'} {task['id']} #{trial + 1}"
                  f" ({sum(record['tool_calls'].values())} calls, {len(record['tool_errors'])} tool errors)", flush=True)
    report(records, folder)
    return 0 if all(record["passed"] for record in records) else 1


if __name__ == "__main__":
    sys.exit(main())
