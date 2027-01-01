use std::borrow::Cow;
use std::path::Path;

use anyhow::{Context, Result};
use vtcode_core::prompts::{expand_prompt_template, find_prompt_template};
use vtcode_core::skills::{CommandSkillSpec, find_command_skill_by_slash_name};
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};

use super::models::SlashCommandOutcome;
use super::parse::{parse_command, split_verb};

/// What a parser says instead of an outcome. The dispatcher prints it, so no
/// parser writes to the terminal.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Reply {
    /// The arguments do not fit: show the usage line from the command catalog.
    Usage,
    /// The arguments are wrong for this reason: show it above the usage line.
    Error(String),
    /// The command only asked for this text.
    Info(Cow<'static, str>),
}

impl From<String> for Reply {
    fn from(reason: String) -> Self {
        Self::Error(reason)
    }
}

impl Reply {
    fn print(&self, usage: &str, renderer: &mut AnsiRenderer) -> Result<()> {
        match self {
            Self::Usage => renderer.line(MessageStyle::Error, &format!("Usage: {usage}")),
            Self::Error(reason) => {
                renderer.line(MessageStyle::Error, reason)?;
                renderer.line(MessageStyle::Info, &format!("Usage: {usage}"))
            }
            Self::Info(text) => print_info(text, renderer),
        }
    }
}

pub(super) fn print_info(text: &str, renderer: &mut AnsiRenderer) -> Result<()> {
    for line in text.lines() {
        renderer.line(MessageStyle::Info, line)?;
    }
    Ok(())
}

/// Parse the text after the `/` of a slash command.
pub(crate) async fn handle_slash_command(
    input: &str,
    renderer: &mut AnsiRenderer,
    workspace: &Path,
) -> Result<SlashCommandOutcome> {
    let input = input.trim();
    if input.is_empty() {
        return Ok(SlashCommandOutcome::Handled);
    }
    let (name, args) = split_verb(input);

    if let Some(spec) = find_command_skill_by_slash_name(&name) {
        return run_parser(spec, &name, args, renderer);
    }
    let Some(template) = find_prompt_template(workspace, &name).await else {
        return Ok(SlashCommandOutcome::SubmitPrompt { prompt: format!("/{input}") });
    };
    match shell_words::split(args) {
        Ok(args) => Ok(SlashCommandOutcome::ReplaceInput {
            content: expand_prompt_template(&template.body, &args),
        }),
        Err(error) => {
            renderer.line(MessageStyle::Error, &format!("Failed to parse template arguments: {error}"))?;
            Ok(SlashCommandOutcome::Handled)
        }
    }
}

/// Parse a built-in command that a command skill names.
pub(crate) fn parse_command_skill(name: &str, args: &str, renderer: &mut AnsiRenderer) -> Result<SlashCommandOutcome> {
    let name = name.trim();
    let spec = find_command_skill_by_slash_name(name).with_context(|| format!("unknown command skill '{name}'"))?;
    run_parser(spec, name, args.trim(), renderer)
}

fn run_parser(
    spec: &CommandSkillSpec,
    name: &str,
    args: &str,
    renderer: &mut AnsiRenderer,
) -> Result<SlashCommandOutcome> {
    parse_command(spec.slash_name, name, args, renderer.supports_inline_ui()).or_else(|reply| {
        reply.print(spec.usage, renderer)?;
        Ok(SlashCommandOutcome::Handled)
    })
}
