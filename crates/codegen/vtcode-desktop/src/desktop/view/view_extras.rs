//! Test launch-intercept records and small view helpers extracted from `view.rs`.

use super::*;

pub(in crate::desktop) fn send_request(commands: &mpsc::Sender<BackendCommand>, method: &str, params: Value) -> bool {
    commands
        .try_send(BackendCommand::Request { method: method.to_string(), params })
        .is_ok()
}

pub(in crate::desktop) fn valid_slash_command_catalog(commands: &[protocol::SlashCommandInfo]) -> bool {
    let valid_name = |name: &String| {
        !name.is_empty()
            && name.len() <= 80
            && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
    };
    commands.len() <= 256
        && commands.iter().all(|command| {
            valid_name(&command.name)
                && command.aliases.len() <= 32
                && command.aliases.iter().all(valid_name)
                && command.description.chars().count() <= 1_000
                && !command.description.chars().any(char::is_control)
        })
}

pub(in crate::desktop) fn workspace_picker_options() -> PathPromptOptions {
    PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some(rust_i18n::t!(i18n::WORKSPACE_CHOOSE).to_string().into()),
    }
}
