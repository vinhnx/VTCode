use std::path::PathBuf;

use super::skills_commands::SkillCommandAction;

/// Parse the arguments of `/skills`. A verb may carry leading dashes.
pub(crate) fn parse_skill_command(args: &str) -> Result<SkillCommandAction, String> {
    use SkillCommandAction as Action;

    let (verb, rest) = args.split_once(char::is_whitespace).unwrap_or((args, ""));
    let (verb, rest) = (verb.trim_start_matches('-'), rest.trim());
    let required = |what: &str| match rest {
        "" => Err(format!("{verb}: {what} required")),
        rest => Ok(rest.to_string()),
    };
    Ok(match verb {
        "" | "manager" | "interactive" => Action::Interactive,
        "list" | "l" => Action::List { query: None },
        "search" | "s" => Action::List { query: Some(required("query string")?) },
        "help" | "h" => Action::Help,
        "create" => {
            let (name, path) = rest.split_once("--path").unwrap_or((rest, ""));
            if name.trim().is_empty() {
                return Err("create: skill name required".to_string());
            }
            Action::Create {
                name: name.trim().to_string(),
                path: path.split_whitespace().next().map(PathBuf::from),
            }
        }
        "validate" => Action::Validate { name: required("skill name")? },
        "package" => Action::Package { name: required("skill name")? },
        "load" => Action::Load { name: required("skill name")? },
        "unload" => Action::Unload { name: required("skill name")? },
        "info" | "show" => Action::Info { name: required("skill name")? },
        "use" | "exec" => {
            let rest = required("skill name")?;
            let (name, input) = rest.split_once(' ').unwrap_or((&rest, ""));
            Action::Use { name: name.to_string(), input: input.to_string() }
        }
        "regenerate-index" | "regen" => Action::RegenerateIndex,
        "doctor" => Action::Doctor,
        _ => return Err(format!("unknown skills subcommand: {verb}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_verb_maps_to_its_action() {
        use SkillCommandAction as Action;
        let name = || "my-skill".to_string();
        for (args, expected) in [
            ("", Action::Interactive),
            ("manager", Action::Interactive),
            ("--interactive", Action::Interactive),
            ("list", Action::List { query: None }),
            ("-l", Action::List { query: None }),
            ("--search rust", Action::List { query: Some("rust".to_string()) }),
            ("-h", Action::Help),
            ("create my-skill", Action::Create { name: name(), path: None }),
            (
                "create my-skill --path /tmp/x",
                Action::Create { name: name(), path: Some(PathBuf::from("/tmp/x")) },
            ),
            ("validate my-skill", Action::Validate { name: name() }),
            ("package my-skill", Action::Package { name: name() }),
            ("load my-skill", Action::Load { name: name() }),
            ("unload my-skill", Action::Unload { name: name() }),
            ("show my-skill", Action::Info { name: name() }),
            ("use my-skill", Action::Use { name: name(), input: String::new() }),
            ("use my-skill hello world", Action::Use { name: name(), input: "hello world".to_string() }),
            ("regen", Action::RegenerateIndex),
            ("--doctor", Action::Doctor),
        ] {
            assert_eq!(parse_skill_command(args), Ok(expected), "{args}");
        }
    }

    #[test]
    fn missing_names_and_unknown_verbs_are_errors() {
        for args in [
            "search",
            "create",
            "create --path /tmp/x",
            "load",
            "use",
            "info",
            "frobnicate",
        ] {
            assert!(parse_skill_command(args).is_err(), "{args}");
        }
    }
}
