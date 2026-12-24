import { desktop } from "./desktop";
import { byId, part } from "./dom";
import { film } from "./film";
import type { Player } from "./player";
import { cuesFor } from "./replay";
import type { Session } from "./session";
import recorded from "./session.json";
import { Sound } from "./sound";
import { Spotlight } from "./spotlight";
import { terminal } from "./tui";

const session = recorded as Session;
const sound = new Sound(cuesFor(session));
const spotlight = new Spotlight<Player>();
const shared = { session, sound, spotlight };

const app = byId("app");
const tui = byId("tui");
const films = [
  { root: app, ...film(app, {
    ...shared, render: desktop(part(app, "desk")), input: "d-draft",
  }) },
  { root: tui, ...film(tui, {
    ...shared, render: terminal(part(tui, "term"), session), input: "t-input",
  }) },
];

sound.changed = () => films.forEach(({ showSound }) => showSound());
sound.changed();
// Browsers keep a page silent until the visitor acts, so the first click or key anywhere starts the sound. The sound
// buttons do that themselves.
const unlock = ({ target }: Event): void => {
  if (!(target instanceof Element && target.closest(".sound"))) sound.unlock();
};
document.addEventListener("click", unlock);
document.addEventListener("keydown", unlock);

const requested = new URLSearchParams(location.search).get("t");
const frozen = requested === null || requested === "" ? Number.NaN : Number(requested);
if (Number.isFinite(frozen)) {
  for (const { player } of films) {
    spotlight.hold(player);
    player.seek(frozen);
  }
}

// The video in view plays. One taller than the screen counts as fully in view when it fills the screen.
const watcher = new IntersectionObserver((entries) => {
  for (const { target, intersectionRatio, intersectionRect, rootBounds } of entries) {
    const player = films.find(({ root }) => root === target)?.player;
    if (!player) continue;
    const share = Math.max(intersectionRatio, rootBounds ? intersectionRect.height / rootBounds.height : 0);
    player.setVisible(share > 0);
    spotlight.seen(player, share);
  }
}, { threshold: Array.from({ length: 21 }, (_, step) => step / 20) });
for (const { root } of films) watcher.observe(root);

/** Show `message` on a button for a moment. */
function flash(label: Element, message: string): void {
  const usual = label.textContent;
  label.textContent = message;
  label.classList.add("flash");
  setTimeout(() => {
    label.textContent = usual;
    label.classList.remove("flash");
  }, 1600);
}

for (const button of document.querySelectorAll<HTMLButtonElement>("[data-copy]")) {
  button.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(button.dataset.copy ?? "");
      flash(button, "Copied");
    } catch {
      flash(button, "Press Ctrl+C");
      const code = button.previousElementSibling;
      if (code) getSelection()?.selectAllChildren(code);
    }
  });
}

/** The system share sheet where there is one, otherwise a copied link. */
byId("share").addEventListener("click", async () => {
  const label = byId("share-label");
  const url = document.querySelector<HTMLLinkElement>("link[rel=canonical]")?.href ?? location.href;
  if (navigator.share) {
    try {
      return await navigator.share({ title: document.title, url });
    } catch (error) {
      if (error instanceof DOMException && error.name === "AbortError") return;
    }
  }
  try {
    await navigator.clipboard.writeText(url);
    flash(label, "Link copied");
  } catch {
    flash(label, "Copy failed");
  }
});
