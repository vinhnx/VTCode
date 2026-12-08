//! Action-aware headlines for the subagent tool family.
//!
//! The canonical `agent` tool and its legacy aliases otherwise all render as
//! a bare "Agent", which hides whether a call delegated work, messaged a
//! running child, waited, or closed one. Completed rows use the past tense
//! and running rows the present tense of the same verb.

use super::*;

/// Most characters of a single target id shown in a headline.
const MAX_TARGET_CHARS: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AgentVerb {
    Delegate,
    StartBackground,
    Message,
    Wait,
    Resume,
    Close,
}

impl AgentVerb {
    pub(super) const fn past(self) -> &'static str {
        match self {
            Self::Delegate => "Delegated to",
            Self::StartBackground => "Started",
            Self::Message => "Messaged",
            Self::Wait => "Waited on",
            Self::Resume => "Resumed",
            Self::Close => "Closed",
        }
    }

    pub(super) const fn present(self) -> &'static str {
        match self {
            Self::Delegate => "Delegating to",
            Self::StartBackground => "Starting",
            Self::Message => "Messaging",
            Self::Wait => "Waiting on",
            Self::Resume => "Resuming",
            Self::Close => "Closing",
        }
    }
}

/// The verb and object of a subagent-family call, or `None` for other tools
/// and for an `agent` call whose action cannot be determined.
pub(super) fn agent_call(name: &str, args: &Value) -> Option<(AgentVerb, String)> {
    let verb = match explicit_action(name, args).as_deref() {
        Some("spawn") => AgentVerb::Delegate,
        Some("spawn_subprocess" | "spawn_background_subprocess") => AgentVerb::StartBackground,
        Some("send_input") => AgentVerb::Message,
        Some("wait") => AgentVerb::Wait,
        Some("resume" | "resume_agent") => AgentVerb::Resume,
        Some("close") => AgentVerb::Close,
        Some(_) => return None,
        None => inferred_verb(name, args)?,
    };
    let object = match verb {
        AgentVerb::Delegate => agent_type(args).unwrap_or_else(|| "a subagent".to_owned()),
        AgentVerb::StartBackground => match agent_type(args) {
            Some(agent) => format!("background {agent}"),
            None => "background subagent".to_owned(),
        },
        AgentVerb::Message => {
            let targets = targets_label(args);
            if args.get("interrupt").and_then(Value::as_bool) == Some(true) {
                format!("{targets} (interrupt)")
            } else {
                targets
            }
        }
        AgentVerb::Wait | AgentVerb::Resume | AgentVerb::Close => targets_label(args),
    };
    Some((verb, object))
}

/// The `action` argument, or the action a legacy alias name implies.
fn explicit_action(name: &str, args: &Value) -> Option<String> {
    if let Some(action) = args.get("action").and_then(Value::as_str) {
        return Some(action.trim().to_ascii_lowercase());
    }
    let implied = match name {
        tool_names::SPAWN_AGENT => "spawn",
        tool_names::SPAWN_BACKGROUND_SUBPROCESS => "spawn_subprocess",
        tool_names::SEND_INPUT => "send_input",
        tool_names::WAIT_AGENT => "wait",
        tool_names::RESUME_AGENT => "resume",
        tool_names::CLOSE_AGENT => "close",
        _ => return None,
    };
    Some(implied.to_owned())
}

/// Shape inference for an `agent` call without `action`, matching the
/// executor: a target plus a message sends input, targets alone wait, and a
/// task without a target spawns.
fn inferred_verb(name: &str, args: &Value) -> Option<AgentVerb> {
    if name != tool_names::AGENT {
        return None;
    }
    let has_target = args.get("id").is_some() || args.get("ids").is_some();
    let has_message = args.get("message").is_some() || args.get("items").is_some();
    match (has_target, has_message) {
        (true, true) => Some(AgentVerb::Message),
        (true, false) if args.get("ids").is_some() => Some(AgentVerb::Wait),
        (false, _) if has_message || args.get("task").is_some() => Some(AgentVerb::Delegate),
        _ => None,
    }
}

fn agent_type(args: &Value) -> Option<String> {
    lookup_string(args, "agent_type")
        .map(|agent| agent.trim().to_owned())
        .filter(|agent| !agent.is_empty())
        .map(|agent| truncate_middle(&agent, MAX_TARGET_CHARS))
}

/// `id` plus `ids`, deduplicated in order, phrased for a headline.
fn targets_label(args: &Value) -> String {
    let mut targets = Vec::<&str>::new();
    let single = args.get("id").and_then(Value::as_str).into_iter();
    let many = args
        .get("ids")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    for target in single.chain(many).map(str::trim).filter(|target| !target.is_empty()) {
        if !targets.contains(&target) {
            targets.push(target);
        }
    }
    match targets.as_slice() {
        [] => "subagent".to_owned(),
        [only] => truncate_middle(only, MAX_TARGET_CHARS),
        many => format!("{} agents", many.len()),
    }
}
