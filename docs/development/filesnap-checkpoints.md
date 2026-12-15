# Checkpoints and combined rewind

## Rewind in the terminal

Checkpoints are saved automatically before new prompts. In the chat input, type `/rewind`, select a prompt with the
arrow keys, press Enter, and choose `Rewind & Run` to restore both files and conversation. Both workspace files and the
conversation return to before that prompt. `/redo` restores both to before the last rewind; repeated redo walks
successive rewinds. A new prompt clears redo. Esc cancels the selector. The action picker also offers conversation-only
and code-only restoration.

Wait for the agent to finish before restoring. If a restore is interrupted, run `/rewind` again before continuing.
`/rewind` auto-recovers a pending restore: it resumes the interrupted restore and fails closed when nothing is pending,
never touching the redo stack. Recovery is journaled before file writes; conversation changes follow successful file
restoration. New combined history starts with prompts captured by this build, not legacy file-only checkpoints.

Capture is bounded. Ignored, remote, or uncaptured files are not protected. Known local write/edit paths are declared
before mutation, including absent files; binary files are restored as bytes. Capture failures never block the tool call:
unresolvable paths are skipped with a warning and the edit still runs, so rewind may not restore that edit. On Unix,
literal output redirects in simple POSIX shell commands (including `printf > file`, `cat > file` with a here-document,
and `>> file`) also declare their targets before execution, relative to the tool's working directory. Absolute targets
are canonicalized (macOS `/var` vs `/private/var`, symlinked workspaces, nearest existing ancestor for not-yet-created
files) and anything still outside the workspace is skipped. Repeated writes preserve the first pre-image in the prompt.
Dynamic destinations, scripts that change directory, nested shell scripts, interpreter file writes and other opaque
shell/MCP writes still need pre-existing capture coverage. These commands do not call a model.

Checkpoints made before shell redirection tracking was added may lack absence records for shell-created files. They
cannot safely infer which files to delete; use a new prompt checkpoint to validate this behavior.

The interactive runtime captures the conversation prefix before the user prompt and records file pre-images after tool
argument normalization. If checkpointing fails because the session is busy or a rewind is pending recovery, the prompt
is not sent: the message is removed from history and restored into the input field so nothing is lost. Other
checkpoint failures warn and run the turn without a checkpoint for it, so that turn cannot be rewound. Native list
modals show only the current branch. Consumed or discarded redo records are retired and their storage reclaimed
instead of leaking. A per-session lease excludes concurrent turns/restores in the same session; other sessions in the
workspace proceed concurrently. Ignore rules are pinned across each combined restoration.

A turn-start checkpoint proceeds even when the workspace scan must skip a path it cannot snapshot: an untracked file
larger than the 16 MiB snapshot size limit, an unreadable file, or a socket/device. The exclusions (exact
count plus a sample of up to three paths with reasons) are recorded on the snapshot, and a warning names them
because /rewind of that turn may be incomplete. A symlink is named only when it is broken or resolves outside the
workspace: anything inside the workspace is captured under its real path or deliberately excluded by the scan
policy, and filesnap never stores the link entry itself, so warning about an internal link every turn would not
change what /rewind can restore. List unrelated paths in `.filesnapignore` (gitignore syntax, workspace root) to
keep captures clean. Restoring such a checkpoint warns again and the rewind picker marks its title with the skipped
count; redo needs no warning because its rescue capture fails closed. The selected-file checkpoints behind reverts
and the rescue capture itself still fail closed, naming the files they could not save.

Legacy CLI revert APIs retain their selected-file checkpoint semantics. New interactive checkpoints scan filesnap’s
three partitions. Existing V0/V1/V2 inline snapshots and V3 engine references remain readable through the legacy API.
Metadata and content use the configured checkpoint directory (default `.vtcode/checkpoints`); restoration refuses
symlink traversal, workspace escape, and overwriting checkpoint storage.
