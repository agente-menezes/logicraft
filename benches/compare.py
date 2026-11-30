#!/usr/bin/env python3
"""Compare committed Logicraft revisions with the headless benchmark harness."""

import argparse
import json
import os
from pathlib import Path
import platform
import re
import shutil
from statistics import median
import subprocess
import sys
import tempfile


SUITES = {
    "digital": [],
    "application": [],
    "analog-speed": ["--analog-speed"],
    "analog-newton": ["--analog-newton-reduction"],
}
KERNELS = {"FullScan", "Dirty", "Planned"}
ROW = re.compile(
    r"^(\S+)\s+(\d+)\s+(\d+)\s+([\d.]+)\s+([\d.]+)\s+\[([\d.]+), ([\d.]+)\]$"
)
WORKER = re.compile(r"^(\S+)\s+(\d+) / (\d+) steps/s$")


def capture(command, cwd, **kwargs):
    return subprocess.check_output(command, cwd=cwd, text=True, **kwargs)


def build(root, folder, revision, targets, offline, isolated_targets=False):
    folder.mkdir()
    archive = folder / "source.tar"
    subprocess.run(
        ["git", "archive", "--format=tar", "-o", str(archive), revision],
        cwd=root,
        check=True,
    )
    # Fresh timestamps keep a shared Cargo cache from reusing older crate outputs.
    subprocess.run(["tar", "-xmf", str(archive), "-C", str(folder)], check=True)
    archive.unlink()
    env = os.environ.copy()
    target = folder / "target" if isolated_targets else Path(env.get("CARGO_TARGET_DIR", "target"))
    env["CARGO_TARGET_DIR"] = str((root / target).resolve())
    if "release_application" in targets:
        benchmark = "release_application"
        harness = Path(__file__).with_name(f"{benchmark}.rs").read_text()
        document_sources = [
            folder / "src/format.rs",
            folder / "crates/logicraft-formats/src/format.rs",
            folder / "crates/logicraft-formats/src/format/mod.rs",
        ]
        if not any(path.is_file() and "trait CircuitDocument" in path.read_text()
                   for path in document_sources):
            # Older revisions provide the same methods directly on Circuit.
            harness = harness.replace("use logic_workbench::format::CircuitDocument as _;\n", "")
        (folder / "benches" / f"{benchmark}.rs").write_text(harness)
        manifest = folder / "Cargo.toml"
        if f'name = "{benchmark}"' not in manifest.read_text():
            with manifest.open("a") as cargo:
                cargo.write(f'\n[[bench]]\nname = "{benchmark}"\nharness = false\n')
    command = ["cargo", "bench", "--locked", "--no-run", "--message-format=json"]
    for target in targets:
        command.extend(["--bench", target])
    if offline:
        command.append("--offline")
    executables = {}
    for line in capture(command, folder, env=env).splitlines():
        message = json.loads(line)
        name = message.get("target", {}).get("name")
        if name in targets and message.get("executable"):
            executable = folder / name
            shutil.copy2(message["executable"], executable)
            executables[name] = executable
    if set(executables) != set(targets):
        raise ValueError(f"Cargo yielded no {set(targets) - executables.keys()} benchmark for {revision}")
    return executables


def read_rows(output):
    rows = {}
    kernel = None
    for line in output.splitlines():
        if line in KERNELS:
            kernel = line
        elif match := ROW.fullmatch(line):
            name, nodes, updates, setup, time, low, high = match.groups()
            key = (kernel, name, "ns/update")
            row = {
                "nodes": int(nodes), "updates": int(updates), "setup_us": float(setup),
                "value": float(time), "min": float(low), "max": float(high),
            }
            if key in rows:
                raise ValueError(f"duplicate benchmark fixture {key}")
            rows[key] = row
        elif match := WORKER.fullmatch(line):
            name, rate, target = match.groups()
            key = (None, name, "steps/s")
            if key in rows:
                raise ValueError(f"duplicate benchmark fixture {key}")
            rows[key] = {"value": int(rate), "target": int(target)}
    if not rows:
        raise ValueError("the benchmark printed no recognized fixture rows")
    return rows


def target_for(suite):
    return "release_application" if suite == "application" else "execution"


def compare(suite, runs):
    baseline, candidate = runs
    if any(run.keys() != baseline[0].keys() for group in runs for run in group):
        raise ValueError(f"fixture sets differ for {suite}")
    for kernel, name, unit in baseline[0]:
        key = (kernel, name, unit)
        samples = [[run[key] for run in group] for group in runs]
        for field in ("nodes", "updates", "target"):
            if len({row.get(field) for group in samples for row in group}) != 1:
                raise ValueError(f"fixture {suite}/{name} changed its {field}")
        before, after = (median(row["value"] for row in group) for group in samples)
        yield {
            "suite": suite, "kernel": kernel, "fixture": name, "unit": unit,
            "baseline": before, "candidate": after,
            "change_percent": 100 * (after / before - 1) if before else None,
            "baseline_rounds": samples[0], "candidate_rounds": samples[1],
        }


def main():
    parser = argparse.ArgumentParser(
        description="Build and compare committed benchmark fixtures without editing the checkout.",
        epilog="Exit status 1 means collection failed, and 2 means invalid usage. Timing deltas "
               "are reported for review. Example: python3 benches/compare.py --suite analog-speed --json",
    )
    parser.add_argument("--baseline", default="release", help="baseline Git revision (default: release)")
    parser.add_argument("--candidate", default="HEAD", help="candidate Git revision (default: HEAD)")
    parser.add_argument("--suite", choices=SUITES, action="append", help="suite to run, repeatable (default: all)")
    parser.add_argument("--rounds", type=int, default=2, help="alternating pairs per suite (default: 2)")
    parser.add_argument("--offline", action="store_true", help="use cached Cargo dependencies")
    parser.add_argument("--isolated-targets", action="store_true", help="build each revision in its own temporary Cargo target directory")
    parser.add_argument("--json", action="store_true", help="emit revision metadata and all measurement rows as JSON")
    options = parser.parse_args()
    if options.rounds < 1:
        parser.error("--rounds must be positive")
    try:
        root = Path(capture(["git", "rev-parse", "--show-toplevel"], Path(__file__).resolve().parent).strip())
        revisions = [
            capture(["git", "rev-parse", "--verify", "--end-of-options", f"{ref}^{{commit}}"], root).strip()
            for ref in (options.baseline, options.candidate)
        ]
        suites = dict.fromkeys(options.suite or SUITES)
        targets = sorted({target_for(suite) for suite in suites})
        results = []
        with tempfile.TemporaryDirectory(prefix="logicraft-benchmark-") as directory:
            builds = []
            for label, revision in zip(("baseline", "candidate"), revisions):
                print(f"Building {label} {revision[:12]}", file=sys.stderr)
                builds.append(build(
                    root, Path(directory) / label, revision, targets, options.offline,
                    options.isolated_targets,
                ))
            for suite in suites:
                runs = [[], []]
                for index in range(options.rounds):
                    for side in (index % 2, 1 - index % 2):
                        executable = builds[side][target_for(suite)]
                        print(f"{suite}: round {index + 1}/{options.rounds}, {revisions[side][:12]}", file=sys.stderr)
                        output = capture([str(executable), *SUITES[suite]], executable.parent)
                        runs[side].append(read_rows(output))
                results.extend(compare(suite, runs))
        report = {
            "schema": 1, "baseline_revision": revisions[0], "candidate_revision": revisions[1],
            "rounds": options.rounds, "isolated_targets": options.isolated_targets,
            "host": platform.platform(),
            "rustc": capture(["rustc", "--version"], root).strip(), "fixtures": results,
        }
        if options.json:
            print(json.dumps(report, indent=2))
        else:
            print(f"{revisions[0][:12]} → {revisions[1][:12]} · {options.rounds} pair(s)")
            print(f"{'Suite / kernel / fixture':<50} {'Baseline':>12} {'Candidate':>12} {'Change':>9}  Unit")
            for row in results:
                title = "/".join(filter(None, (row["suite"], row["kernel"], row["fixture"])))
                change = row["change_percent"]
                delta = "—" if change is None else f"{change:+.1f}%"
                print(f"{title:<50} {row['baseline']:>12.1f} {row['candidate']:>12.1f} {delta:>9}  {row['unit']}")
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        if isinstance(error, subprocess.CalledProcessError) and error.output:
            print(error.output.rstrip(), file=sys.stderr)
        print(f"Performance comparison failed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
