type Child = Node | string;

export function el<K extends keyof HTMLElementTagNameMap>(tag: K, className: string, ...children: Child[]): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  node.append(...children);
  return node;
}

/** Text with `code` spans. Always text nodes, never markup from the recording. */
export function inline(text: string): Child[] {
  return text.split("`").map((part, index) => (index % 2 === 1 ? el("code", "", part) : part));
}

/**
 * A transcript the visitor can scroll. It follows the newest row until they scroll up, and again once they return to the
 * end. Rebuilds only the children whose data changed, so a frame costs one row, not the transcript.
 */
export function transcript<T>(container: HTMLElement, build: (item: T) => HTMLElement): (items: readonly T[]) => void {
  let keys: string[] = [];
  let following = true;
  const follow = (): void => {
    if (following) container.scrollTop = container.scrollHeight;
  };
  container.tabIndex = 0;
  container.setAttribute("role", "group");
  container.setAttribute("aria-label", "Transcript");
  container.addEventListener("scroll", () => {
    following = container.scrollHeight - container.clientHeight - container.scrollTop < 4;
    container.classList.toggle("scrolled", container.scrollTop > 0);
  });
  new ResizeObserver(follow).observe(container);
  return (items) => {
    const next = items.map((item) => JSON.stringify(item));
    if (next.length === keys.length && next.every((key, index) => key === keys[index])) return;
    next.forEach((key, index) => {
      if (key === keys[index]) return;
      const node = build(items[index] as T);
      const current = container.children[index];
      if (current) current.replaceWith(node);
      else container.append(node);
    });
    while (container.children.length > next.length) container.lastElementChild?.remove();
    keys = next;
    follow();
  };
}

export function byId<T extends HTMLElement>(id: string): T {
  const node = document.getElementById(id);
  if (!node) throw new Error(`missing #${id}`);
  return node as T;
}

/** A named piece of one window. */
export function part(root: Element, name: string): HTMLElement {
  const node = root.querySelector<HTMLElement>(`.${name}`);
  if (!node) throw new Error(`missing .${name}`);
  return node;
}

/** Diff lines with at most one line of context on each side of the change. */
export function diffBody(lines: readonly string[], className: string): HTMLElement {
  const changed = (line: string): boolean => /^[+-]/.test(line);
  const first = lines.findIndex(changed);
  const last = lines.findLastIndex(changed);
  const body = el("div", className);
  for (const line of lines.slice(Math.max(0, first - 1), last + 2)) {
    const kind = line.startsWith("+") ? "add" : line.startsWith("-") ? "del" : "same";
    body.append(el("div", kind, el("i", "", line.slice(0, 1)), line.slice(1)));
  }
  return body;
}
