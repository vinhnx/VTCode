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
- Everything wears Noir, the theme the Mac app starts with: the page (`site.css`), the Mac window (`desk.css`), and the
  terminal and terminal output (`term.css`). Controls are the Mac app's: 8 px buttons, 12 px cards, 16 px frames, one
  accent button. Shared window parts live in `window.css`. `test/theme.test.ts` checks the palettes against the source
  and checks contrast, so use the tokens, not new hex values.
- The page reads like a VT Code session. Each `.turn` opens with something a visitor would ask, set as a `>` prompt, and
  VT Code answers under it. Hairlines separate turns; do not go back to rounded panels or two-tone
  headings. Headings use the system sans font; monospace is only for code, commands and terminal output.
- The opening band, the header above it and the security turn sit on `--panel`. The accent is for the cursor, prompt
  signs, icons and the main button, never for large areas. The Mac window stands across the band's lower edge.
  Keep the band sparse: headline with the block cursor, one line, two buttons, and the exact command the first button
  copies. It stacks below 900 px, so judge it near 790 px as well as on a wide screen.
- `--edge`, `--gutter` and `--gap` in `styles/site.css` place everything. Answers line up with the prompt's words.
- Say each thing once: one place per command, claim and icon. Only the install script appears twice, first and last.
- Icons are the Mac app's own set, Lucide by way of GPUI Kit, in one colour with a 2 px stroke. Use the glyph the app
  uses for the same idea, copied from the `gpui-kit-assets` crate. `public/lucide-license.txt` ships with the page.
- VT Code's mark comes straight from `resources/icons/`; the build bundles it. It appears once, behind the opening band.
- Glass (`.glass`) is for controls that float over content, which is the player. The header is a flat bar and text
  panels stay solid. Reduced transparency or increased contrast turns the glass solid.
- Shell sandboxing is off by default (`sandbox.enabled`), so never describe commands as sandboxed out of the box.
- Verify with `../webmcp/node_modules/.bin/tsc -p .`, `bun test` and `./build.sh`, then look at 390 px, 790 px and
  desktop widths.
