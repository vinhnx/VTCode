# Elicitation selection controls

`request_user_input` questions accept optional `multi_select: true`. Desktop displays standard checkboxes and
the terminal displays `[ ]` / `[x]`. Omit the flag for single-answer radio buttons.

Multi-select starts unchecked. Choose at least one option or enter a custom note; a note can accompany checked
options. Moving between questions preserves selections and notes. The response retains `selected` (original
option labels in displayed order) and optional `other` text.

## Quick reference

- Desktop: click a checkbox, or Tab to it and press Space to toggle it; use Next or Submit to commit.
- Terminal: arrows move focus, Space toggles, Enter continues, typing or Tab opens notes, Escape cancels.
- Single-select: selecting another radio option replaces the previous answer.
- Queued composer input does not answer an open picker: it dispatches after the current turn, which the picker
  blocks. The wizard surfaces the queued text in its instruction lines (`↳ queued: …`) — typing in the picker is
  how to answer now. Composer submit shortcuts (`Ctrl+M`/`Ctrl+L`/`Ctrl+O`, `Alt+S`) are consumed while a wizard
  owns input instead of being deferred invisibly.
- Free-form presentation (`freeform_label`/`placeholder`/`default`, `mask_input`) rides the desktop protocol's
  `InteractionStep`; the desktop textarea cannot mask (gpui-base single-line only), so masked steps stay plain
  there — the fields are carried for clients that can render them.
