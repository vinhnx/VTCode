mod discovery;
mod expansion;
mod labels;
mod matching;
mod render;
mod types;

#[cfg(test)]
pub(crate) use discovery::discover_instruction_sources;
pub(crate) use expansion::read_instruction_bundle;
#[cfg(test)]
pub(crate) use labels::instruction_source_label;
pub use labels::{format_instruction_path, instruction_scope_label};
pub use matching::split_frontmatter;
pub(crate) use render::extract_instruction_highlights;
pub(crate) use render::render_instruction_markdown;
pub(crate) use types::InstructionBundle;
pub(crate) use types::InstructionDiscoveryOptions;
pub use types::{InstructionScope, InstructionSegment, InstructionSource, InstructionSourceKind};

const AGENTS_FILENAME: &str = "AGENTS.md";
const AGENTS_OVERRIDE_FILENAME: &str = "AGENTS.override.md";
const CLAUDE_FILENAME: &str = "CLAUDE.md";
const GLOBAL_CONFIG_DIRECTORY: &str = ".config/vtcode";
const RULES_DIRECTORY: &str = ".vtcode/rules";
const IMPORT_PROBE_NAME: &str = "__vtcode_instruction_probe__";

#[cfg(test)]
mod tests;
