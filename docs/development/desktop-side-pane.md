# Desktop side pane

Part of the [VT Code Desktop Workspace](desktop-workspace.md).

The side pane docks secondary work beside a conversation that stays mounted. With no tab open it lists its nine
destinations, each with what is already known about it (`2 running`, `+120 −14`); unknown values are left out rather
than shown as zero. Each tab opens at most once, and each file can have a tab of its own. Width, visibility, and open
tabs persist in `desktop/preferences.json`. Drag the pane's edge, or focus it and use the arrow keys, to resize.
Maximize gives the pane the whole content area. When the window is too narrow for both, the pane takes the content area
instead of squeezing the conversation. A request that arrives while the pane covers the conversation shows a notice in
the pane; **Show request** or `Escape` brings the conversation back without answering it. The pane is not modal, and
hiding it returns focus to the composer.

An empty thread opens the pane by itself where it fits beside the conversation. A pane that opened by itself never
covers the conversation, is not remembered as your choice, and closes when you open a thread that has messages. In a
window too narrow for the destination list, the toggle opens Overview.

A pane that covers the conversation also gives way to anything that appears there: a notification you click, a search
result, a thread you open, or a composer menu. Closing Settings, the thread browser, or a dialog leaves it as it was.

A control in the conversation that opens something here shows as selected while the pane shows it. Right-click a tab, or
press the menu key on the tab strip, to close it, the others, those to its right, or all of them, and to move it.
Closing several tabs asks first when that would end a program running in Terminal.

- **Overview** shows the workspace, branch, sandbox, trust, context use, plan progress, and change totals the window
  already holds.
- **Activity** lists commands and agents: running ones first, then up to 100 finished ones in a section that folds. A
  row expands to its command and the end of its output. A command that needs your approval reads **Waiting** and
  counts no time until you allow it. Background work is timed from the start the service reports; other durations are
  what this window observed, so restored entries show none. Each running command and agent has its own stop button,
  which ends that one after a confirmation and leaves the turn and all other work running. The agent is told that you
  stopped the command. **Stop commands** in the header does the same for every foreground command. **Clear** takes
  finished work off this list and leaves the conversation as it is. A background agent that another session of the
  workspace started is listed here too, but only that session can stop it. An agent with a transcript opens in the
  same tab, with its prompt, its messages, and a box to send it more; `Escape` goes back to the list. A message that
  is not delivered stays in the box, and is reported in the list when you have left that agent. A command launched in
  the background can read as completed until its first progress report, because its launching tool call has completed.
  One that ends or is stopped during a turn reads as ended here at once; its row in the conversation follows when the
  turn ends.
- **Changes** shows the [agent's recorded edits or the working tree](desktop-workspace.md#changes).
- **Plan** shows the plan waiting for approval, or the newest one in the conversation, and says when it was not updated
  since your last message.
- **Goal** shows the thread's goal: its state, the whole objective, time, tokens, and continuation turns, with the same
  Pause, Resume, and Clear as the goal row above the composer.
- **Tasks** shows the agent's checklist as a tree, with the count of completed tasks. Long tasks wrap.
- **Files** shows the workspace tree with a filter. A file opens in a tab of its own: selecting another file reuses that
  tab until you choose **Keep open**. The viewer is read-only, with a breadcrumb, a preview for Markdown, and word wrap.
  Links to workspace files in messages and plans open here. Rename, move to Trash,
  mention in the composer, and open in the default app are available from the keyboard. Scans stop at 5,000 entries and
  12 levels. The listing and an open file are read again after each turn and on Refresh. Paths that leave the workspace,
  including through symlinks, are refused.
- **Terminal** is your own login shell; see the [terminal guide](desktop-terminal.md).
- **Browser** shows a live web page that you and the agent can share; see the [browser guide](desktop-browser.md).

A new approval request takes focus only when you are not working in the pane, because digit keys answer approvals.
