import { cameraAt } from "./camera";
import { el, part } from "./dom";
import { Player } from "./player";
import { BLINK, revertCommand, stateAt, testSpans, type ReplayState } from "./replay";
import type { Session } from "./session";
import type { Sound } from "./sound";
import type { Spotlight } from "./spotlight";

const TURN_NAMES = ["Run the tests", "Fix slugify", "Add a test"];
const ICONS = {
  play: "M7 4.500v15l13-7.500z",
  pause: "M7 5h3v14H7zM14 5h3v14h-3z",
  loop: "M17 3l3 3-3 3M4 11V9a3 3 0 0 1 3-3h13M7 21l-3-3 3-3M20 13v2a3 3 0 0 1-3 3H4",
  sound: "M4 9.500v5h3.500l4.500 4v-13l-4.500 4zM15.500 9a4.500 4.500 0 0 1 0 6M18 6.500a8 8 0 0 1 0 11",
  muted: "M4 9.500v5h3.500l4.500 4v-13l-4.500 4zM16 9.500l5 5M21 9.500l-5 5",
};
const COLORS = { unknown: "var(--line)", failed: "var(--red)", passed: "var(--green)" };
const reducedMotion = matchMedia("(prefers-reduced-motion: reduce)");

interface FilmOptions {
  readonly session: Session;
  readonly sound: Sound;
  readonly spotlight: Spotlight<Player>;
  /** Draws the window for a state. `caretOn` is the blink of the cursor. */
  readonly render: (state: ReplayState, caretOn: boolean) => void;
  /** Class of the input the opening close-up frames. */
  readonly input: string;
}

/** One window with its camera, timeline and controls. Returns a function that refreshes the sound button. */
export function film(root: HTMLElement, options: FilmOptions): { player: Player; showSound: () => void } {
  const { session, sound, spotlight, render } = options;
  const win = part(root, "win");
  const input = part(root, options.input);

  const blur = el("div", "blur", el("i", ""), el("i", ""));
  const turns = el("div", "turns");
  const range = el("input", "playhead");
  const playButton = button();
  const loopButton = button();
  const soundButton = button();
  const note = el("p", "note");
  playButton.classList.add("solid");
  setIcon(playButton, "play", "Play");
  soundButton.classList.add("sound");
  range.type = "range";
  range.min = "0";
  range.max = String(session.duration);
  range.step = "1";
  range.title = "Drag to rewind";
  range.setAttribute("aria-label", "Session timeline");
  range.style.setProperty("--spans", spans(session));
  note.setAttribute("aria-live", "polite");
  // At rest this is one slim row. The turns and the note unfold above it when the visitor points at it.
  root.append(blur, el("div", "timeline glass",
    el("div", "controls", playButton, loopButton, soundButton, range),
    el("div", "extra", el("div", "", note, turns))));

  /** How far the input sits from the point the opening close-up frames. */
  let focus = { dx: 0, dy: 0 };

  /** Find where the input rests. Offsets ignore transforms, so this is right at any moment of the camera move. */
  function frameInput(): void {
    let x = 12;
    let y = input.offsetHeight / 2;
    for (let node: HTMLElement | null = input; node && node !== win; node = node.offsetParent as HTMLElement | null) {
      x += node.offsetLeft;
      y += node.offsetTop;
    }
    const target = { x: win.clientWidth * 0.3, y: win.clientHeight * 0.5 };
    focus = { dx: target.x - x, dy: target.y - y };
    win.style.transformOrigin = `${x}px ${y}px`;
    blur.style.setProperty("--focus", `${win.offsetLeft + target.x}px ${win.offsetTop + target.y}px`);
  }

  /** The window, the timeline and the sound, all drawn from the one time the player reports. */
  function draw(at: number, playedFrom: number | undefined): void {
    const state = stateAt(session, at);
    render(state, state.draft !== "" || at >= session.duration || at % BLINK < BLINK / 2);

    const shot = cameraAt(at, session.opening, !reducedMotion.matches);
    const move = `translate(${focus.dx * shot.near}px, ${focus.dy * shot.near}px)`;
    // "none" rather than an identity transform, because text in a 3D layer is drawn soft.
    win.style.transform = shot.near === 0
      ? "none"
      : `${move} rotateX(${shot.pitch}deg) rotateZ(${shot.roll}deg) scale(${shot.zoom})`;
    win.style.opacity = String(shot.opacity);
    root.style.setProperty("--near", `${shot.near * 100}%`);
    blur.hidden = shot.near === 0;
    blur.style.opacity = String(shot.near);

    range.value = String(Math.round(at));
    range.style.setProperty("--at", `${(at / session.duration) * 100}%`);
    range.setAttribute("aria-valuetext", `Turn ${state.turn} of ${session.turns.length}, ${Math.round(at / 1000)} seconds`);
    for (const [index, turn] of Array.from(turns.children).entries()) turn.classList.toggle("current", index + 1 === state.turn);
    if (playedFrom !== undefined) sound.passed(playedFrom, at);
  }

  /** Shows the command that does what the visitor just did. */
  function showCommand(command: string): void {
    note.textContent = command;
  }

  const player = new Player(session.duration, draw, (playing) => {
    setIcon(playButton, playing ? "pause" : "play", playing ? "Pause" : "Play");
    root.classList.toggle("playing", playing);
    if (playing) {
      showCommand("");
      spotlight.started(player);
    } else if (player.at >= player.duration && !player.loop) spotlight.ended(player);
  });

  function showLoop(): void {
    loopButton.setAttribute("aria-pressed", String(player.loop));
    setIcon(loopButton, "loop", player.loop ? "Replay on: starts again at the end" : "Replay off");
  }
  showLoop();

  playButton.addEventListener("click", () => {
    player.toggle();
    if (!player.playing) spotlight.hold(player);
  });
  loopButton.addEventListener("click", () => {
    player.loop = !player.loop;
    showLoop();
  });
  soundButton.addEventListener("click", () => sound.toggle());
  range.addEventListener("input", () => {
    showCommand("");
    spotlight.hold(player);
    player.seek(Number(range.value));
  });

  session.turns.forEach((end, index) => {
    const turn = button(TURN_NAMES[index] ?? `Turn ${index + 1}`);
    turn.style.flexGrow = String(end - (session.turns[index - 1] ?? 0));
    turn.title = `Go to the end of turn ${index + 1}`;
    turn.addEventListener("click", () => {
      const back = end < player.at;
      spotlight.hold(player);
      player.travel(end, !reducedMotion.matches);
      showCommand(back ? revertCommand(index + 1) : "");
    });
    turns.append(turn);
  });

  const redraw = (): void => {
    frameInput();
    draw(player.at, undefined);
  };
  redraw();
  // Drawing can change the window's size, which a resize callback must not do, so it waits for the next frame.
  let pending = 0;
  new ResizeObserver(() => {
    pending ||= requestAnimationFrame(() => {
      pending = 0;
      redraw();
    });
  }).observe(win);

  return {
    player,
    showSound() {
      soundButton.setAttribute("aria-pressed", String(sound.on));
      // Sound the browser still holds back shows as on, because it starts by itself with the visitor's first click.
      const label = sound.waiting ? "Sound on, starts with your first click" : sound.on ? "Sound on" : "Sound off";
      setIcon(soundButton, sound.on ? "sound" : "muted", label);
    },
  };
}

function button(label = ""): HTMLButtonElement {
  const node = el("button", "", label);
  node.type = "button";
  return node;
}

function setIcon(target: HTMLButtonElement, icon: keyof typeof ICONS, label: string): void {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  const path = document.createElementNS(svg.namespaceURI, "path");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  path.setAttribute("d", ICONS[icon]);
  svg.append(path);
  target.replaceChildren(svg);
  target.title = label;
  target.setAttribute("aria-label", label);
}

/** The timeline's colours: red while the tests fail, green once they pass. */
function spans(session: Session): string {
  const percent = (at: number): string => `${((at / session.duration) * 100).toFixed(2)}%`;
  const stops = testSpans(session).map(({ status, from, to }) => `${COLORS[status]} ${percent(from)} ${percent(to)}`);
  return `linear-gradient(90deg, ${stops.join(", ")})`;
}
