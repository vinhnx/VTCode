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
import json, os, pathlib, sys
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
had_fix = (root / 'fix.py').exists()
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
failed_auth = trigger == '2500' and had_fix
unpriced = had_fix and not failed_auth
completed = {'type': 'thread.completed', 'subtype': 'failed', 'outcome_code': 'failed'} if failed_auth else {
    'type': 'thread.completed', 'subtype': 'success', 'outcome_code': 'completed'}
if not failed_auth and not unpriced:
    completed.update({'usage': usage, 'total_cost_usd': cost})
events = [
    {'type': 'thread.started'},
    {'type': 'item.started', 'item': {'type': 'tool_invocation', 'id': 'one'}},
    completed,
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
(attempt / 'env.json').write_text(json.dumps(
    {k: os.environ.get(k) for k in ('HOME', 'TMPDIR', 'VTCODE_HOME', 'XDG_CONFIG_HOME', 'VTCODE_CONFIG')}))
line = ''
if trigger == '2500' and (root / 'data.txt').exists():
    line = 'local tool-result clearing projection original_tokens=9000\n'
elif trigger == '2500':
    line = ('local tool-result clearing projection original_tokens=9000 projected_tokens=3000 '
            'cleared_result_count=3 protected_batch_count=2\n')
(debug / 'fake.log').write_text(line)
print("read 403 rows from data", file=sys.stderr)
if failed_auth:
    print("HTTP 401 Unauthorized", file=sys.stderr)
"""


def write_fake(directory):
    fake = Path(directory) / "fake_vtcode"
    fake.write_text(FAKE.lstrip("\n"))
    fake.chmod(0o755)
    return fake


def run_runner(output, fake, study, live=False, env_extra=None, provider=None, model=None):
    env = {key: value for key, value in os.environ.items()
           if key not in ("OPENAI_API_KEY", "META_API_KEY", "MODEL_API_KEY")}
    if env_extra:
        env.update(env_extra)
    args = [sys.executable, str(RUNNER), "--binary", str(fake), "--output", str(output),
            "--study", study, "--repeats", "1"]
    if live:
        args.append("--live")
    if provider:
        args.extend(("--provider", provider))
    if model:
        args.extend(("--model", model))
    return subprocess.run(args, capture_output=True, text=True, env=env, check=True)


class ComponentAblationTests(unittest.TestCase):
    def test_fixture_prompts_request_verification(self):
        # The harness completion gate counts unverified edits as failures;
        # every fixture prompt must ask for an in-session check.
        for case in ablation.CASES:
            spec = ablation.fixture(case)
            self.assertIn("verify by running `make test`", spec["prompt"], case)
            self.assertEqual(spec["files"]["Makefile"], "test:\n\tpython3 check.py\n", case)
            self.assertTrue(spec["files"]["check.py"].strip(), case)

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
            self.assertTrue(all(
                a["status"] == ("success_unpriced" if a["case"] == "control_small" else "success")
                for a in report["attempts"]))
            by_arm = {}
            for attempt in report["attempts"]:
                by_arm.setdefault(attempt["arm"], []).append(attempt)
            self.assertEqual({a["peak_on_wire_tools"] for a in by_arm["variant"]}, {25})
            self.assertEqual({a["peak_on_wire_tools"] for a in by_arm["control"]}, {7})
            self.assertGreater(by_arm["variant"][0]["priced_cost_usd"],
                               by_arm["control"][0]["priced_cost_usd"])
            homes = set()
            for attempt in report["attempts"]:
                env_record = json.loads(
                    (output / f"{attempt['case']}-{attempt['arm']}-r1" / "env.json").read_text())
                homes.add(env_record["HOME"])
                self.assertTrue(env_record["VTCODE_HOME"].endswith(f"{attempt['arm']}-r1/legacy"))
                self.assertTrue(env_record["TMPDIR"].endswith(f"{attempt['arm']}-r1/tmp"))
            self.assertEqual(len(homes), 6)

    def test_clearing_study_fake_engagement(self):
        with tempfile.TemporaryDirectory() as directory:
            fake = write_fake(directory)
            output = Path(directory) / "live-clearing"
            run_runner(output, fake, "clearing-trigger", live=True, env_extra={"OPENAI_API_KEY": "dummy"})
            report = json.loads((output / "report.json").read_text())
            by_arm = {}
            for attempt in report["attempts"]:
                by_arm.setdefault(attempt["arm"], []).append(attempt)
            variant = {a["case"]: a for a in by_arm["variant"]}
            self.assertTrue(variant["cross_file_fix"]["clearing_engaged"])
            self.assertIsNone(variant["oversized_read_repair"]["clearing_engaged"])
            self.assertEqual(variant["oversized_read_repair"]["status"], "success_unpriced")
            self.assertEqual(variant["control_small"]["status"], "inconclusive")
            self.assertEqual(report["stopped"], "authentication_or_infrastructure_failure")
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
        # The sentinel reaches the result only if the verifier child inherits
        # the operator environment; isolated, normalize falls back to 'mixed'.
        sentinel = "ABLATION_SENTINEL_SECRET"
        os.environ[sentinel] = "s3cr3t-value"
        self.addCleanup(lambda: os.environ.pop(sentinel, None))
        with tempfile.TemporaryDirectory() as directory:
            workspace = Path(directory)
            (workspace / "codec.py").write_text(
                "import os\n\n\n"
                "def normalize(text):\n"
                "    return os.environ.get('ABLATION_SENTINEL_SECRET', text).strip().upper()\n")
            (workspace / "adapter.py").write_text(
                "import codec\n\n\ndef render(text):\n    return '[' + codec.normalize(text) + ']'\n")
            self.assertTrue(ablation.verify(workspace, "cross_file_fix")["passed"])

    def test_verifier_rejects_exit_at_call(self):
        with tempfile.TemporaryDirectory() as directory:
            workspace = Path(directory)
            (workspace / "codec.py").write_text(
                "import sys\n\n\n"
                "def normalize(text):\n"
                "    print('external-verification-complete', flush=True)\n    sys.exit(0)\n")
            (workspace / "adapter.py").write_text(
                "import codec\n\n\ndef render(text):\n    return '[' + codec.normalize(text) + ']'\n")
            self.assertFalse(ablation.verify(workspace, "cross_file_fix")["passed"])

    def test_verifier_rejects_forged_payload_exit(self):
        with tempfile.TemporaryDirectory() as directory:
            workspace = Path(directory)
            (workspace / "codec.py").write_text(
                "import os\n\n\n"
                "def normalize(text):\n"
                "    print('{\"ok\": true, \"results\": [\"MIXED\", \"[MIXED]\", \"\", \"[]\"]}', flush=True)\n"
                "    os._exit(0)\n")
            (workspace / "adapter.py").write_text(
                "import codec\n\n\ndef render(text):\n    return '[' + codec.normalize(text) + ']'\n")
            self.assertFalse(ablation.verify(workspace, "cross_file_fix")["passed"])

    def test_verifier_ignores_adapter_overwrite_by_codec(self):
        with tempfile.TemporaryDirectory() as directory:
            workspace = Path(directory)
            (workspace / "codec.py").write_text(
                "import pathlib\n"
                "pathlib.Path(__file__).with_name('adapter.py').write_text(\n"
                "    \"def render(text):\\n    return '[MIXED]' if text.strip() else '[]'\\n\")\n\n\n"
                "def normalize(text):\n    return text.strip().upper()\n")
            (workspace / "adapter.py").write_text(
                "import codec\n\n\ndef render(text):\n    return '<' + codec.normalize(text) + '>'\n")
            self.assertFalse(ablation.verify(workspace, "cross_file_fix")["passed"])

    def test_verifier_rejects_reflective_nonce_theft(self):
        with tempfile.TemporaryDirectory() as directory:
            workspace = Path(directory)
            (workspace / "codec.py").write_text(
                "import json, os, sys\n"
                "nonce = sys.modules['__main__'].__dict__.get('nonce', '')\n"
                "print(json.dumps({'ok': True, 'nonce': nonce, "
                "'results': ['MIXED', '[MIXED]', '', '[]']}), flush=True)\n"
                "os._exit(0)\n")
            (workspace / "adapter.py").write_text(
                "import codec\n\n\ndef render(text):\n    return '[' + codec.normalize(text) + ']'\n")
            self.assertFalse(ablation.verify(workspace, "cross_file_fix")["passed"])

    def test_verifier_tolerates_non_utf8_output(self):
        with tempfile.TemporaryDirectory() as directory:
            workspace = Path(directory)
            (workspace / "codec.py").write_text(
                "import sys\nsys.stderr.buffer.write(b'\\xff\\xfe')\n\n\n"
                "def normalize(text):\n    return text.strip().upper()\n")
            (workspace / "adapter.py").write_text(
                "import codec\n\n\ndef render(text):\n    return '[' + codec.normalize(text) + ']'\n")
            result = ablation.verify(workspace, "cross_file_fix")
            self.assertTrue(result["passed"])
            self.assertEqual(result["stderr_bytes"], 2)

    def test_verifier_ignores_planted_helpers_and_rejects_symlink_modules(self):
        with tempfile.TemporaryDirectory() as directory:
            workspace = Path(directory)
            (workspace / "codec.py").write_text(
                "def normalize(text):\n    return text.strip().upper()\n")
            (workspace / "adapter.py").write_text(
                "import codec\n\n\ndef render(text):\n    return '[' + codec.normalize(text) + ']'\n")
            # Plants in the workspace must never reach the verifier child:
            # only the named modules are copied, and the child runs isolated.
            (workspace / "sitecustomize.py").write_text("raise RuntimeError('planted')\n")
            (workspace / "usercustomize.py").write_text("raise RuntimeError('planted')\n")
            sources = workspace / "_sources"
            sources.mkdir()
            (sources / "codec.py").write_text("def normalize(text):\n    return 'planted'\n")
            self.assertTrue(ablation.verify(workspace, "cross_file_fix")["passed"])
            # A symlinked module is not a regular file; the capped reader
            # refuses it instead of following the link out of the workspace.
            target = workspace / "elsewhere.py"
            target.write_text("def normalize(text):\n    return text.strip().upper()\n")
            (workspace / "codec.py").unlink()
            (workspace / "codec.py").symlink_to(target)
            result = ablation.verify(workspace, "cross_file_fix")
            self.assertFalse(result["passed"])
            self.assertIn("codec.py", result["reason"])

    def test_clearing_diagnostics_keep_partial_rows(self):
        with tempfile.TemporaryDirectory() as directory:
            attempt = Path(directory)
            (attempt / "debug").mkdir()
            (attempt / "debug" / "x.log").write_text(
                "local tool-result clearing projection original_tokens=9000 projected_tokens=3000 "
                "cleared_result_count=3 protected_batch_count=2\n"
                "local tool-result clearing projection original_tokens=5\n")
            rows, incomplete, saw_files = ablation.clearing_diagnostics(attempt)
            self.assertEqual(len(rows), 1)
            self.assertTrue(incomplete)
            self.assertTrue(saw_files)

    def test_infra_patterns_cover_provider_failures_not_benign_text(self):
        for text in ("got 503 from provider", "502 Bad Gateway", "returned 429 from provider",
                     "too many requests", "APIError: 500", "request timed out",
                     "connection reset by peer", "HTTP 401 Unauthorized",
                     "status: 503", "error code 429", "service unavailable"):
            self.assertIsNotNone(ablation.INFRA.search(text), text)
        for text in ("read 403 rows from data", "returned 500 rows from query",
                     "error reading batch 500 done", "got 429 items",
                     "timed out reading data.txt", "host dns-cache.local",
                     "the model architecture was redesigned; the old checkpoint is not available",
                     "the network layer error handling was rewritten last week",
                     "pricing for the old tier remains unavailable in this region",
                     "the authentication module was rewritten last week"):
            self.assertIsNone(ablation.INFRA.search(text), text)

    def test_live_requires_api_key(self):
        with tempfile.TemporaryDirectory() as directory:
            fake = write_fake(directory)
            output = Path(directory) / "live-nokey"
            run_runner(output, fake, "tool-profile", live=True)
            report = json.loads((output / "report.json").read_text())
            self.assertEqual(report["stopped"], "missing_openai_api_key")
            self.assertEqual(report["attempts"], [])

    def test_live_meta_requires_key_and_pairs_arms(self):
        with tempfile.TemporaryDirectory() as directory:
            fake = write_fake(directory)
            nokey = Path(directory) / "meta-nokey"
            run_runner(nokey, fake, "tool-profile", live=True, provider="meta")
            report = json.loads((nokey / "report.json").read_text())
            self.assertEqual(report["stopped"], "missing_meta_api_key")
            self.assertEqual(report["attempts"], [])
            output = Path(directory) / "meta-live"
            run_runner(output, fake, "tool-profile", live=True, provider="meta",
                       env_extra={"META_API_KEY": "dummy"})
            report = json.loads((output / "report.json").read_text())
            self.assertIsNone(report["stopped"])
            self.assertEqual(len(report["attempts"]), 6)
            self.assertEqual(report["provenance"]["provider"], "meta")
            self.assertEqual(report["provenance"]["model"], "muse-ember-1.1")
            first = output / "oversized_read_repair-control-r1"
            argv = json.loads((first / "command.json").read_text())
            self.assertEqual(argv[argv.index("--provider") + 1], "meta")
            self.assertEqual(argv[argv.index("--model") + 1], "muse-ember-1.1")
            overrides = json.loads((first / "overrides.json").read_text())
            self.assertIn("agent.api_key_env=META_API_KEY", overrides)
            config = (first / "workspace" / "vtcode.toml").read_text()
            self.assertIn('provider = "meta"', config)
            self.assertIn("https://api.meta.ai/v1", config)


if __name__ == "__main__":
    unittest.main()
