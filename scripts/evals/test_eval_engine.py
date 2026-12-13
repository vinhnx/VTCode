import os
import json
import sys
import unittest

sys.path.insert(0, os.path.dirname(__file__))

from unittest import mock

import metrics
from eval_engine import EvaluationEngine


class EvaluationEngineCommandTests(unittest.TestCase):
    def setUp(self):
        self.engine = EvaluationEngine(provider="test-provider", model="test-model")

    def test_advanced_profile_is_explicit(self):
        command = self.engine.build_command(
            "find symbols", "advanced_vtcode", "/tmp/final-message.txt"
        )

        self.assertIn("-c", command)
        self.assertIn("tools.profile=advanced_vtcode", command)
        self.assertEqual(
            command[-5:],
            [
                "exec",
                "--json",
                "--last-message-file",
                "/tmp/final-message.txt",
                "find symbols",
            ],
        )

    def test_default_profile_is_explicit(self):
        command = self.engine.build_command(
            "list files", "vt_code", "/tmp/final-message.txt"
        )

        self.assertIn("tools.profile=vt_code", command)

    def test_unknown_profile_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "Unsupported eval profile"):
            self.engine.build_command(
                "archival case", "archived_baseline", "/tmp/final-message.txt"
            )

    def test_ai_tool_surface_suite_has_only_executable_profiles(self):
        cases_path = os.path.join(
            os.path.dirname(__file__),
            "..",
            "..",
            "docs",
            "development",
            "ai-tool-surface-eval-cases.json",
        )
        with open(cases_path, encoding="utf-8") as cases_file:
            cases = json.load(cases_file)

        self.assertEqual(len(cases), 7)
        self.assertEqual(
            {case["profile"] for case in cases},
            {"vt_code", "advanced_vtcode"},
        )
        self.assertNotIn(
            "tool_surface_archived_baseline_unavailable",
            {case["id"] for case in cases},
        )
        self.assertEqual(
            [case["metric"] for case in cases[:2]],
            ["llm_grader", "llm_grader"],
        )
        self.assertTrue(
            all(case["metric"] in self.engine.metrics for case in cases)
        )


class LLMGraderRouteTests(unittest.TestCase):
    def test_grader_uses_configured_provider_and_model(self):
        def fake_run(args, **kwargs):
            captured["args"] = args
            return mock.Mock(returncode=0, stdout="<result>correct</result>", stderr="")

        captured = {}
        grader = metrics.LLMGrader(provider="test-judge-provider", model="test-judge-model")
        with mock.patch.object(metrics.subprocess, "run", side_effect=fake_run):
            result = grader.evaluate("some output", "rubric text")

        self.assertEqual(result["result"], "correct")
        args = captured["args"]
        self.assertEqual(args[args.index("--provider") + 1], "test-judge-provider")
        self.assertEqual(args[args.index("--model") + 1], "test-judge-model")

    def test_default_judge_route_matches_historical_hardcode(self):
        grader = metrics.LLMGrader()
        self.assertEqual((grader.provider, grader.model), ("gemini", "gemini-3-flash-preview"))

    def test_engine_uses_explicit_gemini_judge_route(self):
        grader = EvaluationEngine().metrics["llm_grader"]
        self.assertEqual((grader.provider, grader.model), ("gemini", "gemini-3-flash-preview"))


if __name__ == "__main__":
    unittest.main()
