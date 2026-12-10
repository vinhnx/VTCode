#!/usr/bin/env python3
"""Summarize cache counters locally; never sends requests or prints prompt content."""

import argparse
from collections import defaultdict
import json
import math
from pathlib import Path
import statistics


def counter(value):
    return value if type(value) is int and value >= 0 else None


def reported_counter(record, reported_key, legacy_key):
    if reported_key in record:
        return counter(record[reported_key])
    # Old trajectories defaulted absent counters to zero. Only positive legacy
    # values establish that usage was actually reported.
    value = counter(record.get(legacy_key))
    return value if value else None


def summarize(paths, provider=None, model=None, rates=None, scope=None, output_rate=None):
    if output_rate is not None and (rates is None or not math.isfinite(output_rate) or output_rate < 0):
        raise ValueError("output pricing requires three input rates plus a finite non-negative output rate")
    groups = defaultdict(lambda: {"usage": [], "projections": []})
    budget_groups = defaultdict(lambda: {"requests": 0, "first_calls": 0, "system": 0, "tool_schema": 0,
                                         "history": 0, "max_wire_tools": 0, "deferral_requests": 0})
    tool_files = {}
    join_breakdown = defaultdict(list)
    join_usage = defaultdict(list)
    malformed_rows = 0

    def file_entry(path, run_id):
        return tool_files.setdefault((str(path), run_id), {"wire": set(), "called": set(), "tool_rows": 0,
                                                           "subagent_tool_calls": 0, "catalog_rows": 0,
                                                           "catalog_name_rows": 0, "matched": False})

    def run_key(record):
        run_id = record.get("run_id")
        return run_id if isinstance(run_id, str) else ""

    def join_key(record):
        run_id = record.get("run_id")
        turn_id = record.get("turn_id")
        turn = counter(record.get("turn"))
        if isinstance(run_id, str) and run_id and isinstance(turn_id, str) and turn_id and turn is not None:
            return (run_id, turn_id, turn)
        return None

    for path in dict.fromkeys(Path(path).resolve() for path in paths):
        with path.open(encoding="utf-8") as source:
            for line in source:
                if not line.strip():
                    continue
                try:
                    record = json.loads(line)
                except (ValueError, RecursionError):
                    malformed_rows += 1
                    continue
                if not isinstance(record, dict):
                    malformed_rows += 1
                    continue
                if isinstance(record.get("fields"), dict):
                    record = record["fields"]
                kind = record.get("kind")
                if kind == "token_budget_breakdown":
                    name = record.get("model")
                    route = record.get("provider", "unknown")
                    if ((model is not None and model != name)
                            or (provider is not None and provider != route)
                            or scope == "auxiliary"):
                        continue
                    system = counter(record.get("system_prompt_tokens"))
                    schemas = counter(record.get("tool_schema_tokens"))
                    history = counter(record.get("message_history_tokens"))
                    wire_tools = counter(record.get("on_wire_tools"))
                    deferral = record.get("client_local_deferral", False)
                    if (not isinstance(name, str) or not name or not isinstance(route, str) or not route
                            or system is None or schemas is None or history is None or wire_tools is None
                            or type(record.get("first_call")) is not bool or type(deferral) is not bool):
                        malformed_rows += 1
                        continue
                    file_entry(path, run_key(record))["matched"] = True
                    budget = budget_groups[route, name]
                    budget["requests"] += 1
                    budget["first_calls"] += record["first_call"]
                    budget["system"] += system
                    budget["tool_schema"] += schemas
                    budget["history"] += history
                    budget["max_wire_tools"] = max(budget["max_wire_tools"], wire_tools)
                    budget["deferral_requests"] += deferral
                    key = join_key(record)
                    if key is not None:
                        join_breakdown[key].append(((route, name), system + schemas))
                    continue
                if kind == "tool_catalog_cache_metrics":
                    if model is not None and record.get("model") != model:
                        continue
                    if "run_id" in record and not isinstance(record["run_id"], str):
                        malformed_rows += 1
                        continue
                    entry = file_entry(path, run_key(record))
                    if provider is None and scope != "auxiliary":
                        entry["matched"] = True
                    entry["catalog_rows"] += 1
                    if "ordered_wire_tool_names" in record:
                        names = record["ordered_wire_tool_names"]
                        if isinstance(names, list) and all(isinstance(item, str) for item in names):
                            entry["wire"].update(names)
                            entry["catalog_name_rows"] += 1
                        else:
                            malformed_rows += 1
                    continue
                if kind == "tool":
                    name = record.get("name")
                    if not isinstance(name, str) or not name:
                        malformed_rows += 1
                        continue
                    if "run_id" in record and not isinstance(record["run_id"], str):
                        malformed_rows += 1
                        continue
                    is_subagent = record.get("is_subagent", False)
                    if type(is_subagent) is not bool:
                        malformed_rows += 1
                        continue
                    entry = file_entry(path, run_key(record))
                    entry["tool_rows"] += 1
                    entry["called"].add(name)
                    entry["subagent_tool_calls"] += is_subagent
                    continue
                if kind not in ("prompt_cache_metrics", "history_projection_metrics"):
                    continue
                route = record.get("provider") or "unknown"
                name = record.get("model") or record.get("requested_model") or "unknown"
                usage_scope = record.get("scope", "foreground")
                if not isinstance(route, str) or not isinstance(name, str):
                    malformed_rows += 1
                    continue
                if usage_scope not in ("foreground", "auxiliary"):
                    malformed_rows += 1
                    continue
                if provider is not None and provider != route:
                    continue
                if model is not None and model != name and model != record.get("requested_model"):
                    continue
                if scope is not None and scope != usage_scope:
                    continue
                file_entry(path, run_key(record))["matched"] = True
                if kind == "history_projection_metrics":
                    fields = ("original_estimated_tokens", "projected_estimated_tokens", "changed_message_count")
                    if all(counter(record.get(key)) is not None for key in fields):
                        groups[route, name, usage_scope]["projections"].append(record)
                    else:
                        malformed_rows += 1
                    continue
                legacy = "input_tokens" not in record
                total = counter(record.get("input_tokens"))
                if legacy:
                    total = counter(record.get("prompt_tokens"))
                reads = reported_counter(record, "cache_read_tokens_reported", "cache_read_tokens")
                writes = reported_counter(record, "cache_write_tokens_reported", "cache_creation_tokens")
                if total is None or (not legacy and (reads or 0) + (writes or 0) > total):
                    malformed_rows += 1
                    continue
                groups[route, name, usage_scope]["usage"].append(
                    (total, reads, writes, legacy, counter(record.get("elapsed_ms")),
                     reported_counter(record, "output_tokens_reported", "completion_tokens")))
                key = join_key(record)
                if key is not None and not legacy:
                    join_usage[key].append(total)

    result = []
    for (route, name, usage_scope), group in sorted(groups.items()):
        rows = group["usage"]
        total = sum(row[0] for row in rows if not row[3])
        reads = sum(row[1] or 0 for row in rows)
        writes = sum(row[2] or 0 for row in rows)
        missing_reads = sum(row[1] is None for row in rows)
        missing_writes = sum(row[2] is None for row in rows)
        legacy_rows = sum(row[3] for row in rows)
        latencies = [row[4] for row in rows if row[4] is not None]
        outputs = [row[5] for row in rows if not row[3]]
        missing_outputs = sum(value is None for value in outputs)
        legacy_outputs = [row[5] for row in rows if row[3]]
        complete = bool(rows) and not (missing_reads or missing_writes or legacy_rows) and route != "unknown"
        projections = group["projections"]
        item = {
            "provider": route, "model": name, "scope": usage_scope, "requests": len(rows),
            "input_tokens": total, "observed_cache_read_tokens": reads,
            "observed_cache_write_tokens": writes,
            "requests_missing_read_counter": missing_reads,
            "requests_missing_write_counter": missing_writes,
            "legacy_input_rows": legacy_rows,
            "legacy_reported_prompt_tokens": sum(row[0] for row in rows if row[3]),
            "weighted_read_fraction": reads / total if total and not (missing_reads or legacy_rows) else None,
            "weighted_write_fraction": writes / total if total and not (missing_writes or legacy_rows) else None,
            "observed_read_fraction_lower_bound": reads / total if total and not legacy_rows else None,
            "observed_write_fraction_lower_bound": writes / total if total and not legacy_rows else None,
            "median_request_elapsed_ms": statistics.median(latencies) if latencies else None,
            "clearing_projections": len(projections),
            "clearing_changed_projections": sum(row["changed_message_count"] > 0 for row in projections),
            "estimated_tokens_removed_by_clearing": sum(
                row["original_estimated_tokens"] - row["projected_estimated_tokens"] for row in projections),
            "observed_output_tokens": sum(value or 0 for value in outputs),
            "legacy_reported_output_tokens": sum(value or 0 for value in legacy_outputs),
            "requests_missing_output_counter": missing_outputs,
            "estimated_input_cost_usd": None,
            "estimated_output_cost_usd": None,
            "estimated_total_cost_usd": None,
        }
        if rates is not None and complete:
            ordinary = total - reads - writes
            cost = (ordinary * rates[0] + reads * rates[1] + writes * rates[2]) / 1_000_000
            if not math.isfinite(cost):
                raise ValueError("input-cost estimate exceeds the finite numeric range")
            item["estimated_input_cost_usd"] = cost
            if output_rate is not None and not missing_outputs:
                output_cost = item["observed_output_tokens"] * output_rate / 1_000_000
                if not math.isfinite(output_cost):
                    raise ValueError("output-cost estimate exceeds the finite numeric range")
                item["estimated_output_cost_usd"] = output_cost
                item["estimated_total_cost_usd"] = cost + output_cost
        result.append(item)
    joined_by_budget = defaultdict(lambda: {"requests": 0, "prefix": 0, "input": 0})
    joined_pairs = 0
    for key, breakdowns in join_breakdown.items():
        usages = join_usage.get(key, [])
        # Pair from the end: under a duplicated key the last breakdown is the
        # completed attempt and earlier entries are failed dispatches.
        pairs = min(len(breakdowns), len(usages))
        for index in range(pairs):
            (budget_route, budget_name), overhead = breakdowns[len(breakdowns) - pairs + index]
            joined = joined_by_budget[budget_route, budget_name]
            joined["requests"] += 1
            joined["prefix"] += overhead
            joined["input"] += usages[len(usages) - pairs + index]
            joined_pairs += 1
    budget_result = []
    for (route, name), budget in sorted(budget_groups.items()):
        joined = joined_by_budget.get((route, name), {"requests": 0, "prefix": 0, "input": 0})
        budget_result.append({
            "provider": route,
            "model": name,
            "breakdown_requests": budget["requests"],
            "first_call_requests": budget["first_calls"],
            "system_prompt_tokens_est": budget["system"],
            "tool_schema_tokens_est": budget["tool_schema"],
            "fixed_overhead_tokens_est": budget["system"] + budget["tool_schema"],
            "message_history_tokens_est": budget["history"],
            "max_on_wire_tools": budget["max_wire_tools"],
            "deferral_requests": budget["deferral_requests"],
            "joined_requests": joined["requests"],
            "joined_prefix_tokens_est": joined["prefix"],
            "joined_reported_input_tokens": joined["input"],
        })
    filters_active = provider is not None or model is not None or scope is not None
    tool_result = []
    for (file_path, run_id), data in sorted(tool_files.items()):
        if not data["wire"] and not data["tool_rows"]:
            continue
        if filters_active and not data["matched"]:
            continue
        resolved = Path(file_path)
        label = "/".join(resolved.parts[-3:]) if len(resolved.parts) >= 3 else resolved.name
        tool_result.append({
            "file": label,
            "run_id": run_id or None,
            "wire_tools": sorted(data["wire"]),
            "wire_tools_known": data["catalog_name_rows"] > 0,
            "called_tools": sorted(data["called"]),
            "wire_tools_without_logged_calls": sorted(data["wire"] - data["called"]),
            "tool_rows": data["tool_rows"],
            "subagent_tool_calls": data["subagent_tool_calls"],
            "catalog_rows": data["catalog_rows"],
            "catalog_rows_with_wire_names": data["catalog_name_rows"],
        })
    pricing = dict(zip(("input", "cache_read", "cache_write"), rates)) if rates else None
    if pricing is not None and output_rate is not None:
        pricing["output"] = output_rate
    return {"groups": result, "malformed_rows": malformed_rows,
            "token_budget_by_model": budget_result,
            "tool_usage_by_file": tool_result,
            "join_coverage": {"breakdown_rows_with_ids": sum(len(v) for v in join_breakdown.values()),
                             "usage_rows_with_ids": sum(len(v) for v in join_usage.values()),
                             "joined_pairs": joined_pairs},
            "pricing_usd_per_million": pricing,
            "cost_note": "Estimates use supplied USD-per-million rates; verify endpoint, tier, region and context premiums. Missing counters or legacy normalization leave cost unknown.",
            "budget_note": "Token-budget splits are local pre-provider estimates keyed by provider and requested model (legacy breakdown rows carry no provider), not billed usage. Joined prefix stats pair breakdown and usage rows by run/turn ids when present; legacy rows without ids join nothing. Tool usage is per file and run, limited to runs with rows matching the active filters; wire names appear only on catalog-change rows, and wire_tools_known is false when no snapshot was recorded."}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("paths", nargs="+", type=Path)
    parser.add_argument("--provider")
    parser.add_argument("--model")
    parser.add_argument("--scope", choices=("foreground", "auxiliary"))
    parser.add_argument("--input-rate", type=float, help="Uncached input USD per million tokens")
    parser.add_argument("--read-rate", type=float, help="Cache-read USD per million tokens")
    parser.add_argument("--write-rate", type=float, help="Cache-write USD per million tokens")
    parser.add_argument("--output-rate", type=float, help="Output USD per million tokens (enables total-cost estimate)")
    args = parser.parse_args()
    rates = (args.input_rate, args.read_rate, args.write_rate)
    if any(rate is not None for rate in rates) or args.output_rate is not None:
        if (not args.provider or not args.model
                or any(rate is None or not math.isfinite(rate) or rate < 0 for rate in rates)
                or (args.output_rate is not None and (not math.isfinite(args.output_rate) or args.output_rate < 0))):
            parser.error("pricing requires an exact provider and model plus three finite non-negative rates")
    else:
        rates = None
    try:
        result = summarize(args.paths, args.provider, args.model, rates, args.scope, args.output_rate)
    except (OSError, ValueError, OverflowError) as error:
        parser.error(str(error))
    print(json.dumps(result, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
