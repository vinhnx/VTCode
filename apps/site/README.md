# VT Code website

The landing page at <https://vinhnx.github.io/VTCode/>. The [WebMCP editor](../webmcp/README.md) is published below
it, at `/VTCode/webmcp/`, by [webmcp.yml](../../.github/workflows/webmcp.yml).

Two videos replay one recorded run: the macOS app in the hero, and the terminal in its own section. Both are copies of
the real windows built in HTML and CSS, not video files. Each playhead can be dragged both ways, only the video in
view plays, and `?t=<ms>` freezes any frame.

## Develop

Needs Bun 1.3.14. The typecheck borrows `tsc` from `apps/webmcp`, so run `bun install --frozen-lockfile` there once.

```bash
bun ./index.html                        # dev server
../webmcp/node_modules/.bin/tsc -p .    # typecheck
bun test
./build.sh                              # writes dist/
```

## Retake the recording

Record each turn in a throwaway project with `vtcode exec --json`, then `vtcode exec --json resume <session-id>`, and
convert:

```bash
bun scripts/prepare-session.ts --workspace <project-dir> --version <vtcode-version> --model <model-id> \
  turn1.jsonl turn2.jsonl turn3.jsonl > src/session.json
```

The script shortens waits, keeps a message repeated back to back once, and stops if a turn did not complete, a command
has no `tool_output` event (empty output is fine), or the text looks private (home paths, emails, keys). Patterns cannot
catch everything: read the result and look at new images before you commit them. Text is not otherwise rewritten. The
turn names on the timeline are in `src/film.ts`. The model name in both windows is a label in `index.html`, not the
model that made the recording.

`public/still.jpg` is a 1200x630 capture of the finished Mac app frame, for visitors without JavaScript. Retake it with
the recording.

## Retake the share card

`public/social.png` is the preview that X and other sites show for a link. `social.html` draws it from the page's own
styles, in the Ciapre Dark theme, and holds only the logo, the name and the headline. It is not published.

```bash
bun ./index.html ./social.html          # then open /social
```

Capture it at 1280x640 with a device pixel ratio of 2, as a PNG under 1 MB, which is GitHub's limit, and compress it
without loss. This is the only copy. GitHub does not read it from the site: upload the same file under Settings,
General, Social preview.
