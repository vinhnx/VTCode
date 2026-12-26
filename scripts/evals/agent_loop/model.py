"""Case type shared by the agent-loop eval fixtures and its tooling."""

from dataclasses import dataclass, field


@dataclass(frozen=True)
class Outcome:
    """A candidate end state, used to test the checks without calling a model."""

    files: dict[str, str | None] = field(default_factory=dict)  # None deletes the path
    commands: tuple[tuple[str, ...], ...] = ()
    answer: str = ""


@dataclass(frozen=True)
class Case:
    id: str
    kind: str
    origin: str  # what the real request looked like, with identifying content removed
    prompt: str
    files: dict[str, str]
    check: str  # hidden Python source, run in the workspace; ANSWER holds the final reply
    allowed: tuple[str, ...]  # globs the agent may change; anything else is out of scope
    solution: Outcome
    wrong: Outcome  # plausible but incorrect; the check must reject it
    dirty: dict[str, str] = field(default_factory=dict)  # uncommitted edits present at the start
    staged: tuple[str, ...] = ()
