import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from core import Call, Replay, ReplayError, TrialFiles, read_trial


class ReplayTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.trial = self.root / "run" / "build-counter" / "1"
        self.trial.mkdir(parents=True)
        self.scratch = self.root / "scratch"

    def transcript(self, events):
        path = self.trial / "transcript.jsonl"
        path.write_text("".join(json.dumps(event) + "\n" for event in events))
        return path

    def calls(self, *names):
        return {"type": "assistant", "message": {"content": [
            {"type": "tool_use", "name": "mcp__logicraft__" + name,
             "id": f"call-{index}", "input": {}}
            for index, name in enumerate(names)
        ]}}

    def test_transcript_preserves_request_order_and_pairs_replies_by_id(self):
        path = self.transcript([
            self.calls("get_status", "list_issues", "wait"),
            {"type": "user", "message": {"content": [
                {"type": "tool_result", "tool_use_id": "call-1", "is_error": True,
                 "content": [{"type": "text", "text": "Example error"}]},
                {"type": "tool_result", "tool_use_id": "call-0", "content": [
                    {"type": "text", "text": "Status"},
                    {"type": "image", "data": "ignored image"},
                ]},
            ]}},
        ])
        _, calls, _ = read_trial(path)
        self.assertEqual([call.name for call in calls], ["get_status", "list_issues", "wait"])
        self.assertEqual([call.recorded for call in calls], ["ok", "error", "unrecorded"])
        self.assertEqual([call.recorded_reply for call in calls], ["Status", "Example error", ""])

    def test_relocated_fixture_and_saved_output_stay_in_scratch(self):
        files = TrialFiles(self.trial, self.scratch)
        fixture = self.trial / "assets" / "fixture.logicraft"
        fixture.parent.mkdir()
        fixture.write_text("archived fixture")
        opened = files.arguments(Call("open_circuit", {
            "path": r"C:\previous\run\build-counter\1\assets\fixture.logicraft",
        }))
        working = Path(opened["path"])
        files.applied("open_circuit", opened, {
            "content": [{"type": "text", "text": '{"format":"Logicraft"}'}],
        })
        unnamed = files.arguments(Call("save_circuit", {}))
        self.assertEqual(unnamed["path"], str(working))
        Path(unnamed["path"]).write_text("updated fixture")
        self.assertEqual(fixture.read_text(), "archived fixture")
        self.assertEqual(working, self.scratch / "assets" / "fixture.logicraft")

        # Reopening a result must load the replay's write, even if the archive
        # has a copy of the original agent's result at that name.
        (self.trial / "result.logicraft").write_text("original result")
        saved = files.arguments(Call("save_circuit", {"path": "/past/result"}))
        result = Path(saved["path"])
        self.assertFalse(result.exists())
        read_back = files.arguments(Call("open_circuit", {"path": "/past/result.logicraft"}))
        self.assertEqual(read_back["path"], str(result))
        self.assertFalse(result.exists())
        result.write_text("new result")
        self.assertEqual(Path(read_back["path"]).read_text(), "new result")
        self.assertEqual((self.trial / "result.logicraft").read_text(), "original result")

    def test_escape_and_missing_inputs_are_rejected(self):
        files = TrialFiles(self.trial, self.scratch)
        for path in ("../outside.logicraft", "/previous/missing.logicraft"):
            with self.subTest(path=path), self.assertRaises(ReplayError):
                files.arguments(Call("open_circuit", {"path": path}))
        self.assertFalse(self.scratch.exists())

    def test_transport_failure_cannot_resend_a_possibly_applied_edit(self):
        path = self.transcript([self.calls("add_components")])
        with patch("core.Logicraft") as connection:
            replay = Replay(self.root / "app", path, window=False, capture=False)
            self.addCleanup(replay.close)
            connection.return_value.call.side_effect = ReplayError("Connection lost")
            with self.assertRaisesRegex(ReplayError, "Connection lost"):
                replay.step()
            with self.assertRaisesRegex(ReplayError, "may already have run"):
                replay.step()
            connection.return_value.call.assert_called_once()
            self.assertEqual(replay.position, 0)

    def test_cli_preserves_existing_gif(self):
        destination = self.root / "existing.gif"
        destination.write_bytes(b"original")
        finished = subprocess.run([
            sys.executable, "-B", str(Path(__file__).parent), "gif", str(self.trial),
            "--logicraft", sys.executable, "-o", str(destination),
        ], capture_output=True, text=True, check=False)
        self.assertEqual(finished.returncode, 1)
        self.assertIn("already exists", finished.stderr)
        self.assertEqual(finished.stdout, "")
        self.assertEqual(destination.read_bytes(), b"original")


if __name__ == "__main__":
    unittest.main()
