const showing = new WeakMap<Element, { usual: string | null; timer: ReturnType<typeof setTimeout> }>();

/** Show `message` on a button for a moment, then call `done`. Pressing again restarts the moment and keeps the
    button's own label. */
export function flash(label: Element, message: string, { length = 1600, done }: { length?: number; done?: () => void } = {}): void {
  const earlier = showing.get(label);
  clearTimeout(earlier?.timer);
  const usual = earlier ? earlier.usual : label.textContent;
  label.textContent = message;
  label.classList.add("flash");
  const timer = setTimeout(() => {
    showing.delete(label);
    label.textContent = usual;
    label.classList.remove("flash");
    done?.();
  }, length);
  showing.set(label, { usual, timer });
}
