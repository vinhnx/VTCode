# VT Code Desktop Workspace

VT Code Desktop is a macOS 15+ GPUI Kit application backed by the matching local `vtcode desktop-server` executable. The
GUI sends typed JSON-RPC commands; the existing unified runloop remains responsible for provider calls, tool policy,
verification, cancellation, and durable session events. The desktop service does not initialize a terminal or emit
terminal presentation output to its protocol stream.

The [GPUI Kit guide review](desktop-gpui-kit-review.md) records coverage of all 41 main guide
topics, the applicable ownership/lifecycle improvements, and verification boundaries.

<p>
  <img src="./resources/gif/demo-desktop.gif" alt="VT Code Desktop" />
  <sub>Desktop app</sub>
</p>

<p>
  <img src="../../resources/screenshots/vtcode-desktop-light.png" width="49%"
    alt="VT Code Desktop in light appearance" />
  <img src="../../resources/screenshots/vtcode-desktop-dark.png" width="49%"
    alt="VT Code Desktop in dark appearance" />
</p>
<p align="center"><sub>Light and dark appearances</sub></p>

## System requirements

To run the app:

- macOS 15 or newer, on Apple Silicon or Intel.
- **One-time macOS security approval on first launch** (details in the
  [install callout](#download-a-release-build)): builds are ad hoc signed, so Gatekeeper blocks the first launch until
  you click **Open Anyway** in System Settings › Privacy & Security. Notarized releases skip it.
- Provider credentials configured for the CLI (see below); the desktop service reuses the CLI's configuration,
  credentials, workspace trust, and sandbox policy.

To build and install from source (only needed when a release ships no prebuilt desktop asset for the host:
`scripts/install.sh` falls back to this automatically, `--without-desktop` skips it entirely, or run
`scripts/package-desktop-macos.sh` directly):

- A macOS 15+ build host (enforced by the packaging script).
- Git, when installing through `install.sh` (it clones the release tag); not needed when packaging from a checkout.
- Rust 1.100.1 or newer (the workspace MSRV).
- Xcode command line tools (`xcode-select --install`) for the linker and macOS SDK; the packaging script also
  requires `codesign`, `ditto`, `sips`, `iconutil`, and `plutil`.
- Build time: the release build compiles the GUI and its matching CLI helper from source and takes several minutes.

## Download a release build

Every release ships a prebuilt Apple Silicon app on
[GitHub Releases](https://github.com/vinhnx/VTCode/releases/latest) (expand **Assets**). On macOS 15+ Apple Silicon,
install it with Homebrew:

```sh
brew install --cask vinhnx/tap/vtcode-desktop
```

Homebrew keeps the bundle updated (`brew upgrade --cask vinhnx/tap/vtcode-desktop`) without touching the standalone
CLI executable. Without Homebrew, `vtcode desktop --install` downloads the same prebuilt asset automatically
(`scripts/install.sh` and `vtcode update` offer it too, asking between `~/Applications` and `/Applications` for fresh
installs, while `--install`/`--with-desktop` use `~/Applications` without asking). To install by hand, download
`vtcode-desktop-<version>-aarch64-apple-darwin.zip`, unzip, and drag **VT Code.app** to `~/Applications`,
verifying with the matching `.sha256` sidecar or `checksums.txt`. Only hosts without a published asset fall back
to a from-source build, or package from a checkout as below.

> [!WARNING]
> **One-time macOS security step required.** Release builds are ad hoc signed, not notarized, so macOS blocks the
> first launch (Homebrew cask installs included, because Homebrew quarantines the download). Allow it once, then open
> the app again:
>
> 1. Open the app from Applications so macOS records the block
> 2. Open **System Settings › Privacy & Security**
> 3. Click **Open Anyway** next to the VT Code message
> 4. Open the app again — from Finder, or run `vtcode desktop`
>
> **Open Anyway only appears for about an hour after a blocked launch**; if it is gone, open the app again to re-trigger
> the block. You only do this once, macOS 15+ removed the old right-click › Open shortcut for unnotarized apps, and
> notarized releases skip the step entirely.

Launching the CLI without the app installed shows a reminder at most once per day; mute it permanently with
`[desktop] suggest-install = false` in vtcode.toml.

## Build and launch

For local development, build the service and launch the GUI from the workspace root:

```sh
scripts/run-desktop.sh
```

That helper runs the two commands below (add `--release` for a release build);
use them directly when you prefer not to add a script step:

```sh
cargo build --locked -p vtcode
cargo run --locked -p vtcode-desktop
```

The workspace dev profile optimizes every dependency at `opt-level = 1` and lifts
the GPUI rendering, layout, and text crates (`gpui*`, `harfrust`, `taffy`,
`ttf-parser`) to `opt-level = 3`, following the
[GPUI Kit installation guide](https://gpui-kit.com/docs/installation/). Application code stays debuggable;
the first build of those framework crates can take longer. Release builds carry the same list
because `opt-level = "z"` slows every frame. `scripts/check_dev_profile.py` keeps both override
lists in sync with `Cargo.lock`. Always re-run the `cargo build` line before relaunching: `cargo run`
rebuilds only the GUI, so a restarted app otherwise respawns the previous backend
binary, and a still-running backend keeps serving old code until the app quits.

Choose a workspace folder in the app. The desktop client starts `vtcode desktop-server` with an absolute workspace path
and uses the existing VT Code configuration, provider credentials, workspace trust, and sandbox policy. If startup
reports missing credentials, the service still boots so the app stays connected: configure the provider from Terminal
with the command shown by the app (or switch to an authenticated provider), then choose Reload CLI settings in
Settings → VT Code to reconnect. No app restart is needed.
Credential entry and OAuth onboarding are not part of this version.

To make a local application bundle on macOS 15 or newer:

```sh
scripts/package-desktop-macos.sh
```

The optional first argument selects the output `.app` path. The script builds the release GUI and matching service,
places the service in `Contents/Helpers`, signs both executables before signing the app, and verifies the bundle. The
default output is `dist/VT Code.app`; the script refuses to overwrite an existing bundle unless `--force` (or
`VTCODE_PACKAGE_FORCE=1`) is given, in which case the old bundle is replaced only after the new one is signed and
verified. `--skip-build` reuses the binaries already in the release directory, and `--no-assets` skips the Liquid Glass
`Assets.car` catalog (the icns fallback still ships). Ad hoc signatures support local development only. They do not
establish Developer ID trust or notarize a downloaded app; see [Apple Developer ID](https://developer.apple.com/developer-id/).
Every package writes Gatekeeper first-launch steps next to the bundle (`FIRST-LAUNCH.txt`) and prints a highlighted
`ACTION REQUIRED` banner: allow the app once in System Settings › Privacy & Security (Open Anyway), then open it again.
The packaged GUI uses only its bundled `Contents/Helpers/vtcode`; if that helper is missing, it asks you to rebuild or
reinstall instead of starting an unrelated workspace binary. Development runs prefer an adjacent `vtcode` binary, then
check the workspace `target/release` and `target/debug` outputs. The GUI and helper must come from the same build: a
protocol-compatible but older helper can miss newer runtime behavior such as detached completion updates for
long-running commands. Settings → Connections shows the helper version; rebuild or reinstall the pair together when they
differ.

Launch a packaged build by its exact path with `scripts/open-desktop-macos.sh "dist/VT Code.app"`. The launcher asks
macOS to open a new instance of that bundle; this avoids selecting a different local copy when several development apps
share the same display name or bundle identifier. From any terminal, `vtcode desktop [APP_PATH]` opens the GUI the same
way on macOS: it checks the explicit path, then `VTCODE_DESKTOP_APP`, then `~/Applications` and `/Applications`.
`vtcode desktop --install` downloads and installs the app from the prebuilt release asset instead (updates install in
place; fresh installs go to `~/Applications`) and prints the resulting `VT Code.app` path, both on a fresh install and
when the app is already current.

The GUI accepts CLI session links through `--session <id> --workspace <path>` (either order;
`--flag=value` also works) or `vtcode://session/<id>?workspace=<path>`. The URL is addressed to the resolved
app bundle and delivered to a running window through `on_open_urls`; the argv form is the fallback when URL
delivery is unavailable. Both select the workspace and load the thread through the pending-navigation path.
Unknown arguments, including Finder's `-psn_*` tokens, are ignored. Settings links from the CLI's local-model
guide use `vtcode://settings/<tab>?workspace=<path>` and select the corresponding Settings page.

**A CLI handoff is a fork, not a resume in place.** The canonical event log is single-writer, so CLI `/desktop`
copies the live thread into a new archive (new id, source recorded as its parent) and hands the fork to the app,
which continues it while the CLI keeps its own copy. If no fork can be prepared, the app opens without loading
the still-locked live thread. The arrival raises a notice whose click opens that thread. It names no thread: a
fork's id is new and the sidebar does not know it yet.

The GUI crate is non-publishable and outside Cargo's default members. It uses the pinned [`gpui-kit` 1.0.0 setup](https://gpui-kit.com/docs/installation/).

## Runtime and session behavior

The app owns one selected workspace. Every open thread has a local service process of its own, so several threads can
run at once, each with at most one active turn. Switching threads or starting a new one leaves the others running;
their rows and tabs show a spinner while they work and an attention badge when they need you. A thread that is already
open appears at once. Up to three idle threads stay open in the background; older idle ones close, and selecting them
loads them again. If a thread cannot be loaded, the app returns to the thread shown before.

Closing a tab leaves a working thread running; select it in the sidebar to return. Only closing the running thread
itself asks you to stop the turn first. A workspace change waits until no open thread is working, and quitting asks
first when one still is. Closing the app or disconnecting the protocol cancels owned work and pending interactions.
The browser page belongs to the thread on screen: an agent in a hidden thread cannot control it.

At launch, the workspace window shows connection status in the conversation area while the service starts.
Settings and other local controls are available during the handshake. Service-backed actions become available as
their data arrives.

Session history is discovered from VT Code's existing durable stores. The recent-thread sidebar virtualizes its
bounded session list and retains a themed scrollbar as history grows. The sidebar reuses its fixed-row geometry until
row count or height changes; row content still renders only in the visible range. Selecting a previous session
explicitly loads its bounded text projection and resume state. A restart does not replay a submitted prompt or an
approval automatically. Until the archive persists its first-prompt preview, the sidebar names a new session from the
first submitted prompt and keeps that name across session-list refreshes. The session list reloads whenever a turn
ends. A Close button deselects the current session through `session/close` without starting a replacement. A thread
row that needs you carries an attention badge and says why in its accessible name: a bell while the live session waits
on an approval, question, or choice; a warning when its last turn was blocked; and a cross when its last turn failed.
A running turn shows its spinner instead. The blocked and failed markers are saved with the session at each turn end,
so they survive a restart, and the next clean turn clears them. A custom sidebar section with the **Needs attention**
filter gathers every flagged thread at the top of the sidebar as a live inbox; a thread leaves it once its marker
clears at the next session-list refresh. The transcript follows new output while it is at the latest position and
preserves the reader's position after they scroll upward. Running commands start in their collapsed activity-group
form — a lone command already shows its group header; expand a command and its activity group, if present, to see live
stdout and stderr. The output viewport follows the latest eight lines; scroll or use the keyboard to read earlier
captured output without interrupting the stream. Disclosure choices persist during updates. The inline capture is
bounded; use the output viewer for the full available capture. A finished turn's collapsed work log says what was
done, for how long, and the added/deleted lines, with a **View changes** action into the side pane's Changes tab.

New Thread immediately shows a transition while the previous session closes, and the draft remains editable; a
replacement runtime starts only when the first prompt is submitted. Attached sources remain available throughout.
Session creation, loading, closing, and model changes run one at a time. While a transition is pending, submission,
attachments, and further session/model/workspace changes wait for its response. A first message waits for confirmed
session creation before any turn is sent. Failed creation or submission leaves the original content recoverable;
an empty prompt does not create a session.
Pending CLI questions and approvals also block new desktop turns and session changes until answered.
If a new thread's first prompt is explicitly rejected because a startup question is pending, Desktop waits for the
acknowledged decision and retries that same prompt once. The user can keep it as an unsent draft instead; uncertain
delivery is never retried automatically.
Early runtime notifications remain in the bounded event queue while restored history is prepared, then are applied to
the selected session in order.
If a first prompt reaches the runtime before a startup question is displayed, the shared runloop retains the prompt
and its attachments until the question is answered or dismissed.

When the main window is inactive, a completed or failed/blocked run, or a request waiting for a decision, posts a
system notification through GPUI Kit. Notifications contain only generic status text; the transcript and interaction
state remain authoritative in the app. Clicking a Kit notification activates its originating window. OS permission,
focus modes, and notification settings may suppress delivery. On macOS, verify delivery from a trusted bundled `.app`;
`cargo run` does not post to Notification Center.

## UI quick reference

The window opens with a compact navigation rail and the conversation. The project/thread sidebar starts collapsed on
each launch; its stored width is retained.

<!-- markdownlint-disable MD060 -- intentionally unpadded long behavior cells -->
| Action                               | Behavior                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| ------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Reopen the app                       | Dock or Finder relaunch activates the existing window. If the last window was closed, it opens a new window and restores the most recent existing workspace.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| Launch filling the screen            | Every launch fills the visible area of the screen the pointer is on, main or external. Resizing afterwards lasts until the app quits. View > Enter Full Screen hides the menu bar too.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| Filter projects by tag               | The filter button in the sidebar's Projects heading opens the searchable tag picker. A plain click selects one tag context, Shift+click combines tags with OR semantics, and an active filter is labeled `work` or `work +1` on the trigger. The filter scopes the recent-project list, composer workspace picker, recent threads, thread browser, and palette session rows; raw history stays intact and an already-open conversation stays open. Manage tags renames (merging onto an existing tag), deletes, and edits each project's tags; a newly added workspace inherits the single active tag, and picking a tag moves only an untouched new-thread page into the context. Tags and the active filter persist in `desktop/preferences.json` and are local to this desktop profile.                                                                                                                                                                                        |
| Pin threads, projects, and tags      | The Workspace sidebar's collapsible Pinned section appears above Projects only while something is pinned. Thread row menus (sidebar, browser, tab strip, Pinned section) offer Pin/Unpin thread, and the toolbar's thread menu gives a keyboard-reachable toggle for the selected thread; project rows in the sidebar and every workspace picker carry a pin toggle; tag rows in the picker and tag manager carry a pin toggle. Pins are client-local shortcuts in `desktop/preferences.json`: pinned threads lead the session list in their own workspace (most recently pinned first), pinned projects lead the project list and survive the eight-item recent-workspace cap, and pinned tags appear as quick-filter chips that toggle the existing OR filter without changing it. The Pinned section keeps showing explicit picks even when a tag filter narrows the normal lists. A deleted thread or tag loses its pin; renaming a tag moves the pin to the new name. The section shows at most three thread rows, three project rows, and four tag chips so the thread list keeps room to scroll.                        |
| Connect to a workspace               | Initialization validates the negotiated protocol before configuration and session discovery. Session commands and Send wait for this handshake; incompatible helpers disconnect with the initialization error preserved.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| Recover a disconnected service       | Startup failures and unexpected local-service exits announce an accessible error and direct you to Settings → VT Code → Reload CLI settings. Pending interactions are dismissed when the service exits, so they cannot block recovery or carry answers into a later question. Repair provider credentials in Terminal when requested. If delivery was uncertain, restore or dismiss the retained message first; it is never resent automatically.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| Use native menus                     | File, Edit, View, and Window menus dispatch the same typed actions as keyboard controls. The application menu adds About VT Code — the native macOS About panel, showing the marketing version with its build commit (CFBundleVersion) plus credits that link to the GitHub repository and third-party acknowledgments; off the main thread it falls back to a themed in-app card with the monochrome V mark, the same version line, and License, Acknowledgments, and Website actions — and Settings; the View menu adds Toggle Sidebar and Enter Full Screen (⌃⌘F) — the item reads Exit Full Screen while full screen is active; the Help menu opens the project repository. Session commands disable while unavailable; Edit targets the focused text field. ⌘W closes the window, ⌘M minimizes, ⌘Q quits, and ⌘⇧N shows or reopens the main window.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| Use touch on a Mac                   | Touch-display Macs and Sidecar iPads work through the system's touch-to-mouse emulation, so no setup is needed: tap clicks, touch-and-drag drags panes, one-finger pan scrolls, and touch-and-hold opens the right-click menu. Pinch and rotate are not delivered to the app today. Pane resize handles have arrow-key equivalents (arrows move ±10, Shift+arrows ±50), so every touch path keeps a keyboard fallback.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| Navigate back or forward             | Header arrows, ⌘[ / ⌘], and mouse back/forward buttons move through recent workspace/thread history; mouse buttons act on the workspace surface only, so an open palette or config editor/page keeps its thread. While a navigation is in flight, the active arrow shows a loading spinner and a “Navigating back/forward…” status appears above the conversation. Cross-workspace navigation waits for the local service to reconnect before restoring the destination thread. If a saved thread is no longer available, Desktop keeps the destination workspace open without selecting a thread.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| Inspect tool activity | Expand a consecutive tool-action summary, then open an action to see its command and controls. Running and failed counts remain visible while collapsed. The keyboard-reachable output action opens that exact capture in the side pane's Activity tab, with bounded paging when more captured output is available. |
| Receive a background notice          | Run completion/failure/blocking, permission prompts, questions needing input, an unexpected service exit, or a newly available app update posts a system notification. Settings → Notifications controls delivery: turn-completion timing (always, only when unfocused, never) plus permission, question, and update toggles behind a master switch. A focused window shows update announcements as an in-app toast instead, while approval and question prompts show both the toast and the system banner. Clicking an update announcement lands on Settings → About → Update status, where Check for updates and Install update live; it never opens notes for a release that has not been installed yet. After an update, the first launch opens the running version's notes in the changelog viewer once (dismissible via Done, Escape, or backdrop click); when the viewer is already open or the notes land later, a dismissible inline banner above the conversation (welcome and workspace alike) offers the same viewer through View instead, and the shared seen marker means a release `vtcode update` or the TUI already announced is not repeated. Each release version announces once; intentional service restarts never banner. App state remains available if OS notification delivery is suppressed.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| Read streamed output | Running commands start in their collapsed activity-group form. Expand the row (and its group, if present) to see the command and a bounded live output preview. The inline viewport follows new output until you scroll up and supports wheel and keyboard scrolling. Choose View output to open the larger output viewer in the Activity tab; it pages through retained or spooled capture without rerunning the tool. |
| Read the conversation                | User messages use trailing, filled neutral bubbles; agent prose has no visible speaker label or avatar. Speaker identity remains available to assistive technology. Compact tool summaries stay between the agent messages that surround them; expanded tools keep their title and disclosure together, with status text reserved for active, failed, or archived activity. Restored conversations omit model-only context while retaining ordinary system notices.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| Scroll upward                        | Tail following pauses; returning to the bottom resumes it. Older rows evicted by the history bound preserve the remaining reader anchor.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| Send a prompt | Enter submits the composer draft; Shift+Enter inserts a newline. The composer rests at one row, grows with the draft to five, then switches to a sixteen-row surface; Expand toggles that surface manually. With an active thread and a connected service, Continue in terminal opens the handoff card. Copy copies `vtcode --fork-session <id>`; Terminal also opens the terminal chosen in Settings at the workspace, ready for pasting. Send creates a session automatically when none is selected, then submits the captured prompt and attachments. |
| Use CLI composer completions         | Typing `@` at a token boundary opens filtered workspace-file mentions; selecting one inserts `@path` into the draft and leaves file loading to the shared runtime. A leading `/` opens commands from the CLI's visible slash-command catalog. Up/Down changes the highlighted command, Tab completes without submitting, and Enter completes the selected command and sends it through the normal desktop turn path. An alias typed in full, such as `/settings` or `/permissions`, is the first row and runs as typed. Email addresses and package-manager scopes such as `bun install @types/node` do not open file mentions.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| Run CLI slash commands | Desktop uses VT Code's shared slash-command dispatcher, with native equivalents for `/new`, `/exit`, `/stop`, `/files [filter]`, `/history`, `/model`, `/fast`, `/mode`, `/theme`, `/config`, `/splash`, `/help`, `/cli`, and `/goal`. Command matching is case-insensitive. `/config` opens the configuration page and can target a group, path, or search query; runtime-owned sections stay with the CLI. `/files` opens filtered `@` file mentions, and `/history` restores a recent prompt without submitting it. `/cli` opens the copy-only handoff card. Bare `/go` and the palette Go to entry open a destination palette with Settings and Browse threads; `/go <destination>` is rejected because general deeplinks were removed. |
| Recover a submission                 | The app retains the submitted prompt and attachments until its turn starts, queued prompts included. A rejected request, or a prompt the runtime refuses, offers Restore draft, Copy prompt, and Dismiss; restoration requires an empty composer so newer work is preserved. A disconnect before acknowledgement warns that delivery is uncertain. Recovery never resends automatically.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| Attach files | + Attach opens the native multi-select picker. Up to five files attach per prompt; UTF-8 text files are limited to 64 KiB each and oversized or binary files are rejected. Supported images attach by path. Contained files use workspace-relative paths; absolute native picks and drops may refer to files outside the workspace. Chips above the composer remove items, and the transcript echoes attached paths. |
| Switch models                        | The composer's Model button opens a searchable kit Command picker, grouped by provider. Search names, providers, or exact IDs; rows show context token counts and preselect the current model, including configured models outside the built-in catalog. Arrow keys and Enter choose a model through `config/select`; the switch restarts the runtime under the same session id and the thread keeps its history. The first prompt on the new model compacts that history (`agent.harness.compact_on_model_switch`); opening a saved session on another model sends and changes nothing until then. The selection persists to the workspace config and the inherited effort maps onto the new route's nearest supported level (CLI parity). Escape clears a nonempty query, then dismisses without changes.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| Track the active agent               | The composer mode control follows primary-agent changes from live slash commands. Its picker lists the CLI-discovered primary agents and saves the workspace default for the next session.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| Expand tool details                  | The changed row is remeasured while the reading position is preserved.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| Review file changes | An edit's tool row links its file to the Changes tab. An edit keeps a card of its own only while nothing else reaches it: a multi-file change before its turn finishes, a failed patch, or an incomplete preview. Its file rows and View changes open that edit in the Changes tab, which also copies the patch. A failed patch changed nothing, so its rows open nothing. |
| Follow a turn's work                 | Each completed turn reads as one unit: your message, a single collapsible work log with assistant/tool counts, and the final response with its completion time beneath it. The work log starts collapsed unless visible activity was already opened; an explicit collapse stays in effect. It expands inline with full keyboard and screen-reader support. No dividers separate the messages; failed, blocked, cancelled, and interrupted turns keep their work visible with its status instead of grouping it as a success. |
| Review a turn's files | A turn that changed files shows one card with its first three files: name, `A` or `D` for an added or deleted file, and a bar for the size of the change. Hovering a row shows its +/− counts, and files of one name also show their directory. A partial marker appears when evidence is incomplete. View changes opens the Changes tab on the first file; an individual file row opens it on that path. It lists the edits recorded in that turn, so a commit does not empty it. Turns the agent starts on its own (goal continuations, corrections, retries) add to the card of the request they work on: it moves to the newest answer and lists every file of the request. Undo reverts one turn, so a card that spans several turns has none. A reopened request that stopped without an answer has the same card without Undo, unless a later answer is already shown; its edits are then in the Changes tab. |
| Undo a turn's files                  | The file summary carries an Undo button that reverts exactly the changes that turn recorded. The button disables while the request is in flight; a confirmed undo flips the card to an Undone status and toasts once. Refusals (later edits, incomplete evidence, unverifiable deletes) toast the reason; the service rejects undos while a turn is running, and a flush that aborts midway keeps its already-reverted files.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| Review current Git changes | ⌘⇧G or the side pane's Changes entry opens a read-only snapshot beside the conversation. Choose an optional folder and untracked-text inclusion, then Load changes; Refresh or ⌘R updates the capture. |
| Keep secondary work beside the conversation | ⌥⌘B or the toolbar's side pane button shows a resizable pane with Overview, Plan, Activity, Changes, Files, Browser, and Terminal tabs. See the [side pane guide](desktop-side-pane.md). |
| Use a shell | ⌘J shows your login shell in the side pane's Terminal tab and returns to the composer. See the [terminal guide](desktop-terminal.md). |
| Start from the welcome view          | The brand mark, the heading "What are we building?", and the project chip sit above the composer, which stays at the bottom of the window. A folder with no CLI trust record gets a checkbox-gated confirmation dialog as soon as its service connects (**Trust with full auto** or **Stay restricted**; Escape and backdrop count as Stay restricted); a declined folder stays in Restricted Mode. An untrusted workspace shows a dismissible banner with Manage and Learn more, and the welcome wizard explains trusted versus restricted behavior, shows the CLI's persisted trusted folders with a Remove action, and offers Trust workspace or Stay restricted. A compact Restricted Mode chip stays in the toolbar and Zen chrome while the workspace is untrusted, surviving both dismissals and route changes; selecting it reopens the wizard. An arriving approval or question closes a reopened wizard; reopening it beside a waiting request shortens the request to make room, and Stay restricted closes it again. Trust opens a checkbox-gated consent modal and writes full-auto trust through the CLI service; the setup panel appears once that decision is made. Normal mode offers the folder picker through the workspace name, or a **Choose folder…** button while no folder is open. The mode and effort controls appear once a folder is chosen, because the workspace service supplies their values. The conversation and inline activity empty states appear until session data arrives.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| Open the command palette             | ⌘K searches session commands, view toggles, all loaded sessions (up to 200), and workspace files (first 200 of the bounded mention scan) to attach as context. Suggested rows cover Home (Workspace), Browse threads, Toggle Zen mode, navigation/status toggles, prompt history, settings search, all-options search, and workspace actions (the last group only when a folder is open). Rows for bound commands show their saved shortcut badge, and a Settings entry deep-links to Shortcuts settings (searchable as keyboard, shortcut, or keybinding). Use Refresh recent threads to sync sessions created by the CLI; the desktop updates the active session from runtime events instead of rescanning archives after every turn. Named accessible rows retain selection semantics; Tab stays inside. Enter confirms. Escape clears a nonempty query first, then dismisses and returns focus; a backdrop click also dismisses.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| Find conversation content | ⌘⇧F or Command Palette → Find in conversation searches loaded user, VT Code, tool-activity text, and bounded captured output. Select a message or activity result to reveal it in the virtualized transcript; select an output result to open that capture in the output viewer. Load earlier messages pages through archived conversation history without reading the archive separately. |
| Expand navigation                    | Appearance → Layout places navigation on the left or right (right by default), or hides it while keeping thread and Settings actions in the overflow menus. The window-actions overflow menu, ⌘B, or Ctrl+B (unless reassigned in Shortcuts) shows/hides the rail; hovering the rail's Home button or tabbing to it reveals a transient projects-and-threads list, and leaving navigation or pressing Escape dismisses the peek. Clicking Home, clicking anywhere inside the peeked sidebar, or pressing Enter/Space on the focused Home button pins it open; activating Home again or either shortcut unpins it. Clicking Home or pressing ⌘⇧H also returns to the workspace landing page from any panel.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| Set chat width                       | Appearance → Layout → Chat width caps the centered conversation column. Comfortable (the default) keeps the 80-column reading measure (768px, or 680px in Zen); Wide uses a 1200px column for code and wide tables; Full extend fills the conversation area while the sidebar keeps its space. Wide and Full extend override Zen's narrow column, and the choice persists across launches.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| Browse threads                       | Browse threads in the rail, the command palette, or ⌘T opens the browser panel in the content slot beneath the persistent toolbar, over cached sessions using the sidebar's Filters/Groups/Sort choice: by default a Pinned section followed by recency-ordered threads, with by-project groups (current workspace first) or one flat list available from the section sliders menus. Rows carry a compact recency and size lane; selecting a row loads the thread and returns to the workspace; the header also offers New thread and Close thread. The toolbar Back button, ⌘[, or Escape pops the panel (Forward reopens it); the header Close button dismisses it outright. Up/Down move a highlight across threads in row order (Home/End jump to the ends) and Enter loads the highlighted thread; the highlight is shared with the sidebar list. Delete removes the highlighted thread with confirmation in either list. Either way focus lands in the composer.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| Organize the thread list             | The sidebar's Pinned, Projects, and Recent threads headers each carry a sliders menu. Organize sidebar manages saved sections and clears filters; Sort by switches pinned threads between manual pin order and last-updated order; Sort chats by chooses a Pinned section, by-project sections (current workspace first), or one flat list; Show filters intersect pinned-only, this workspace, and active workspace tags. Removable chips show what is active. New section… creates a persisted saved view over one of those filters (up to six); each thread appears in the first matching section, then the built-in groups. Choices persist in desktop preferences; grouping and sort also drive the thread browser, saved sections stay in the sidebar, and keyboard highlight remains aligned with section headers. Chat type and By connection are omitted because SessionSummary has no such fields. When filters match nothing, the list explains how to recover.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| Switch open threads                  | With more than one thread open, a tab strip above the conversation lists them in first-open order with per-tab close buttons and a New thread action. Selecting a tab loads that thread; closing the selected tab loads the nearest neighbor (next first, else previous), and a refused load keeps the tab so the selection stays reachable. Right-click a tab for Close tab, Close other tabs, or Copy thread title. With zero or one thread open, a compact header shows the thread title with a New thread action instead, for threads with content or a selection (the empty welcome state keeps no header), so a lone tab never repeats the window title. With the tab strip focused, Left/Right move across tabs in first-open order (Home/End jump to the ends) and Enter switches to the highlighted tab.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| Use right-click menus | Sidebar session rows, thread-browser rows, thread tabs, and config rows offer context-relevant actions such as copying thread titles or config paths/values, closing tabs, and deleting threads behind confirmation. There are no file-tree context menus, rename/Trash actions, or file drag-out surface. |
| Focus the conversation | Zen mode starts active. Its floating top-right chrome starts with the VT Code mark and keeps New thread, Back/Forward, and the Zen toggle in one right-anchored band; Home and Browse threads remain reachable through the command palette and keyboard commands. Use the title-bar toggle, window-actions overflow menu, command palette, or configurable Ctrl+⌘Z to toggle Zen. The side pane stays hidden in Zen until you open it. Zen hides the navigation rail, thread title, inline workspace switcher, status bar, and auxiliary composer controls while preserving the transcript, input, attachments, model/mode/policy controls, and send/cancel action. The conversation spans the window edge to edge beneath the title bar. Empty threads place the VT mark and greeting above the composer; the workspace name below it opens the folder picker in both modes. |
| Navigate settings | Settings opens in the content slot beneath the persistent toolbar. Arrow keys move between pages; Home and End select the first and last. Each page scrolls independently. Back walks interior layers first, then pops the panel, and Forward reopens it; Close dismisses it outright. Focus returns to the composer. |
| Search settings and CLI config       | ⌘F or the Settings search control filters settings categories and the loaded, bounded CLI config catalog. Selecting a category opens that page; selecting a config path opens its existing editor. Escape returns to Settings.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| Search all options                   | The ⌘K command palette's **Search all options…** entry opens one searchable palette over every editable option: models, agent modes, command permissions, reasoning effort, and the loaded CLI config catalog. Rows reuse their dedicated pickers' actions and availability gates, so a blocked session change or disconnected service omits that source instead of offering a refused row. Selecting a model, mode, permission, or effort commits the typed `config/select` or `config/options` value; selecting a CLI setting opens its existing editor. Escape dismisses and restores focus without touching the composer draft.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| Configure shortcuts | Settings → Shortcuts lists the configurable desktop commands with descriptions and GPUI Kit `Kbd` badges, filterable by inline search. Each row captures a chord or unbinds to Unassigned; invalid, duplicate, typing-only, and reserved combinations are rejected. Function keys are available for review navigation. Save/Cancel persists or discards staged edits and Reset all to defaults stages the defaults; Save applies changes immediately. Import from CLI reuses configured interrupt/model bindings. |
| Use keyboard commands | ⌘N creates a session, ⌘⇧W closes it, ⌘O chooses a workspace, ⌘L focuses the composer, ⌘B toggles the sidebar, ⌘⇧G opens Changes, ⌥⌘B toggles the side pane, ⌘J toggles the terminal, ⌘R refreshes the review and the file list, ⌘T opens Browse threads, ⌘⇧H returns Home, and ⌘. cancels the active run. |
| Dismiss an overlay | Escape closes the topmost layer and restores prior keyboard focus: consent and confirmation dialogs, panel-interior layers, then route history, navigation peek, or palettes. ⌘L dismisses supported overlays and focuses the composer. Escape alone does not cancel agent work. While focus is inside the side pane, Escape steps back from an open file or full output; it never closes the pane. Settings and the thread browser close with Escape, their X, or Back, with confirmation when staged edits or config changes would be lost. |
| Read the status bar                  | Workspace name, the workspace's git branch (walked up to the repository root; detached HEAD shortened; worktree pointers followed), the sandbox policy label, Context % (the runtime's own context measure, the same number the CLI status line shows; hidden while unknown), the configured provider · model, and the agent running/idle state. When enabled, a Kit Marker announces agent state and shows a compact loading spinner while work is running; its text remains visible.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| Notice a context boundary            | Automatic or manual compaction and fresh-context resets post a transcript notice with message counts or prior pressure, and Context % hides until the runtime reports the size of the new context.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| Reduce motion                        | Settings → Accessibility offers System, On, and Off as a segmented choice (Left/Right or Home/End when focused). System uses the current macOS accessibility setting at launch or when selected; explicit choices persist with Desktop preferences and apply to GPUI Kit animations.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| Switch workspaces                    | The sidebar's Projects section lists up to 3 recent projects for one-click switching, always including the open one (a pinned project is listed under Pinned instead), and "N more…" opens the full picker; the most recent workspace reopens on launch when it still exists. The folder button in the Projects heading, the workspace chip in the conversation (normal and Zen), and the Zen composer pill open the same picker popover: Choose folder… plus the tag-filtered recent projects. Picking a recent project closes the popover and uses the normal service-switch transition; native folder selection stays available from the picker and the keyboard shortcut.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| Resize panes | Drag the sidebar splitter or Tab to it and use Left/Right; hold Shift for 50px steps. Sidebar width clamps to 180–560px and persists. |
| Read with assistive technology | Conversation messages expose readable text without Markdown markers, tool activity groups expose their expanded state, the output viewer exposes captured text in a separately named region, composer errors are alerts, and visible navigation status changes are announced. |
| Copy a message or code block | Message copy retains the original Markdown; code copy contains only the code. Shell fences also offer the terminal, which types the code at the prompt and leaves Return to you. Markdown formatting, links, lists, and tables render through GPUI Kit. Code fences of every language carry Copy code. |
| Follow a link                        | Explicit activation opens valid, credential-free HTTP(S) URLs in the system browser. Other schemes, malformed links, and URLs with embedded credentials are blocked; images are not fetched and raw HTML is removed from rendered Markdown.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| Choose a workspace                   | One asynchronous native picker opens at a time. Selection is rejected if a turn started or service cleanup is pending before the picker returns.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| Add context                          | ⌘⇧A opens the composer-anchored file/skill/plugin/command search. Selection adds context or invokes an existing native action; it never submits.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| Change runtime options               | Composer permission and mode controls select validated CLI options for the next session. The compact model popup shows the selected model and supported reasoning effort; Search all models opens the full catalog. Active work blocks changes. These controls stay available in the Zen composer, where the processing tier renders as quiet text.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| Toggle status bar                    | Hidden by default. Settings → Accessibility, the header menu, and ⌘⇧S share one saved visibility preference.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| Sync theme to CLI                    | Settings → VT Code → CLI preferences or ⌘⇧T saves the selected built-in theme with the CLI's layered config writer. New CLI sessions use the saved theme; Desktop switches to following the CLI theme after the save succeeds.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| Reload CLI settings                  | Settings → VT Code → CLI preferences or configurable ⌘⇧R restarts the idle service, reads CLI configuration layers, and preserves the draft and attached sources. Previous sessions remain in history.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| View license and third-party notices | Settings → About shows the monochrome V mark, app name, version, and copyright with Release notes, License, Acknowledgments, and Website rows, and Settings → VT Code → License & open source keeps the same entry point; both open the in-app viewer with the MIT and Apache-2.0 texts plus third-party notices, dependency inventory, and license texts. Copy, or open the document in the system editor as a secondary action; the in-app About fallback links to the same viewer, while the native About panel's credits link to the public acknowledgments document.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| Read the changelog                   | Settings → About → Release notes opens the changelog viewer for the installed binary's own release notes, whether or not an update is offered. Notes cached for a newer, not-yet-installed release never appear here — the update offer and its notification stay in the Update status row. The row names the running version and disables itself with an explanation when no Highlights are cached; the viewer shows those Highlights with a full-release-notes link and no upgrade subtitle. Also reachable from the post-update first-launch auto-open and the fallback banner's View action.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| Keep the app in the menu bar         | Settings → VT Code → Show in menu bar adds a macOS status item with the monochrome V template icon (auto-adapts to light/dark, never follows the app-icon preference). Closing the last window hides the app and preserves its session and draft; the grouped status menu offers Show, New Session / Open Workspace, Settings / Help / About, and Quit — window-bound commands reopen the window first, and items validate through the same rendered-tree check as the main menu so unavailable commands disable. Right-clicking the Dock icon offers the same groups; titles rebuild on a language change and window-gated items disable without an active window. Settings → VT Code → Launch at login registers the main-app login item instead, reconciling the saved intent with the OS status on every launch and offering an Open Login Items shortcut while macOS holds approval.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| Edit CLI settings                    | `/config` opens Configuration in Settings on its Overview: Safety (sandboxing, approval policy, sandbox mode, network access), Responses (web search, output detail, reasoning display, communication style), and the available reasoning efforts. Open vtcode.toml opens the file for the selected write target. Search every setting, or pick a group from the list nested under Configuration in the Settings navigation, and edit rows in place. Booleans toggle with a switch; strings/numbers use typed editors and arrays/maps use JSON. Choose the User, Workspace, or Project write target; VT Code validates and version-checks the write, then reloads the service and reports higher-precedence overrides on the page. Credential-bearing fields stay excluded and schema templates without concrete values show as read-only references; layer resets stay in the terminal (`vtcode config reset`). Settings → VT Code → CLI configuration keeps the same summary with a Browse entry point into the catalog.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| Open settings | The rail or window-actions overflow menu, application menu, or ⌘, opens Settings. The navigation groups pages under App (VT Code, Appearance, Accessibility, Shortcuts, Notifications, Storage) and Agent (Connections, Computer use, Local Models, Configuration), then About. Connections shows local-service details and the selected thread's `vtcode --fork-session <id>` command; its terminal and copy controls only copy the command. Appearance retains a file-destination preference, but no desktop file-open surface consumes it. Notifications controls completion timing and category toggles; Storage provides usage and cleanup; About includes app updates and installed-release notes. |
| Review storage usage                 | Settings → Storage shows total disk usage with a per-category breakdown (sessions, worktrees, session memory, other) and a manual refresh. Review lists archived sessions oldest-first with per-session sizes for deletion (the active session is protected); Manage lists worktrees with dirty-state badges for removal. Errors stay scoped to the tab with retry.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| Make the sidebar translucent         | Settings → Appearance → Layout enables a blurred macOS backdrop behind the navigation rail, sidebar, and toolbar band: the window opens with the vibrancy layer mounted and the chrome tints it instead of painting over it. The root body paints one tinted sheet under all three, dense enough that text holds AA and muted text 3:1 even over a white or black window; macOS Reduce Transparency forces the surfaces opaque while preserving the saved preference, and Reset appearance turns the option off.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| Increase text contrast               | Settings → Accessibility → Contrast adjusts desktop text toward the high-contrast end of the selected theme. The default is zero; the setting persists across theme changes and Reset appearance restores the default.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| Change interface language            | Settings → Appearance offers 20 languages, including Hindi, Ukrainian, and Swedish. Use the searchable language picker by native name or locale code; the selection updates supported labels immediately and persists in desktop preferences. Untranslated desktop copy falls back to English.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| Separate light and dark themes       | Appearance stores independent theme selections; its Light/Dark controls switch between saved profiles. The selected profile remains visible in the theme swatches.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| Choose a code theme | Settings → Appearance → Code has one searchable picker for light app themes and one for dark, each with a preview. The choice colors code blocks, code previews, the Changes diff, and the file viewer, background included; added and removed lines keep the app theme's tints. The defaults are Vitesse Light and Ciapre Dark. Match app theme keeps code on the app theme's own surface. The choice is separate from the CLI's `/theme code`, and Reset appearance restores the defaults. |
| Create a custom theme                | Appearance → Custom themes is a collapsed section: its header expands to the saved-theme list, the New theme action, and the editor; folding it closes the editor, so an editor is never left running out of sight. Saving a theme keeps a personal palette with a name, a Light or Dark base, and the seven seed colors (background, text, accent, secondary, success, danger, warning) picked with the Kit color picker. Each row applies, renames, or deletes; renames keep the theme's stable id so profile assignments survive. Save rejects empty/duplicate names and a text/background pair below 4.5:1; the editor's live preview reports the measured ratio. Derived tokens, hover fills, and focus treatment come from the same contrast derivation as built-in themes, so accent and semantic seeds self-correct when a hand-edited value is unreadable. Deleting the active theme falls back to that mode's default, and custom themes stay on this device — they never sync to the CLI, whose registry owns only its own palettes. Saved themes also appear as swatches in the Light or Dark visual theme grid, so they remain visible and selectable across launches without expanding the section.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |

<!-- markdownlint-enable MD060 -->

### Inline activity and captured output

Tool calls stay in the transcript as compact, collapsible activity groups and tool rows. The group header
says what the calls did, such as `Edited 4 files, ran a command`, with work in progress first and failures named.
Disclosure choices survive streaming updates. Expanded command rows show a
bounded live tail. **View output** opens the selected capture in the side pane's Activity tab, so the conversation
stays visible. The viewer provides Previous/Next page, Back, keyboard and wheel scrolling, and notices for
incomplete or unavailable capture. Restored output and completed live spools load in bounded pages; opening or
closing the viewer never reruns a tool.

### Side pane

The side pane docks secondary work beside a conversation that stays mounted: Overview, Plan, Activity, Changes, Files,
Terminal, and Browser. See the [side pane guide](desktop-side-pane.md) and the [browser guide](desktop-browser.md).

### Compact composer

The composer is centered with a 720-pixel width cap. The text field rests at one row and grows with the draft to five.
A longer draft switches to a sixteen-row edit surface with an accent border; the Expand control toggles the same surface
manually (a manual collapse holds until the draft fits again), and only that switch eases. The composer is one raised
box with a fixed border width and an accent light along its top edge, which brightens on focus. The draft shares the
leading spine of the attachment, execution-policy, agent-mode, model selection, and send/cancel controls in one quiet
row beneath at typical widths. Workspace selection lives in the sidebar (the toolbar shows its name); switch via the
project chip, the sidebar, the palette, or ⌘O. Only the Zen no-workspace state keeps a picker row above the input, where
it is the sole visible path to choose one. Footer controls wrap when space is limited; long model names are bounded.
Empty or whitespace-only drafts cannot be sent. Enter/Shift+Enter behavior, attachment delivery, approval requests,
cancellation, and uncertain-delivery draft recovery retain their existing ownership and safeguards.

The draft text is decorated as you type: leading slash commands, `@agent-…` references, `@file` mentions, and
backtick-delimited code spans each use a distinct foreground color (plus bold or underline) drawn from the active
theme's text colors. Decoration is presentation-only — it does not change tokenizing for completion, submission, or
history — and updates in place when the theme or its contrast changes. The composer uses Kit's `EditorState` solely
to host this highlighter; borderless with the UI font, it reserves five rows and hands overflow to the tall surface.

### Composer context and runtime controls

**Add files** (the composer + button) opens the native multi-select file picker directly. There is no in-app
file tree. **Add files and more @** (⌘⇧A) opens a filtered Kit Command popup above the composer with the bounded
workspace file list, the native file picker, CLI skills, installed Agent Plugins, and native commands.
Skills insert their explicit `$skill-name` mention. Plugins insert a plain-language request to use the installed
plugin; this does not grant new access or install anything. Commands reuse existing model, workspace,
working-tree-review, and CLI slash-command actions. Typing `@` or a leading `/` opens inline completion without
moving focus from the composer; file selection inserts a workspace-relative `@path`, while slash-command selection
follows the CLI's Tab-complete and Enter-run behavior. The Add popup never submits a prompt. Attachments reuse the
five-file limit, 64 KiB UTF-8 text cap, and supported-image path handling.
Supported images (png, jpeg, webp, gif) attach by path instead of inline text; composer chips show a thumbnail and
Remove action. Binary formats no vision provider accepts (bmp, tiff) reject with a clear notice. Dropping files
from Finder onto the window attaches them through the same limits and notices — reads run on the background
executor, duplicates are skipped, and batches stop at five files. Relative paths must resolve inside the
workspace; absolute native picks and drops may attach external files by path. Files copied to the clipboard paste
as attachments inside the composer; pasting text still inserts text. While files hover the window, a drop overlay
appears only when a workspace is open. Workspace-file discovery for mentions and the Add popup is bounded and
follows the CLI file picker: hidden files, ignored files, dependency folders, and secret files stay out.
Workspace trust is shared with the CLI: opening a folder with no trust record shows a checkbox-gated confirmation
dialog once per folder, as soon as the service reports its trust snapshot. **Trust with full auto** writes a
`full_auto` entry to the CLI trust store after explicit checkbox consent; **Stay restricted** (including Escape and
backdrop dismissal) records a local per-folder decision and leaves Restricted Mode active. The wizard's Trust action
uses the same modal and grant path. The service restarts the session so the new prompt policy applies. Untrusted
workspaces keep safe-mode prompts and full-auto/autonomous runs unavailable; those features can only be
unlocked by the same trust grant the CLI enforces. Full access remains a separate, session-only option and is cleared
when trust is granted. Removing an entry from the wizard revokes trust through the service; local dismissal flags only
hide the banner or wizard, and revoking a folder
makes the first-open prompt available again.

The permission control (⌘⇧P) chooses **Ask before protected actions**, **Auto-approve commands**, or **Full access**. It
controls the CLI's command confirmation flag. Ask and Auto are saved per recent workspace in Desktop preferences and
restored after service initialization; Full access is session-only. Choosing Full access opens a confirmation modal
listing the granted access; Confirm stays disabled until the risk checkbox is checked, and the request carries a
one-shot attestation the CLI service enforces. Full access disables the process sandbox and
approves promptable tool calls; configured denials and hard safety blocks still apply, and direct file tools can retain
their workspace boundaries. The CLI equivalent is `vtcode --full-access`. Ask is a confirmation policy,
separate from the agent mode. **Mode** (⌘⇧B) lists the CLI-discovered primary
agents (Build, Plan, Auto, Duck, Coordinator, and custom primary agents) and uses the CLI's primary-agent configuration
and planning entry point. Mode changes save `default_primary_agent` through the shared layered CLI config writer.
Mode, effort, and permission changes
require an idle service, validate before shutting down the old session, and apply to the next session. The current
draft and attached files survive the change, including model switches. Model changes wait for file loading.
Reasoning effort remains a helper-lifetime override. Mode and fast-processing choices persist through CLI configuration;
permission choices are workspace-scoped Desktop preferences. The mode label follows the active primary agent
when it changes through CLI slash commands or agent selection. The picker still edits the configured mode for the
next session, and stale updates from another session are ignored.

The status bar starts hidden. Settings → **Accessibility → Show status bar**, the header menu, or
⌘⇧S toggles it and saves the choice. The header keeps one overflow control for thread/window actions.
Settings → **Connections** shows the local service identity, version, protocol, and workspace, plus the selected
thread's fork command. **Copy** copies it. **Terminal application** picks the app that Continue in terminal opens.

### Desktop and CLI handoff

CLI `/desktop` opens the desktop app on a forked copy of the current thread. The fork lets the desktop service own
the archive while the CLI keeps its original session; a failed fork leaves the app open without loading the
still-locked live thread. Desktop `/cli`, the composer's Continue in terminal action, and the command palette open
the same handoff card. The command is `vtcode --fork-session <id>` (or `vtcode` with no selected thread), and
Terminal and Copy both place it on the clipboard. Terminal also opens the terminal chosen in Settings → Connections
at the workspace, ready for pasting. General `/go <destination>` deeplinks and the desktop WebMCP pairing panel were
removed; the desktop-server WebMCP RPCs remain available to direct protocol clients, and the CLI/TUI retains its own
browser integration.

### Cursor and contrast reliability

The desktop builds on official GPUI 0.3.0's platform backend (the gpui-kit 1.0.0 default; the earlier locally
patched `gpui-pre-macos` snapshot retired with that migration, including its immediate cursor-refresh fix, which
has not been ported). Hover cursors resolve per element for buttons, text fields, and resize handles; disabled
controls keep the arrow.

The composer is a raised box on the page background. Muted text is tested at WCAG AA 4.5:1 on the page, composer,
popover, and chrome surfaces for every built-in palette, rather than only against the page background. Conversation
and thread-heading nodes have stable accessible IDs and labels. Effort option rows retain Kit focus, keyboard
activation, disabled boundaries, and accessible labels.

### Native window chrome

The header uses Kit’s `TitleBar` over a transparent macOS title bar, with the real traffic-light controls
reserved at the left. Kit owns window dragging and delegates double clicks to the system title-bar behavior.
The header and navigation rail share a subtle theme-derived surface; each track pins at most three
icons and funnels the rest into its own `...` overflow (Zen stays pinned), exposing thread, navigation, search,
status, and Settings actions while unavailable actions stay disabled.
Menus preserve the draft and retain Kit keyboard navigation and dismissal. Toolbar, sidebar, and status bar persist
while the settings or browser panel owns the content slot. The panel Back/Forward history sits in front of
session history: toolbar Back pops panel layers before walking threads, Forward reopens a backed-out panel, and each
panel header carries an explicit Close control that dismisses without a Forward trail.

### Startup and desktop shortcuts

Noir is the CLI default; with no saved desktop preference the starting theme follows the OS appearance:
**Vitesse Light** on light, **Noir** (a neutral high-headroom palette that keeps the muted-text ramp readable) on
dark. The CLI-resolved theme from `config/discover` still wins for new desktop profiles, so a picked CLI theme is
kept, and explicit desktop choices survive preference migration. Choosing a swatch creates a desktop override;
**CLI preferences → Use CLI theme** restores inheritance. **Sync current theme to CLI** persists a built-in swatch
to the active CLI config layer via the shared `ConfigManager` writer, then starts the next session with that theme.
System appearance swatches and custom themes cannot be written as CLI themes; a failed write leaves Desktop's
current appearance unchanged.
Font families and sizes remain independent of theme inheritance, and theme updates preserve the draft; unsupported
CLI themes produce an explicit error rather than silently substituting a palette.

**CLI configuration** reads a bounded, searchable projection of the typed CLI configuration from the shared
`ConfigService`, fills in CLI defaults, and reuses the same curated group and field metadata as the CLI `/config`
catalog. The value type is preserved: booleans toggle, strings and numbers use typed fields, and arrays or maps use a
JSON editor. Documented optional fields can be set when no value is currently configured; schema templates without a
concrete key remain read-only references. Writes select the existing User, Workspace, or Project layer, carry its
observed version for conflict detection, and pass through the CLI's normal config validation and safe writer.
Credential-bearing branches are never sent to the GUI or accepted as write values; use `vtcode auth` and configured
environment variables for credentials. Large values and catalogs beyond the UI bound are omitted and called out in
Settings. A successful write restarts the local service to reload all CLI layers while retaining the draft, attached
files, and history. If a higher-precedence layer still overrides the saved value, Settings reports that after
reloading. The page opens on an Overview with a Safety group (sandboxing, approval policy, sandbox mode,
network access), a Responses group (web search, output detail, reasoning display, communication style), and a choice of
which reasoning effort levels appear in model controls; every row reuses the same typed editors, palette, and validated
writer as the catalog.
Open vtcode.toml opens the selected layer file in the default editor through a service-side `config/openFile`
call (protocol 1.22), which creates a never-written layer file first; the service resolves the path itself, so no
filesystem path crosses the protocol. The effort picker is a desktop preference (`availableEfforts`): it filters the
route-supported levels in model controls while the active effort stays visible whenever the route supports it, and
explicit fallback choices ignore the filter when the inherited effort is unsupported.

**CLI preferences → Reload CLI settings** remains available to refresh configuration changed outside Desktop.
It starts a fresh conversation and resets helper-lifetime model, effort, and permission overrides. The editable
draft and attached files remain; previous sessions are available in history. Reload waits for service shutdown
and is unavailable during active turns, pending submissions, interactions, session changes, or file pickers/reads.
It also retries a disconnected service after configuration or authentication has been repaired outside the app.

Protocol 1.22 adds service-side `config/openFile` so Desktop can open the selected `vtcode.toml` layer without
a filesystem path crossing the protocol. Protocol 1.16 reports first-prompt rejection with a dedicated
startup-interaction error so Desktop can retry after the acknowledged decision. Protocol 1.15 adds bounded
restored-output paging. Protocol 1.14 adds the
CLI slash-command catalog, the CLI-discovered primary-agent catalog, and documented settings metadata
(labels, types, defaults) for the native configuration browser. Protocol 1.13 added model capability
metadata and a CLI-backed fast-processing toggle. Protocol 1.10 adds live
primary-agent display updates without changing the next-session mode. Protocol 1.9 added searchable settings
read/write methods alongside typed built-in theme synchronization. The service
uses the CLI startup loader for provider, model, runtime policy, and agent execution.
Its non-secret `sharedUi` projection carries the resolved theme and equivalent shortcut overrides.
**Import CLI shortcuts** uses the CLI key parser, normalizes modifier aliases, and imports the first
configured `interrupt` and `open_model_picker` binding as native Cancel Run and Choose Model commands.
An explicit empty list unbinds that command. Invalid bindings are reported rather than converted into
an unbind; reserved/native editing shortcuts and conflicts reject the whole import. Unsaved edits to
other shortcut fields are retained. Credentials and full configuration documents are not transferred.

The shortcut editor covers command search, conversation search, settings/config search, new/close thread,
workspace/model choice, composer focus,
sidebar, side pane, and terminal toggles, cancellation, overlay dismissal, Settings, Changes,
and workspace refresh. Searchable palette rows highlight matching label text while keeping the command name
accessible. A row-level search filters commands by label, description, and binding; each row captures a chord
by pressing keys (Escape cancels, Tab or clicking away dismisses the capture) or removes it to Unassigned.
Badges show the staged draft, not the live keymap, so edits read as they will save.
Choose Model defaults to ⌘⇧M. Saving uses atomic private-file persistence and displays write errors;
changes apply after restart. Kit editing, working-tree-review arrow navigation, and native window/application
shortcuts retain their own bindings. Per-item actions remain keyboard-accessible through focus navigation
and palettes without each receiving a global chord. Shortcut badges use Kit's platform-specific key formatting
in both their visual labels and accessibility descriptions. CLI-only terminal actions have no inferred native mapping.
The preference projection reflects the helper's startup snapshot: restart the service to reload on-disk CLI
changes. The searchable CLI configuration catalog reads effective values through the shared CLI config service;
edits target User, Workspace, or Project layers, preserve the existing value type, and reload the helper after the
validated write. Credential-bearing branches are excluded, and large catalogs or values are bounded.

Settings is constrained to the available screen and scrolls rather than compressing its theme/typography
sections. The code-font preview is a fenced Rust block rendered by the same syntax-aware Markdown path
as conversations. Kit’s `syntect` feature supplies the highlighter (fences alone do not enable highlighting).
Settings groups are flat, with hairlines between rows, and keep named accessibility groups; explanatory CLI guidance
uses GroupBox footers so it stays associated with the section without enlarging its control surface.
Native buttons use a pointing hand when enabled and an arrow when disabled; text and
resize handles retain their own cursors.

### Model picker

The composer opens a compact 352 px model/effort panel above the input; the full catalog search is 392 px wide.
The compact panel shows the selected model name, its current reasoning-effort value, and one radio row per
supported reasoning-effort level.
The composer model button also shows the acknowledged effort and effective Fast or Ultrafast tier. Ultrafast
uses a filled theme-accent badge and active toggle; Fast uses a quieter surface. Both labels are capitalized.
Both refresh from the CLI configuration response after a selection is accepted. Long model names truncate in
the composer button while the accessible name retains the complete model, effort, and speed.
Model choices stay in the full search opened by **Search all models…**. Long model names wrap within the compact
panel. Catalog rows expose supported reasoning, vision, tool use,
structured output, pro tier, audio/video/PDF input, and a compact context-window size when the CLI provides them.
Effort rows appear only for advertised provider/model capabilities. One click commits a level; arrow keys
step through levels and Home/End jump to the ends. The group's accessible name includes the current CLI
level (for example, “Reasoning effort: medium”). Changes commit immediately, and restart the idle
session so the runtime receives the new effort. Compatible native OpenAI and Anthropic routes expose a
toggle for the CLI's Ultrafast or Fast tier. Eligibility uses the same CLI rules as `/fast`; a change is validated,
saved through the CLI config writer, and applied when the next session starts. The control is a labeled accessible
toggle and reports its active state. The header continues to reflect the CLI's effective processing tier.
The searchable model panel is anchored above the growing composer and snaps inside the window. Model names appear above
quieter provider, canonical ID, and context-window metadata; the current model has a checkmark and is selected
initially. Search accepts display names, providers, and canonical IDs. The composer uses the catalog display name when
available and preserves the canonical ID for service requests. Escape dismisses the panel and restores focus. The
service exposes only CLI-advertised effort levels; the picker does not invent effort choices or a recommended/default
model group.

### Conversation activity

For activity grouping and the output viewer, see the [desktop conversation guide](../../crates/codegen/vtcode-desktop/README.md#conversation-activity-and-output).

The virtualized transcript uses Kit MessageScroller to preserve the reader anchor during streaming, history
eviction, and loading earlier archived messages. Restored conversations page backward in bounded batches with a
labelled “Load earlier messages” action; the local transcript remains capped at 2,000 rows. A labelled jump-to-latest
control appears after scrolling away from new activity, and a scroll-to-first control appears after scrolling away
from the top. Clicking a message anchors the keyboard highlight as position memory without moving the viewport;
palette search and transcript navigation share one jump-to-message path that reveals collapsed tool rows first.
Search jumps also seed a match-cycling pill that steps through every hit in transcript order with a dismiss control.
Transcript Markdown remains a document renderer: images are blocked, and only valid HTTP(S) links without embedded
credentials open in the system browser. The desktop GUI has no WebMCP pairing panel; the desktop-server protocol
still exposes the listener RPCs for clients that use them directly.
Runtime errors, compaction/reset notices, and run status render as compact severity rows (danger/warning/subdued,
alert or status roles) with plain-text bodies and no message actions. User and assistant message actions reveal on
hover inside a fixed-height slot so rows never reflow; keyboard users copy the newest message through the command
palette instead. Expanded group rows nest under their header, and captured tool output opens in the output viewer.
Commands wrap in a separate code surface with a copy action. Later user turns open with a hairline divider, and
tool rows always reserve their status slot so state changes hold layout.

## Accessibility

The desktop follows the [VT Code accessibility conventions](tui-design-system.md#accessibility):
status includes text, active navigation does not rely on color, and decorative chrome does not
add keyboard stops. Conversation bodies expose the author and original message text through the transcript's
log region; the Output action opens captured tool output in a separately named region.
Font selectors announce the current family, and font-size values expose their current pixel size.
Existing keyboard controls, modal focus containment/restoration, and theme contrast tokens remain shared.
The conversation stays virtualized: only mounted rows appear in the accessibility tree. Dynamic navigation, change,
and attachment rows keep IDs tied to thread or path identity so sorting does not transfer an accessibility node to
a different item. Workspace paths are hashed before they become element IDs. Restored transcript rows use session,
role, content, and duplicate occurrence so bounded-history shifts do not transfer a node to another message.

## Themes

The desktop builds its theme catalog from the full shared VT Code theme registry (`available_themes()` in
`vtcode-ui`), so every CLI built-in theme — **Noir** (the CLI default), Ciapre, the
Ciapre variants, Solarized, Gruvbox,
Catppuccin, Nord, Vitesse, Tomorrow, and the rest of the registry — is selectable on desktop, alongside the kit's
System Light/Dark bases. The catalog is not enumerated here; see the [color guidelines](../guides/color_guidelines.md)
for the registry list and the desktop↔CLI sync rules. A theme sets background,
foreground, accent, danger, and warning; border, muted text, and panel colors are derived from the palette.
Muted text is binary-searched to the WCAG AA 4.5:1 threshold and filled controls pick softened label ink (`#171C26`
dark, `#CCCCCC` light) at the equal-contrast crossover; the destructive fill sits dark enough (`#9B2C2C`) for the
light label to hold the floor — both enforced by tests. The choice persists in preferences.
Palette changes use the kit's theme update path so Component and Base tokens stay synchronized. Tabs, primary
controls, and the text caret inherit VT Code's accent; no focus-ring border highlight paints anywhere (the ring
token stays transparent), so keyboard focus reads through the caret instead; hover and pressed states stay readable.

Toolbar and command-palette mode switches share the theme-picker application
path and persist the selected System Light/Dark theme. They preserve typography
and drafts and remeasure the transcript. Retained Markdown derives its text,
inline-code, table, link, and fenced-code styles from the active theme each frame;
it must not install Base's fixed light default over Kit's theme tokens.

## Preferences

Comfort settings live in the resolved config directory's `desktop/preferences.json`: the selected theme, recent
workspaces (at most 8), sidebar visibility and width, and the `notifications` block (master toggle, turn-completion
mode, category toggles, and the last announced release version). The pre-XDG `~/.vtcode/desktop/preferences.json` is
still read when the canonical file is absent, so existing installs keep their settings. A missing or corrupt canonical
file falls back to defaults; write failures are ignored. The most recent workspace reopens on launch when it still
exists.

The file-open destination chooses the app for **Open in editor** in the Files tab: the default text editor, an
installed editor, Finder (reveals the file), or a terminal (opens at the file's folder). The CLI terminal selector
chooses the terminal for the handoff. Both list only supported apps found in `/Applications` and `~/Applications`,
plus the saved choice. Unknown saved file destinations fall back to the system default.

The UI drains at most 64 service events per foreground tick so a busy stream yields to input. Row data and GPUI's
measured list state are maintained together; streaming text, expansion, theme changes, and viewport resizing invalidate
the affected geometry. No estimated character count is used for transcript row heights.

Attachment reads and native workspace-picker continuations are retained by the owning view; closing the view drops
unfinished continuations, and results from an old workspace cannot replace the current view. Switching, creating,
or closing sessions clears prior changes, diff
selection, context usage, pending interaction answers, and attachments together. Model/runtime-option switches
clear runtime projections while preserving the editable draft and its attached sources.
A retained unsent message survives reloading its selected session. Restore or Dismiss must resolve it before changing
sessions, models, or workspaces. Restoration waits for pending session requests to finish. Before enqueueing a turn,
the client checks its encoded JSON request, including escaping and envelope overhead, against the protocol's
1 MiB frame bound; oversized requests leave the composer and attachments intact. Once the runtime starts or finishes
a turn, a later acknowledgement cannot restart it or offer its accepted input for recovery.

A command approval shows the exact shell text that will run, including operators and quoting. A saved approval of single
commands covers a longer script only when every command in it was approved and nothing else in the script, such as a file
redirection or a standalone assignment, changes what those commands do.

A turn that stops without a verified result leaves one notice, which states the reason.

Approval, plan approval, and question panels return the exact opaque option identities supplied by the service. Wizard
steps retain their order and collect free-form answers separately from display labels. The GUI does not create its own
agent loop or bypass VT Code's approval and execution policy.
Multi-question requests validate the current choice before advancing. **Previous** returns to earlier questions
with the selected option and typed answer intact; advancing again restores later drafts. Selected choices show
a checkmark and an accessible selected label. Only **Submit answers** sends the ordered choices and answers to the CLI.
Submitted decisions remain visible with disabled controls until the CLI acknowledges them. Rejections preserve
the selected choices and answer drafts for manual retry. Replies are correlated with the original session, turn,
and interaction, so an older reply cannot dismiss a newer question. Duplicate notifications preserve drafts.
Accepted decisions clear private answer text. Focus returns to the composer when it is still inside the decision
panel and no overlay is open; choosing another area while waiting preserves that focus.
Cancelling sends no answer drafts; oversized submissions remain editable instead of disconnecting the service.

## Local service protocol

`vtcode desktop-server` uses one UTF-8 JSON-RPC object per line on stdin/stdout. Diagnostics go to stderr. The client
and server negotiate the highest version both speak, `1.56` to `1.57`, so the app and the CLI can be one release apart.
A `1.56` client gets whole message snapshots instead of `item/textDelta`. Incompatible ranges fail explicitly. The
protocol crate caps a line at 1 MiB. Restored history keeps archive indices for model-only context but marks those rows
hidden; desktop paging advances through hidden-only pages without displaying them. The CLI resume view uses the same
context filter. The runtime-event, service-notification, host-command, and desktop-request queues each hold at most 128
entries; the GUI event bridge holds at most 256 events. The runtime-event queue is a bounded coalescing channel with one
slot per item: `item.updated` snapshots replace the pending delta for that item, consecutive `plan.delta` and
tool-output deltas merge, and a merged active stream moves to the back so ordered events displace quiet stale entries
first. A slow GUI therefore degrades the stream instead of failing a healthy turn, and saturation cannot strand a
long-running command's accumulated preview in a separate evicted slot; only a disconnected consumer is fatal, and
displaced or dropped events are counted and logged by the service pump. The transcript appends incremental `plan.delta`
chunks to their stable plan row; empty deltas that carry only recovery checkpoints remain persistence-only, and the
completed plan snapshot replaces the accumulated stream.

Assistant and reasoning text streams as `item/textDelta` notifications. Each one carries `sessionId`, `turnId`, `itemId`,
the byte `offset` where its text starts, and `delta`. The app appends a delta only when the offset matches the text it
already shows. The service merges deltas for 40 ms before sending them. When an `item.updated` snapshot only
extends text the client holds, the service sends the new text as a delta instead. It still sends the whole snapshot each
time the message doubles in size, so a client that missed a delta recovers.
Deltas are live only: `events.jsonl` keeps the throttled `ThreadEvent` snapshots, and `item.completed` still carries the
whole message. Both ends read frames through `FrameReader`, which keeps a partial line when its read is cancelled.

<!-- markdownlint-disable MD060 -- intentionally unpadded long protocol cells -->
| Method                                                                               | Purpose                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| ------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `desktop/initialize`                                                                 | Negotiate protocol compatibility and confirm the selected workspace.                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| `config/discover`                                                                    | Read active provider, model, sandbox label, and context window.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| `config/settings/read`, `config/settings/write`                                      | Browse bounded, credential-filtered effective settings and save type-checked edits through the CLI config service.                                                                                                                                                                                                                                                                                                                                                                                                                               |
| `config/models`, `config/select`                                                     | List the model catalog, or switch provider/model for the selected session while preserving the thread (requires no active turn). The selection persists to the workspace config; inherited effort maps onto the new route.                                                                                                                                                                                                                                                                                                                       |
| `config/secret/store`                                                                | Store a provider API key from the Settings form in secure storage (requires no active turn); returns the refreshed configuration plus whether the session runtime was reset. The secret travels the local channel only and is never echoed back.                                                                                                                                                                                                                                                                                                 |
| `config/options`, `config/theme`                                                     | Read typed idle-session selections (mode, effort, compaction, thinking) for the composer controls, or apply a built-in CLI theme ID.                                                                                                                                                                                                                                                                                                                                                                                                             |
| `diagnostics/checkup`, `diagnostics/apply`                                           | List applicable setup repairs computed from the shared core (same set `/doctor` shows), or apply one directly-appliable repair by id and restart the session preserving the thread. Picker and secret repairs route client-side to native UI instead.                                                                                                                                                                                                                                                                                            |
| `workspace/review`                                                                   | Capture bounded Git changes against HEAD or an unborn branch’s empty tree, with optional untracked text previews. `compare` selects a branch’s merge base or one commit instead, `ignoreWhitespace` hides whitespace-only changes, and `path` loads one file that a large diff cut off.                                                                                                                                                                                                                                                          |
| `workspace/review/refs`                                                              | List the branches and recent commits that `compare` accepts.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `session/list`, `session/create`, `session/load`, `session/history`, `session/close` | List up to 200 recent archives for the active workspace (optional `limit` pages newest-first; omitted keeps the full list), create sessions, restore durable messages, canonical change reviews, activity, and captured output, and page backward through archived conversation messages.                                                                                                                                                                                                                                                        |
| `session/output/read`                                                                | Page one bounded spooled tool-output blob by cursor without re-running the tool.                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| `session/exec/background`                                                            | Move the foreground command to the background at once, during the turn. Answers `requested`, `atCapacity`, or `noForeground`.                                                                                                                                                                                                                                                                                                                                                                                                                    |
| `session/task/stop`                                                                  | End one command or agent of the selected session, by id and kind. A command also answers to the id of its tool call's item, in the foreground too. Unknown and foreign ids are refused.                                                                                                                                                                                                                                                                                                                                                          |
| `session/subagent/history`, `session/subagent/message`                               | Page through one agent’s transcript, or send a delegated agent a follow-up.                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| `storage/summary`                                                                    | Measure on-disk usage with bounded walks: session archives, managed worktrees, per-workspace memory stores, and the rest of the state directory; session archives and worktrees also report entry counts.                                                                                                                                                                                                                                                                                                                                        |
| `session/delete`                                                                     | Delete one archived session by ID after validating the archive path; the selected (active) session is protected and the request fails.                                                                                                                                                                                                                                                                                                                                                                                                           |
| `worktree/list`, `worktree/remove`                                                   | List managed `.vtcode/worktrees/` checkouts with their HEAD and dirty flag, or remove one by name.                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| `turn/submit`, `turn/cancel`                                                         | Submit one user turn (queued behind a running turn when busy) or cancel its exact session/turn identity. Stops also kill exec sessions where the stop is observed (foreground cooperatively; every session, background included, once forced); a repeat press while a cancel is outstanding escalates immediately, otherwise a turn still active 5s after cancel rebuilds from durable history (see escalation below).                                                                                                                           |
| `turn/queue/take-latest`                                                             | Pop the newest queued message back for editing; returns its text (empty queue returns null).                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `turn/queue/remove`, `turn/queue/edit`                                               | Remove one queued message by `entryId` (a `qe-…` token). `edit` replaces a queued prompt's text in place, keeping FIFO position and id; stale ids answer `removed`/`edited` false without an error.                                                                                                                                                                                                                                                                                                                                              |
| `turn/queue/clear`, `turn/queue/resume`                                              | Remove every queued message in one step, except one that waits for its steering result, or resume a queue that a stop paused. Both return the queue snapshot; `clear` lists the removed ids in `discardedEntryIds`. |
| `turn/steer`, `turn/steer/result`                                                    | Send a prompt to the live turn. The service reserves any addressed queue entry until the runtime receipt resolves, bounded by a 5 s lease: a hung tool releases the reservation so FIFO can drain, but a late admission still consumes the paired queued row so the prompt never runs twice. An entry-id-less steer (optimistic promotion of a fresh draft) consumes its newest matching queued row on acceptance. Rejection releases the row for normal dispatch.                                                                               |
| `turn/queue-status`                                                                  | Publish the authoritative queue snapshot (`queueDepth`, oldest-first `previews`, matching `entryIds`, cumulative `droppedTotal`, and legacy `queuedForSecs`, no longer rendered by the client).                                                                                                                                                                                                                                                                                                                                                  |
| `interaction/respond`                                                                | Resolve one pending approval or question using its session, turn, and interaction IDs.                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| `composer/resources`                                                                 | List bounded CLI-safe resource tokens for composer file and mention autocomplete.                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| `mcp/app/read`                                                                       | Read one bounded MCP app resource body. The RPC remains in the desktop-server protocol, but the GUI MCP-app preview surface was removed.                                                                                                                                                                                                                                                                                                                                                                                                                      |
| `session/primaryAgentChanged`                                                        | Publish ephemeral active-agent display state for a live session; it does not change next-session options.                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| `session/ui_progress`                                                                | Publish transient loading state (`active`) for the selected session; the client folds it into the shared `LoadingActivity` model with its own turn/thinking signals.                                                                                                                                                                                                                                                                                                                                                                             |
| `webmcp/status`, `webmcp/pair`, `webmcp/stop`                                        | Report, pair, or stop the desktop-server's authenticated browser bridge. The listener RPCs remain implemented and tested, but the desktop GUI no longer exposes pairing controls or calls them.                                                                                                                                                                                                                                                                                                                                                                                                                |
| `update/status`, `update/acknowledge`                                                | Read the cached updater snapshot (current/latest version, release URL, latest and current Highlights, whether the running version's notes were already announced, channel, check-due flag, live install phase) without network I/O; acknowledge marks the running version's notes seen in the shared update cache and returns the refreshed snapshot, so a release announced by `vtcode update` or the TUI is not repeated by the desktop banner (and vice versa).                                                                               |
| `update/check`, `update/install`, `update/installProgress`                           | `check` re-runs the update check against GitHub (channel-aware, 30 s bound) and returns the refreshed snapshot, so Settings → About → Check for updates observes releases newer than the cached check; `install` replaces the whole app bundle like `vtcode desktop --install` (refuses while one runs, returns the starting phase immediately) and streams `installProgress` (`downloading`/`verifying`/`extracting`/`installing`/`completed`/`failed`) while it runs; `completed` carries a Gatekeeper-approval flag for ad hoc-signed builds. |
| `desktop/shutdown`                                                                   | Cancel and clean up owned work before exit.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
<!-- markdownlint-enable MD060 -->

The service consumes an interaction response only after the active runtime accepts its typed event. Failed delivery
leaves the interaction pending so the client can retry or let session cleanup dismiss it.

While a turn is running, Tab and Cmd+Enter queue drafts one per turn, and the Queue button queues a draft;
none of those gestures steer. Plain Enter attempts live steering for text-only prompts after the service
acknowledges the draft with its queue entry id, so duplicate prompt text cannot select the wrong row. Enter with
attachments or a slash command queues instead. If the turn ends before the submission is acknowledged, the draft
starts immediately rather than receiving a stale steer. The FIFO row stays visible until the runtime accepts the
steer; rejection or timeout leaves it queued for one-by-one dispatch after the turn ends. Each queued prompt is one
numbered line; hovering one that its row may cut shows the text. The queue card's Steer
button does the same for an already-queued row. A single persistent service-side driver owns all queue advancement and
wakes on every
terminal turn event, steer release, and dispatch failure; a disconnected client never costs a queued prompt,
because notification delivery is advisory and the queued entry is committed before it is published. See the
[queue protocol and reconciliation notes](maintainer-notes/vtcode-desktop.md#gotchas).

Inline tool activity stays in the transcript. Expanded running command rows show a memoized eight-line output
tail; settled rows retain their captured preview without following a live stream. Tool-output deltas update the
transcript/output-viewer revision without rebuilding unrelated activity rows. The output viewer reads the retained
output of a running command and follows it, or restored archive pages, or a completed live spool, and validates every
page against its request, session, item, and offset.

Notifications stream the canonical `VersionedThreadEvent` from `vtcode-exec-events` along with interaction requests,
turn status, and session-scoped primary-agent display changes. A client must reject stale or duplicate interaction
responses. EOF triggers service cleanup. The full wire
types and framing helpers live in [`vtcode-desktop-protocol`](../../crates/common/vtcode-desktop-protocol/README.md).

Transient loading state travels as `session/ui_progress` (`sessionId`, `active`). The service pump folds turn
activity, typed progress phases, and background-agent signals into `active`, publishes only on change for the
currently selected session, and emits a final `active: false` when the runtime ends with live state. The desktop
combines that flag with its own turn and awaiting-content signals through the shared `LoadingActivity`
aggregation in `vtcode-commons`, so both surfaces apply identical blocked/loading semantics. It clears the flag
on session change and disconnect; at turn end the service's idle/finish transition publishes the reset.

Turn cleanup uses the accepted active-turn identity and typed runtime outcomes. It does not depend on receipt of
`turn.started`: cancellation during preparation or a saturated live queue can omit that event. The UI rejects
notifications for another selected session or active turn, including known old terminal events received while the next
submission awaits acknowledgement. Session-start questions remain valid for their selected session. Full attribution
of late events across adjacent accepted submissions remains limited because canonical terminal events do not carry
an input-submission identity.

Cancellation escalates when cooperation fails. Stop means stop: every delivered `turn/cancel` also kills foreground
exec sessions where the stop is observed, and a forced stop — the accompanying `exec/force-cancel` while a turn is
active, a repeat press with `force: true`, or the watchdog escalation — widens the teardown to every session,
including background ones a long-running task left behind. If the exact cancelled turn is still active five seconds
after `turn/cancel` — or immediately when a repeat press carries `force: true` — the service force-stops execution,
awaits bounded runtime shutdown, and rebuilds the session from durable history under the same session
id. The stopped turn emits one terminal `turn/status` `failed`
outcome carrying a `restarted` flag. A stop pauses the queue, as in the CLI: queued prompts are preserved and stay
visible until the user resumes the queue or submits another prompt. A slash command runs at once and keeps the pause. A
resumed queue dispatches once the replacement runtime is ready.
Submissions stay blocked while the escalation runs, and if termination cannot be confirmed the session stays blocked
until the service restarts instead of reporting a stop that never happened.

The separation between client commands, streamed events, and interaction responses follows the public shape of the
[pinned Codex app-server protocol](https://github.com/openai/codex/blob/89461ea6833832b0551ce24ee32205824d5c108d/codex-rs/app-server-protocol/src/protocol/common.rs).
This reference informs the protocol boundary only; the desktop UI and runtime integration are VT Code-specific.

A submission can end without starting a turn: a slash command such as `/status`, a prompt a hook refuses, or an image
the model cannot read. The runloop marks such a submission as settled once no dialog it opened is waiting for an answer.
The service then ends it with `turn/status` `completed` and `settled: true`. That status carries the printed `output`
(at most 64 KiB) and `restoreDraft` when the prompt was refused, so the client can show the result and give the draft
back. The queue continues with its next prompt.

`session/contextUsageChanged` reports `usedTokens` and `limitTokens` from the runtime's context manager.
`config/modelsChanged` tells the client to reread the model catalog after background discovery changes it. The service
starts from the models that the last discovery saved, which the CLI shares, and asks the servers again as soon as it
starts, so the first catalog is complete and nothing waits for a server.
`composer/resources` is answered beside the request loop, so the requests behind it do not wait for the disk.

## Shared core, separate shells

The CLI and the desktop app run the same implementation of every feature. A shell parses its own input and renders the
result; it decides nothing else. Before adding logic to `src/cli/desktop_server/` or `crates/codegen/vtcode-desktop/`,
look for the CLI's version, move it to a shared home if needed, and call it from both. Do not write a second version
with a comment saying that it matches the first.

| Behavior | Shared implementation |
| --- | --- |
| Turn execution, queue core, slash commands | `src/agent/runloop/unified/` |
| Provider, model and effort of a resumed session | `src/agent/resume_route.rs` |
| Model catalog and saved selection | `src/agent/runloop/model_picker/` |
| Compaction on a model switch | `src/agent/runloop/unified/model_switch_compaction/apply.rs` |
| API key targets, storage and `.env` cleanup | `src/agent/secret_store.rs` |
| Settings writes and the file they go to | `ConfigService` in `vtcode-core` |
| Workspace trust and its environment override | `src/startup/workspace_trust.rs` |
| WebMCP listener | `src/agent/runloop/unified/webmcp.rs` |
| MCP app resources | `vtcode-core/src/mcp/cli/resources.rs` |
| Slash command ranking, `@` mention text, prompt tokens | `search`, `at_pattern`, `prompt_tokens` in `vtcode-commons` |
| Tool titles, categories and spool reads | `tool_headlines`, `tool_intent` in `vtcode-commons` |
| Context percentage and token labels | `tokens` in `vtcode-commons` |
| Git branch label | `git_branch` in `vtcode-commons` |

The GUI crate must not depend on `vtcode-core`, so logic it needs lives in `vtcode-commons` or `vtcode-ui`.

These differences are intentional:

- Turn undo in the desktop is separate from the CLI's `/rewind`.
- The desktop force-stops a turn that ignores a cancel for five seconds.
- A desktop window loads sessions of its own workspace only.
- The desktop saves the selected mode as `default_primary_agent`.
- The settings page hides credential keys.
- An app update installs the version that was offered.
- WebMCP refuses a request while a turn is running.
- `VTCODE_TRUST_WORKSPACE=full-auto` counts as trust for the desktop service, and `deny` refuses a new grant. A saved
  trust record still applies, as in the CLI.
- The Codex app-server provider runs in the CLI only; the desktop reports that instead of using another loop.
- `[ui.notifications] enabled = false` silences both shells. Desktop notification settings can only narrow it further.

## Scope

The first desktop release is local and macOS-only. It has no embedded editor, terminal, remote service, automatic
updater, concurrent turns, GUI credential setup, or full parity with every TUI command.

### Desktop update policy

Settings → About checks for and installs updates in-app (`update/check` for a live channel-aware
check, `update/install` for a whole-bundle replace with streamed progress; protocol 1.34). Every release
ships a prebuilt
`vtcode-desktop-<version>-<macos-target>.zip` (+ `.sha256`) on GitHub Releases, built by `release.sh` Step 4 from
`scripts/package-desktop-macos.sh`: ad hoc signed with `FIRST-LAUNCH.txt` Gatekeeper guidance by default, or Developer
ID signed, notarized, and stapled when `VTCODE_MACOS_SIGNING_IDENTITY`/`VTCODE_MACOS_NOTARY_PROFILE` are configured (set
`RELEASE_REQUIRE_DESKTOP=false` to ship a CLI-only release). Homebrew cask users upgrade the whole bundle explicitly
with `brew upgrade --cask vinhnx/tap/vtcode-desktop`. The asset name matches no CLI updater selector, so it rides
the normal upload queue without affecting `vtcode update`, which still updates a standalone CLI executable rather than
the desktop bundle and its bundled helper as one unit. The main-branch macOS workflow additionally uploads a seven-day
CI artifact for development builds.

The in-app controls follow [GPUI Kit's update guidance](https://gpui-kit.com/docs/auto-update/) for release identity, artifact
verification, retryable checks, and recovery: the checksum is resolved from every published checksum file before the
archive downloads, verification stays fail-closed, and a second concurrent install is refused. A checksum fetched beside
an artifact does not authenticate its publisher. Ad hoc-signed builds (the default) need a one-time Gatekeeper approval
after an in-app replace, so the finished state names the approval step instead of only prompting a restart; Developer ID
signed, notarized, and stapled builds relaunch without it.

The shell layout and app-icon packaging are detailed in [Desktop shell and icons](desktop-shell-and-icons.md).

### Appearance and typography

Open Settings (`Cmd+,`) for theme previews and a Typography card. UI font size
ranges from 14–24 logical pixels (default 16); code size ranges from 11–24
(default 14). The accessible decrease/increase buttons apply immediately and
save to desktop preferences. Code size controls Markdown code blocks and gpui-kit diff typography.
Kit diff sizing also follows the UI scale. Transcript measurements refresh when typography changes. The
syntax-highlighted Rust sample in Appearance tracks the selected code font and
size, so changes can be previewed before closing Settings.

Enable **Separate light and dark modes** to save a theme and typography profile
for each appearance. Settings has Light and Dark controls for editing either profile.
Turning the option off keeps the active profile's typography as the shared setting.

| Setting                       | Behavior                                                                                              |
| ----------------------------- | ----------------------------------------------------------------------------------------------------- |
| UI font                       | Native system font by default (SF Pro on macOS); searchable installed-font selector                   |
| Code font                     | SF Mono when installed, otherwise the platform's resolved monospace default; independent selector     |
| UI font size                  | Base size for controls and conversation text                                                          |
| Code font size                | Monospace code surfaces; independent saved preference                                                 |
| Separate light and dark modes | Stores independent themes and typography for each appearance                                          |
| Reset appearance to defaults  | Restores the default theme (Noir), font families, sizes; preserves workspaces, sessions, pane widths  |

When no UI size is set, VT Code follows the macOS accessibility text setting
(System Settings → Accessibility → Display → Text): the base scales with the
system preference (clamped to the supported bounds) and re-applies at launch
and whenever typography settings change. Choosing a size in Appearance pins that override.

Existing preference files retain defaults for missing typography fields. Saved
sizes survive theme selection and are clamped to the supported bounds when loaded.
Font selections also survive theme switches and restarts. Missing saved fonts
fall back to the native UI or code default instead of being passed to the font
renderer. Font discovery is cached once per process; restart after installing
new fonts. The font picker reuses Kit's searchable command palette and returns
to Appearance on confirmation or cancellation. Default sizes are a base scale:
headings and secondary labels retain their relative hierarchy.

Type scale (all `rem`-based, so UI size changes preserve every step): the start
heading uses semibold `text_3xl` in both modes. `components.rs` owns the label ladder: page
titles are semibold `text_2xl`, panel/dialog headers semibold `text_lg`, section
and group headings semibold `text_base`, row/field labels semibold `text_sm`,
and eyebrows plus help text `text_xs` (semibold and regular). Body copy is
regular `text_sm`; call the helper for the role instead of repeating a size and
weight chain. Secondary copy uses `muted_text` (7:1 target), true captions use
`aa_muted` (5:1 floor), and both clear the WCAG AA 4.5:1 floor. Settings rows
stack title and description with `gap_1` air (no dividers) and separate rows by
the Kit `gap_4` rhythm. Transcript Markdown keeps 1.6x body leading with a 1rem paragraph gap; inline
code renders as a mono pill with explicit text and fill colors that hold AA on
both assistant canvas and user-bubble fills.
Settings keeps its title and navigation visible while the active page scrolls vertically;
its width and content are constrained to the available screen. In a narrow window the navigation stacks above the page,
and the Configuration groups become a strip above the rows. Shortcuts render with Kit `Kbd` badges in the default
read-only view; edit fields appear only after choosing Edit shortcuts.
Visual themes form two grouped horizontal Kit scrolling rows — Light, then Dark —
each with fixed-width previews, a scrollbar, and trackpad/mouse-wheel support;
one shared Previous/Next pair pages both rows for keyboard or pointer paging.
Their scrolling does not move the settings below them.
Separate theme profiles retain independent themes, font families, and sizes for
light and dark modes. macOS font smoothing is not controlled by this version of Desktop.

### Component composition and visual hierarchy

See the [complete component review](desktop-component-review.md) for the 79-page
catalog audit and adoption decisions. Conversation rows compose `Message`/`Bubble`,
composer files use `Attachment`, and `InputGroup` provides the shared composer frame.
Appearance uses dialog heading parts and `GroupBox`; theme previews are keyboard-accessible kit buttons.
Neutral kit hover colors are
distinct from VT Code's brand primary. Component surfaces preserve readable text.
The Workspace shell shares `workspace_surface` across the sidebar and conversation card, while
`thread_section_header` gives sidebar and browser groups the same label/count geometry; filtering, grouping, and
sorting live in one desktop-local projection so the lists and keyboard highlight cannot disagree.

| Interaction          | Behavior                                                                                                                                         |
| -------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| Thread overflow      | New/close actions reuse existing guarded session commands                                                                                        |
| Settings             | Full-width content route with scoped category navigation and explicit close                                                                      |
| Escape from Settings | Returns to previous focus without altering the composer draft                                                                                    |
| Welcome              | Brand mark, heading, and project chip above the composer; the chip opens the project picker                                                      |
| Zen empty state      | The same composer-aligned heading; the composer offers a picker when no workspace is set                                                         |

Navigation retains real kit buttons with left-aligned icon/title content and
keyboard/disabled behavior. Transcript virtualization and raw-copy behavior retain
the existing measured list and shared runtime projection.

### Changes

The side pane's **Changes** tab is a read-only review beside the conversation. A switch selects its source:

- **Agent edits** lists every edit recorded in the conversation, in order, grouped by file. An edit and a later edit
  that undoes it both stay listed. Committing, stashing, or restoring files does not change this list. It is the
  default once the conversation has edits. Edits made by shell commands are not recorded; use the working tree for them.
- **Working tree** compares files on disk with Git's HEAD, so it is empty after a commit.

Opening the tab does not capture the working tree automatically: choose an optional folder and whether to include
untracked text, then **Load changes**. **Refresh** (⌘R) sends a new `workspace/review` request. Responses must match the
pending request id and workspace; stale responses are ignored, and a failed refresh keeps the last successful snapshot
with a warning.

The service captures tracked staged and unstaged changes against HEAD (or an unborn branch's empty tree), with
optional untracked text previews. The client shows file count and +/− totals, a searchable file list, previous/next
file controls, unified/split layout, and Copy patch. F7/Shift+F7 moves between changed groups;
Option+F7/Option+Shift+F7 moves between files. These bindings are configurable. The Kit diff viewer owns its
virtualized viewport and scroll axes. If structured parsing is unavailable, the retained patch is shown as read-only
text; truncation and missing previews are called out rather than presented as complete.

Transcript file rows and a turn summary's **View changes** action open this same tab on the edits recorded by that
call or turn, and select the corresponding path. When no recorded patch covers the path, they fall back to a fresh
working-tree snapshot. The tab never stages, discards, applies, reverts, or commits changes, and snapshots never enter
the transcript. The working tree can also be compared with a branch, or replaced by what one commit changed. See the
[Git working-tree review guide](desktop-git-review.md) for capture rules, preview budgets, unborn-branch baselines,
and navigation.

### Restored changes and output

Reopening a session restores bounded file-change and tool/activity snapshots from the canonical `events.jsonl`
through the same transcript projection used during a live turn. Change cards, their recorded patches, and turn-file
summaries remain available after reopening. Historical lifecycle and approval events are not dispatched as live
runtime events, and archives without a canonical log still restore their messages.

The read-only query uses handle-bound filesystem access and rejects symlinked paths. It reads the final 4 MiB,
excludes incomplete edge records, keeps the latest snapshot per item, and returns at most 80 review items within a
200 KiB encoded budget and 80 activity items within a separate 64 KiB budget. Large output cannot displace saved
patches. These limits include encoded JSON escaping. Each category retains its newest contiguous suffix; an
oversized item stops that category rather than allowing an older patch or tool status to appear current. Incomplete
limits are reported as partial restored history. Malformed complete records or unsafe paths fail loading explicitly.
No desktop-specific history store is written.

Historical tool-output rows recover a bounded prefix when the reference resolves beneath the workspace's
`.vtcode/context/tool_outputs` directory. Session restore and explicit viewer paging read at most 32 KiB per page;
remaining pages load only when requested. UTF-8 boundaries are preserved, and every page reopens the spool with
handle-bound workspace checks. The output viewer's Previous/Next controls page through the loaded capture, while Close
or Escape restores focus to the trigger. A viewer opened on a running command follows it: a reader at the end stays at
the end, and one who scrolled or paged back stays put. It holds up to 1 MiB of what it followed, more than the
transcript row keeps. When the command ends with more output than was kept, **Load full output** reads the capture.
Restoring never starts a command, reopens an approval, or marks a turn running.

### Turn-level transcript

Each completed turn renders as one unit — user message, one collapsible work
log over that turn's assistant/tool rows (counts in the header, collapsed by
default, keyboard and screen-reader accessible), and the final response with
its completion time — with no dividers between messages. Grouping keys on
canonical turn identity, so it survives restore, and search reveals collapsed
groups before navigating. A restored turn that has no recorded `final_answer`
row (for example a plan-approval exit) is closed when the next user message
arrives and collapses around its newest assistant row, which stays visible as
the turn's summary. Failed, blocked, cancelled, and interrupted turns
keep their work visible with its status instead of grouping it as a success.
Turns that changed files add a file summary to the final response (first
three files, change bars with +/− counts on hover, partial marker, and a View changes action into the turn's recorded
edits); only completed, parseable, same-turn change-sets count.

### GPUI reference review (2026-10-25)

Reviewed Zed commit `347f171a3fd00a3b672382d78348b37bd969d17c`:
[accessibility](https://github.com/zed-industries/zed/blob/347f171a3fd00a3b672382d78348b37bd969d17c/crates/gpui/src/_accessibility.rs),
[ownership/data flow](https://github.com/zed-industries/zed/blob/347f171a3fd00a3b672382d78348b37bd969d17c/crates/gpui/src/_ownership_and_data_flow.rs),
and [examples](https://github.com/zed-industries/zed/tree/347f171a3fd00a3b672382d78348b37bd969d17c/crates/gpui/examples),
particularly `a11y.rs` and `popover.rs`. Applied stable roles/labels, retained entity/subscription ownership,
and anchored/deferred popovers using the APIs actually available through pinned GPUI Kit 0.9.0.
These are original VT Code integrations; no main-branch APIs or example implementation were copied.

Desktop `/config` opens a dedicated configuration page grouped by the shared CLI catalog. Choose a group under
Configuration to inspect effective values, search the whole catalog from the page's own field, and select User, Workspace,
or Project as the write target. Changes use the CLI validated writer and reload the service; documented reference-only
entries and omitted sensitive or oversized values are identified in the page.

An inline search filters every group, the group list carries match counts while searching, rows lead with the live
value, booleans toggle with a switch, and writer/omission/reset notes trail the list. `/config <group or path>`
deep-links into the page; runtime-owned sections (`reset`, `clear`, `checkup`, `doctor`, `memory`, `tasks`, `jobs`,
`log`, `subprocess`, `notify`) stay with the CLI. On wide viewports the groups rail sits beside the rows; on narrow
viewports it stacks above them.

Shared naming and compatibility rules: [agent modes and permissions](agent-mode-wording.md).

Question prompts use standard radio buttons for one answer and checkboxes for `multi_select: true`;
see [elicitation selection controls](elicitation-selection.md) for the shared Desktop/TUI contract.
