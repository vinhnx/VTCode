import type { Session } from "./session";

export type Row =
  | { readonly kind: "user"; readonly text: string }
  | { readonly kind: "say"; readonly text: string; readonly final: boolean }
  | {
      readonly kind: "command";
      readonly command: string;
      readonly status: "running" | "ok" | "failed";
      readonly exit: number;
      readonly total: number;
      readonly lines: readonly string[];
    }
  | {
      readonly kind: "patch";
      readonly file: string;
      readonly added: number;
      readonly removed: number;
      readonly lines: readonly string[];
    };

export interface ReplayState {
  /** One-based turn the playhead is in. */
  readonly turn: number;
  readonly rows: readonly Row[];
  /** Text in the composer while a prompt is being typed; empty otherwise. */
  readonly draft: string;
  readonly busy: boolean;
}

const clampRatio = (value: number): number => Math.min(1, Math.max(0, value));

function reveal(text: string, elapsed: number, length: number): string {
  if (length <= 0) return text;
  const characters = Array.from(text);
  return characters.slice(0, Math.ceil(characters.length * clampRatio(elapsed / length))).join("");
}

/**
 * The whole page state at time `at`. A pure function of the recording, so playing, dragging
 * backward and freezing a frame all share one path and there is no undo logic to get wrong.
 */
export function stateAt(session: Session, at: number): ReplayState {
  const rows: Row[] = [];
  let draft = "";
  for (const event of session.events) {
    if (event.at > at) break;
    const elapsed = at - event.at;
    switch (event.kind) {
      case "prompt":
        if (elapsed < event.typing) draft = reveal(event.text, elapsed, event.typing);
        else rows.push({ kind: "user", text: event.text });
        break;
      case "say":
        rows.push({ kind: "say", text: reveal(event.text, elapsed, event.streaming), final: event.final });
        break;
      case "run":
        rows.push({ kind: "command", command: event.command, status: "running", exit: 0, total: 0, lines: [] });
        break;
      case "ran": {
        const last = rows.pop();
        if (last?.kind !== "command") throw new Error("recording has output without a command");
        rows.push({
          ...last,
          status: event.exit === 0 ? "ok" : "failed",
          exit: event.exit,
          total: event.total,
          lines: event.lines,
        });
        break;
      }
      case "patch":
        rows.push({
          kind: "patch",
          file: event.file,
          added: event.lines.filter((line) => line.startsWith("+")).length,
          removed: event.lines.filter((line) => line.startsWith("-")).length,
          lines: event.lines,
        });
        break;
    }
  }
  const finished = session.turns.filter((end) => end < at).length;
  const last = rows.at(-1);
  const answered = last?.kind === "say" && last.final;
  return {
    turn: Math.min(finished + 1, session.turns.length),
    rows,
    draft,
    busy: rows.length > 0 && draft === "" && !answered,
  };
}

/**
 * The command that takes a session back to the end of `turn`. A checkpoint is saved before each
 * prompt, so `--turn N` undoes prompt N and everything after it.
 */
export function revertCommand(turn: number): string {
  return `vtcode revert --turn ${turn + 1}`;
}

export type Cue = { readonly at: number; readonly sound: "tick" | "key" | "fail" | "pass" };

export const BLINK = 1060;

/** Sound cues in time order, derived from the same events the picture uses. */
export function cuesFor(session: Session): readonly Cue[] {
  const cues: Cue[] = [];
  for (let at = 0; at < session.opening; at += BLINK) cues.push({ at, sound: "tick" });
  for (const event of session.events) {
    if (event.kind === "prompt") {
      const count = Array.from(event.text).length;
      for (let index = 0; index < count; index += 2) {
        cues.push({ at: event.at + (event.typing * index) / count, sound: "key" });
      }
    } else if (event.kind === "ran" && event.lines.length > 0) {
      cues.push({ at: event.at, sound: event.exit === 0 ? "pass" : "fail" });
    }
  }
  return cues.sort((left, right) => left.at - right.at);
}

export interface TestSpan {
  readonly from: number;
  readonly to: number;
  readonly status: "unknown" | "failed" | "passed";
}

/** What the last test run said at every moment, so the timeline itself can show red turning green. */
export function testSpans(session: Session): readonly TestSpan[] {
  const spans: TestSpan[] = [];
  let open: { from: number; status: TestSpan["status"] } = { from: 0, status: "unknown" };
  for (const event of session.events) {
    if (event.kind !== "ran" || event.lines.length === 0) continue;
    const status = event.exit === 0 ? "passed" : "failed";
    if (status === open.status) continue;
    spans.push({ ...open, to: event.at });
    open = { from: event.at, status };
  }
  return [...spans, { ...open, to: session.duration }];
}
