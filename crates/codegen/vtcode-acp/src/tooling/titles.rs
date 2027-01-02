use serde_json::Value;

use super::catalog::{SupportedTool, ToolDescriptor};
use super::schemas::{
    TOOL_LIST_FILES_CONTENT_PATTERN_ARG, TOOL_LIST_FILES_NAME_PATTERN_ARG, TOOL_LIST_FILES_PATH_ARG,
    TOOL_READ_FILE_PATH_ARG, TOOL_READ_FILE_URI_ARG,
};
use vtcode_commons::formatting::truncate_middle;
use vtcode_core::tools::registry::labels::tool_action_label;

pub(super) fn render_title(descriptor: ToolDescriptor, function_name: &str, args: &Value) -> String {
    let ToolDescriptor::Acp(tool) = descriptor else {
        return tool_action_label(function_name, args).to_string();
    };
    let arg = |name: &str| args.get(name).and_then(Value::as_str).filter(|value| !value.is_empty());
    let title = match tool {
        SupportedTool::ReadFile => arg(TOOL_READ_FILE_PATH_ARG)
            .or_else(|| arg(TOOL_READ_FILE_URI_ARG))
            .map(|target| format!("Read file {}", truncate_middle(target, 80))),
        SupportedTool::ListFiles => arg(TOOL_LIST_FILES_PATH_ARG)
            .map(|path| match path {
                "." => "List files in workspace root".to_string(),
                _ => format!("List files in {}", truncate_middle(path, 60)),
            })
            .or_else(|| {
                arg(TOOL_LIST_FILES_NAME_PATTERN_ARG)
                    .map(|pattern| format!("Find files named {}", truncate_middle(pattern, 40)))
            })
            .or_else(|| {
                arg(TOOL_LIST_FILES_CONTENT_PATTERN_ARG)
                    .map(|pattern| format!("Search files for {}", truncate_middle(pattern, 40)))
            }),
    };
    title.unwrap_or_else(|| tool.default_title().to_string())
}
