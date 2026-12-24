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
- Three surfaces, three styles, one file each. The page (`site.css`) is Ciapre Blue with the Mac app's controls: 8 px
  buttons, 12 px cards, 16 px panels, one accent button. The Mac window (`desk.css`) is Noir and the terminal
  (`term.css`) is Ciapre, the themes they start with; terminal output on the page is styled as terminal. Shared window
  parts live in `window.css`. `test/theme.test.ts` checks all three against the source and checks contrast, so use the
  tokens, not new hex values. The windows sit in separate sections, never overlapping.
- The hero stays sparse: icon, two-tone headline, one line, two buttons, and the exact command the first button copies.
  Text and video stack below 1180 px, so judge the hero near 790 px as well as on a wide screen.
- One layout grid (`--edge`, `--pad`, `--gap` in `styles/site.css`): every panel shares one inset, and `.split` and `.grid`
  share the same three columns. Use them for new sections instead of new ratios.
- Say each thing once: one place per command, claim and icon. Only the install script appears twice, first and last.
- Icons are the Mac app's own set, Lucide by way of GPUI Kit, in one colour with a 2 px stroke. Use the glyph the app
  uses for the same idea, copied from the `gpui-kit-assets` crate. `public/lucide-license.txt` ships with the page.
- The VT Code icon comes straight from `resources/icons/`; the build bundles it. It appears once, in the hero. Never copy it into `public/`.
- Glass (`.glass`) is for controls that float over content, which is the player. The header is a flat bar and text
  panels stay solid. Reduced transparency or increased contrast turns the glass solid.
- Shell sandboxing is off by default (`sandbox.enabled`), so never describe commands as sandboxed out of the box.
- Verify with `../webmcp/node_modules/.bin/tsc -p .`, `bun test` and `./build.sh`, then look at 390 px, 790 px and
  desktop widths.
