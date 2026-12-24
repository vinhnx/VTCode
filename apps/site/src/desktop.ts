import { diffBody, el, inline, part, transcript } from "./dom";
import type { ReplayState, Row } from "./replay";

const counts = (added: number, removed: number): HTMLElement =>
  el("span", "d-counts", el("span", "d-add", `+${added}`), " ", el("span", "d-del", `−${removed}`));

function row(item: Row): HTMLElement {
  switch (item.kind) {
    case "user":
      return el("div", "d-user", item.text);
    case "say":
      return el("div", "d-say", ...inline(item.text));
    case "command": {
      const node = el("div", "d-tool", el("span", `d-dot ${item.status}`), `Ran ${item.command}`);
      if (item.status === "failed") node.append(el("span", "d-del d-end", `exit ${item.exit}`));
      return node;
    }
    case "patch":
      return el(
        "div", "d-card",
        el("div", "d-card-head", el("b", "", "File changes"), counts(item.added, item.removed), el("span", "d-muted", "applied"), el("span", "d-end", "Hide diff")),
        el("div", "d-card-file", item.file, el("span", "d-muted d-end", "modified")),
        diffBody(item.lines, "diff"),
      );
  }
}

/** The macOS app window, driven by the same state as the terminal. */
export function desktop(root: Element): (state: ReplayState) => void {
  const update = transcript(part(root, "d-rows"), row);
  const title = part(root, "d-title");
  const draft = part(root, "d-draft");
  const empty = part(root, "d-empty");
  const status = part(root, "d-status");
  const send = part(root, "d-send");
  return (state) => {
    update(state.rows);
    const first = state.rows[0];
    title.textContent = first?.kind === "user" ? first.text : "";
    empty.hidden = state.rows.length > 0;
    draft.textContent = state.draft || "Type a request…";
    draft.classList.toggle("typed", state.draft !== "");
    status.textContent = state.busy ? "Working" : "";
    send.textContent = state.busy ? "■" : "↑";
    send.classList.toggle("ready", state.busy || state.draft !== "");
  };
}
