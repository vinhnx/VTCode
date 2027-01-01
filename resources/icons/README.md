# VT Code app and terminal profile icons

Current artwork is the `vtcode-app-*` set: Light is a sand tile with a charcoal `V`, Dark is a
charcoal tile with a warm-white `V`, Dynamic is a diagonal split tile, Clear is the glass `V` on a
subtle translucent glass tile, and Tinted is a monochrome slate tile with a white `V`. Use the
smallest icon that looks sharp.

| File | Size | Use |
| --- | --- | --- |
| `vtcode-app-light-128.png` | 128x128, 7.5K | iTerm2 HiDPI profile artwork (light mode). Embedded by `vtcode-core/build.rs`. |
| `vtcode-app-dark-128.png` | 128x128, 7.1K | iTerm2 HiDPI profile artwork (dark mode). Embedded by `vtcode-core/build.rs`. |
| `vtcode-app-clear-128.png` | 128x128, 7.5K | iTerm2 HiDPI profile artwork (clear glass tile). Embedded by `vtcode-core/build.rs`. |
| `vtcode-app-tinted-128.png` | 128x128, 6.7K | iTerm2 HiDPI profile artwork (tinted slate). Embedded by `vtcode-core/build.rs`. |
| `vtcode-app-dynamic-128.png` | 128x128, 7.5K | Mode-neutral split tile for manual setups (Windows Terminal `settings.json` `"icon"`). |
| `vtcode-app-dynamic-512.png` | 512x512, 40K | Companion plugin logo/composer icon. |
| `vtcode-logo.svg` | vector, 220B | Main logo: the outline `V` in the Ciapre accent (`#bfb38f`), cut to the shape. Used by the website, its tab icon and the share card. |
| `vtcode.svg` | vector, 245B | Scalable source for docs. |
| `vtcode-mono.svg` | vector, 195B | Monochrome V mark (white on transparent) for program registries. |
| `vtcode-mono-32.png` | 32x32, 308B | Mono raster handoff for small icon tiles. |
| `vtcode-mono-120.png` | 120x120, 827B | Monochrome registration art + HiDPI tile handoff. |

The legacy `vtcode-profile-*.png` set (yellow `V` mark from `vtchat_resources/v2_1`) was removed; the
companion plugin now vendors `vtcode-app-dynamic-512.png` as its logo/composer icon, and new manual terminal
setups should use the `vtcode-app-*` set.

## Variant selection

`Dynamic` (default) follows the active light/dark mode; `Light`/`Dark`/`Clear`/`Tinted` pin one artwork. Per the
artwork notes, automatic switching selects Light or Dark art at runtime — the Dynamic split tile itself is only used
where the context cannot switch (manual setups).

- CLI: `ui.app_icon = "dynamic"|"light"|"dark"|"clear"|"tinted"` in `vtcode.toml` (default `"dynamic"`). The iTerm2
  tab icon installer resolves Dynamic against the active CLI theme at startup and reinstalls on drift, so a
  theme-mode change applies on the next launch. Switch immediately with
  `/terminal-setup icon light|dark|clear|tinted|dynamic`.

## Runtime behavior

VT Code sets both the terminal icon label (`OSC 1`) and window title (`OSC 2`) to the same sanitized status text on
every title update. This keeps the built-in profile/tab icon label in sync on emulators that distinguish icon from
title, instead of relying on `OSC 0` aliasing.

## Program registries (Rex/Ghostty)

Rex renders OSC 7501 records (`app=vtcode`, on by default) as tab/pane status chrome with no per-terminal
install; Ghostty implements the same protocol. The provider icon tile itself comes from each terminal's
built-in program registry keyed by that `app` id, so a `vtcode` tile appears only after the terminal maps it.
The `vtcode-mono.*` files above are the registration artwork for that upstream request; see
[Terminal pane icons](../../docs/development/terminal-program-status.md#terminal-pane-icons-rexghostty) for the
full spec. No escape sequence can set registry artwork from the CLI side.

## Manual graphical icon setup

Text `OSC 1`/`OSC 2` works everywhere. For a graphical icon, configure once per terminal:

- iTerm2 (automatic): run `/terminal-setup install-iterm2-icon` inside VT Code — or just launch VT Code under iTerm2,
  which installs the profile on first run and prints a notice. It installs a `VT Code` dynamic profile (custom icon)
  under `~/Library/Application Support/iTerm2/DynamicProfiles/vtcode.json` with artwork in the VT Code data dir. New
  tabs pick it up immediately. The installer also runs on every interactive iTerm2 launch and rewrites the profile file
  whenever it is missing or the bundled profile/artwork changed, so deleting `vtcode.json` is not a persistent opt-out —
  it reappears on the next launch (there is no config key to disable this; `--quiet` suppresses only the install
  notice). VT Code switches the session to the profile once at TUI startup, only when the file exists, and switches back
  to the session's original profile on exit — so the icon is shown only while the TUI runs. If a tab is already stuck
  showing the icon from an older build, run `/terminal-setup reset-iterm2-icon` in it or open a new tab.
- iTerm2 (manual): Settings > Profiles > General > Icon, choose `vtcode-app-light-128.png`,
  `vtcode-app-dark-128.png`, `vtcode-app-clear-128.png`, or `vtcode-app-tinted-128.png` to match the
  terminal theme (the automatic installer picks for you).
- Windows Terminal: set the profile `"icon"` to `resources/icons/vtcode-app-dynamic-128.png`.
- VS Code / Zed / Warp: these use theme/picker icons, not image files; keep the runtime `OSC 1`/`OSC 2` label and
  optionally reference `vtcode.svg` in docs.
- Kitty / Ghostty / WezTerm / Alacritty / Terminal.app / Hyper / Tabby: window icons come from the OS app bundle; no
  per-profile image needed. The runtime icon label still applies to tabs and taskbars.
