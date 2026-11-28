use anyhow::{Result, bail};
use vtcode_core::cli::args::{Cli, Commands, ExecSubcommand};
use vtcode_core::utils::validation::validate_non_empty;

use super::SessionResumeMode;

fn validate_session_id_suffix(suffix: &str) -> Result<()> {
    validate_non_empty(suffix, "Custom session ID suffix")?;
    if suffix.len() > 64 {
        bail!("Custom session ID suffix too long (maximum 64 characters)");
    }
    if !suffix.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        bail!("Custom session ID suffix must contain only alphanumeric characters, dashes, or underscores");
    }
    Ok(())
}

pub(super) fn resolve_session_resume(args: &Cli) -> Result<(Option<String>, Option<SessionResumeMode>)> {
    let custom_session_id = args.session_id.clone();
    if let Some(ref suffix) = custom_session_id {
        validate_session_id_suffix(suffix)?;
    }

    let session_resume = if let Some(fork_id) = args.fork_session.as_ref() {
        Some(SessionResumeMode::Fork(fork_id.clone()))
    } else if let Some(value) = args.resume_session.as_ref() {
        if value == "__interactive__" {
            Some(SessionResumeMode::Interactive)
        } else if custom_session_id.is_some() {
            Some(SessionResumeMode::Fork(value.clone()))
        } else {
            Some(SessionResumeMode::Specific(value.clone()))
        }
    } else if args.continue_latest {
        if custom_session_id.is_some() {
            Some(SessionResumeMode::Fork("__latest__".to_string()))
        } else {
            Some(SessionResumeMode::Latest)
        }
    } else {
        None
    };

    Ok((custom_session_id, session_resume))
}

pub(super) fn validate_resume_all_usage(args: &Cli, session_resume: Option<&SessionResumeMode>) -> Result<()> {
    if args.all
        && session_resume.is_none()
        && !matches!(args.command, Some(Commands::Continue))
        && !matches!(args.command, Some(Commands::Exec { command: Some(ExecSubcommand::Resume(_)), .. }))
    {
        bail!("--all can only be used with resume, continue, fork-session, or exec resume");
    }

    if args.summarize {
        // The `continue` subcommand becomes a fork of the latest session when a
        // custom session id is supplied, so `--summarize` is valid there too.
        let is_continue_fork = matches!(args.command, Some(Commands::Continue)) && args.session_id.is_some();
        let is_fork_operation = matches!(session_resume, Some(SessionResumeMode::Fork(_)))
            || (args.session_id.is_some() && session_resume.is_some())
            || is_continue_fork;
        if !is_fork_operation {
            bail!("--summarize can only be used with forked session flows");
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    /// The OSC 7577 resume advertisement must round-trip through the real CLI:
    /// parse the exact argv we report, resolve it, and confirm it selects the
    /// same archived session. Catches flag renames, new conflicts, or resolver
    /// drift that would otherwise break terminal restores silently.
    #[test]
    fn advertised_resume_argv_parses_and_selects_the_session() {
        let workspace = tempfile::tempdir().expect("workspace");
        let identifier = "session-ws1-20260101T000000Z_000001-12345";
        let update =
            crate::agent::runloop::unified::program_resume::resume_update_for_identifier(identifier, workspace.path())
                .expect("fixture must be reportable");
        let vtcode_commons::program_resume::ProgramResumeUpdate::SetTarget { argv, .. } = update else {
            panic!("expected a resume target");
        };

        let args = Cli::try_parse_from(argv).expect("advertised argv must parse");
        // The workspace travels as the report's `cwd`; an absent `--workspace`
        // resolves to the directory the terminal runs the command in.
        assert_eq!(args.workspace, None);
        let (custom_session_id, session_resume) = resolve_session_resume(&args).expect("must resolve");
        assert_eq!(custom_session_id, None);
        assert!(matches!(&session_resume, Some(SessionResumeMode::Specific(id)) if id == identifier));
        validate_resume_all_usage(&args, session_resume.as_ref()).expect("must validate");
    }
}
