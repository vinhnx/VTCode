#!/usr/bin/env python3
"""Compare two commands with interleaved paired rounds and an A/A control.

Each round pairs one baseline run with one candidate run in seeded-shuffled
order. The comparison works on per-round log-ratios (candidate / baseline):
the Hodges-Lehmann ratio with an exact Wilcoxon interval, a Wilcoxon
signed-rank test, and a TOST equivalence test at a +/-5% margin. Fewer than
six effective rounds cannot support an exact 95% interval, so the verdict
stays inconclusive and only the effect size and range are reported.

Wall time includes process startup and cleanup. Use this for executable-level
comparisons, not as a substitute for operation-level Criterion measurements.
"""

import argparse
import hashlib
import json
import math
import os
import random
import signal
import statistics
import subprocess
import sys
import tempfile
import time
from collections.abc import Callable, Sequence
from functools import lru_cache, partial
from pathlib import Path


PASS_LIMIT_PCT = 3.0
FAIL_LIMIT_PCT = 5.0
CONTROL_LIMIT_PCT = 3.0
SPREAD_LIMIT_PCT = 6.0
FLOAT_TOLERANCE = 1e-9
# Equivalence margin: a candidate within +/-5% of the baseline is parity.
MARGIN_PCT = 5.0
MARGIN_LOG = math.log(1.0 + MARGIN_PCT / 100.0)
ALPHA = 0.05
MIN_ROUNDS_FOR_VERDICT = 6
EXACT_MAX_N = 30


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


def _run_with_retry(
    runner: Callable[[Sequence[str]], float],
    command: Sequence[str],
    invalid_key: str,
    invalid_attempts: dict,
) -> float:
    """Run once, retry once on failure, and count the invalid attempt.

    The retry rule is identical for baseline and candidate. A second failure
    propagates and aborts the comparison, so a broken command never produces
    a partial report.
    """
    try:
        return runner(command)
    except (subprocess.CalledProcessError, subprocess.TimeoutExpired, OSError):
        invalid_attempts[invalid_key] += 1
        return runner(command)


def _command_sha256(command: Sequence[str]) -> str | None:
    if not command:
        return None
    path = Path(command[0])
    try:
        if not path.is_file():
            return None
        digest = hashlib.sha256()
        with path.open("rb") as handle:
            for chunk in iter(lambda: handle.read(1024 * 1024), b""):
                digest.update(chunk)
        return digest.hexdigest()
    except OSError:
        return None


def _host_load() -> float | None:
    getloadavg = getattr(os, "getloadavg", None)
    if getloadavg is None:
        return None
    try:
        return float(getloadavg()[0])
    except (OSError, IndexError, ValueError):
        return None


@lru_cache(maxsize=None)
def _wilcoxon_cdf(n: int) -> tuple[float, ...]:
    """Exact P(W+ <= w) for w = 0..n(n+1)/2 under the signed-rank null."""
    total = n * (n + 1) // 2
    counts = [0] * (total + 1)
    counts[0] = 1
    for rank in range(1, n + 1):
        for value in range(total, rank - 1, -1):
            counts[value] += counts[value - rank]
    outcomes = 2**n
    cumulative = []
    running = 0
    for count in counts:
        running += count
        cumulative.append(running / outcomes)
    return tuple(cumulative)


def _average_ranks(values: Sequence[float]) -> tuple[list[float], list[int]]:
    order = sorted(range(len(values)), key=values.__getitem__)
    ranks = [0.0] * len(values)
    tie_sizes: list[int] = []
    index = 0
    while index < len(order):
        end = index
        while end + 1 < len(order) and values[order[end + 1]] == values[order[index]]:
            end += 1
        average = (index + end) / 2.0 + 1.0
        for position in range(index, end + 1):
            ranks[order[position]] = average
        if end > index:
            tie_sizes.append(end - index + 1)
        index = end + 1
    return ranks, tie_sizes


def _wplus(diffs: Sequence[float]) -> tuple[int, float, list[int]]:
    """Signed-rank sum for nonzero diffs, with average ranks for ties."""
    nonzero = [value for value in diffs if value != 0.0]
    if not nonzero:
        return 0, 0.0, []
    ranks, tie_sizes = _average_ranks([abs(value) for value in nonzero])
    w_plus = sum(rank for rank, value in zip(ranks, nonzero, strict=True) if value > 0)
    return len(nonzero), w_plus, tie_sizes


def wilcoxon_p_values(diffs: Sequence[float]) -> dict:
    """Two-sided signed-rank p-value on nonzero diffs (exact, else normal)."""
    n, w_plus, tie_sizes = _wplus(diffs)
    if n == 0:
        return {"n": 0, "w_plus": 0.0, "p_two_sided": 1.0, "method": "exact"}
    if not tie_sizes and n <= EXACT_MAX_N:
        cdf = _wilcoxon_cdf(n)
        observed = int(round(w_plus))
        p_le = cdf[observed]
        p_ge = 1.0 - (cdf[observed - 1] if observed > 0 else 0.0)
        p_two_sided = min(1.0, 2.0 * min(p_le, p_ge))
        return {"n": n, "w_plus": w_plus, "p_two_sided": p_two_sided, "method": "exact"}
    variance = n * (n + 1) * (2 * n + 1) / 24.0 - sum(
        size**3 - size for size in tie_sizes
    ) / 48.0
    if variance <= 0:
        return {"n": n, "w_plus": w_plus, "p_two_sided": 1.0, "method": "normal"}
    mean = n * (n + 1) / 4.0
    offset = w_plus - mean
    if offset > 0:
        offset -= 0.5
    elif offset < 0:
        offset += 0.5
    z_score = offset / math.sqrt(variance)
    p_two_sided = math.erfc(abs(z_score) / math.sqrt(2.0))
    return {
        "n": n,
        "w_plus": w_plus,
        "p_two_sided": min(1.0, p_two_sided),
        "method": "normal",
    }


def _one_sided_p(diffs: Sequence[float], upper_tail: bool) -> float:
    """One-sided signed-rank p-value: upper tail tests centre > 0."""
    n, w_plus, tie_sizes = _wplus(diffs)
    if n == 0:
        return 1.0
    if not tie_sizes and n <= EXACT_MAX_N:
        cdf = _wilcoxon_cdf(n)
        observed = int(round(w_plus))
        if upper_tail:
            return 1.0 - (cdf[observed - 1] if observed > 0 else 0.0)
        return cdf[observed]
    variance = n * (n + 1) * (2 * n + 1) / 24.0 - sum(
        size**3 - size for size in tie_sizes
    ) / 48.0
    if variance <= 0:
        return 1.0
    mean = n * (n + 1) / 4.0
    offset = w_plus - mean
    if upper_tail and offset > 0:
        offset -= 0.5
    elif not upper_tail and offset < 0:
        offset += 0.5
    z_score = offset / math.sqrt(variance)
    if upper_tail:
        return 0.5 * math.erfc(z_score / math.sqrt(2.0))
    return 0.5 * math.erfc(-z_score / math.sqrt(2.0))


def _walsh_averages(diffs: Sequence[float]) -> list[float]:
    averaged = [
        (diffs[i] + diffs[j]) / 2.0
        for i in range(len(diffs))
        for j in range(i, len(diffs))
    ]
    averaged.sort()
    return averaged


def _hl_interval(walsh: Sequence[float], n: int, alpha: float) -> tuple[float, float] | None:
    """Hodges-Lehmann interval from sorted Walsh averages.

    Exact (Wilcoxon-rank cut) up to ``EXACT_MAX_N`` rounds — the exact
    null table is cubic to build, so large sessions cut the same number of
    Walsh averages from each end via the normal approximation instead.
    Returns None when no exact interval exists at this n and alpha.
    """
    if n == 0 or not walsh:
        return None
    if n > EXACT_MAX_N:
        mean = n * (n + 1) / 4.0
        variance = n * (n + 1) * (2 * n + 1) / 24.0
        z_value = statistics.NormalDist().inv_cdf(1.0 - alpha / 2.0)
        cut = int(round(mean - z_value * math.sqrt(variance)))
        cut = max(0, min(cut, (len(walsh) - 1) // 2))
        return walsh[cut], walsh[len(walsh) - 1 - cut]
    cdf = _wilcoxon_cdf(n)
    cut = -1
    for value, probability in enumerate(cdf):
        if probability <= alpha / 2.0:
            cut = value
        else:
            break
    if cut < 0:
        return None
    return walsh[cut], walsh[len(walsh) - 1 - cut]


def _sign_flip_p(diffs: Sequence[float], seed: int) -> float:
    """Permutation cross-check on the mean; no verdict depends on it."""
    nonzero = [value for value in diffs if value != 0.0]
    if not nonzero:
        return 1.0
    observed = abs(statistics.fmean(nonzero))
    n = len(nonzero)
    if n <= 16:
        extreme = 0
        for mask in range(2**n):
            flipped = sum(
                value if (mask >> index) & 1 else -value
                for index, value in enumerate(nonzero)
            ) / n
            if abs(flipped) >= observed - 1e-15:
                extreme += 1
        return extreme / (2**n)
    rng = random.Random(seed)
    draws = 20000
    extreme = 0
    for _ in range(draws):
        flipped = sum(rng.choice((-1.0, 1.0)) * value for value in nonzero) / n
        if abs(flipped) >= observed - 1e-15:
            extreme += 1
    return (extreme + 1) / (draws + 1)


def paired_analysis(log_ratios: Sequence[float], seed: int = 0) -> dict:
    """Paired statistics on per-round log-ratios.

    Exact-zero log-ratios are dropped for the rank statistics (recorded as
    ``n_effective``); the TOST shifts use every round before dropping zeros
    relative to the shifted centre.
    """
    diffs = [value for value in log_ratios if value != 0.0]
    n = len(diffs)
    walsh = _walsh_averages(diffs)
    hl_log = statistics.median(walsh) if walsh else 0.0
    ci95_log = _hl_interval(walsh, n, 0.05)
    ci90_log = _hl_interval(walsh, n, 0.10)
    wilcoxon = wilcoxon_p_values(diffs)
    p_lower = _one_sided_p([value + MARGIN_LOG for value in log_ratios], True)
    p_upper = _one_sided_p([value - MARGIN_LOG for value in log_ratios], False)

    def as_ratio(interval: tuple[float, float] | None) -> list[float] | None:
        if interval is None:
            return None
        return [math.exp(interval[0]), math.exp(interval[1])]

    return {
        "log_ratios": list(log_ratios),
        "n_effective": n,
        "hl_ratio": math.exp(hl_log),
        "ci95_ratio": as_ratio(ci95_log),
        "ci90_ratio": as_ratio(ci90_log),
        "log_ratio_range": [min(log_ratios), max(log_ratios)] if log_ratios else None,
        "wilcoxon": wilcoxon,
        "sign_flip_p": _sign_flip_p(diffs, seed),
        "tost": {
            "margin_pct": MARGIN_PCT,
            "p_lower": p_lower,
            "p_upper": p_upper,
            "equivalent": p_lower <= ALPHA and p_upper <= ALPHA,
        },
    }


def _chi2_fifth_percentile(df: int) -> float:
    """Chi-square 5th percentile (exact at df=1, Wilson-Hilferty above)."""
    if df == 1:
        # The approximation's cubic term collapses near zero at df=1; the
        # exact 5th percentile of chi-square(1) is 0.00393214...
        return 0.003932140028544284
    z_value = -1.6448536269514722
    term = 1.0 - 2.0 / (9.0 * df) + z_value * math.sqrt(2.0 / (9.0 * df))
    return max(df * term**3, 1e-9)


def plan_rounds(
    log_ratios: Sequence[float],
    sims: int = 1000,
    seed: int = 12345,
    target_power: float = 0.8,
    max_rounds: int = 40,
) -> dict:
    """Plan rounds from a pilot by simulation at a pessimistic spread.

    Simulates normal log-ratios at the pilot spread's upper confidence bound
    (a short pilot underestimates spread easily) and finds the smallest round
    count reaching ``target_power`` both for detecting a margin-sized
    difference and for showing equivalence within the margin. A zero-variance
    pilot usually means a stuck metric; it is flagged, never planned from.
    """
    clean = [value for value in log_ratios if math.isfinite(value)]
    if len(clean) < 2:
        raise ValueError("planning needs at least 2 pilot log-ratios")
    if sims < 1:
        raise ValueError("sims must be at least 1")
    sd_measured = statistics.stdev(clean)
    base = {
        "pilot_rounds": len(clean),
        "sd_measured_log": sd_measured,
        "margin_pct": MARGIN_PCT,
        "target_power": target_power,
        "sims_per_level": sims,
        "seed": seed,
    }
    if sd_measured == 0.0:
        return {
            **base,
            "sd_planning_log": 0.0,
            "zero_variance": True,
            "rounds_for_detection": None,
            "rounds_for_equivalence": None,
            "rounds_recommended": None,
            "note": "zero pilot variance: audit the metric before planning",
        }
    chi2 = _chi2_fifth_percentile(len(clean) - 1)
    sd_planning = sd_measured * math.sqrt((len(clean) - 1) / chi2)
    rng = random.Random(seed)

    def draw(count: int, centre: float) -> list[float]:
        return [rng.gauss(centre, sd_planning) for _ in range(count)]

    def detection_power(count: int) -> float:
        hits = sum(
            wilcoxon_p_values(draw(count, MARGIN_LOG))["p_two_sided"] <= ALPHA
            for _ in range(sims)
        )
        return hits / sims

    def equivalence_power(count: int) -> float:
        hits = 0
        for _ in range(sims):
            sample = draw(count, 0.0)
            lower = _one_sided_p([value + MARGIN_LOG for value in sample], True)
            upper = _one_sided_p([value - MARGIN_LOG for value in sample], False)
            if lower <= ALPHA and upper <= ALPHA:
                hits += 1
        return hits / sims

    rounds_for_detection = None
    rounds_for_equivalence = None
    for count in range(MIN_ROUNDS_FOR_VERDICT, max_rounds + 1):
        if rounds_for_detection is None and detection_power(count) >= target_power:
            rounds_for_detection = count
        if rounds_for_equivalence is None and equivalence_power(count) >= target_power:
            rounds_for_equivalence = count
        if rounds_for_detection is not None and rounds_for_equivalence is not None:
            break
    recommended = None
    if rounds_for_detection is not None and rounds_for_equivalence is not None:
        recommended = max(rounds_for_detection, rounds_for_equivalence)
    return {
        **base,
        "sd_planning_log": sd_planning,
        "zero_variance": False,
        "rounds_for_detection": rounds_for_detection,
        "rounds_for_equivalence": rounds_for_equivalence,
        "rounds_recommended": recommended,
    }


def _verdict_for(analysis: dict, control_exceeded: bool) -> tuple[str, str, str]:
    """Map paired statistics to (verdict, reason, detail).

    Verdicts need the test and the interval to agree. A significant result
    inside the margin still reads as parity.
    """
    if control_exceeded:
        return "inconclusive", "host-noise-control-exceeded", "inconclusive"
    if analysis["n_effective"] < MIN_ROUNDS_FOR_VERDICT:
        return "inconclusive", "too-few-rounds-for-exact-interval", "inconclusive"
    ci90 = analysis["ci90_ratio"]
    margin_inner = 1.0 / (1.0 + MARGIN_PCT / 100.0)
    margin_outer = 1.0 + MARGIN_PCT / 100.0
    if (
        analysis["tost"]["equivalent"]
        and ci90 is not None
        and ci90[0] >= margin_inner
        and ci90[1] <= margin_outer
    ):
        return "pass", "parity-within-margin", "parity"
    ci95 = analysis["ci95_ratio"]
    significant = analysis["wilcoxon"]["p_two_sided"] <= ALPHA
    if significant and ci95 is not None and ci95[0] > 1.0:
        return "fail", "worse-than-baseline", "worse"
    if significant and ci95 is not None and ci95[1] < 1.0:
        return "pass", "better-than-baseline", "better"
    return "inconclusive", "insufficient-evidence", "inconclusive"


def compare(
    baseline: Sequence[str],
    candidate: Sequence[str],
    rounds: int,
    runner: Callable[[Sequence[str]], float] | None = None,
    timeout: float | None = None,
    seed: int | None = None,
) -> dict:
    if rounds < 2:
        raise ValueError("rounds must be at least 2")
    if timeout is not None and (not math.isfinite(timeout) or timeout <= 0):
        raise ValueError("timeout must be finite and greater than zero")
    if runner is None:
        runner = partial(timed_run, timeout=timeout)
    actual_seed = random.SystemRandom().randrange(2**63) if seed is None else seed
    rng = random.Random(actual_seed)
    invalid_attempts = {"baseline": 0, "candidate": 0}

    def run_tracked(command: Sequence[str], key: str) -> float:
        duration = _run_with_retry(runner, command, key, invalid_attempts)
        if not math.isfinite(duration) or duration <= 0:
            raise ValueError("all durations must be finite and positive")
        return duration

    for _ in range(2):
        run_tracked(baseline, "baseline")
        run_tracked(candidate, "candidate")

    baseline_runs = []
    candidate_runs = []
    control_first_runs = []
    control_second_runs = []
    round_order = []
    host_load_per_round = []
    for _ in range(rounds):
        host_load_per_round.append(_host_load())
        candidate_first = rng.random() < 0.5
        round_order.append("candidate_first" if candidate_first else "baseline_first")
        pair = (candidate, baseline) if candidate_first else (baseline, candidate)
        durations = [
            run_tracked(pair[0], "candidate" if candidate_first else "baseline"),
            run_tracked(pair[1], "baseline" if candidate_first else "candidate"),
        ]
        if candidate_first:
            candidate_runs.append(durations[0])
            baseline_runs.append(durations[1])
        else:
            baseline_runs.append(durations[0])
            candidate_runs.append(durations[1])

        control_first_runs.append(run_tracked(baseline, "baseline"))
        control_second_runs.append(run_tracked(baseline, "baseline"))

    baseline_median = statistics.median(baseline_runs)
    candidate_median = statistics.median(candidate_runs)
    control_first_median = statistics.median(control_first_runs)
    control_second_median = statistics.median(control_second_runs)

    delta_pct = (candidate_median / baseline_median - 1.0) * 100.0
    control_delta_pct = (control_second_median / control_first_median - 1.0) * 100.0
    deltas = [delta_pct, control_delta_pct]
    spread_pct = max(deltas) - min(deltas)
    # The A/A control judges host drift on its own delta. Gating on the
    # candidate/control spread would punish large true effects: a planted
    # 3.7x slowdown read inconclusive under the old spread rule.
    control_exceeded = abs(control_delta_pct) > CONTROL_LIMIT_PCT + FLOAT_TOLERANCE

    log_ratios = [
        math.log(candidate_run / baseline_run)
        for baseline_run, candidate_run in zip(
            baseline_runs, candidate_runs, strict=True
        )
    ]
    analysis = paired_analysis(log_ratios, seed=actual_seed)
    control_log_ratios = [
        math.log(second / first)
        for first, second in zip(
            control_first_runs, control_second_runs, strict=True
        )
    ]
    control_analysis = paired_analysis(control_log_ratios, seed=actual_seed)
    verdict, reason, detail = _verdict_for(analysis, control_exceeded)

    return {
        "baseline_command": list(baseline),
        "candidate_command": list(candidate),
        "baseline_sha256": _command_sha256(baseline),
        "candidate_sha256": _command_sha256(candidate),
        "rounds": rounds,
        "timeout_seconds": timeout,
        "seed": actual_seed,
        "round_order": round_order,
        "warmup_runs_per_command": 2,
        "invalid_attempts": invalid_attempts,
        "host_load_per_round": host_load_per_round,
        "baseline_runs_ms": baseline_runs,
        "candidate_runs_ms": candidate_runs,
        "control_first_runs_ms": control_first_runs,
        "control_second_runs_ms": control_second_runs,
        "baseline_median_ms": baseline_median,
        "candidate_median_ms": candidate_median,
        "delta_pct": delta_pct,
        "control_delta_pct": control_delta_pct,
        "control_hl_ratio": control_analysis["hl_ratio"],
        "spread_pct": spread_pct,
        "limits_pct": {
            "pass_at_or_below": PASS_LIMIT_PCT,
            "fail_at_or_above": FAIL_LIMIT_PCT,
            "control_absolute_max": CONTROL_LIMIT_PCT,
            "spread_max": SPREAD_LIMIT_PCT,
            "equivalence_margin": MARGIN_PCT,
        },
        "paired": analysis,
        "control_paired": {
            "hl_ratio": control_analysis["hl_ratio"],
            "ci95_ratio": control_analysis["ci95_ratio"],
            "wilcoxon_p": control_analysis["wilcoxon"]["p_two_sided"],
        },
        "verdict": verdict,
        "reason": reason,
        "detail": detail,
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


def _plan_from_report(path: str, sims: int, seed: int) -> dict:
    payload = json.loads(Path(path).read_text(encoding="utf-8"))
    if isinstance(payload, list):
        log_ratios = payload
    elif isinstance(payload, dict) and "paired" in payload:
        log_ratios = payload["paired"]["log_ratios"]
    elif isinstance(payload, dict) and "log_ratios" in payload:
        log_ratios = payload["log_ratios"]
    else:
        raise ValueError("plan input must be a paired report or a log-ratio list")
    return plan_rounds([float(value) for value in log_ratios], sims=sims, seed=seed)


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
        "--seed",
        type=int,
        help="shuffle seed for round order (recorded; random when omitted)",
    )
    parser.add_argument(
        "--plan-from",
        type=str,
        help="pilot paired report: simulate the rounds a full session needs",
    )
    parser.add_argument(
        "--plan-sims",
        type=int,
        default=1000,
        help="simulations per candidate round count when planning (default 1000)",
    )
    parser.add_argument(
        "baseline", nargs=argparse.REMAINDER, help="baseline command after --"
    )
    args = parser.parse_args(argv)

    if args.plan_from:
        if args.plan_sims < 1:
            parser.error("--plan-sims must be at least 1")
        try:
            plan = _plan_from_report(
                args.plan_from, args.plan_sims, args.seed or 12345
            )
        except (ValueError, OSError, KeyError, TypeError) as error:
            print(f"paired_compare: {error}", file=sys.stderr)
            return 2
        print(json.dumps(plan, indent=2) + "\n", end="")
        return 0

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
        report = compare(
            baseline, candidate, args.rounds, timeout=args.timeout, seed=args.seed
        )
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
