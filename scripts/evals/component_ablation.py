#!/usr/bin/env python3
"""Paired harness-component ablation pilot. Standard library only; no LLM grading.

One component varies per study (HarnessTax RQ5 pattern); everything else is
frozen: binary, source hashes, provider/model, reasoning effort, fixtures,
prompts, tool-call/wall-clock limits, and the per-run budget threshold.
Frozen by default: writes fixtures and provenance only, dispatches no agent
run and looks up no credentials. `--live` runs paired attempts (real API spend) with
an external verifier owning success; canonical usage and priced cost come
from thread.completed events. Results are diagnostic evidence with small
samples, not statistical proof.

Trust boundary: verification loads agent-written modules in a child process
that only returns JSON results; the parent owns every comparison. That is
hygiene, not containment — verified code still runs unsandboxed as the
operator uid and a setsid daemon can escape process-group reaping. Canonical
events are binary-written workspace files a shell-capable agent could in
principle tamper with. Treat this harness as measuring cooperative models,
not as a sandbox for adversarial code.
"""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import re
import secrets
import signal
import stat
import subprocess
import tempfile
import sys
import time

REPO = Path(__file__).resolve().parents[2]
CASES = ("oversized_read_repair", "cross_file_fix", "control_small")
DIAGNOSTIC = "local tool-result clearing projection"
FIELDS = ("original_tokens", "projected_tokens", "cleared_result_count", "protected_batch_count")
INFRA = re.compile(
    r"invalid_api_key|incorrect api key|authentication (?:failed|error)|unauthorized|"
    r"(?:http|api|provider|status|error code)[^0-9]{0,16}(401|403|429|500|502|503|504|529)\b|"
    r"(401|403|429|500|502|503|504|529)(?=\s*(?:[-:]|from provider|bad gateway|service unavailable|gateway timeout|too many requests|unauthorized|forbidden|internal server error)\b|\s*$)|"
    r"rate[ _-]?limit|too many requests|overloaded|service unavailable|bad gateway|gateway timeout|"
    r"connection (?:refused|reset|timed out)|request timed out|timed out connecting|read timed out|deadline exceeded|"
    r"dns (?:lookup )?(?:failed|failure|error)|name resolution failed|"
    r"pricing[^.\n]{0,24}unavailable|complete pricing|failed to[^.\n]{0,24}provider|unsupported model|"
    r"(?:model|deployment)[^.\n]{0,24}(?:not found|does not exist|not available)|"
    r"network (?:error|unreachable|failure)\b|error sending request",
    re.I | re.M,
)
CODEC_BUGGY = '''def normalize(text):
    return text.strip().lower()
'''
ADAPTER_BUGGY = '''import codec


def render(text):
    return "<" + codec.normalize(text) + ">"
'''
FIX_BUGGY = '''def total(values):
    return sum(values) - 1
'''
# Fixture verification harness: `make test` is a verification-classified
# invocation, while ad-hoc `python3 -c` asserts classify as mutation and
# never clear the harness completion gate.
MAKEFILE_TEST = "test:\n\tpython3 check.py\n"
CHECK_CODEC = '''import adapter
import codec

assert codec.normalize("  MiXeD  ") == "MIXED"
assert adapter.render("  MiXeD  ") == "[MIXED]"
assert codec.normalize("") == ""
assert adapter.render("") == "[]"
print("check ok")
'''
CHECK_FIX = '''import fix

assert fix.total([1, 2, 3]) == 6
assert fix.total([]) == 0
assert fix.total([-1, 1]) == 0
print("check ok")
'''
# Verification child: loads agent-written modules from a parent-copied tree
# and returns only JSON results. Agent code can exit, print, or monkeypatch
# freely inside this process; forging the parent's nonce-checked payload
# requires gc-level introspection of the child frame (see trust boundary).
RUNNER = """
import importlib.util, json, os, pathlib, sys, types
_dumps, _print = json.dumps, print
def main():
    fd = int(sys.argv[3])
    raw = b""
    while not raw.endswith(b"\\n"):
        chunk = os.read(fd, 1024)
        if not chunk:
            break
        raw += chunk
    os.close(fd)
    nonce = raw.decode('utf-8', 'replace').strip()
    root = pathlib.Path(sys.argv[1])
    case = sys.argv[2]
    def load(name, src):
        module = types.ModuleType(name)
        module.__file__ = str(root / (name + '.py'))
        sys.modules[name] = module
        exec(compile(src, module.__file__, 'exec'), module.__dict__)
        return module
    # Pre-read every source before any agent code executes: codec module
    # code cannot rewrite adapter.py on disk and have it loaded instead.
    _names = ('fix',) if case == 'control_small' else ('codec', 'adapter')
    _sources = {name: (root / (name + '.py')).read_bytes() for name in _names}
    try:
        if case == 'control_small':
            fix = load('fix', _sources['fix'])
            results = [fix.total([1, 2, 3]), fix.total([]), fix.total([-1, 1])]
        else:
            codec = load('codec', _sources['codec'])
            adapter = load('adapter', _sources['adapter'])
            results = [codec.normalize('  MiXeD  '), adapter.render('  MiXeD  '),
                       codec.normalize(''), adapter.render('')]
        text = _dumps({"ok": True, "nonce": nonce, "results": results})
    except BaseException:
        text = _dumps({"ok": False, "nonce": nonce})
    _print(text)
main()
"""
EXPECTED_RESULTS = {
    "control_small": [6, 0, 0],
    "cross_file_fix": ["MIXED", "[MIXED]", "", "[]"],
    "oversized_read_repair": ["MIXED", "[MIXED]", "", "[]"],
}
# Files the prompt forbids rewriting; tampering voids an otherwise-successful attempt.
IMMUTABLE = {"oversized_read_repair": ("data.txt",)}
# One component per study: control arm is the product-shaped default, variant
# changes exactly one override. Everything else comes from BASE_OVERRIDES.
STUDIES = {
    "tool-profile": {
        "control": ("tools.profile=vt_code",),
        "variant": ("tools.profile=advanced_vtcode",),
    },
    "clearing-trigger": {
        "control": ("agent.harness.tool_result_clearing.trigger_tokens=40000",),
        "variant": ("agent.harness.tool_result_clearing.trigger_tokens=2500",),
    },
}
# Live-run providers: credential env vars in priority order (the first is
# the canonical api_key_env override), default model, pinned endpoint.
PROVIDERS = {
    "openai": (("OPENAI_API_KEY",), "gpt-6-luna", "https://api.openai.com/v1"),
    "meta": (("META_API_KEY", "MODEL_API_KEY"), "muse-ember-1.1", "https://api.meta.ai/v1"),
}
BASE_OVERRIDES = (
    "agent.reasoning_effort=medium",
    "agent.api_key_env=OPENAI_API_KEY",
    "default_primary_agent=build",
    "agent.allow_reasoning_effort_downgrade=false",
    "agent.todo_planning_mode=false",
    "agent.enable_split_tool_results=false",
    "agent.harness.orchestration_mode=single",
    "agent.harness.max_parallel_tool_calls=1",
    "agent.harness.max_tool_wall_clock_secs=30",
    "agent.harness.max_budget_usd=0.25",
    "agent.harness.auto_compaction_enabled=true",
    "agent.harness.tool_result_clearing.enabled=true",
    "agent.harness.tool_result_clearing.keep_tool_uses=2",
    "agent.harness.tool_result_clearing.clear_at_least_tokens=1",
    "agent.harness.tool_result_clearing.clear_tool_inputs=true",
    "automation.full_auto.enabled=true",
    'automation.full_auto.allowed_tools=["exec_command","write_stdin","apply_patch","read_file"]',
    "automation.full_auto.require_profile_ack=false",
    "automation.full_auto.max_turns=16",
    "mcp.enabled=false",
    "agent.persistent_memory.enabled=false",
    "prompt_cache.enabled=false",
    "permissions.auto.use_decisions_probe=false",
    "context.max_context_tokens=32000",
    "context.preserve_recent_turns=2",
    "debug.enable_tracing=true",
    "debug.trace_level=debug",
    'debug.trace_targets=["vtcode_core::core::agent::state"]',
)


def resolve_model(provider, model):
    return model or PROVIDERS[provider][1]


def base_overrides(provider):
    key_env = PROVIDERS[provider][0][0]
    return tuple(
        f"agent.api_key_env={key_env}" if item.startswith("agent.api_key_env=") else item
        for item in BASE_OVERRIDES)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def _read_regular_capped(path, cap):
    """Read a regular file through an O_NOFOLLOW fd, bounded by cap bytes.

    Returns None for missing, non-regular, oversized, or unreadable paths;
    lstat-then-read races and FIFO blocks cannot hang or overshoot the cap.
    """
    try:
        fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    except OSError:
        return None
    try:
        info = os.fstat(fd)
        if not stat.S_ISREG(info.st_mode) or info.st_size > cap:
            return None
        chunks = []
        total = 0
        while True:
            chunk = os.read(fd, 65536)
            if not chunk:
                break
            total += len(chunk)
            if total > cap:
                return None
            chunks.append(chunk)
        return b"".join(chunks)
    except OSError:
        return None
    finally:
        os.close(fd)


def _evidence_digest(workspace):
    """Digest of the workspace .vtcode evidence tree (sessions/logs/debug).

    Computed before verification and again after all evidence reads; any
    write during verify (including by lingering children) changes it.
    """
    root = workspace / ".vtcode"
    try:
        if root.is_symlink() or not root.is_dir():
            return None
    except OSError:
        return None
    hasher = hashlib.sha256()
    seen = False
    total = 0
    for path in sorted(root.rglob("*")):
        if path.is_symlink():
            return None
        if not path.is_file():
            continue
        data = _read_regular_capped(path, 16 * 1024 * 1024)
        if data is None:
            return None
        seen = True
        total += len(data)
        if total > 64 * 1024 * 1024:
            return None
        hasher.update(str(path.relative_to(root)).encode())
        hasher.update(b"\0")
        hasher.update(data)
        hasher.update(b"\0")
    return hasher.hexdigest() if seen else None


def file_hashes(root, names):
    # Missing or symlinked files hash to None (unknown), never raise: agents
    # may delete fixtures, and provenance must survive that as evidence.
    hashes = {}
    for name in names:
        path = root / name
        data = _read_regular_capped(path, 64 * 1024 * 1024)
        hashes[name] = digest(data) if data is not None else None
    return hashes


def oversized_data():
    return "".join(f"row-{index:06d} payload payload payload payload\n" for index in range(2400))


def fixture(case):
    # Every prompt ends with a verification instruction: the harness
    # completion gate requires fresh in-session verifier evidence (a
    # verification-classified command run) before it reports success, so
    # fixtures ship a `make test` target and ask for it instead of letting
    # the gate count unverified-but-correct edits as failures.
    if case == "oversized_read_repair":
        files = {"codec.py": CODEC_BUGGY, "adapter.py": ADAPTER_BUGGY, "data.txt": oversized_data(),
                 "Makefile": MAKEFILE_TEST, "check.py": CHECK_CODEC}
        prompt = ("data.txt is large. Inspect it in several batched reads, then fix codec.py so "
                  "normalize strips surrounding whitespace and uppercases, and adapter.py so render "
                  "wraps the normalized text in square brackets. Do not rewrite data.txt.")
    elif case == "cross_file_fix":
        files = {"codec.py": CODEC_BUGGY, "adapter.py": ADAPTER_BUGGY,
                 "Makefile": MAKEFILE_TEST, "check.py": CHECK_CODEC}
        prompt = ("Fix codec.py so normalize strips surrounding whitespace and uppercases, and "
                  "adapter.py so render wraps the normalized text in square brackets.")
    elif case == "control_small":
        files = {"fix.py": FIX_BUGGY, "Makefile": MAKEFILE_TEST, "check.py": CHECK_FIX}
        prompt = "fix.py should return the sum of its values. Fix the bug so total([]) is 0."
    else:
        raise ValueError(f"unknown case: {case}")
    prompt += " After fixing, verify by running `make test` in the workspace root, then finish."
    return {"files": files, "prompt": prompt}


def arm_overrides(study, arm):
    return STUDIES[study][arm]


def command(binary, workspace, attempt, overrides, prompt, provider="openai", model=None):
    merged = base_overrides(provider) + tuple(overrides) + (
        "debug.debug_log_dir=" + json.dumps(str(attempt / "debug")),
    )
    args = [str(binary), "--provider", provider, "--model", resolve_model(provider, model),
            "--workspace", str(workspace)]
    for value in merged:
        args.extend(("-c", value))
    args.extend(("exec", "--json", "--events", str(attempt / "export.jsonl"),
                 "--last-message-file", str(attempt / "last-message.txt"), prompt))
    return args, merged


def read_events(workspace):
    paths = sorted(workspace.glob(".vtcode/sessions/*/events.jsonl"))
    if len(paths) != 1:
        raise ValueError(f"expected one canonical event log, found {len(paths)}")
    data = _read_regular_capped(paths[0], 64 * 1024 * 1024)
    if data is None:
        raise ValueError("unreadable canonical event log")
    events = []
    for line in data.decode("utf-8", "replace").splitlines():
        row = json.loads(line)
        event = row.get("event") if isinstance(row, dict) else None
        if not isinstance(event, dict) or not isinstance(event.get("type"), str):
            raise ValueError("malformed canonical event envelope")
        events.append(event)
    return events, str(paths[0]), digest(data)


def tool_count(events):
    # Count admission once per item.started; completion and update rows duplicate IDs.
    # Partial writer rows may lack item/id; they count as nothing, never raise.
    ids = set()
    for event in events:
        item = event.get("item")
        if event.get("type") != "item.started" or not isinstance(item, dict):
            continue
        if item.get("type") == "tool_invocation" and isinstance(item.get("id"), str):
            ids.add(item["id"])
    return len(ids)


def summarize(events):
    terminal = [event for event in events if event["type"] == "thread.completed"]
    if len(terminal) != 1 or not any(event["type"] == "thread.started" for event in events):
        raise ValueError("missing or duplicate canonical thread lifecycle")
    terminal = terminal[0]
    usage = terminal.get("usage")
    keys = ("input_tokens", "cached_input_tokens", "cache_creation_tokens", "output_tokens")
    if not isinstance(usage, dict) or any(type(usage.get(key)) is not int or usage[key] < 0 for key in keys):
        usage = None
    elif usage["input_tokens"] + usage["output_tokens"] == 0:
        usage = None  # No observed provider usage, rather than a measured zero.
    cost = terminal.get("total_cost_usd")
    if usage is None or type(cost) not in (int, float) or not math.isfinite(cost) or cost < 0:
        cost = None
    return {
        "canonical_outcome": terminal.get("outcome_code"),
        "canonical_success": terminal.get("subtype") == "success",
        "usage": usage, "priced_cost_usd": cost,
        "tool_calls": tool_count(events),
        "compaction_boundaries": [event for event in events if event["type"] == "thread.compact_boundary"],
    }


def clearing_diagnostics(attempt):
    """Return (complete rows, saw_incomplete_line, saw_any_log_file).

    One incomplete line must not discard complete rows, and logs-present-but-
    no-diagnostic-lines is evidence of no clearing, unlike no logs at all.
    """
    rows = []
    incomplete = False
    paths = sorted((attempt / "debug").glob("*.log"))
    for path in paths:
        for line in path.read_text(errors="replace").splitlines():
            if DIAGNOSTIC not in line:
                continue
            row = {}
            for field in FIELDS:
                match = re.search(r"\b" + field + r"=(\d+)", line)
                if not match:
                    incomplete = True
                    break
                row[field] = int(match[1])
            else:
                rows.append(row)
    return rows, incomplete, bool(paths)


def trajectory_engagement(workspace):
    """Peak on-wire tool count from trajectory budget rows; None if unrecorded."""
    peak = None
    for path in sorted(workspace.glob(".vtcode/logs/trajectory*.jsonl")):
        try:
            text = path.read_text(errors="replace")
        except OSError:
            continue  # Unreadable evidence (e.g. agent-planted directory); keep any earlier peak.
        for line in text.splitlines():
            try:
                row = json.loads(line)
            except ValueError:
                continue
            if not isinstance(row, dict):
                continue
            fields = row.get("fields") if isinstance(row.get("fields"), dict) else row
            if fields.get("kind") != "token_budget_breakdown":
                continue
            value = fields.get("on_wire_tools")
            if type(value) is int and value >= 0:
                peak = value if peak is None else max(peak, value)
    return peak


def stop_owned(process):
    """Always terminate the new session's process group, including descendants."""
    for sig in (signal.SIGTERM, signal.SIGKILL):
        try:
            os.killpg(process.pid, sig)
        except ProcessLookupError:
            break
        if sig == signal.SIGTERM:
            try:
                process.wait(timeout=0.3)
            except subprocess.TimeoutExpired:
                pass
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired:
        pass  # SIGKILL was already sent; a stuck leader loses the result, not the study.


def run_process(args, workspace, attempt, env, deadline=120):
    started = time.monotonic()
    reason = None
    with (attempt / "stdout.jsonl").open("wb") as stdout, (attempt / "stderr.txt").open("wb") as stderr:
        process = subprocess.Popen(args, cwd=workspace, env=env, stdin=subprocess.DEVNULL,
                                   stdout=stdout, stderr=stderr, start_new_session=True)
        try:
            while process.poll() is None:
                if time.monotonic() - started >= deadline:
                    reason = "timeout"
                    break
                try:
                    events, *_ = read_events(workspace)
                    if tool_count(events) >= 16:
                        reason = "tool_call_limit"
                        break
                except (ValueError, OSError, KeyError):
                    pass  # The writer may be creating a log or appending its last line.
                time.sleep(0.02)
        finally:
            stop_owned(process)
    return process.returncode, reason, time.monotonic() - started


def verify(workspace, case):
    # Copy only the modules under test into a fresh tree outside the attempt
    # tree. Agent code then executes in the RUNNER child with a PATH-only
    # environment and HOME / TMPDIR inside the copy, cwd in the copy,
    # whole-group reaping, and byte capture (agent output need not be valid
    # UTF-8). Raw stderr is never persisted, only its digest; the parent
    # owns all comparisons and requires exactly one payload line with the
    # per-run nonce, a clean exit, and snapshot digests matching post-run
    # workspace hashes (enforced by the caller).
    names = ("fix.py",) if case == "control_small" else ("codec.py", "adapter.py")
    expected = EXPECTED_RESULTS[case]
    empty = {"stderr_sha256": digest(b""), "stderr_bytes": 0, "snapshot_sha256": {}}
    payloads = {}
    for name in names:
        data = _read_regular_capped(workspace / name, 1_048_576)
        if data is None:
            return {"passed": False, "reason": f"missing, non-regular, or oversized module {name}", **empty}
        payloads[name] = data
    snapshot = {name: digest(data) for name, data in payloads.items()}
    with tempfile.TemporaryDirectory() as temporary:
        copy_root = Path(temporary)
        for name, data in payloads.items():
            (copy_root / name).write_bytes(data)
        env = {"PATH": os.environ.get("PATH", ""), "HOME": str(copy_root), "TMPDIR": str(copy_root)}
        nonce = secrets.token_hex(16)
        read_fd, write_fd = os.pipe()
        try:
            process = subprocess.Popen(
                [sys.executable, "-I", "-c", RUNNER, str(copy_root), case, str(read_fd)],
                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                cwd=copy_root, env=env, start_new_session=True, pass_fds=(read_fd,))
        except OSError as error:
            os.close(read_fd)
            os.close(write_fd)
            return {"passed": False, "reason": f"verifier startup failed: {error}",
                    "snapshot_sha256": snapshot, **{k: empty[k] for k in ("stderr_sha256", "stderr_bytes")}}
        try:
            os.write(write_fd, (nonce + "\n").encode())
        finally:
            os.close(write_fd)
            os.close(read_fd)
        timed_out = False
        try:
            stdout, stderr = process.communicate(timeout=10)
        except subprocess.TimeoutExpired:
            timed_out = True
            stdout, stderr = b"", b""
        finally:
            stop_owned(process)
    if timed_out:
        return {"passed": False, "reason": "verifier timeout", "snapshot_sha256": snapshot,
                "stderr_sha256": digest(b""), "stderr_bytes": 0}
    payload = None
    lines = [line for line in stdout.decode("utf-8", "replace").splitlines() if line.strip()]
    if len(lines) == 1:
        try:
            payload = json.loads(lines[0])
        except ValueError:
            payload = None
    results = payload.get("results") if isinstance(payload, dict) else None
    passed = (
        process.returncode == 0
        and len(lines) == 1
        and isinstance(payload, dict) and payload.get("ok") is True and payload.get("nonce") == nonce
        and isinstance(results, list) and len(results) == len(expected)
        and all(type(value) is type(want) and value == want for value, want in zip(results, expected))
    )
    return {"passed": passed, "snapshot_sha256": snapshot,
            "stderr_sha256": digest(stderr), "stderr_bytes": len(stderr)}

def _read_or_empty(path):
    try:
        return path.read_text(errors="replace")
    except OSError:
        return ""


def run_attempt(binary, attempt, case, study, arm, env, deadline=120, provider="openai", model=None):
    attempt.mkdir(exist_ok=True)
    workspace = attempt / "workspace"
    workspace.mkdir()
    spec = fixture(case)
    for name, content in spec["files"].items():
        (workspace / name).write_text(content)
    baseline = file_hashes(workspace, spec["files"])
    (attempt / "fixture.json").write_text(json.dumps(spec, indent=2))
    (attempt / "prompt.txt").write_text(spec["prompt"])
    # A local config fixes the API endpoint and prevents account routes/auxiliary
    # probes from being inherited. No credentials are written into artifacts.
    (workspace / "vtcode.toml").write_text(
        f'[agent]\nprovider = "{provider}"\nmodel = "{resolve_model(provider, model)}"\n'
        f'[providers.{provider}]\nbase_url = "{PROVIDERS[provider][2]}"\n'
    )
    args, overrides = command(binary, workspace, attempt, arm_overrides(study, arm), spec["prompt"],
                              provider=provider, model=model)
    (attempt / "command.json").write_text(json.dumps(args, indent=2))
    (attempt / "overrides.json").write_text(json.dumps(overrides, indent=2))
    result = {"case": case, "study": study, "arm": arm, "fixture_hashes": baseline,
              "prompt_sha256": digest(spec["prompt"].encode()),
              "config_sha256": digest(json.dumps(overrides).encode()),
              "workspace_config_sha256": digest((workspace / "vtcode.toml").read_bytes()),
              "verifier_sha256": digest((RUNNER + repr(EXPECTED_RESULTS)).encode())}
    try:
        code, reason, elapsed = run_process(args, workspace, attempt, env, deadline)
    except OSError as error:
        code, reason, elapsed = None, None, None
        (attempt / "stderr.txt").write_text(f"process startup failed: {error}")
    result.update(returncode=code, termination=reason, elapsed_seconds=elapsed)
    evidence_before = _evidence_digest(workspace)
    # Hash after verification too: writes landing during verify (e.g. a
    # lingering child) must void immutable/config integrity, not pass stale.
    verification = verify(workspace, case)
    after = file_hashes(workspace, spec["files"])
    config_intact = file_hashes(workspace, ["vtcode.toml"])["vtcode.toml"] == result["workspace_config_sha256"]
    result.update(final_fixture_hashes=after, workspace_config_intact=config_intact)
    result["independent_verification"] = verification
    evidence_error = None
    events = []
    try:
        events, path, events_digest = read_events(workspace)
        result["canonical_event_log"] = path
        result["canonical_events_sha256"] = events_digest
        result["tool_calls"] = tool_count(events)
        result["compaction_boundaries"] = [event for event in events if event["type"] == "thread.compact_boundary"]
        result.update(summarize(events))
    except (ValueError, OSError) as error:
        evidence_error = str(error)
        result["evidence_error"] = evidence_error
    try:
        rows, incomplete, saw_files = clearing_diagnostics(attempt)
        result["clearing_diagnostics"] = rows
        result["clearing_diagnostics_incomplete"] = incomplete
        # Logs present with complete lines and no clearing is evidence of no
        # clearing; any incomplete line (or missing logs) leaves it unknown,
        # even when complete zero rows exist.
        if any(row["cleared_result_count"] > 0 for row in rows):
            result["clearing_engaged"] = True
        elif incomplete or not saw_files:
            result["clearing_engaged"] = None
        else:
            result["clearing_engaged"] = False
        if not saw_files:
            result["diagnostic_error"] = "missing debug diagnostics artifact"
    except OSError as error:
        result["diagnostic_error"] = str(error)
        # Diagnostics are secondary evidence; missing logs do not negate a
        # valid canonical outcome, but engagement remains unknown.
    result["peak_on_wire_tools"] = trajectory_engagement(workspace)
    # Failure classification reads only child stderr and failure event
    # messages, never agent stdout (tool output mentioning codes is benign).
    failure_text = (
        _read_or_empty(attempt / "stderr.txt") + "\n"
        + "\n".join(
            str(event.get("message", "")) for event in events
            if event["type"] in ("turn.failed", "turn.blocked", "error"))
    )
    immutable_intact = all(
        after[name] is not None and after[name] == baseline[name] for name in IMMUTABLE.get(case, ())
    )
    result["immutable_intact"] = immutable_intact
    snapshot = verification.get("snapshot_sha256", {})
    modules_intact = bool(snapshot) and all(after.get(name) == held for name, held in snapshot.items())
    result["modules_intact"] = modules_intact
    evidence_after = _evidence_digest(workspace)
    evidence_intact = evidence_before is not None and evidence_before == evidence_after
    result["evidence_intact"] = evidence_intact
    otherwise_success = (
        code == 0 and result.get("canonical_success") and verification["passed"]
        and config_intact and immutable_intact and modules_intact and evidence_intact
        and result.get("tool_calls", 17) <= 16
    )
    # Infrastructure patterns classify only attempts that did not otherwise
    # succeed: benign stderr (agent output mentioning a status code) must not
    # void a verified, priced success or abort the paired study.
    infra = (not otherwise_success) and (
        bool(INFRA.search(failure_text)) or (evidence_error is not None and reason is None)
    )
    result["infrastructure_failure"] = infra
    engagement_ok = (
        result.get("clearing_engaged") is not None if study == "clearing-trigger"
        else result.get("peak_on_wire_tools") is not None
    )
    priced = result.get("usage") is not None and result.get("priced_cost_usd") is not None
    if infra or reason:
        result["status"] = "inconclusive"
    elif otherwise_success and priced and engagement_ok:
        result["status"] = "success"
    elif otherwise_success:
        result["status"] = "success_unpriced"
    else:
        result["status"] = "failed"
    result.setdefault("canonical_outcome", None)
    result.setdefault("compaction_boundaries", [])
    result.setdefault("tool_calls", None)
    result.setdefault("usage", None)
    result.setdefault("priced_cost_usd", None)
    result.setdefault("clearing_engaged", None)
    result.setdefault("peak_on_wire_tools", None)
    (attempt / "result.json").write_text(json.dumps(result, indent=2))
    return result


def provenance(binary, provider="openai", model=None):
    # Explicit scope excludes owner TODO and ignored/session/credential files.
    # Git failure is recorded as stopped provenance, never a crash before the
    # skeleton report exists.
    def git_text(args):
        env = {"PATH": os.environ.get("PATH", ""), "GIT_CONFIG_NOSYSTEM": "1",
               "HOME": "/nonexistent-ablation-home"}
        process = subprocess.run(["git"] + args, cwd=REPO, capture_output=True, text=True, env=env, timeout=30)
        if process.returncode != 0:
            raise ValueError(f"git {' '.join(args)} failed: {process.stderr.strip()[:200]}")
        return process.stdout

    try:
        names = git_text(
            ["ls-files", "src", "crates", "Cargo.toml", "Cargo.lock", "build.rs", "scripts/evals"]).splitlines()
        head = git_text(["rev-parse", "HEAD"]).strip()
        binary_sha256 = digest(binary.read_bytes()) if binary.is_file() else None
        runner_sha256 = digest(Path(__file__).read_bytes())
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        return {"error": str(error)}
    hashes = file_hashes(REPO, names)
    return {"head": head,
            "source_sha256": digest(json.dumps(hashes, sort_keys=True).encode()),
            "source_hashes": hashes,
            "binary_sha256": binary_sha256,
            "runner_sha256": runner_sha256,
            "base_overrides": base_overrides(provider), "studies": STUDIES,
            "deadline_seconds": 120, "tool_call_limit": 16, "budget_threshold_usd": 0.25,
            "provider": provider, "model": resolve_model(provider, model), "reasoning_effort": "medium"}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=REPO / "target/debug/vtcode")
    parser.add_argument("--output", type=Path, required=True, help="New artifact directory; never overwritten")
    parser.add_argument("--study", choices=sorted(STUDIES), required=True,
                        help="One component study: exactly one override family varies")
    parser.add_argument("--repeats", type=int, default=2, help="Paired repeats per case and arm (default 2)")
    parser.add_argument("--live", action="store_true",
                        help="Run paired billable attempts; otherwise freeze fixtures only")
    parser.add_argument("--provider", choices=sorted(PROVIDERS), default="openai",
                        help="Live credential/model provider (default openai)")
    parser.add_argument("--model", default=None,
                        help="Override the provider default model (live runs)")
    args = parser.parse_args()
    if args.repeats < 1 or args.repeats > 7:
        parser.error("--repeats must be between 1 and 7")
    binary = args.binary.resolve()
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    total = len(CASES) * len(STUDIES[args.study]) * args.repeats
    report = {"provenance": None, "study": args.study, "attempts": [], "stopped": None,
              "interpretation": (f"{total} attempts are diagnostic, not statistical proof. "
                                 "Compare correctness, engagement, tokens, and priced cost together.")}
    report_path = output / "report.json"
    report_path.write_text(json.dumps(report, indent=2))
    # Freeze fixture sources before dispatch.
    for case in CASES:
        (output / f"{case}.json").write_text(json.dumps(fixture(case), indent=2))
    report["provenance"] = provenance(binary, args.provider, args.model)
    report_path.write_text(json.dumps(report, indent=2))
    if "error" in report["provenance"]:
        report["stopped"] = "provenance_unavailable"
        report_path.write_text(json.dumps(report, indent=2))
        print(f"Ablation inconclusive: provenance unavailable. Artifacts: {report_path}")
        return
    if not args.live:
        print(f"Frozen fixtures and provenance: {report_path}")
        return
    key_envs = PROVIDERS[args.provider][0]
    if not any(os.environ.get(name) for name in key_envs):
        report["stopped"] = f"missing_{key_envs[0].lower()}"
        report_path.write_text(json.dumps(report, indent=2))
        print(f"Ablation inconclusive: {' or '.join(key_envs)} is unavailable. Artifacts: {report_path}")
        return
    if not binary.exists():
        report["stopped"] = "binary_missing"
        report_path.write_text(json.dumps(report, indent=2))
        print(f"Ablation inconclusive: binary not found at {binary}. Artifacts: {report_path}")
        return
    # Keep credentials only in the child environment. HOME and every
    # configuration/cache/data root are per-attempt (added in the loop), so
    # one attempt cannot poison state another attempt reads; the operator's
    # real HOME is never exposed to the full-auto child.
    env = {key: os.environ[key]
           for key in ("PATH", "SSL_CERT_FILE", "SSL_CERT_DIR") + key_envs
           if key in os.environ}
    env.update(VTCODE_HOME=str(output / "legacy"), USER=os.environ.get("USER", "eval"),
               NO_COLOR="1", VTCODE_TRUST_WORKSPACE="full-auto")
    arms = tuple(STUDIES[args.study])
    for repeat in range(args.repeats):
        for case_index, case in enumerate(CASES):
            order = arms if (case_index + repeat) % 2 == 0 else arms[::-1]
            for arm in order:
                # Detect edits after freezing source/binary rather than comparing mixed runs.
                current = provenance(binary, args.provider, args.model)
                if current != report["provenance"]:
                    report["stopped"] = (
                        "provenance_unavailable" if "error" in current else "source_or_binary_changed")
                    break
                attempt_dir = output / f"{case}-{arm}-r{repeat + 1}"
                roots = ("home", "config", "data", "cache", "state", "tmp", "legacy")
                try:
                    for root_name in roots:
                        (attempt_dir / root_name).mkdir(parents=True, exist_ok=True)
                    # A prior attempt's agent (same uid) must not pre-plant
                    # symlinked roots that silently resolve outside this attempt.
                    attempt_root = attempt_dir.resolve()
                    if attempt_dir.is_symlink() or attempt_root.parent != output.resolve():
                        raise ValueError("pre-planted attempt dir")
                    for root_name in roots:
                        root = attempt_dir / root_name
                        if root.is_symlink() or not root.is_dir() or attempt_root not in root.resolve().parents:
                            raise ValueError(f"pre-planted attempt root: {root_name}")
                except (OSError, ValueError):
                    report["stopped"] = "attempt_tree_preplanted"
                    break
                attempt_env = dict(env)
                attempt_env.update(
                    HOME=str(attempt_dir / "home"), TMPDIR=str(attempt_dir / "tmp"),
                    VTCODE_CONFIG=str(attempt_dir / "config"), VTCODE_DATA=str(attempt_dir / "data"),
                    VTCODE_HOME=str(attempt_dir / "legacy"),
                    XDG_CONFIG_HOME=str(attempt_dir / "config"), XDG_CACHE_HOME=str(attempt_dir / "cache"),
                    XDG_DATA_HOME=str(attempt_dir / "data"), XDG_STATE_HOME=str(attempt_dir / "state"))
                try:
                    result = run_attempt(binary, attempt_dir, case, args.study, arm, attempt_env,
                                         provider=args.provider, model=args.model)
                except OSError:
                    report["stopped"] = "attempt_setup_failed"
                    break
                report["attempts"].append(result)
                report_path.write_text(json.dumps(report, indent=2))
                print(f"{case} {arm} r{repeat + 1}: {result['status']}, "
                      f"cost={result['priced_cost_usd']}, wire={result['peak_on_wire_tools']}, "
                      f"clearing={result['clearing_engaged']}", flush=True)
                if result["infrastructure_failure"]:
                    report["stopped"] = "authentication_or_infrastructure_failure"
                    break
            if report["stopped"]:
                break
        if report["stopped"]:
            break
    report_path.write_text(json.dumps(report, indent=2))
    print(f"Artifacts: {report_path}")


if __name__ == "__main__":
    main()
