import { describe, expect, test } from "bun:test";
import { cuesFor, revertCommand, stateAt, testSpans } from "../src/replay";
import type { Session } from "../src/session";
import recorded from "../src/session.json";

const session: Session = {
  version: "1", model: "m", opening: 100, duration: 2000, turns: [899, 1999],
  events: [
    { at: 100, kind: "prompt", text: "abcd", typing: 40 },
    { at: 200, kind: "run", command: "cargo test" },
    { at: 300, kind: "ran", exit: 101, total: 9, lines: ["test tests::a ... FAILED"] },
    { at: 400, kind: "say", text: "It fails.", streaming: 90, final: true },
    { at: 900, kind: "prompt", text: "fix", typing: 30 },
    { at: 1000, kind: "patch", file: "src/lib.rs", lines: [" keep", "-old", "+new", "+more"] },
    { at: 1500, kind: "say", text: "Done.", streaming: 0, final: true },
  ],
};

describe("stateAt", () => {
  test("is empty before the first prompt", () => {
    expect(stateAt(session, 0)).toEqual({ turn: 1, rows: [], draft: "", busy: false });
    expect(stateAt(session, 99).draft).toBe("");
  });

  test("types the prompt into the composer, then sends it", () => {
    expect(stateAt(session, 120)).toMatchObject({ draft: "ab", rows: [], busy: false });
    expect(stateAt(session, 139).rows).toHaveLength(0);
    expect(stateAt(session, 140)).toMatchObject({ draft: "", rows: [{ kind: "user", text: "abcd" }], busy: true });
  });

  test("output completes its command instead of adding a row", () => {
    expect(stateAt(session, 299).rows.at(-1)).toMatchObject({ command: "cargo test", status: "running" });
    const after = stateAt(session, 300);
    expect(after.rows).toHaveLength(2);
    expect(after.rows.at(-1)).toMatchObject({ status: "failed", exit: 101 });
  });

  test("turn boundary: last frame of turn 1, first frame of turn 2", () => {
    expect(stateAt(session, 899).turn).toBe(1);
    expect(stateAt(session, 900)).toMatchObject({ turn: 2, busy: false });
    expect(stateAt(session, 1000).rows.at(-1)).toMatchObject({ kind: "patch", added: 2, removed: 1 });
  });

  test("the end and any later time show the finished session", () => {
    expect(stateAt(session, 2000)).toEqual(stateAt(session, 99_999));
    expect(stateAt(session, 2000)).toMatchObject({ turn: 2, busy: false, draft: "" });
  });

  test("dragging back to a time equals having played to it", () => {
    const forward = [150, 450, 1200].map((at) => JSON.stringify(stateAt(session, at)));
    stateAt(session, 2000);
    const backward = [1200, 450, 150].map((at) => JSON.stringify(stateAt(session, at))).reverse();
    expect(backward).toEqual(forward);
  });
});

test("going back to the end of a turn reverts the turn after it", () => {
  // `vtcode revert --turn N` restores the checkpoint saved before prompt N.
  expect(revertCommand(1)).toBe("vtcode revert --turn 2");
  expect(revertCommand(2)).toBe("vtcode revert --turn 3");
});

test("cues are ordered, tick in the opening and separate red from green", () => {
  const cues = cuesFor(recorded as Session);
  expect(cues.map((cue) => cue.at)).toEqual(cues.map((cue) => cue.at).toSorted((a, b) => a - b));
  expect(cues[0]).toEqual({ at: 0, sound: "tick" });
  expect(cues.filter((cue) => cue.sound === "fail")).toHaveLength(1);
  expect(cues.filter((cue) => cue.sound === "pass")).toHaveLength(2);
});

test("the shipped recording replays from red to green in three turns", () => {
  const shipped = recorded as Session;
  expect(shipped.turns).toHaveLength(3);
  const lastTest = (at: number) => stateAt(shipped, at).rows.filter((row) => row.kind === "command" && row.lines.length > 0).at(-1);
  expect(lastTest(shipped.turns[0]!)).toMatchObject({ status: "failed" });
  expect(lastTest(shipped.turns[1]!)).toMatchObject({ status: "ok" });
  expect(stateAt(shipped, shipped.turns[0]!).rows.some((row) => row.kind === "patch")).toBe(false);
  expect(stateAt(shipped, shipped.duration).busy).toBe(false);
});

test("test spans cover the whole session without gaps and end green", () => {
  const spans = testSpans(recorded as Session);
  expect(spans.map((span) => span.status)).toEqual(["unknown", "failed", "passed"]);
  expect(spans[0]!.from).toBe(0);
  expect(spans.at(-1)!.to).toBe((recorded as Session).duration);
  for (let index = 1; index < spans.length; index += 1) expect(spans[index]!.from).toBe(spans[index - 1]!.to);
});
