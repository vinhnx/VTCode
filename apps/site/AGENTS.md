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
  the newest row until the visitor scrolls up. Only `site.css` may set a window's size: the build and the dev server
  load the style sheets in different orders.
- Never draw inside a `ResizeObserver` callback: drawing can resize the window. Wait for the next frame.
- Sound is on by default. Browsers hold sound until the first click or key, so never queue notes
  while the context is paused; the button shows sound as on meanwhile. Under reduced motion the videos still play, but the
  opening close-up dissolves instead of moving and jumps to a turn are not animated.
- The first view follows the Mac app's Zen mode, the layout a fresh install starts with: one 680 px column on the bare
  ground, one left edge, the window below it, and a few floating controls at the top right that scroll away. Dark rounded
  cards follow across the full width, two and three to a row, so the page stays near 5200 px tall on a desktop. Add to a
  card before adding a row. On phones a pair of cards becomes one row to swipe. `--column`, `--page`, `--pad` and `--gap`
  in `styles/site.css` place everything.
- Colours are Noir with Ciapre Dark's accent (`#bfb38f`). The Mac window (`desk.css`), the terminal and terminal output
  (`term.css`) use Noir's own ground (`#0a0a0b`). The page (`site.css`) is a step lighter (`#101012`), so the windows
  stand out, and its cards a step above that. The share card alone wears all of Ciapre Dark.
  Controls are the Mac app's: 8 px buttons, 12 px cards, one accent button. Shared window parts live in `window.css`.
  `test/theme.test.ts` checks the palettes against the source and checks contrast, so use the tokens, not new hex values.
- A heading says one thing in white and carries on in grey (`h2 span`), and what shows it follows below or beside it.
  Judge the page near 790 px as well as on a wide screen. Text is SF Pro Text where the device has it, never a hosted
  copy; monospace is only for code, commands and terminal output.
- Keep colour scarce, above all in the first view: grey icons and controls. The accent is for the logo, commands and the
  two buttons that copy the install script. The timeline shows red and green only while the visitor uses the controls,
  and diff rows are faint tints.
- Cards react to the pointer: a faint light, a brighter edge, and the row under it is picked. Nothing moves or changes
  size, and hover never reveals information, since touch screens do not have it.
- Copy is short and plain, with no slogans beyond the headline. A heading gets one short follow-up and an item one line;
  details belong in the docs it links to.
- Commands look the same in every box: accent prompt, white command (`kbd`, or `code` beside a copy button), grey output,
  red error. CSS draws the prompt, `$` or `>` for PowerShell, so it is never copied.
- `build.sh` puts the style sheet inside the page (`inline-css.ts`), so the first paint needs one request. Keep
  `index.html` under 14 KB compressed, and add no web fonts, libraries or images to the first view.
- The provider list links each name to its guide in `docs/providers/`: the largest AI labs first, then other labs, then
  gateways and local servers.
- The footer tells who makes VT Code and links to the docs. Its links mirror the root `README.md`; leave out pages the
  sections above already link to.
- Say each thing once: one place per command, claim and icon. Only the install script appears twice, first and last.
- Icons are the Mac app's own set, Lucide by way of GPUI Kit, in one colour with a 2 px stroke. Use the glyph the app
  uses for the same idea, copied from the `gpui-kit-assets` crate. `public/lucide-license.txt` ships with the page.
- VT Code's main logo is the outline V in the Ciapre accent (`#bfb38f`), `resources/icons/vtcode-logo.svg`. Use that
  file wherever the site shows the logo, never the sand tile: above the headline, in the app window, on the share card
  and as the tab icon. `test/theme.test.ts` checks its colour.
- The app window shows Zen mode. It and the install boxes follow the app's empty thread (`transcript_render/welcome.rs`,
  `composer_render.rs`, `chrome.rs`): the logo, a hairline and the name start on the same line as the prompt below them.
- Glass (`.glass`) is only for the player, which floats over content. Reduced transparency or increased contrast turns
  it solid.
- Shell sandboxing is off by default (`sandbox.enabled`), so never describe commands as sandboxed out of the box.
- Verify with `../webmcp/node_modules/.bin/tsc -p .`, `bun test` and `./build.sh`, then look at the built `dist/`,
  not only the dev server, at 390 px, 790 px and desktop widths.
