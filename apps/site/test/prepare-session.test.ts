import { expect, test } from "bun:test";
import { assertPublic, prepare } from "../scripts/prepare-session";

const options = { workspace: "/private/tmp/demo", version: "1", model: "m" };
const line = (value: unknown) => JSON.stringify(value);
const turn = (output: string, end = "turn.completed") => [
  line({ type: "turn.started", context: { goal: "Run it" } }),
  line({ type: "item.completed", item: { type: "tool_invocation", tool_name: "exec_command", arguments: { cmd: "cargo test" } } }),
  line({ type: "item.completed", item: { type: "tool_output", output, exit_code: 101 } }),
  line({ type: "item.completed", item: { type: "agent_message", text: "One failed." } }),
  line({ type: end }),
].join("\n");

test("keeps test lines, the exit code and the final answer", () => {
  const session = prepare([turn("Compiling slug (/private/tmp/demo)\ntest tests::a ... FAILED\nnoise\ntest result: ok. 0 passed; 0 failed; 0 ignored\nStructured output:\n{}")], options);
  expect(session.events.map((event) => event.kind)).toEqual(["prompt", "run", "ran", "say"]);
  expect(session.events[2]).toMatchObject({ exit: 101, total: 4, lines: ["test tests::a ... FAILED"] });
  expect(session.events[3]).toMatchObject({ final: true });
});

test("refuses a turn that did not complete", () => {
  for (const end of ["turn.failed", "turn.blocked", "item.completed"]) {
    expect(() => prepare([turn("", end)], options)).toThrow("did not complete");
  }
});

test("collapses a message the model repeats back to back, and nothing else", () => {
  const message = (text: string) => line({ type: "item.completed", item: { type: "agent_message", text } });
  const internal = line({ type: "item.completed", item: { type: "harness" } });
  const said = (...texts: string[]) => {
    const [start] = turn("").split("\n");
    const session = prepare([[start, ...texts.flatMap((text) => [message(text), internal]), line({ type: "turn.completed" })].join("\n")], options);
    return session.events.flatMap((event) => (event.kind === "say" ? [[event.text, event.final]] : []));
  };
  expect(said("Fixed.", "Fixed.", "Fixed.")).toEqual([["Fixed.", true]]);
  expect(said("Fixed.", "Checking.", "Fixed.")).toEqual([["Fixed.", false], ["Checking.", false], ["Fixed.", true]]);
});

test("replaces the workspace path but rejects any other private text", () => {
  const say = (text: string) => turn("").replace("One failed.", text);
  expect(JSON.stringify(prepare([say("see /private/tmp/demo/src")], options))).toContain("~/slug/src");
  for (const text of ["/Users/someone/x", "/home/someone/x", "a@example.com", "sk-abcdefghijklmnop", "a1".repeat(20)]) {
    expect(() => prepare([say(text)], options)).toThrow("recording contains");
  }
  expect(() => assertPublic("cargo test passes with all 3 tests")).not.toThrow();
});
