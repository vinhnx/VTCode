#!/usr/bin/env bun
/**
 * Turn raw `vtcode exec --json` output into the small recording the page replays.
 *
 *   bun scripts/prepare-session.ts --workspace <dir> --version <v> --model <m> \
 *     turn1.jsonl turn2.jsonl ... > src/session.json
 *
 * Waits are shortened to fixed beats, and a message repeated back to back is kept once. Text is never
 * rewritten, apart from replacing the workspace path. Anything that still looks private stops the script.
 */
import type { Session, SessionEvent } from "../src/session";

export interface PrepareOptions {
  readonly workspace: string;
  readonly version: string;
  readonly model: string;
}

const OPENING = 2 * 1060;
const PRIVATE: readonly (readonly [string, RegExp])[] = [
  ["home or temporary path", /\/(?:Users|home|private|tmp|var\/folders)\//],
  ["Windows home path", /\b[a-z]:[\\/]users[\\/]/i],
  ["email address", /[\w.+-]+@[\w-]+\.[\w.]+/],
  ["key-like string", /\b(?:sk|pk|ghp|gho|xox[abp]|AKIA|AIza)[-_A-Za-z0-9]{12,}/],
  ["long opaque token", /\b(?=[A-Za-z0-9_-]*\d)(?=[A-Za-z0-9_-]*[A-Za-z])[A-Za-z0-9_-]{32,}\b/],
];

export function assertPublic(text: string): void {
  for (const [label, pattern] of PRIVATE) {
    const match = pattern.exec(text);
    if (match) throw new Error(`recording contains a ${label} at offset ${match.index}`);
  }
}

/** Keep the lines a reader needs from `cargo test`; other output, such as the empty doc-test run, is only counted. */
function testLines(output: string): string[] {
  return output.split("\n").map((line) => line.trimEnd()).filter((line) => /^test (?:tests::|result:)/.test(line) && !/ 0 passed; 0 failed/.test(line))
    .map((line) => line.replace(/; 0 ignored.*$/, ""));
}

/** One event per file. The runtime joins the previews of a patch that touches several files into one output. */
function patches(output: string): { file: string; lines: string[] }[] {
  return output.split(/^(?=diff preview for )/m).map((preview) => {
    const lines = preview.trimEnd().split("\n");
    const hunk = lines.findIndex((line) => line.startsWith("@@"));
    if (hunk < 0) throw new Error("a recorded file change has no diff; retake it");
    const name = (prefix: string) => lines.slice(0, hunk).find((line) => line.startsWith(prefix))?.slice(prefix.length);
    return { file: name("+++ b/") ?? name("--- a/") ?? "", lines: lines.slice(hunk + 1) };
  });
}

type Raw = Record<string, any>;

export function prepare(turns: readonly string[], options: PrepareOptions): Session {
  const events: SessionEvent[] = [];
  const ends: number[] = [];
  let at = OPENING;
  for (const turn of turns) {
    const raw: Raw[] = turn.split("\n").filter(Boolean).map((line) => JSON.parse(line)).map((line) => line.event ?? line);
    const goal = raw.find((event) => event.type === "turn.started")?.context?.goal;
    if (typeof goal !== "string") throw new Error("turn has no goal; record it with `vtcode exec --json`");
    if (!raw.some((event) => event.type === "turn.completed")) throw new Error("a recorded turn did not complete; retake it");
    const typing = goal.length * 30;
    events.push({ at, kind: "prompt", text: goal, typing });
    at += typing + 500;

    const items = raw.filter((event) => event.type === "item.completed").map((event) => event.item as Raw)
      .filter((item) => item.type !== "harness")
      .filter((item, index, all) => item.type !== "agent_message" || item.text !== all[index - 1]?.text);
    const messages = items.filter((item) => item.type === "agent_message" && !String(item.text).startsWith("Task: "));
    const answer = messages.at(-1);
    // Commands that run side by side finish in any order, so each is shown together with its own output.
    const commands = new Map<string, string>();
    for (const item of items) {
      if (item.type === "agent_message" && messages.includes(item)) {
        const streaming = Math.min(1100, item.text.length * 9);
        events.push({ at, kind: "say", text: item.text, streaming, final: item === answer });
        at += streaming + (item === answer ? 1900 : 450);
      } else if (item.type === "tool_invocation" && item.tool_name === "exec_command") {
        commands.set(item.id, item.arguments.cmd);
      } else if (item.type === "tool_output" && typeof item.output === "string") {
        const output = item.output.split("\nStructured output:")[0] as string;
        if (output.startsWith("diff preview for ")) {
          for (const patch of patches(output)) {
            events.push({ at, kind: "patch", ...patch });
            at += 1700;
          }
        } else if (commands.has(item.call_id)) {
          events.push({ at, kind: "run", command: commands.get(item.call_id) as string });
          commands.delete(item.call_id);
          at += 750;
          events.push({
            at, kind: "ran", exit: Number(item.exit_code ?? 0), total: output.split("\n").length, lines: testLines(output),
          });
          at += testLines(output).length > 0 ? 1100 : 350;
        }
      }
    }
    if (commands.size > 0) throw new Error("a recorded command has no output; retake it");
    ends.push(at - 1);
  }
  const session: Session = {
    version: options.version, model: options.model, opening: OPENING, duration: at, turns: ends, events,
  };
  // Check decoded text: JSON doubles the backslashes of a Windows path.
  return JSON.parse(JSON.stringify(session), (_, value) => {
    if (typeof value !== "string") return value;
    const text = value.replaceAll(options.workspace, "~/slug");
    assertPublic(text);
    return text;
  }) as Session;
}

if (import.meta.main) {
  const files: string[] = [];
  const flags = new Map<string, string>();
  const args = Bun.argv.slice(2);
  while (args.length > 0) {
    const arg = args.shift() as string;
    if (arg.startsWith("--")) flags.set(arg.slice(2), args.shift() ?? "");
    else files.push(arg);
  }
  const need = (name: string): string => {
    const value = flags.get(name);
    if (!value) throw new Error(`--${name} is required`);
    return value;
  };
  const session = prepare(await Promise.all(files.map((file) => Bun.file(file).text())), {
    workspace: need("workspace"), version: need("version"), model: need("model"),
  });
  console.log(JSON.stringify(session, null, 1));
}
