use anyhow::{Context, Result};
use regex::Regex;

use super::engine::LifecycleHookCommandPreview;
use crate::config::{HookGroupConfig, LifecycleHooksConfig};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HookEvent {
    SessionStart,
    SessionEnd,
    SubagentStart,
    SubagentStop,
    UserPromptSubmit,
    PreToolUse,
    PostToolUse,
    PermissionRequest,
    PreCompact,
    Stop,
    Notification,
}

impl HookEvent {
    /// Name used in hook payloads, the hook environment and messages.
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::SessionStart => "SessionStart",
            Self::SessionEnd => "SessionEnd",
            Self::SubagentStart => "SubagentStart",
            Self::SubagentStop => "SubagentStop",
            Self::UserPromptSubmit => "UserPromptSubmit",
            Self::PreToolUse => "PreToolUse",
            Self::PostToolUse => "PostToolUse",
            Self::PermissionRequest => "PermissionRequest",
            Self::PreCompact => "PreCompact",
            Self::Stop => "Stop",
            Self::Notification => "Notification",
        }
    }

    /// Exit code 2 refuses the prompt, tool call or stop, with stderr as the reason.
    pub(super) fn exit_two_refuses(self) -> bool {
        matches!(self, Self::UserPromptSubmit | Self::PreToolUse | Self::PostToolUse | Self::Stop)
    }

    /// Plain stdout is context for the model instead of a message for the user.
    pub(super) fn stdout_is_context(self) -> bool {
        matches!(self, Self::SessionStart | Self::UserPromptSubmit)
    }
}

/// One configured command, in the order the engine runs it.
pub(super) struct CompiledHook {
    pub(super) event: HookEvent,
    /// `None` matches every subject.
    matcher: Option<Regex>,
    pub(super) preview: LifecycleHookCommandPreview,
}

impl CompiledHook {
    pub(super) fn matches(&self, event: HookEvent, subject: &str) -> bool {
        self.event == event && self.matcher.as_ref().is_none_or(|regex| regex.is_match(subject))
    }
}

pub(super) fn compile_hooks(config: &LifecycleHooksConfig) -> Result<Vec<CompiledHook>> {
    let events: [(HookEvent, &'static str, &[HookGroupConfig]); 13] = [
        (HookEvent::SessionStart, "session_start", &config.session_start),
        (HookEvent::SessionEnd, "session_end", &config.session_end),
        (HookEvent::SubagentStart, "subagent_start", &config.subagent_start),
        (HookEvent::SubagentStop, "subagent_stop", &config.subagent_stop),
        (HookEvent::UserPromptSubmit, "user_prompt_submit", &config.user_prompt_submit),
        (HookEvent::PreToolUse, "pre_tool_use", &config.pre_tool_use),
        (HookEvent::PostToolUse, "post_tool_use", &config.post_tool_use),
        (HookEvent::PermissionRequest, "permission_request", &config.permission_request),
        (HookEvent::PreCompact, "pre_compact", &config.pre_compact),
        (HookEvent::Stop, "stop", &config.stop),
        // Deprecated aliases of `stop`.
        (HookEvent::Stop, "stop", &config.task_completion),
        (HookEvent::Stop, "stop", &config.task_completed),
        (HookEvent::Notification, "notification", &config.notification),
    ];

    let mut compiled = Vec::new();
    for (event, key, groups) in events {
        for group in groups {
            let matcher = compile_matcher(group.matcher.as_deref())?;
            compiled.extend(group.hooks.iter().map(|hook| CompiledHook {
                event,
                matcher: matcher.clone(),
                preview: LifecycleHookCommandPreview {
                    event: key,
                    matcher: group.matcher.clone(),
                    command: hook.command.clone(),
                    timeout_seconds: hook.timeout_seconds,
                },
            }));
        }
    }
    Ok(compiled)
}

fn compile_matcher(pattern: Option<&str>) -> Result<Option<Regex>> {
    match pattern.map(str::trim) {
        None | Some("" | "*") => Ok(None),
        Some(trimmed) => Regex::new(&format!("^(?:{trimmed})$"))
            .map(Some)
            .with_context(|| format!("invalid lifecycle hook matcher: {trimmed}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::HookCommandConfig;

    fn group(command: &str) -> Vec<HookGroupConfig> {
        vec![HookGroupConfig {
            matcher: None,
            hooks: vec![HookCommandConfig { command: command.into(), ..Default::default() }],
        }]
    }

    #[test]
    fn deprecated_task_events_run_as_stop_hooks() {
        let hooks = compile_hooks(&LifecycleHooksConfig {
            stop: group("first"),
            task_completion: group("second"),
            task_completed: group("third"),
            ..Default::default()
        })
        .unwrap();
        assert!(hooks.iter().all(|hook| hook.event == HookEvent::Stop));
        let commands: Vec<_> = hooks.iter().map(|hook| hook.preview.command.as_str()).collect();
        assert_eq!(commands, ["first", "second", "third"]);
    }
}
