# Git Working-Tree Review

Part of the [VT Code Desktop Workspace](desktop-workspace.md).

This guide covers the **Working tree** source of the Changes tab. The tab's other source, **Agent edits**, shows the
patches recorded in the conversation and needs no Git capture; see [Changes](desktop-workspace.md#changes).

Open **Changes** in the side pane (`Cmd-Shift-G`) and select **Working tree**. Leave **Folder** empty
for the selected workspace or enter a relative directory, then choose **Load changes**.
No Git capture starts merely by opening the tab. After the first capture the folder and
untracked options fold away; the options button shows them again. Folder resolution reuses the
shared workspace path resolver; missing folders, files, and paths escaping the
workspace (including symlink escapes) are rejected.

**Compare** chooses what the snapshot shows: uncommitted changes (the default), everything since the current work left a
branch, or what one commit changed. A branch is compared from its merge base to the files on disk; a commit is compared
with its first parent, or with the empty tree when it has none. Branches must match a listed local branch exactly and
commits must be full object ids. Both are resolved to object ids before any diff runs, so text from the client never
reaches Git as a revision or an option. **Hide whitespace changes** is in **Diff options**.

The snapshot combines tracked staged and unstaged changes against HEAD within
that directory. Untracked files are excluded by default; enable **Include untracked
text files**, then Load changes or Refresh to capture them. Git ignore rules still
apply. The snapshot remains separate from historical
agent-attributed session patches. It never stages, discards, applies, or commits
changes. The shared core Git reader disables external diff/textconv, clean/process
filters, and filesystem-monitor hooks, disables optional index refresh writes,
redacts secrets, and enforces a two-second
timeout. Explanation snapshots retain their existing 8 KiB limit; desktop review
uses a separate 200 KiB bound.

Untracked previews use the shared no-follow file reader and diff formatter, with
at most 80 files and 64 KiB per file. Symlinks, hard links, non-regular files,
binary/non-UTF-8 content, unsupported filenames, and files exceeding the remaining
preview budget are omitted and counted in the capture note. Any omission marks
the preview incomplete. An oversized or failed Git listing makes the capture
unavailable. Empty new files retain their added-file header. Untracked review
never stages files or changes the index. Explanation snapshots stay tracked-only.

Before the first commit, a valid unborn branch is compared with Git's empty tree
in the repository's native object format (SHA-1 or SHA-256). The capture note
identifies that baseline. The reader computes the empty-tree ID without writing
objects, creating an index, or making a commit. A corrupt branch reference,
unresolvable detached HEAD, or invalid repository remains unavailable rather than
being treated as an empty history. Existing committed and detached branches use
their resolved HEAD tree.

GPUI Kit renders complete supported patches in unified or split mode with soft
wrapping. **Previous file** and **Next file** jump to file headers and wrap at the
ends; the navigation row shows the selected path and its position. Refresh keeps
that path when it remains in the patch, even if files reorder, and otherwise
selects the first remaining file. Navigation is disabled for a single-file patch
and unavailable for raw or truncated previews.
When a capture passes the size limit, **Large diff** says how many files are not fully shown. They stay in the file list
with their totals, and **Load all** reads one of them on its own. If Git cannot count the files within the time limit,
the captured part is shown without that list.
Choose the current path to search all captured files without closing the review;
Escape first clears a non-empty query, then closes the picker and returns to the
same review snapshot.
**Copy preview** copies the captured redacted text. A truncated or
unsupported patch is shown as raw text with an explicit notice rather than as a
complete structured diff. Clean tracked state is distinct from invalid or
unavailable Git state. Use Refresh after edits; captures are snapshots, not a filesystem watcher.
When an agent turn ends after a capture, the tab says that files may have changed, and the totals shown in Overview and
the pane's list disappear until the next refresh. Opening a file from a transcript
card shows its recorded edit; when none was recorded, the card opens this source and refreshes such a capture first.

The tab is not modal: the conversation stays usable, and maximizing the pane gives the
diff the full width. Refresh retains the display mode. Request and workspace identities reject late
captures after refresh or workspace changes. Service failures unblock
retry. Captured Git changes never enter the agent transcript or session history.
