# Git Command Execution Policy

Git runs through `exec_command` like any other program. Three checks decide what happens to a git command.

## Destructive modes are blocked

`classify_git_subcommand` in `crates/codegen/vtcode-safety/src/command_safety/dangerous_commands/mod.rs` rejects these
before they start and names a safer alternative where one exists:

- `git reset` with `--hard`, `--merge`, or `--keep`
- `git rm` without `--cached`
- forced branch deletion: `git branch -D`, `--delete --force`, and stacked forms such as `-df`
- `git push` that force-updates or deletes remote refs
- `git clean` with `--force`

Recoverable forms (`git reset --soft`, `git rm --cached`, `git branch -d`) pass this check. Other history rewrites, such
as `git rebase`, are not blocked here; they go through the two checks below.

## The command rules apply

The `[commands]` section of `vtcode.toml` holds allow and deny rules (`allow_list`, `allow_glob`, `allow_regex`,
`deny_list`, `deny_glob`, `deny_regex`). Deny rules win. Every command of a pipeline or `&&` chain is checked on its own.
If any allow rule is configured, a command that matches none of them is refused.

## Approval depends on whether the command only reads

`crates/codegen/vtcode-core/src/tools/tool_intent/readonly/` decides whether a command is read-only. Plan mode admits only
read-only commands. Listing forms such as `git status`, `git log`, `git diff`, `git stash list`, and bare `git branch` are
read-only. `git stash`, `git tag <name>`, and `git remote add` are not.

See the [command security model](../development/command_security_model.md) for the shell parsing rules.
