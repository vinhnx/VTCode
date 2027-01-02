use std::path::PathBuf;

use super::plugin_commands::PluginCommandAction;

/// Parse the arguments of `/plugin`. A verb may carry leading dashes.
pub(crate) fn parse_plugin_command(args: &str) -> Result<PluginCommandAction, String> {
    use PluginCommandAction as Action;

    let words: Vec<&str> = args.split_whitespace().collect();
    let (verb, rest) = words.split_first().unwrap_or((&"", &[]));
    let verb = verb.trim_start_matches('-');
    Ok(match (verb, rest) {
        ("" | "manager" | "interactive", []) => Action::Interactive,
        ("list" | "l", []) => Action::List,
        ("help" | "h", []) => Action::Help,
        ("refresh", []) => Action::Refresh,
        ("info" | "show", [name]) => Action::Info { name: name.to_string() },
        ("remove" | "rm", [name]) => Action::Remove { name: name.to_string() },
        // A path may contain spaces.
        ("validate", [_, ..]) => Action::Validate { path: PathBuf::from(rest.join(" ")) },
        ("add", [source]) => Action::Add { source: source.to_string(), name: None },
        ("add", [source, "--name" | "-n", name]) => Action::Add {
            source: source.to_string(),
            name: Some(name.to_string()),
        },
        ("add", _) => return Err("add: expected <git URL or local path> [--name <id>]".to_string()),
        ("info" | "show" | "remove" | "rm" | "validate", _) => {
            return Err(format!("{verb}: one plugin name or path required"));
        }
        _ => return Err(format!("unknown plugin subcommand: {args}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_verb_maps_to_its_action() {
        use PluginCommandAction as Action;
        let name = || "my-plugin".to_string();
        let source = || "https://github.com/example/my-plugin.git".to_string();
        for (args, expected) in [
            ("", Action::Interactive),
            ("manager", Action::Interactive),
            ("--interactive", Action::Interactive),
            ("list", Action::List),
            ("-l", Action::List),
            ("--help", Action::Help),
            ("refresh", Action::Refresh),
            ("info my-plugin", Action::Info { name: name() }),
            ("--show my-plugin", Action::Info { name: name() }),
            ("rm my-plugin", Action::Remove { name: name() }),
            ("validate ./my-plugin", Action::Validate { path: PathBuf::from("./my-plugin") }),
            ("validate ./my plugin", Action::Validate { path: PathBuf::from("./my plugin") }),
            ("add https://github.com/example/my-plugin.git", Action::Add { source: source(), name: None }),
            (
                "add https://github.com/example/my-plugin.git --name my-plugin",
                Action::Add { source: source(), name: Some(name()) },
            ),
        ] {
            assert_eq!(parse_plugin_command(args), Ok(expected), "{args}");
        }
    }

    #[test]
    fn incomplete_and_unknown_commands_are_errors() {
        for args in [
            "info",
            "add",
            "add src --name",
            "add src extra",
            "remove",
            "validate",
            "frobnicate",
        ] {
            assert!(parse_plugin_command(args).is_err(), "{args}");
        }
    }
}
