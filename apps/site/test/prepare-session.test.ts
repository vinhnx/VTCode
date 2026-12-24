import { expect, test } from "bun:test";
import { assertPublic, prepare } from "../scripts/prepare-session";
import recorded from "../src/session.json";

const options = { workspace: "/private/tmp/demo", version: "1", model: "m" };
const line = (value: unknown) => JSON.stringify(value);
const turn = (output: string, end = "turn.completed") => [
  line({ type: "turn.started", context: { goal: "Run it" } }),
  line({ type: "item.completed", item: { id: "a", type: "tool_invocation", tool_name: "exec_command", arguments: { cmd: "cargo test" } } }),
  line({ type: "item.completed", item: { call_id: "a", type: "tool_output", output, exit_code: 101 } }),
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
  const say = (text: string) => turn("").replace("One failed.", JSON.stringify(text).slice(1, -1));
  expect(JSON.stringify(prepare([say("see /private/tmp/demo/src")], options))).toContain("~/slug/src");
  for (const text of ["/Users/someone/x", "/home/someone/x", "C:\\Users\\someone\\x", "d:/users/someone/x", "a@example.com", "sk-abcdefghijklmnop", "a1".repeat(20)]) {
    expect(() => prepare([say(text)], options)).toThrow("recording contains");
  }
  expect(() => assertPublic("cargo test passes with all 3 tests")).not.toThrow();
});

test("replaces a Windows workspace path", () => {
  const windows = turn("").replace("One failed.", "see C:\\\\Users\\\\me\\\\demo\\\\src");
  const session = prepare([windows], { ...options, workspace: "C:\\Users\\me\\demo" });
  expect(session.events.at(-1)).toMatchObject({ text: "see ~/slug\\src" });
});

test("the published recording is public", () => {
  for (const event of recorded.events) assertPublic(Object.values(event).flat().join("\n"));
});

const item = (value: object) => line({ type: "item.completed", item: value });
const invoke = (id: string, tool: string, cmd = "") => item({ id, type: "tool_invocation", tool_name: tool, arguments: { cmd } });
const output = (call_id: string, text: string, exit_code = 0) => item({ call_id, type: "tool_output", output: text, exit_code });
const events = (...items: string[]) => {
  const [start] = turn("").split("\n");
  return prepare([[start, ...items, line({ type: "turn.completed" })].join("\n")], options).events.slice(1);
};

test("pairs each command with its own output and ignores other tools", () => {
  const paired = events(
    invoke("s", "search_tools"), output("s", "found"),
    invoke("a", "exec_command", "ls"), invoke("b", "exec_command", "cargo test"), output("a", "x"), output("b", "y\nz", 101),
  );
  expect(paired.map((event) => event.kind)).toEqual(["run", "ran", "run", "ran"]);
  expect(paired).toMatchObject([{ command: "ls" }, { exit: 0, total: 1 }, { command: "cargo test" }, { exit: 101, total: 2 }]);
  expect(() => events(invoke("a", "exec_command", "ls"))).toThrow("no output");
});

test("gives each file of a patch its own event", () => {
  const preview = (file: string, ...lines: string[]) =>
    `diff preview for ${file} (updated) (+1 -1):\n--- a/${file}\n+++ b/${file}\n@@ -1 +1 @@\n${lines.join("\n")}`;
  const patches = events(invoke("p", "apply_patch"), output("p", [preview("a.rs", "-one", "+two"), preview("b.rs", " same", "+new")].join("\n")));
  expect(patches).toMatchObject([
    { kind: "patch", file: "a.rs", lines: ["-one", "+two"] },
    { kind: "patch", file: "b.rs", lines: [" same", "+new"] },
  ]);
  expect(() => events(invoke("p", "apply_patch"), output("p", "diff preview for a.rs (updated): too large"))).toThrow("no diff");
});
