#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.12"
# ///
"""Draw the SVG charts for README.md and docs/benchmarks/deepswe-comparison.md. The numbers are the published results."""

from __future__ import annotations

from html import escape
from pathlib import Path

OUTPUT = Path(__file__).resolve().parents[3] / "docs" / "benchmarks" / "assets"
WIDTH = 800
STYLE = """<style>
text { font: 13px system-ui, -apple-system, "Segoe UI", sans-serif; fill: #191919; }
.title { font-size: 17px; font-weight: 600; }
.panel { font-weight: 600; }
.muted { fill: #666666; }
.surface { fill: #ffffff; }
.axis { stroke: #c8c8c8; }
.a { fill: #257de0; }
.b { fill: #f47230; }
@media (prefers-color-scheme: dark) {
  text { fill: #efefef; }
  .muted { fill: #9c9c9c; }
  .surface { fill: #191919; }
  .axis { stroke: #4a4a4a; }
  .a { fill: #338ced; }
  .b { fill: #e76624; }
}
</style>"""

BUILDS = (("a", "0.195.3"), ("b", "Unreleased build"))
# Tasks solved of the same 12. Leaderboard Lite ran 0.191.1; the other two ran on one Mac.
SOLVED = (("", "0.191.1 (run by the board)", 0), ("a", "0.195.3", 10), ("b", "Unreleased build", 11))
# Panel name, largest value on its scale, and each build's value and label.
TOTALS = (
    ("Cost at normal prices", 2.12, ((2.12, "$2.12"), (1.14, "$1.14"))),
    ("Uncached input tokens", 10.83, ((10.83, "10.83M"), (3.63, "3.63M"))),
)
# Task, cost in dollars per build, and the build that did not solve it.
TASKS = (
    ("numba-stencil-boundary-modes", (0.212, 0.086), None),
    ("fastapi-implicit-head-options", (0.130, 0.099), None),
    ("psd-tools-blend-range-api", (0.073, 0.071), None),
    ("vitest-duration-sharding", (0.265, 0.108), None),
    ("eicrud-keyset-pagination-cursor", (0.250, 0.093), None),
    ("task-task-graph-export", (0.217, 0.098), None),
    ("wasmi-trap-coredumps", (0.298, 0.219), 0),
    ("mobly-grouped-test-barriers", (0.160, 0.046), None),
    ("mnamer-daemon-watch-lifecycle", (0.085, 0.069), None),
    ("cliffy-config-file-parsing", (0.232, 0.133), 0),
    ("igel-persist-feature-schema", (0.156, 0.074), 1),
    ("ytt-jsonpath-query-api", (0.046, 0.040), None),
)
# Leaderboard Lite, VT Code 0.191.1, read from its public API on 2026-12-31.
LITE = (
    ("Terminal-Bench 2.1, 87 tasks", 87, (50, 60, 40)),
    ("DeepSWE v1.1, 50 tasks", 50, (3, 2, 0)),
)
LITE_MODELS = ("GLM-5.3-Flash (low)", "DeepSeek-V4.1-Flash (low)", "Inkling 2 Mini (max)")


def text(x: float, y: float, value: str, css: str = "", anchor: str = "start") -> str:
    return f'<text x="{x:g}" y="{y:g}" class="{css}" text-anchor="{anchor}">{escape(value)}</text>'


def bar(x: float, y: float, width: float, height: float, css: str) -> str:
    """A horizontal bar: square at the baseline, rounded at its end."""
    if width <= 0:
        return ""
    r = min(4.0, width, height / 2)
    return (
        f'<path class="{css}" d="M{x:g} {y:g}h{width - r:.1f}a{r:g} {r:g} 0 0 1 {r:g} {r:g}'
        f'v{height - 2 * r:g}a{r:g} {r:g} 0 0 1 -{r:g} {r:g}h-{width - r:.1f}z"/>'
    )


def axis(x: float, top: float, bottom: float) -> str:
    return f'<path class="axis" d="M{x:g} {top:g}V{bottom:g}"/>'


def svg(height: int, title: str, description: str, body: list[str]) -> str:
    head = (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {WIDTH} {height}" width="{WIDTH}" height="{height}" '
        f'role="img" aria-labelledby="t d">\n<title id="t">{escape(title)}</title>\n<desc id="d">{escape(description)}</desc>'
    )
    surface = f'<rect class="surface" width="{WIDTH}" height="{height}" rx="8"/>'
    return "\n".join([head, STYLE, surface, *(line for line in body if line), "</svg>"]) + "\n"


def deepswe(per_task: bool) -> str:
    """The totals, for the README, and with `per_task` also the cost of each task."""
    title = "DeepSWE: the same 12 tasks, one run per version"
    body = [text(24, 34, title, "title"), text(24, 55, "DeepSeek-V4.1-Flash, low effort", "muted")]
    for i, (css, name) in enumerate(BUILDS):
        x = 24 + i * 100
        body += [f'<rect class="{css}" x="{x}" y="72" width="12" height="12" rx="2"/>', text(x + 18, 83, name)]
    body += [text(24, 120, "Tasks solved, of 12", "panel"), axis(250, 130, 202)]
    for i, (css, name, count) in enumerate(SOLVED):
        width = 400 * count / 12
        body += [text(240, 146 + i * 24, name, anchor="end"), bar(250, 132 + i * 24, width, 20, css)]
        body.append(text(250 + width + 7, 146 + i * 24, str(count)))
    for i, (name, largest, values) in enumerate(TOTALS):
        x = 24 + i * 390
        body += [text(x, 238, name, "panel"), axis(x, 248, 292)]
        for j, (value, label) in enumerate(values):
            width = 280 * value / largest
            body += [bar(x, 250 + j * 21, width, 19, BUILDS[j][0]), text(x + width + 7, 264 + j * 21, label)]
    description = (
        "Solved: 0.191.1 none, run by the board; 0.195.3 ten; the unreleased build eleven. "
        "Cost: $2.12 and $1.14. Uncached input tokens: 10.83 and 3.63 million."
    )
    if not per_task:
        return svg(312, title, description, body)
    body.append(text(24, 330, "Cost per task at normal prices", "panel"))
    left, top, row = 250, 344, 38
    body.append(axis(left, top, top + row * len(TASKS)))
    for i, (task, costs, unsolved) in enumerate(TASKS):
        y = top + i * row + 4
        body.append(text(left - 10, y + 19, task, anchor="end"))
        for j, cost in enumerate(costs):
            width = 1350 * cost
            label = f"${cost:.3f}" + (" (not solved)" if unsolved == j else "")
            body += [bar(left, y + j * 15, width, 13, BUILDS[j][0]), text(left + width + 7, y + 11 + j * 15, label)]
    return svg(top + row * len(TASKS) + 20, title, description, body)


def lite() -> str:
    title = "Leaderboard Lite: VT Code 0.191.1, tasks passed"
    body = [text(24, 34, title, "title"), text(24, 55, "Run by the board, one attempt per task, as listed on 2026-12-31", "muted")]
    left, scale = 220, 250
    for i, model in enumerate(LITE_MODELS):
        body.append(text(left - 10, 125 + i * 32, model, anchor="end"))
    for i, (name, tasks, passed) in enumerate(LITE):
        x = left + i * 300
        body += [text(x, 92, name, "panel"), axis(x, 104, 202)]
        for j, count in enumerate(passed):
            width = scale * count / tasks
            body += [bar(x, 110 + j * 32, width, 22, "a"), text(x + width + 7, 126 + j * 32, f"{100 * count / tasks:.0f}%")]
    return svg(222, title, "Terminal-Bench 2.1: 50, 60 and 40 of 87. DeepSWE v1.1: 3, 2 and 0 of 50.", body)


def main() -> None:
    OUTPUT.mkdir(parents=True, exist_ok=True)
    (OUTPUT / "deepswe-summary.svg").write_text(deepswe(per_task=False))
    (OUTPUT / "deepswe-comparison.svg").write_text(deepswe(per_task=True))
    (OUTPUT / "leaderboard-lite.svg").write_text(lite())


if __name__ == "__main__":
    main()
