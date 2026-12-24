# VT Code website

[Root guidance](../../AGENTS.md) | Plain HTML, CSS and strict TypeScript, bundled by Bun. No npm dependencies.

- Everything in both videos (`src/film.ts`) is drawn from `stateAt(session, at)` in `src/replay.ts`: pure, no DOM,
  no clock. Never add undo or per-direction logic; dragging back must use the same path as playing.
- `src/session.json` is generated from a real run by `scripts/prepare-session.ts`. Never edit it by hand; retake it.
- Render recorded text through `textContent` only.
- Claims and commands come from the root `README.md` and `docs/guides/security.md`; check security claims in code.
  Command output on the page must be real output, only trimmed.
- `vtcode revert --turn N` restores the checkpoint saved before prompt N; only interactive sessions save checkpoints.
- One video plays at a time (`src/spotlight.ts`): the one in view. It stops when scrolled away and resumes on return,
  unless the visitor paused it. Videos loop until the visitor turns that off.
- The controls rest as one slim row and unfold on hover, tap or keyboard focus. They fade to 0.1 while a video
  plays, except with increased contrast or reduced transparency.
- The windows have a fixed height. The transcript scrolls inside them and must never stretch them. It follows
  the newest row until the visitor scrolls up.
- Never draw inside a `ResizeObserver` callback: drawing can resize the window. Wait for the next frame.
- Sound is on by default. Browsers hold sound until the first click or key, so never queue notes
  while the context is paused. Under reduced motion the videos still play, but the
  opening close-up dissolves instead of moving and jumps to a turn are not animated.
- The page uses VT Code's `ciapre-dark` colours (`crates/codegen/vtcode-ui/src/theme/registry/curated.rs`). The windows
  keep the app's default Noir colours and are kept in separate sections, never overlapping.
- Glass (`.glass`) is for controls that float over content: the toolbar and the player. Text panels stay solid, and
  reduced transparency or increased contrast turns the glass solid.
- Shell sandboxing is off by default (`sandbox.enabled`), so never describe commands as sandboxed out of the box.
- Verify with `../webmcp/node_modules/.bin/tsc -p .`, `bun test` and `./build.sh`, then look at 390 px and desktop
  widths.
