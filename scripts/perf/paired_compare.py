#!/usr/bin/env python3
"""Compare two commands with rotating order and an identical-code A/A control.

Wall time includes process startup and cleanup. Use this for executable-level
comparisons, not as a substitute for operation-level Criterion measurements.
"""

import argparse
import json
import math
import os
import signal
import statistics
import subprocess
import sys
import tempfile
import time
from collections.abc import Callable, Sequence
from functools import partial
from pathlib import Path


PASS_LIMIT_PCT = 3.0
FAIL_LIMIT_PCT = 5.0
CONTROL_LIMIT_PCT = 3.0
SPREAD_LIMIT_PCT = 6.0
FLOAT_TOLERANCE = 1e-9


def positive_timeout(value: str) -> float:
    try:
        timeout = float(value)
    except ValueError as error:
        raise argparse.ArgumentTypeError("timeout must be a number") from error
    if not math.isfinite(timeout) or timeout <= 0:
        raise argparse.ArgumentTypeError("timeout must be finite and greater than zero")
    return timeout


def terminate_process_tree(process: subprocess.Popen) -> None:
    if os.name == "nt":
        try:
            subprocess.run(
                ["taskkill", "/PID", str(process.pid), "/T", "/F"],
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                check=False,
            )
        except OSError:
            pass
    else:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except OSError:
            pass
    try:
        process.kill()
    except OSError:
        pass


def run_command(command: Sequence[str], timeout: float | None) -> None:
    options = (
        {"creationflags": subprocess.CREATE_NEW_PROCESS_GROUP}
        if os.name == "nt"
        else {"start_new_session": True}
    )
    process = subprocess.Popen(
        command,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        **options,
    )
    try:
        process.wait(timeout=timeout)
    except BaseException:
        terminate_process_tree(process)
        process.wait()
        raise
    if process.returncode:
        raise subprocess.CalledProcessError(process.returncode, command)


def timed_run(command: Sequence[str], timeout: float | None = None) -> float:
    started = time.perf_counter()
    run_command(command, timeout)
    return (time.perf_counter() - started) * 1000.0


def compare(
    baseline: Sequence[str],
    candidate: Sequence[str],
    rounds: int,
    runner: Callable[[Sequence[str]], float] | None = None,
    timeout: float | None = None,
) -> dict:
    if rounds < 2:
        raise ValueError("rounds must be at least 2")
    if timeout is not None and (not math.isfinite(timeout) or timeout <= 0):
        raise ValueError("timeout must be finite and greater than zero")
    if runner is None:
        runner = partial(timed_run, timeout=timeout)

    for _ in range(2):
        runner(baseline)
        runner(candidate)

    baseline_runs = []
    candidate_runs = []
    control_first_runs = []
    control_second_runs = []
    for index in range(rounds):
        pair = (baseline, candidate) if index % 2 == 0 else (candidate, baseline)
        durations = [runner(command) for command in pair]
        baseline_runs.append(durations[0] if index % 2 == 0 else durations[1])
        candidate_runs.append(durations[1] if index % 2 == 0 else durations[0])

        control_first_runs.append(runner(baseline))
        control_second_runs.append(runner(baseline))

    baseline_median = statistics.median(baseline_runs)
    candidate_median = statistics.median(candidate_runs)
    control_first_median = statistics.median(control_first_runs)
    control_second_median = statistics.median(control_second_runs)
    if (
        min(
            baseline_median,
            candidate_median,
            control_first_median,
            control_second_median,
        )
        <= 0
    ):
        raise ValueError("all median durations must be positive")

    delta_pct = (candidate_median / baseline_median - 1.0) * 100.0
    control_delta_pct = (control_second_median / control_first_median - 1.0) * 100.0
    deltas = [delta_pct, control_delta_pct]
    spread_pct = max(deltas) - min(deltas)
    if (
        abs(control_delta_pct) > CONTROL_LIMIT_PCT + FLOAT_TOLERANCE
        or spread_pct > SPREAD_LIMIT_PCT + FLOAT_TOLERANCE
    ):
        verdict = "inconclusive"
        reason = "host-noise-control-exceeded"
    elif delta_pct <= PASS_LIMIT_PCT + FLOAT_TOLERANCE:
        verdict = "pass"
        reason = "within-pass-limit"
    elif delta_pct >= FAIL_LIMIT_PCT - FLOAT_TOLERANCE:
        verdict = "fail"
        reason = "exceeds-fail-limit"
    else:
        verdict = "inconclusive"
        reason = "between-pass-and-fail-limits"

    return {
        "baseline_command": list(baseline),
        "candidate_command": list(candidate),
        "rounds": rounds,
        "timeout_seconds": timeout,
        "warmup_runs_per_command": 2,
        "baseline_runs_ms": baseline_runs,
        "candidate_runs_ms": candidate_runs,
        "control_first_runs_ms": control_first_runs,
        "control_second_runs_ms": control_second_runs,
        "baseline_median_ms": baseline_median,
        "candidate_median_ms": candidate_median,
        "delta_pct": delta_pct,
        "control_delta_pct": control_delta_pct,
        "spread_pct": spread_pct,
        "limits_pct": {
            "pass_at_or_below": PASS_LIMIT_PCT,
            "fail_at_or_above": FAIL_LIMIT_PCT,
            "control_absolute_max": CONTROL_LIMIT_PCT,
            "spread_max": SPREAD_LIMIT_PCT,
        },
        "verdict": verdict,
        "reason": reason,
    }


def write_report(path: str, report: dict) -> None:
    """Atomically replace a report without exposing command lines to other users."""
    destination = Path(path)
    temporary_path = None
    try:
        with tempfile.NamedTemporaryFile(
            mode="w",
            encoding="utf-8",
            dir=destination.parent,
            prefix=f".{destination.name}.",
            delete=False,
        ) as handle:
            temporary_path = Path(handle.name)
            handle.write(json.dumps(report, indent=2) + "\n")
        os.replace(temporary_path, destination)
    finally:
        if temporary_path is not None:
            temporary_path.unlink(missing_ok=True)


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--rounds", type=int, default=9, help="measured rounds (minimum 2; default 9)"
    )
    parser.add_argument(
        "--report", type=str, help="also write the JSON report to this path"
    )
    parser.add_argument(
        "--timeout",
        type=positive_timeout,
        help="per-command timeout in seconds; terminates the command on expiry",
    )
    parser.add_argument(
        "baseline", nargs=argparse.REMAINDER, help="baseline command after --"
    )
    args = parser.parse_args(argv)
    commands = args.baseline
    if commands[:1] == ["--"]:
        commands = commands[1:]
    if "--" not in commands:
        parser.error("expected: [options] -- baseline-command -- candidate-command")
    separator = commands.index("--")
    baseline = commands[:separator]
    candidate = commands[separator + 1 :]
    if not baseline or not candidate:
        parser.error("baseline and candidate commands must not be empty")

    try:
        report = compare(baseline, candidate, args.rounds, timeout=args.timeout)
        output = json.dumps(report, indent=2) + "\n"
        if args.report:
            write_report(args.report, report)
    except (
        ValueError,
        OSError,
        subprocess.CalledProcessError,
        subprocess.TimeoutExpired,
    ) as error:
        print(f"paired_compare: {error}", file=sys.stderr)
        return 2

    print(output, end="")
    return {"pass": 0, "fail": 1, "inconclusive": 2}[report["verdict"]]


if __name__ == "__main__":
    sys.exit(main())
