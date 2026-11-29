"""Read Logicraft eval transcripts and play them through either MCP transport."""

import copy
import json
import os
import queue
import re
import secrets
import shutil
import subprocess
import tempfile
import threading
import time
from dataclasses import dataclass
from http.client import HTTPConnection
from pathlib import Path, PureWindowsPath


EVALS = Path(__file__).resolve().parents[1]
ROOT = EVALS.parent
PREFIX = "mcp__logicraft__"
TIMEOUT = 125
WIDTH, HEIGHT = 960, 720


class ReplayError(Exception):
    """An input, transport or capture failure with a message for the operator."""


@dataclass
class Call:
    name: str
    arguments: dict
    recorded: str = "unrecorded"
    recorded_reply: str = ""


@dataclass
class Frame:
    path: Path
    position: int


def read_jsonl(path):
    with path.open(encoding="utf-8") as stream:
        for number, line in enumerate(stream, 1):
            if not line.strip():
                continue
            try:
                event = json.loads(line)
                if not isinstance(event, dict):
                    raise ValueError("Expected an event object.")
            except ValueError as error:
                raise ReplayError(f"{path}:{number}: {error}") from error
            yield event


def read_trial(path):
    path = path.resolve()
    if path.is_dir():
        path /= "transcript.jsonl"
    calls, pending, model = [], {}, None
    for event in read_jsonl(path):
        if event.get("type") == "system" and event.get("subtype") == "init":
            model = event.get("model")
        message = event.get("message")
        if not isinstance(message, dict):
            continue
        blocks = message.get("content")
        if not isinstance(blocks, list):
            continue
        for block in blocks:
            if not isinstance(block, dict):
                continue
            name = block.get("name")
            if (event.get("type") == "assistant" and block.get("type") == "tool_use"
                    and isinstance(name, str) and name.startswith(PREFIX)):
                arguments = block.get("input")
                if not isinstance(arguments, dict) or not isinstance(block.get("id"), str):
                    raise ReplayError(f"{path}: Invalid arguments for {name}.")
                call = Call(name.removeprefix(PREFIX), arguments)
                calls.append(call)
                pending[block["id"]] = call
            elif event.get("type") == "user" and block.get("type") == "tool_result":
                call = pending.pop(block.get("tool_use_id"), None)
                if call:
                    call.recorded = "error" if block.get("is_error") else "ok"
                    call.recorded_reply = content_text(block.get("content"))
    if not calls:
        raise ReplayError(f"No recorded Logicraft MCP calls in {path}.")
    meta = path.with_name("result.json")
    result = json.loads(meta.read_text()) if meta.is_file() else {}
    task_id = result.get("task", path.parent.parent.name)
    task_path = EVALS / "tasks" / f"{Path(task_id).name}.json"
    task = json.loads(task_path.read_text()) if task_path.is_file() else {}
    return path, calls, {
        "task": task_id,
        "title": task_id.replace("-", " ").capitalize(),
        "model": model,
        "domain": task.get("domain") or result.get("domain"),
        "tier": task.get("tier") or result.get("tier"),
        "passed": result.get("passed"),
    }


def read_lines(stream, destination):
    for line in stream:
        destination.put(line.rstrip("\r\n"))
    destination.put(None)


class Logicraft:
    """Own one app process and one serial MCP session."""

    def __init__(self, binary, *, window):
        self.window = window
        self.sequence = 0
        self.session = None
        self.protocol = "2025-06-18"
        self.closed = False
        self.lines = queue.Queue()
        self.log_dir = tempfile.TemporaryDirectory(prefix="logicraft-mcp-")
        self.log_path = Path(self.log_dir.name) / "logicraft.log"
        self.token = secrets.token_urlsafe(24) if window else None
        command = [str(binary), "--mcp-http=127.0.0.1:0" if window else "--mcp"]
        env = dict(os.environ, LOGICRAFT_MCP_TOKEN=self.token) if window else None
        try:
            with self.log_path.open("wb") as log:
                self.process = subprocess.Popen(
                    command, stdin=subprocess.DEVNULL if window else subprocess.PIPE,
                    stdout=subprocess.DEVNULL if window else subprocess.PIPE,
                    stderr=log, env=env, text=True, encoding="utf-8",
                    start_new_session=True,
                )
        except OSError:
            self.log_dir.cleanup()
            raise
        try:
            if window:
                self.port = self.wait_for_endpoint()
            else:
                threading.Thread(target=read_lines, args=(self.process.stdout, self.lines),
                                 daemon=True).start()
            hello = self.request("initialize", {
                "protocolVersion": self.protocol, "capabilities": {},
                "clientInfo": {"name": "Logicraft Benchmark Replay", "version": "1"},
            })
            self.protocol = hello["protocolVersion"]
            self.request("notifications/initialized", {}, notification=True)
        except BaseException:
            self.close()
            raise

    def wait_for_endpoint(self):
        deadline = time.monotonic() + 15
        pattern = re.compile(r"Logicraft MCP endpoint: http://127\.0\.0\.1:(\d+)/mcp")
        data = ""
        while time.monotonic() < deadline:
            with self.log_path.open(encoding="utf-8", errors="replace") as log:
                data = log.read(65536)
            match = pattern.search(data)
            if match:
                return int(match.group(1))
            if self.process.poll() is not None:
                break
            time.sleep(0.04)
        raise ReplayError(f"Logicraft could not open its window. {data.strip()[-500:]}")

    def request(self, method, params, *, notification=False):
        if self.closed:
            raise ReplayError("The Logicraft session is closed. Restart the replay.")
        self.sequence += 1
        message = {"jsonrpc": "2.0", "method": method, "params": params}
        if not notification:
            message["id"] = self.sequence
        payload = json.dumps(message)
        try:
            if self.window:
                body = self.post(payload)
            else:
                self.process.stdin.write(payload + "\n")
                self.process.stdin.flush()
                body = None if notification else self.lines.get(timeout=TIMEOUT)
            if body is None and notification:
                return None
            reply = json.loads(body or "")
            if reply.get("id") != self.sequence:
                raise ReplayError("Logicraft returned an unexpected response.")
            if "error" in reply:
                raise ReplayError(reply["error"].get("message", "MCP request failed."))
            return reply["result"]
        except (OSError, queue.Empty, ValueError) as error:
            raise ReplayError(f"Lost contact with Logicraft during {method}. Restart the replay.") from error

    def post(self, payload):
        headers = {
            "Content-Type": "application/json",
            "Accept": "application/json, text/event-stream",
            "Authorization": f"Bearer {self.token}",
            "MCP-Protocol-Version": self.protocol,
        }
        if self.session:
            headers["Mcp-Session-Id"] = self.session
        connection = HTTPConnection("127.0.0.1", self.port, timeout=TIMEOUT)
        try:
            connection.request("POST", "/mcp", payload, headers)
            response = connection.getresponse()
            self.session = response.getheader("Mcp-Session-Id", self.session)
            body = response.read()
            if response.status == 202:
                return None
            if response.status != 200:
                raise ReplayError(f"Logicraft MCP returned HTTP {response.status}. Restart the replay.")
            return body
        finally:
            connection.close()

    def call(self, name, arguments):
        return self.request("tools/call", {"name": name, "arguments": arguments})

    def close(self):
        if self.closed:
            return
        self.closed = True
        if self.process.poll() is None:
            if self.window:
                self.process.terminate()
            else:
                self.process.stdin.close()
            try:
                self.process.wait(timeout=2)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()
        for stream in (self.process.stdin, self.process.stdout):
            if stream and not stream.closed:
                stream.close()
        self.log_dir.cleanup()


class TrialFiles:
    """Give recorded paths replay-local destinations and seed inputs on demand."""

    def __init__(self, trial, scratch):
        self.trial = trial.resolve()
        self.scratch = scratch
        self.mapped = {}
        self.outputs = set()
        self.active = None

    def relative(self, recorded):
        path = (PureWindowsPath(recorded) if re.match(r"^(?:[a-zA-Z]:[\\/]|\\\\)", recorded)
                else Path(recorded))
        parts = path.parts
        if not parts or ".." in parts:
            raise ReplayError("A recorded path is empty or contains '..'.")
        suffix = self.trial.parts[-3:]
        for index in range(len(parts) - 3):
            if parts[index:index + 3] == suffix:
                return Path(*parts[index + 3:])
        if not path.is_absolute() and not path.anchor:
            return Path(*parts)
        return Path(parts[-1])

    def local(self, recorded, *, output=False, save=False):
        if not isinstance(recorded, str) or not recorded:
            raise ReplayError("Expected a nonempty recorded file path.")
        relative = self.relative(recorded)
        if relative == Path("."):
            raise ReplayError("Expected a recorded file path, not a directory.")
        if save and not relative.suffix:
            relative = relative.with_suffix(".logicraft")
        target = self.mapped.setdefault(recorded, self.scratch / relative)
        if output:
            target.parent.mkdir(parents=True, exist_ok=True)
            self.outputs.add(target)
        elif target not in self.outputs and not target.exists():
            source = (self.trial / relative).resolve()
            if not source.is_relative_to(self.trial) or not source.is_file():
                raise ReplayError(f"The trial is missing the recorded input {relative}.")
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, target)
        return str(target)

    def arguments(self, call):
        args = copy.deepcopy(call.arguments)
        name = call.name
        if name == "save_circuit" and args.get("path") is None and self.active:
            args["path"] = self.active
            return args
        elif name == "save_circuit" and args.get("path") is None:
            # Preserve the app's unsaved-document error without risking a file
            # opened manually in the live window.
            raise ReplayError("The replay has no active file to save without a path.")
        if args.get("path") is not None and name in {
            "open_circuit", "save_circuit", "scope_read", "screenshot",
        }:
            args["path"] = self.local(args["path"], output=name != "open_circuit",
                                      save=name == "save_circuit")
        if name == "memory_write" and args.get("file") is not None:
            args["file"] = self.local(args["file"])
        if name == "add_components" and isinstance(args.get("components"), list):
            for component in args["components"]:
                if isinstance(component, dict) and component.get("file") is not None:
                    component["file"] = self.local(component["file"])
        return args

    def applied(self, name, args, reply):
        if name in {"new_circuit", "open_example"}:
            self.active = None
        elif name == "save_circuit":
            self.active = args.get("path")
        elif name == "open_circuit":
            self.active = None
            for block in reply.get("content", []):
                if block.get("type") == "text":
                    payload = json.loads(block["text"])
                    if payload.get("format") == "Logicraft":
                        self.active = args.get("path")
                    break


def content_text(content):
    if isinstance(content, str):
        text = content
    elif isinstance(content, list):
        text = "\n".join(block["text"] for block in content
                         if isinstance(block, dict) and isinstance(block.get("text"), str))
    else:
        text = ""
    return text if len(text) <= 1600 else text[:1600] + "…"


def result_text(reply):
    return content_text(reply.get("content"))


class Replay:
    def __init__(self, binary, trial, *, window, capture, clean_canvas=False):
        path, self.calls, self.metadata = read_trial(trial)
        self.temp = tempfile.TemporaryDirectory(prefix="logicraft-replay-")
        self.workspace = Path(self.temp.name)
        self.files = TrialFiles(path.parent, self.workspace / "files")
        self.capture = capture
        self.clean_canvas = clean_canvas
        self.frames = []
        self.outcomes = []
        self.replies = []
        self.paused = False
        self.capture_error = None
        self.client = None
        try:
            self.client = Logicraft(binary, window=window)
            if clean_canvas:
                definitions = self.client.request("tools/list", {})["tools"]
                view = next(tool for tool in definitions if tool["name"] == "set_view")
                properties = view["inputSchema"].get("properties", {})
                args = {"panels": {"library": False, "inspector": False, "map": False}}
                if "show_symbol_labels" in properties:
                    args["show_symbol_labels"] = False
                reply = self.client.call("set_view", args)
                if reply.get("isError"):
                    raise ReplayError(result_text(reply))
            self.take_frame()
        except BaseException:
            self.close()
            raise

    @property
    def position(self):
        return len(self.outcomes)

    def close(self):
        if self.client:
            self.client.close()
        self.temp.cleanup()

    def step(self):
        if self.paused:
            raise ReplayError("The last request may already have run. Restart to replay it.")
        if self.position >= len(self.calls):
            return
        call = self.calls[self.position]
        try:
            args = self.files.arguments(call)
        except ReplayError as error:
            reply = {"isError": True, "content": [{"type": "text", "text": str(error)}]}
        else:
            try:
                reply = self.client.call(call.name, args)
            except (OSError, ReplayError):
                self.paused = True
                raise
            if not reply.get("isError"):
                self.files.applied(call.name, args, reply)
        actual = "error" if reply.get("isError") else "ok"
        self.replies.append(result_text(reply))
        self.outcomes.append({
            "actual": actual,
            "message": self.replies[-1] if actual == "error" else "",
            "diverged": call.recorded not in {"unrecorded", actual},
        })
        self.take_frame()

    def take_frame(self, *, manual=False):
        if not manual and (not self.capture or self.capture_error):
            return
        filename = self.workspace / f"frame-{len(self.frames):05}.png"
        # Don't mistake a partially written file from a failed capture for a new frame.
        filename.unlink(missing_ok=True)
        try:
            reply = self.client.call("screenshot", {
                "path": str(filename), "width": WIDTH, "height": HEIGHT, "scale": 1, "fit": True,
            })
            if reply.get("isError") or not filename.is_file():
                raise ReplayError(result_text(reply) or "Logicraft did not write a screenshot.")
        except ReplayError as error:
            self.capture_error = str(error)
        else:
            self.capture_error = None
            self.frames.append(Frame(filename, self.position))

    def state(self):
        return {
            "metadata": self.metadata,
            "position": self.position,
            "total": len(self.calls),
            "calls": [{"name": c.name, "recorded": c.recorded} for c in self.calls],
            "outcomes": self.outcomes,
            "capture_error": self.capture_error,
            "capture": self.capture,
            "clean_canvas": self.clean_canvas,
            "frames": len(self.frames),
            "interrupted": self.paused,
        }
