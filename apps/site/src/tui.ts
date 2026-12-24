import { diffBody, el, inline, part, transcript } from "./dom";
import type { ReplayState, Row } from "./replay";
import type { Session } from "./session";

const HINT = "@files /commands • Enter run • Tab queue";

function row(item: Row): HTMLElement {
  switch (item.kind) {
    case "user":
      return el("div", "t-user", item.text);
    case "say":
      return el("div", "t-say", ...inline(item.text));
    case "command": {
      const bullet = el("span", "t-ok", "• ");
      if (item.status === "running" || item.lines.length === 0) {
        return el("div", "t-tool", bullet, el("b", "", "Ran"), ` ${item.command}`);
      }
      const summary = el("div", "", bullet, el("b", "", "Ran"), ` ${item.command} · +${item.total} lines`);
      if (item.status === "failed") summary.append(" · ", el("span", "t-bad", `✗ exit ${item.exit}`));
      const lines = item.lines.map((line) => el("div", /FAILED/.test(line) ? "t-bad" : "t-dim", line));
      return el("div", "t-tool", summary, ...lines);
    }
    case "patch":
      return el(
        "div", "t-tool",
        el("div", "", el("span", "t-ok", "• "), "Edited ", el("strong", "", item.file), " (",
          el("span", "t-ok", `+${item.added}`), " ", el("span", "t-bad", `-${item.removed}`), ")"),
        diffBody(item.lines, "diff"),
      );
  }
}

/** The terminal window. Layout and wording follow captures of the 0.193.0 TUI in the Noir theme. */
export function terminal(root: Element, session: Session): (state: ReplayState, caretOn: boolean) => void {
  part(root, "t-version").textContent = `(${session.version})`;
  const update = transcript(part(root, "t-rows"), row);
  const status = part(root, "t-status");
  const draft = part(root, "t-draft");
  const hint = part(root, "t-hint");
  const caret = part(root, "t-caret");
  return (state, caretOn) => {
    update(state.rows);
    const last = state.rows.at(-1);
    const running = last?.kind === "command" && last.status === "running";
    status.textContent = state.busy ? (running ? "Running tools" : "Waiting for model") : "";
    draft.textContent = state.draft;
    const text = state.draft ? " " : `${state.rows.length > 0 ? "Continue…" : "Type a request…"} ${HINT}`;
    caret.textContent = text.slice(0, 1);
    hint.textContent = text.slice(1);
    caret.classList.toggle("off", !caretOn);
  };
}
