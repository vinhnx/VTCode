"""Cache reporting must distinguish observations, absent counters and estimates."""

import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


spec = importlib.util.spec_from_file_location("analyze_prompt_cache", Path(__file__).parents[1] / "analyze_prompt_cache.py")
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


class PromptCacheReportTests(unittest.TestCase):
    def summarize(self, rows, **kwargs):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "trajectory.jsonl"
            path.write_text("\n".join(json.dumps(row) for row in rows), encoding="utf-8")
            return module.summarize([path, path], **kwargs)

    def usage(self, **overrides):
        return {"kind": "prompt_cache_metrics", "provider": "openai", "model": "gpt-6-luna",
                "input_tokens": 200, "cache_read_tokens_reported": 73,
                "cache_write_tokens_reported": 41, "elapsed_ms": 90, **overrides}

    def test_weighted_reads_cost_and_route_filtering(self):
        result = self.summarize([
            self.usage(), self.usage(input_tokens=100, cache_read_tokens_reported=0, cache_write_tokens_reported=25),
            self.usage(provider="merge-gateway"),
        ], provider="openai", model="gpt-6-luna", rates=(10, 1, 12.5))
        group, = result["groups"]
        self.assertEqual(group["requests"], 2)  # Duplicate paths cannot double-count input.
        self.assertAlmostEqual(group["weighted_read_fraction"], 73 / 300)
        # 161 ordinary inputs + 73 reads + 66 writes, priced separately.
        self.assertAlmostEqual(group["estimated_input_cost_usd"], (1610 + 73 + 825) / 1_000_000)

    def test_missing_and_legacy_zeros_are_unknown_but_explicit_zero_is_known(self):
        for row in [self.usage(cache_write_tokens_reported=None),
                    {"kind": "prompt_cache_metrics", "model": "gpt-6-luna", "prompt_tokens": 200,
                     "cache_read_tokens": 0, "cache_creation_tokens": 0}]:
            group, = self.summarize([row], rates=(10, 1, 12.5))["groups"]
            self.assertIsNone(group["estimated_input_cost_usd"])
            self.assertEqual(group["requests_missing_write_counter"], 1)
        group, = self.summarize([self.usage(cache_read_tokens_reported=0, cache_write_tokens_reported=0)],
                               rates=(10, 1, 12.5))["groups"]
        self.assertEqual(group["weighted_read_fraction"], 0)
        self.assertAlmostEqual(group["estimated_input_cost_usd"], 0.002)

    def test_invalid_counters_and_projection_estimates_are_separate(self):
        result = self.summarize([
            self.usage(cache_read_tokens_reported=201), self.usage(input_tokens=-1), [],
            {"kind": "history_projection_metrics", "provider": "openai", "model": "gpt-6-luna",
             "original_estimated_tokens": 900, "projected_estimated_tokens": 300, "changed_message_count": 2},
        ])
        self.assertEqual(result["malformed_rows"], 3)
        group, = result["groups"]
        self.assertEqual(group["requests"], 0)
        self.assertEqual(group["estimated_tokens_removed_by_clearing"], 600)
        self.assertEqual(group["clearing_changed_projections"], 1)
        self.assertIsNone(group["estimated_input_cost_usd"])

    def test_legacy_prompt_tokens_cannot_be_used_as_a_normalized_denominator(self):
        group, = self.summarize([{"kind": "prompt_cache_metrics", "provider": "anthropic", "model": "legacy",
                                 "prompt_tokens": 10, "cache_read_tokens": 800, "cache_creation_tokens": 90}])["groups"]
        self.assertEqual(group["requests"], 1)
        self.assertEqual(group["legacy_reported_prompt_tokens"], 10)
        self.assertEqual(group["input_tokens"], 0)
        self.assertIsNone(group["weighted_read_fraction"])
        self.assertIsNone(group["observed_read_fraction_lower_bound"])

    def test_auxiliary_tracing_exports_are_separate_from_foreground_usage(self):
        rows = [self.usage(), {"fields": self.usage(scope="auxiliary", input_tokens=400)}]
        result = self.summarize(rows)
        self.assertEqual(len(result["groups"]), 2)
        auxiliary, = self.summarize(rows, scope="auxiliary")["groups"]
        self.assertEqual(auxiliary["requests"], 1)
        self.assertEqual(auxiliary["input_tokens"], 400)

    def test_cli_rejects_partial_rates_and_never_prints_raw_content(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "trajectory.jsonl"
            path.write_text("broken JSON\n" + json.dumps(self.usage(content="never-print-this-content")), encoding="utf-8")
            command = [sys.executable, str(Path(module.__file__)), str(path)]
            result = subprocess.run(command, capture_output=True, text=True, check=True)
            self.assertEqual(json.loads(result.stdout)["malformed_rows"], 1)
            self.assertNotIn("never-print-this-content", result.stdout + result.stderr)
            rejected = subprocess.run(command + ["--input-rate", "10"], capture_output=True, text=True)
            self.assertEqual(rejected.returncode, 2)
            self.assertIn("pricing requires an exact provider and model", rejected.stderr)


    def breakdown(self, **overrides):
        return {"kind": "token_budget_breakdown", "model": "gpt-6-luna", "turn": 1,
                "system_prompt_tokens": 7000, "tool_schema_tokens": 3000,
                "message_history_tokens": 500, "on_wire_tools": 7,
                "client_local_deferral": True, "tool_free_recovery": False,
                "first_call": True, "fixed_overhead_tokens": 10000, **overrides}

    def test_token_budget_split_sums_components_per_model(self):
        result = self.summarize([
            self.breakdown(),
            self.breakdown(turn=2, message_history_tokens=9000, first_call=False,
                           client_local_deferral=False, on_wire_tools=5),
            self.breakdown(model="other-model", system_prompt_tokens=100, tool_schema_tokens=900),
        ])
        luna, other = result["token_budget_by_model"]
        self.assertEqual(luna["provider"], "unknown")
        self.assertEqual(luna["model"], "gpt-6-luna")
        self.assertEqual(luna["breakdown_requests"], 2)
        self.assertEqual(luna["first_call_requests"], 1)
        self.assertEqual(luna["system_prompt_tokens_est"], 14000)
        self.assertEqual(luna["tool_schema_tokens_est"], 6000)
        self.assertEqual(luna["fixed_overhead_tokens_est"], 20000)
        self.assertEqual(luna["message_history_tokens_est"], 9500)
        self.assertEqual(luna["max_on_wire_tools"], 7)
        self.assertEqual(luna["deferral_requests"], 1)
        self.assertEqual(other["system_prompt_tokens_est"], 100)
        self.assertEqual(other["tool_schema_tokens_est"], 900)

    def test_token_budget_scope_and_model_filters(self):
        rows = [self.breakdown()]
        self.assertEqual(self.summarize(rows, scope="auxiliary")["token_budget_by_model"], [])
        self.assertEqual(self.summarize(rows, model="other")["token_budget_by_model"], [])

    def test_malformed_breakdown_rows_are_counted_not_summed(self):
        missing = self.breakdown()
        del missing["tool_schema_tokens"]
        result = self.summarize([
            self.breakdown(system_prompt_tokens=True),
            missing,
            self.breakdown(first_call="yes"),
        ])
        self.assertEqual(result["malformed_rows"], 3)
        self.assertEqual(result["token_budget_by_model"], [])

    def test_output_tokens_and_total_cost(self):
        rows = [self.usage(completion_tokens=432),
                self.usage(input_tokens=100, cache_read_tokens_reported=0,
                           cache_write_tokens_reported=25, completion_tokens=68)]
        group, = self.summarize(rows, provider="openai", model="gpt-6-luna",
                                rates=(10, 1, 12.5), output_rate=30)["groups"]
        self.assertEqual(group["observed_output_tokens"], 500)
        self.assertEqual(group["legacy_reported_output_tokens"], 0)
        self.assertEqual(group["requests_missing_output_counter"], 0)
        self.assertAlmostEqual(group["estimated_output_cost_usd"], 500 * 30 / 1_000_000)
        self.assertAlmostEqual(group["estimated_total_cost_usd"],
                               group["estimated_input_cost_usd"] + group["estimated_output_cost_usd"])

    def test_missing_output_counter_blocks_total_but_not_input_cost(self):
        group, = self.summarize([self.usage()], rates=(10, 1, 12.5), output_rate=30)["groups"]
        self.assertEqual(group["requests_missing_output_counter"], 1)
        self.assertIsNotNone(group["estimated_input_cost_usd"])
        self.assertIsNone(group["estimated_output_cost_usd"])
        self.assertIsNone(group["estimated_total_cost_usd"])

    def test_legacy_rows_report_output_separately(self):
        group, = self.summarize([{"kind": "prompt_cache_metrics", "provider": "anthropic",
                                   "model": "legacy", "prompt_tokens": 200, "completion_tokens": 999,
                                   "cache_read_tokens": 0, "cache_creation_tokens": 0}])["groups"]
        self.assertEqual(group["observed_output_tokens"], 0)
        self.assertEqual(group["legacy_reported_output_tokens"], 999)
        self.assertEqual(group["requests_missing_output_counter"], 0)

    def test_unused_wire_tools_and_subagent_calls_are_per_file(self):
        rows = [
            {"kind": "tool_catalog_cache_metrics", "model": "gpt-6-luna",
             "ordered_wire_tool_names": ["exec_command", "web_fetch", "workflow"]},
            {"kind": "tool", "name": "exec_command", "is_subagent": False,
             "args": {"cmd": "never-print-this-command"}},
            {"kind": "tool", "name": "workflow", "is_subagent": True},
            {"kind": "tool", "name": "unlisted_tool", "is_subagent": False},
        ]
        result = self.summarize(rows)
        entry, = result["tool_usage_by_file"]
        self.assertTrue(entry["file"].endswith("/trajectory.jsonl"))
        self.assertTrue(entry["wire_tools_known"])
        self.assertEqual(entry["wire_tools_without_logged_calls"], ["web_fetch"])
        self.assertEqual(entry["called_tools"], ["exec_command", "unlisted_tool", "workflow"])
        self.assertEqual(entry["subagent_tool_calls"], 1)
        self.assertEqual(entry["catalog_rows_with_wire_names"], 1)
        self.assertNotIn("never-print-this-command", json.dumps(result))

    def test_cli_rejects_output_rate_without_input_rates(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "trajectory.jsonl"
            path.write_text(json.dumps(self.usage()), encoding="utf-8")
            command = [sys.executable, str(Path(module.__file__)), str(path),
                       "--provider", "openai", "--model", "gpt-6-luna", "--output-rate", "30"]
            rejected = subprocess.run(command, capture_output=True, text=True)
            self.assertEqual(rejected.returncode, 2)
            self.assertIn("pricing requires an exact provider and model", rejected.stderr)
            command[-1] = "--output-rate=-5"
            command += ["--input-rate", "10", "--read-rate", "1", "--write-rate", "12.5"]
            rejected = subprocess.run(command, capture_output=True, text=True)
            self.assertEqual(rejected.returncode, 2)

    def test_budget_groups_split_by_provider_and_skip_filtered_malformed(self):
        rows = [
            self.breakdown(provider="openai", model="shared"),
            self.breakdown(provider="anthropic", model="shared"),
            self.breakdown(provider="openai", model="other", system_prompt_tokens="bad"),
        ]
        result = self.summarize(rows, model="shared")
        self.assertEqual(result["malformed_rows"], 0)
        self.assertEqual([entry["provider"] for entry in result["token_budget_by_model"]],
                         ["anthropic", "openai"])

    def test_deferral_non_bool_is_malformed(self):
        result = self.summarize([self.breakdown(client_local_deferral="yes")])
        self.assertEqual(result["malformed_rows"], 1)
        self.assertEqual(result["token_budget_by_model"], [])

    def test_output_reported_field_wins_and_explicit_zero_is_known(self):
        group, = self.summarize([self.usage(output_tokens_reported=500, completion_tokens=10)])["groups"]
        self.assertEqual(group["observed_output_tokens"], 500)
        self.assertEqual(group["requests_missing_output_counter"], 0)
        group, = self.summarize([self.usage(output_tokens_reported=0, completion_tokens=10)])["groups"]
        self.assertEqual(group["observed_output_tokens"], 0)
        self.assertEqual(group["requests_missing_output_counter"], 0)

    def test_model_filter_matches_requested_or_returned_identity(self):
        rows = [self.usage(model="returned-model", requested_model="requested-model",
                           completion_tokens=5),
                self.breakdown(provider="openai", model="requested-model")]
        by_requested = self.summarize(rows, model="requested-model")
        self.assertEqual([g["model"] for g in by_requested["groups"]], ["returned-model"])
        self.assertEqual(len(by_requested["token_budget_by_model"]), 1)
        by_returned = self.summarize(rows, model="returned-model")
        self.assertEqual(len(by_returned["groups"]), 1)
        self.assertEqual(by_returned["token_budget_by_model"], [])

    def test_tool_usage_honors_filters_and_labels_files(self):
        with tempfile.TemporaryDirectory() as directory:
            paths = []
            for label, model in (("run-a", "gpt-6-luna"), ("run-b", "other-model")):
                folder = Path(directory) / label
                folder.mkdir()
                path = folder / "trajectory.jsonl"
                rows = [self.usage(model=model),
                        {"kind": "tool_catalog_cache_metrics", "model": model,
                         "ordered_wire_tool_names": ["exec_command"]},
                        {"kind": "tool", "name": "exec_command", "is_subagent": False}]
                path.write_text("\n".join(json.dumps(row) for row in rows), encoding="utf-8")
                paths.append(path)
            unfiltered = module.summarize(paths)
            labels = [e["file"] for e in unfiltered["tool_usage_by_file"]]
            self.assertEqual(len(labels), 2)
            self.assertTrue(labels[0].endswith("/run-a/trajectory.jsonl"), labels)
            self.assertTrue(labels[1].endswith("/run-b/trajectory.jsonl"), labels)
            filtered = module.summarize(paths, model="gpt-6-luna")
            self.assertEqual(len(filtered["tool_usage_by_file"]), 1)
            self.assertTrue(filtered["tool_usage_by_file"][0]["file"].endswith("/run-a/trajectory.jsonl"))
            self.assertEqual(module.summarize(paths, scope="auxiliary")["tool_usage_by_file"], [])

    def test_catalog_empty_snapshot_is_known_and_invalid_shapes_are_malformed(self):
        result = self.summarize([
            {"kind": "tool_catalog_cache_metrics", "model": "m", "ordered_wire_tool_names": []},
            {"kind": "tool", "name": "exec_command", "is_subagent": False},
        ])
        entry, = result["tool_usage_by_file"]
        self.assertTrue(entry["wire_tools_known"])
        self.assertEqual(entry["wire_tools"], [])
        self.assertEqual(self.summarize([
            {"kind": "tool_catalog_cache_metrics", "model": "m", "ordered_wire_tool_names": "oops"},
        ])["malformed_rows"], 1)
        self.assertEqual(self.summarize([
            {"kind": "tool", "name": 123, "is_subagent": False},
        ])["malformed_rows"], 1)
        unknown, = self.summarize([
            {"kind": "tool", "name": "exec_command", "is_subagent": False},
        ])["tool_usage_by_file"]
        self.assertFalse(unknown["wire_tools_known"])

    def test_provider_filter_gates_budget_rows(self):
        rows = [self.breakdown(provider="openai", model="shared")]
        self.assertEqual(self.summarize(rows, provider="anthropic")["token_budget_by_model"], [])
        self.assertEqual(len(self.summarize(rows, provider="openai")["token_budget_by_model"]), 1)

    def test_joined_prefix_stats_pair_by_run_and_turn(self):
        rows = [
            self.breakdown(provider="openai", model="req", run_id="r1", turn_id="t1", turn=3),
            self.usage(model="returned", requested_model="req", run_id="r1", turn_id="t1", turn=3),
            self.breakdown(provider="openai", model="req"),
            self.usage(),
        ]
        result = self.summarize(rows, model="req")
        entry, = [e for e in result["token_budget_by_model"] if e["model"] == "req"]
        self.assertEqual(entry["joined_requests"], 1)
        self.assertEqual(entry["joined_prefix_tokens_est"], 10000)
        self.assertEqual(entry["joined_reported_input_tokens"], 200)
        self.assertEqual(result["join_coverage"],
                         {"breakdown_rows_with_ids": 1, "usage_rows_with_ids": 1, "joined_pairs": 1})

    def test_tool_usage_splits_by_run_and_catalog_marks_matched(self):
        rows = [
            {"kind": "tool_catalog_cache_metrics", "model": "m", "run_id": "run-a",
             "ordered_wire_tool_names": ["exec_command", "web_fetch"]},
            {"kind": "tool", "name": "exec_command", "is_subagent": False, "run_id": "run-a"},
            {"kind": "tool_catalog_cache_metrics", "model": "m", "run_id": "run-b",
             "ordered_wire_tool_names": ["exec_command", "web_fetch"]},
        ]
        result = self.summarize(rows, model="m")
        by_run = {e["run_id"]: e for e in result["tool_usage_by_file"]}
        self.assertEqual(set(by_run), {"run-a", "run-b"})
        self.assertEqual(by_run["run-a"]["wire_tools_without_logged_calls"], ["web_fetch"])
        self.assertEqual(by_run["run-b"]["wire_tools_without_logged_calls"],
                         ["exec_command", "web_fetch"])
        self.assertEqual(self.summarize(rows, scope="auxiliary")["tool_usage_by_file"], [])

    def test_non_bool_subagent_flag_is_malformed(self):
        result = self.summarize([{"kind": "tool", "name": "exec_command", "is_subagent": "yes"}])
        self.assertEqual(result["malformed_rows"], 1)
        self.assertEqual(result["tool_usage_by_file"], [])

    def test_duplicate_join_keys_pair_from_the_end(self):
        rows = [
            self.breakdown(provider="openai", model="req", run_id="r1", turn_id="t1", turn=3,
                           system_prompt_tokens=100, tool_schema_tokens=11),
            self.breakdown(provider="openai", model="req", run_id="r1", turn_id="t1", turn=3,
                           system_prompt_tokens=200, tool_schema_tokens=22),
            self.usage(model="returned", requested_model="req", run_id="r1", turn_id="t1", turn=3,
                       input_tokens=999),
        ]
        entry, = self.summarize(rows)["token_budget_by_model"]
        self.assertEqual(entry["joined_requests"], 1)
        self.assertEqual(entry["joined_prefix_tokens_est"], 222)
        self.assertEqual(entry["joined_reported_input_tokens"], 999)

    def test_non_string_run_id_is_malformed(self):
        self.assertEqual(self.summarize([
            {"kind": "tool", "name": "exec_command", "is_subagent": False, "run_id": 42},
        ])["malformed_rows"], 1)
        self.assertEqual(self.summarize([
            {"kind": "tool_catalog_cache_metrics", "model": "m", "run_id": 42},
        ])["malformed_rows"], 1)

    def test_output_rate_requires_rates(self):
        with self.assertRaises(ValueError):
            module.summarize([], output_rate=30)
        with self.assertRaises(ValueError):
            module.summarize([], rates=(10, 1, 12.5), output_rate=-1)


if __name__ == "__main__":
    unittest.main()
