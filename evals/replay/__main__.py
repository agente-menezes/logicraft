"""Launch the replay companion or render a transcript to GIF."""

import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
import re
import secrets
import sys
import tempfile
import threading
import webbrowser
from pathlib import Path

from core import EVALS, ROOT, Replay, ReplayError
from gif import gif_bytes, pillow, write_gif


def trial_library(root, initial):
    root = root.resolve()
    transcripts = {path.resolve(): str(path.relative_to(root).parent)
                   for path in root.glob("*/*/*/transcript.jsonl")
                   if path.is_file() and path.resolve().is_relative_to(root)}
    selected = None
    if initial:
        path = initial.resolve()
        if path.is_dir():
            path /= "transcript.jsonl"
        if not path.is_file():
            raise ReplayError(f"No transcript at {path}.")
        transcripts.setdefault(path, str(path.parent))
        selected = path
    return sorted(transcripts.items(), key=lambda entry: entry[1], reverse=True), selected


class Companion:
    def __init__(self, binary, trials):
        self.binary = binary
        self.trials = trials
        self.replay = None
        self.selected = None
        self.generation = 0
        self.lock = threading.Lock()

    def load(self, trial, capture, clean_canvas):
        if type(trial) is not int or not 0 <= trial < len(self.trials):
            raise ReplayError("Choose a recorded trial.")
        # Open the replacement first, so a bad transcript leaves the former
        # replay and any changes in its window available.
        new = Replay(self.binary, self.trials[trial][0], window=True, capture=capture,
                     clean_canvas=clean_canvas)
        if self.replay:
            self.replay.close()
        self.replay = new
        self.selected = trial
        self.generation += 1

    def state(self):
        return {
            "trials": [label for _, label in self.trials],
            "selected": self.selected,
            "generation": self.generation,
            "replay": self.replay.state() if self.replay else None,
        }


def serve(args, binary):
    trials, initial = trial_library(args.results, args.trial)
    app = Companion(binary, trials)
    prefix = "/" + secrets.token_urlsafe(24) + "/"
    page = Path(__file__).with_name("panel.html").read_bytes()

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_):
            # The private URL is a capability. Keep it out of request logs.
            pass

        def send(self, data, content_type, status=200, **headers):
            self.send_response(status)
            self.send_header("Content-Type", content_type)
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Cache-Control", "no-store")
            self.send_header("Referrer-Policy", "no-referrer")
            self.send_header("X-Content-Type-Options", "nosniff")
            self.send_header("Content-Security-Policy", "default-src 'none'; script-src 'unsafe-inline'; "
                             "style-src 'unsafe-inline'; img-src 'self'; connect-src 'self'; "
                             "frame-ancestors 'none'; base-uri 'none'")
            for key, value in headers.items():
                self.send_header(key.replace("_", "-"), value)
            self.end_headers()
            self.wfile.write(data)

        def send_json(self, data, status=200):
            self.send(json.dumps(data).encode(), "application/json", status)

        def route(self):
            if self.headers.get("Host") != authority or not self.path.startswith(prefix):
                return None
            return self.path[len(prefix):].split("?", 1)[0]

        def do_GET(self):
            route = self.route()
            try:
                if route == "":
                    self.send(page, "text/html; charset=utf-8")
                    return
                with app.lock:
                    replay = app.replay
                    if route == "state":
                        self.send_json(app.state())
                    elif replay and route and route.startswith("call/"):
                        suffix = route.removeprefix("call/")
                        if not suffix.isdecimal() or int(suffix) >= len(replay.calls):
                            raise ReplayError("Call index is out of range.")
                        index = int(suffix)
                        reply = replay.replies[index] if index < replay.position else None
                        self.send_json({**vars(replay.calls[index]), "replay_reply": reply})
                    elif replay and route == "preview" and replay.frames:
                        self.send(replay.frames[-1].path.read_bytes(), "image/png")
                    elif replay and route == "export.gif":
                        name = re.sub(r"[^a-zA-Z0-9_.-]", "-", replay.metadata["task"])
                        self.send(gif_bytes(replay), "image/gif",
                                  Content_Disposition=f'attachment; filename="{name}.gif"')
                    else:
                        self.send_json({"error": "Page or capture unavailable."}, 404)
            except (ValueError, OSError, ReplayError) as error:
                self.send_json({"error": str(error)}, 400)

        def do_POST(self):
            if self.route() != "action" or self.headers.get("Origin") != f"http://{authority}":
                self.send_json({"error": "Open the replay panel at its local address."}, 403)
                return
            try:
                length = int(self.headers.get("Content-Length", 0))
                if not 0 < length <= 4096:
                    raise ReplayError("Invalid replay action.")
                action = json.loads(self.rfile.read(length))
                if not isinstance(action, dict):
                    raise ReplayError("Invalid replay action.")
                with app.lock:
                    if action.get("generation") != app.generation:
                        raise ReplayError("The replay changed in another tab. Refresh to continue.")
                    if action.get("type") == "load":
                        app.load(action.get("trial"), action.get("capture") is True,
                                 action.get("clean_canvas") is True)
                    elif action.get("type") == "step" and app.replay:
                        if action.get("position") != app.replay.position:
                            raise ReplayError("The replay advanced in another tab. Refresh to continue.")
                        app.replay.step()
                    elif action.get("type") == "capture" and app.replay:
                        app.replay.take_frame(manual=True)
                    else:
                        raise ReplayError("Choose a trial before advancing a replay.")
                    self.send_json(app.state())
            except (ValueError, OSError, ReplayError) as error:
                self.send_json({"error": str(error)}, 400)

    if initial:
        index = next(i for i, (path, _) in enumerate(trials) if path == initial)
        app.load(index, not args.no_capture, args.clean_canvas)
    try:
        with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
            authority = f"127.0.0.1:{server.server_port}"
            url = f"http://{authority}{prefix}"
            if args.json:
                print(json.dumps({"schema_version": 1, "url": url, "trial_count": len(trials)}), flush=True)
            else:
                print(f"Open the replay companion at {url}\nPress Ctrl-C to close it.", flush=True)
            if not args.no_browser:
                webbrowser.open(url)
            server.serve_forever()
    finally:
        with app.lock:
            if app.replay:
                app.replay.close()


def export(args, binary):
    destination = args.output.absolute()
    if destination.exists() or destination.is_symlink():
        raise ReplayError(f"{destination} already exists. Choose a new output path.")
    pillow()
    replay = Replay(binary, args.trial, window=False, capture=True, clean_canvas=args.clean_canvas)
    try:
        while replay.position < len(replay.calls) and not replay.capture_error:
            replay.step()
        if replay.capture_error:
            raise ReplayError(replay.capture_error)
        with tempfile.TemporaryDirectory(dir=destination.parent) as directory:
            temporary = Path(directory) / "replay.gif"
            frames = write_gif(replay, temporary)
            os.link(temporary, destination)
        changed = sum(outcome["diverged"] for outcome in replay.outcomes)
        result = {"schema_version": 1, "path": str(destination), "frames": frames,
                  "calls": replay.position, "changed_outcomes": changed}
        if args.json:
            print(json.dumps(result))
        else:
            print(f"Saved {destination} ({frames} frames, {replay.position} calls replayed).")
            if changed:
                print(f"{changed} tool outcomes differed from the recording.", file=sys.stderr)
        return int(changed > 0)
    finally:
        replay.close()


def find_binary(override):
    if override:
        binary = override.resolve()
    else:
        choices = [ROOT / "target" / profile / ("logic-workbench.exe" if os.name == "nt" else "logic-workbench")
                   for profile in ("release", "debug")]
        built = [path for path in choices if path.is_file()]
        binary = max(built, key=lambda path: path.stat().st_mtime) if built else choices[0]
    if not binary.is_file():
        raise ReplayError(f"Logicraft binary missing at {binary}. Build it with cargo build --release.")
    return binary


def main():
    parser = argparse.ArgumentParser(
        description="Replay Logicraft benchmark tool calls and export native-rendered GIFs.",
        epilog="Example: python3 evals/replay serve evals/results/RUN/TASK/1", allow_abbrev=False,
    )
    commands = parser.add_subparsers(dest="command")
    ui = commands.add_parser("serve", help="open the companion for live Logicraft playback",
                             allow_abbrev=False)
    ui.add_argument("trial", type=Path, nargs="?", help="trial folder or transcript to select at startup")
    ui.add_argument("--results", type=Path, default=EVALS / "results",
                    help="folder to discover runs in (default: evals/results)")
    ui.add_argument("--no-browser", action="store_true", help="print the local URL without opening a browser")
    ui.add_argument("--no-capture", action="store_true", help="start the selected trial without GIF capture")
    gif = commands.add_parser("gif", help="replay in the background and save a new GIF",
                              description="Replay using Logicraft's offscreen renderer. A graphics adapter and "
                                          "Pillow are required. An existing output is preserved. "
                                          "Exit status 1 indicates a failed export or changed tool outcomes.",
                              allow_abbrev=False)
    gif.add_argument("trial", type=Path, help="trial folder or transcript.jsonl")
    gif.add_argument("-o", "--output", type=Path, required=True, help="new GIF file")
    for command in (ui, gif):
        command.add_argument("--logicraft", type=Path, help="path to the Logicraft executable")
        command.add_argument("--clean-canvas", action="store_true",
                             help="hide side panels, minimap and automatic symbol labels when supported")
        command.add_argument("--json", action="store_true", help="emit one versioned result object")
    args = parser.parse_args()
    if not args.command:
        parser.print_help()
        return 0
    try:
        binary = find_binary(args.logicraft)
        if args.command == "serve":
            serve(args, binary)
            return 0
        return export(args, binary)
    except (OSError, ValueError, ReplayError) as error:
        print(f"Replay: {error}", file=sys.stderr)
        return 1
    except KeyboardInterrupt:
        return 130


if __name__ == "__main__":
    sys.exit(main())
