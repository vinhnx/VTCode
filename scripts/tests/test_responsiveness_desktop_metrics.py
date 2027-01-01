"""Native Desktop frame-metric log parsing stays strict and lossless."""

import sys
import tempfile
import unittest
from pathlib import Path

PERF_DIR = Path(__file__).resolve().parents[1] / "perf"
sys.path.insert(0, str(PERF_DIR))

import responsiveness  # noqa: E402


class DesktopFrameMetricsTests(unittest.TestCase):
    def test_parses_only_desktop_metric_windows(self):
        with tempfile.TemporaryDirectory(prefix="vtcode-desktop-metrics-") as directory:
            root = Path(directory)
            (root / "desktop.stderr.log").write_text(
                "unrelated stderr line\n"
                "desktop frame metrics window window_kind=interval draw_count=12 draw_p50_us=7 "
                "draw_p95_us=11 draw_p99_us=19 draw_max_us=23 "
                "input_to_present_p99_us=31 mid_draw_events_dropped=2\n"
                "desktop frame metrics window window_kind=cumulative draw_count=18 draw_p50_us=9 "
                "draw_p95_us=13 draw_p99_us=29 draw_max_us=37 "
                "input_to_present_p99_us=41 mid_draw_events_dropped=3\n",
                encoding="utf-8",
            )

            metrics = responsiveness.desktop_frame_metrics(root)

        self.assertEqual(len(metrics), 2)
        self.assertEqual(
            metrics[0],
            {
                "window_kind": "interval",
                "draw_count": 12,
                "draw_p50_us": 7,
                "draw_p95_us": 11,
                "draw_p99_us": 19,
                "draw_max_us": 23,
                "input_to_present_p99_us": 31,
                "mid_draw_events_dropped": 2,
            },
        )
        self.assertEqual(metrics[1]["window_kind"], "cumulative")
        self.assertEqual(metrics[1]["draw_count"], 18)
        self.assertEqual(metrics[1]["input_to_present_p99_us"], 41)

    def test_missing_log_has_no_metrics(self):
        with tempfile.TemporaryDirectory(prefix="vtcode-desktop-metrics-") as directory:
            self.assertEqual(responsiveness.desktop_frame_metrics(Path(directory)), [])


if __name__ == "__main__":
    unittest.main()
