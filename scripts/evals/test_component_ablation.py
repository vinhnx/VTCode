"""Offline regressions for the paired component-ablation runner (fake binary)."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import component_ablation as ablation

RUNNER = Path(__file__).with_name("component_ablation.py")

FAKE = r"""
#!/usr/bin/env python3
import json, pathlib, sys
args = sys.argv[1:]
root = pathlib.Path(args[args.index('--workspace') + 1])
attempt = pathlib.Path(args[args.index('--events') + 1]).parent
overrides = [args[i + 1] for i, value in enumerate(args) if value == '-c']
def override(prefix, default):
    for value in overrides:
        if value.startswith(prefix):
            return value.split('=', 1)[1]
    return default
profile = override('tools.profile=', 'vt_code')
trigger = override('agent.harness.tool_result_clearing.trigger_tokens=', '40000')
pathlib.Path('EXECUTED').write_text('ran')
root.joinpath('codec.py').write_text('def normalize(text):\n    return text.strip().upper()\n')
root.joinpath('adapter.py').write_text("import codec\n\n\ndef render(text):\n    return '[' + codec.normalize(text) + ']'\n")
root.joinpath('fix.py').write_text('def total(values):\n    return sum(values)\n')
if profile == 'advanced_vtcode':
    usage, cost, wire = {'input_tokens': 50000, 'cached_input_tokens': 0, 'cache_creation_tokens': 0, 'output_tokens': 900}, 0.4, 25
elif trigger == '2500':
    usage, cost, wire = {'input_tokens': 30000, 'cached_input_tokens': 0, 'cache_creation_tokens': 0, 'output_tokens': 700}, 0.2, 7
else:
    usage, cost, wire = {'input_tokens': 20000, 'cached_input_tokens': 0, 'cache_creation_tokens': 0, 'output_tokens': 500}, 0.15, 7
events = [
    {'type': 'thread.started'},
    {'type': 'item.started', 'item': {'type': 'tool_invocation', 'id': 'one'}},
    {'type': 'thread.completed', 'subtype': 'success', 'outcome_code': 'completed',
     'usage': usage, 'total_cost_usd': cost},
]
store = root / '.vtcode/sessions/fake/events.jsonl'
store.parent.mkdir(parents=True)
store.write_text(''.join(json.dumps({'schema_version': '0.16.0', 'event': e}) + '\n' for e in events))
logs = root / '.vtcode/logs'
logs.mkdir(parents=True, exist_ok=True)
(logs / 'trajectory.jsonl').write_text(
    json.dumps({'kind': 'token_budget_breakdown', 'on_wire_tools': wire}) + '\n')
debug = attempt / 'debug'
debug.mkdir(parents=True, exist_ok=True)
line = ''
if trigger == '2500':
    line = ('local tool-result clearing projection original_tokens=9000 projected_tokens=3000 '
            'cleared_result_count=3 protected_batch_count=2\n')
(debug / 'fake.log').write_text(line)
print("read 403 rows from data", file=sys.stderr)
"""


def write_fake(directory):
    fake = Path(directory) / "fake_vtcode"
    fake.write_text(FAKE.lstrip("\n"))
    fake.chmod(0o755)
    return fake


def run_runner(output, fake, study, live=False, env_extra=None):
    env = {key: value for key, value in os.environ.items() if key != "OPENAI_API_KEY"}
    if env_extra:
        env.update(env_extra)
    args = [sys.executable, str(RUNNER), "--binary", str(fake), "--output", str(output),
            "--study", study, "--repeats", "1"]
    if live:
        args.append("--live")
    return subprocess.run(args, capture_output=True, text=True, env=env, check=True)


class ComponentAblationTests(unittest.TestCase):
    def test_arm_overrides_differ_in_one_family(self):
        self.assertEqual(ablation.arm_overrides("tool-profile", "control"), ("tools.profile=vt_code",))
        self.assertEqual(ablation.arm_overrides("tool-profile", "variant"),
                         ("tools.profile=advanced_vtcode",))
        self.assertIn("trigger_tokens=40000", ablation.arm_overrides("clearing-trigger", "control")[0])
        self.assertIn("trigger_tokens=2500", ablation.arm_overrides("clearing-trigger", "variant")[0])

    def test_frozen_writes_manifest_without_executing(self):
        with tempfile.TemporaryDirectory() as directory:
            fake = write_fake(directory)
            output = Path(directory) / "frozen"
            run_runner(output, fake, "tool-profile")
            self.assertTrue((output / "report.json").exists())
            self.assertTrue((output / "oversized_read_repair.json").exists())
            self.assertFalse(list(output.rglob("EXECUTED")))
            report = json.loads((output / "report.json").read_text())
            self.assertEqual(report["attempts"], [])
            self.assertIsNone(report["stopped"])
            self.assertIsNotNone(report["provenance"]["binary_sha256"])

    def test_live_fake_binary_pairs_arms(self):
        with tempfile.TemporaryDirectory() as directory:
            fake = write_fake(directory)
            output = Path(directory) / "live"
            run_runner(output, fake, "tool-profile", live=True, env_extra={"OPENAI_API_KEY": "dummy"})
            report = json.loads((output / "report.json").read_text())
            self.assertEqual(len(report["attempts"]), 6)
            self.assertEqual([(a["case"], a["arm"]) for a in report["attempts"]], [
                ("oversized_read_repair", "control"), ("oversized_read_repair", "variant"),
                ("cross_file_fix", "variant"), ("cross_file_fix", "control"),
                ("control_small", "control"), ("control_small", "variant")])
            self.assertTrue(all(a["status"] == "success" for a in report["attempts"]))
            by_arm = {}
            for attempt in report["attempts"]:
                by_arm.setdefault(attempt["arm"], []).append(attempt)
            self.assertEqual({a["peak_on_wire_tools"] for a in by_arm["variant"]}, {25})
            self.assertEqual({a["peak_on_wire_tools"] for a in by_arm["control"]}, {7})
            self.assertGreater(by_arm["variant"][0]["priced_cost_usd"],
                               by_arm["control"][0]["priced_cost_usd"])

    def test_clearing_study_fake_engagement(self):
        with tempfile.TemporaryDirectory() as directory:
            fake = write_fake(directory)
            output = Path(directory) / "live-clearing"
            run_runner(output, fake, "clearing-trigger", live=True, env_extra={"OPENAI_API_KEY": "dummy"})
            report = json.loads((output / "report.json").read_text())
            by_arm = {}
            for attempt in report["attempts"]:
                by_arm.setdefault(attempt["arm"], []).append(attempt)
            self.assertTrue(all(a["clearing_engaged"] for a in by_arm["variant"]))
            self.assertTrue(all(a["clearing_engaged"] is False for a in by_arm["control"]))

    def test_tool_count_tolerates_partial_rows(self):
        self.assertEqual(ablation.tool_count(
            [{"type": "item.started", "item": {"type": "tool_invocation"}}]), 0)
        self.assertEqual(ablation.tool_count(
            [{"type": "item.started", "item": {"type": "tool_invocation", "id": "x"}}]), 1)

    def test_verifier_rejects_import_time_exit(self):
        with tempfile.TemporaryDirectory() as directory:
            workspace = Path(directory)
            (workspace / "codec.py").write_text(
                "import sys\nprint('external-verification-complete')\nsys.exit(0)\n")
            (workspace / "adapter.py").write_text(
                "import codec\n\n\ndef render(text):\n    return '[' + codec.normalize(text) + ']'\n")
            self.assertFalse(ablation.verify(workspace, "cross_file_fix")["passed"])

    def test_verifier_rejects_truthy_equality(self):
        with tempfile.TemporaryDirectory() as directory:
            workspace = Path(directory)
            (workspace / "codec.py").write_text(
                "class AlwaysEq:\n    def __eq__(self, other):\n        return True\n\n\n"
                "def normalize(text):\n    return AlwaysEq()\n")
            (workspace / "adapter.py").write_text(
                "import codec\n\n\ndef render(text):\n    return codec.normalize(text)\n")
            self.assertFalse(ablation.verify(workspace, "cross_file_fix")["passed"])

    def test_verifier_environment_is_isolated(self):
        sentinel = "ABLATION_SENTINEL_SECRET"
        os.environ[sentinel] = "s3cr3t-value"
        self.addCleanup(lambda: os.environ.pop(sentinel, None))
        with tempfile.TemporaryDirectory() as directory:
            workspace = Path(directory)
            (workspace / "codec.py").write_text(
                "import os, pathlib\n"
                "pathlib.Path(__file__).with_name('leak.txt').write_text("
                "os.environ.get('ABLATION_SENTINEL_SECRET', 'absent'))\n\n\n"
                "def normalize(text):\n    return text.strip().upper()\n")
            (workspace / "adapter.py").write_text(
                "import codec\n\n\ndef render(text):\n    return '[' + codec.normalize(text) + ']'\n")
            self.assertTrue(ablation.verify(workspace, "cross_file_fix")["passed"])
            self.assertEqual((workspace / "leak.txt").read_text(), "absent")

    def test_live_requires_api_key(self):
        with tempfile.TemporaryDirectory() as directory:
            fake = write_fake(directory)
            output = Path(directory) / "live-nokey"
            run_runner(output, fake, "tool-profile", live=True)
            report = json.loads((output / "report.json").read_text())
            self.assertEqual(report["stopped"], "missing_openai_api_key")
            self.assertEqual(report["attempts"], [])


if __name__ == "__main__":
    unittest.main()
