# VT Code Desktop

The macOS desktop workspace is a GPUI Kit client for the local `vtcode desktop-server` process. It is intentionally
non-publishable and excluded from default Cargo builds. See [desktop development](../../../docs/development/desktop-workspace.md)
for protocol, packaging, and local build instructions.

The first local app bundle targets macOS 15 and is ad hoc signed. It is not a Developer ID or notarized distribution.

## Conversation activity and output

Consecutive tool calls within a known turn appear as one expandable activity summary between assistant messages.
Different known turns have separate summaries; unidentified rows cannot bridge conflicting known turns. The summary
says what happened in one sentence ("Edited 2 files, ran a command, 1 failed") and counts each file once. Work in
progress leads it ("Running a command, edited 2 files"). `Tests failed` appears when the latest test command failed.
Assistant commentary always breaks a group. Expand the summary to see compact action rows titled by outcome ("Read
Cargo.toml", "cargo check"), then activate a row to show its output. Long action titles truncate visually and remain
available in tooltips and accessible names. Command/tool output uses the configured code font, with structured event
details as a fallback when plain output is unavailable. Streaming updates retain group and detail expansion.
Collapsing activity pauses automatic tail following, so inspecting earlier work does not pull the conversation away.
Original events and inspector history remain unchanged; this is a presentation grouping over the measured transcript
rows. A completed turn's collapsed work header reads like `Edited 12 files, ran 10 commands · 4m 12s` with green
`+added` and red `−deleted` line counts, followed by a **View changes** action into the side pane's Changes tab.
Counts are omitted when the turn's diff is partial and duration is omitted when the session has no start stamp;
failures stay visible on the expanded rows and in the Activity tab.

Expanded command rows and the Output inspector offer **Open output viewer**, a larger read-only, selectable surface.
Previous and Next navigate bounded pages; completed live spools and restored captures load further pages on demand.
The viewer reports unavailable or incomplete captures and labels running output as a snapshot. Escape closes it
and returns focus to the opener. Loaded pages are retained in memory; restored pages can remain until the session
closes. Exceptionally large metadata-bearing captures may require additional background processing.
If the service disconnects during a page request, the viewer keeps the loaded output and offers a retry after reconnection.
