mod catalog;
mod schemas;
mod titles;

pub(crate) use catalog::AcpToolRegistry;
pub(crate) use catalog::SupportedTool;
pub(crate) use catalog::ToolDescriptor;
pub(crate) use schemas::TOOL_LIST_FILES_ITEMS_KEY;
pub(crate) use schemas::TOOL_LIST_FILES_MESSAGE_KEY;
pub(crate) use schemas::TOOL_LIST_FILES_PATH_ARG;
pub(crate) use schemas::TOOL_LIST_FILES_RESULT_KEY;
pub(crate) use schemas::TOOL_LIST_FILES_SUMMARY_MAX_ITEMS;
pub(crate) use schemas::TOOL_LIST_FILES_URI_ARG;
pub(crate) use schemas::TOOL_READ_FILE_LIMIT_ARG;
pub(crate) use schemas::TOOL_READ_FILE_LINE_ARG;
pub(crate) use schemas::TOOL_READ_FILE_PATH_ARG;
pub(crate) use schemas::TOOL_READ_FILE_URI_ARG;

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;
    use vtcode_core::config::constants::tools;
    use vtcode_core::llm::provider::ToolDefinition;

    use super::{AcpToolRegistry, SupportedTool, ToolDescriptor};

    fn local_definition(name: &str) -> ToolDefinition {
        ToolDefinition::function(name.to_string(), format!("{name} description"), json!({"type": "object"}))
    }

    #[test]
    fn definitions_for_preserve_core_local_tool_order() {
        let local_definitions = vec![
            local_definition(tools::EXEC_COMMAND),
            local_definition(tools::WRITE_STDIN),
            local_definition(tools::APPLY_PATCH),
            local_definition(tools::CODE_SEARCH),
        ];
        let registry = AcpToolRegistry::new(Path::new("/tmp/workspace"), true, true, local_definitions);

        let definitions = registry.definitions_for(&[SupportedTool::ReadFile], true);
        let names = definitions
            .into_iter()
            .map(|definition| definition.function_name().to_string())
            .collect::<Vec<_>>();

        assert_eq!(
            names,
            vec![
                tools::READ_FILE.to_string(),
                tools::EXEC_COMMAND.to_string(),
                tools::WRITE_STDIN.to_string(),
                tools::APPLY_PATCH.to_string(),
                tools::CODE_SEARCH.to_string(),
            ]
        );
    }

    #[test]
    fn lookup_checks_native_map_before_local_membership() {
        let registry =
            AcpToolRegistry::new(Path::new("/tmp/workspace"), true, false, vec![local_definition(tools::CODE_SEARCH)]);

        assert_eq!(registry.lookup(tools::READ_FILE), Some(ToolDescriptor::Acp(SupportedTool::ReadFile)));
        assert_eq!(registry.lookup(tools::CODE_SEARCH), Some(ToolDescriptor::Local));
        assert_eq!(registry.lookup("unknown_tool"), None);
    }
}
