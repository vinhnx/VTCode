use super::*;

#[test]
fn fresh_runtime_tool_guidance_preserves_existing_matching_headings() {
    use crate::llm::providers::OpenAIProvider;

    let base = "User base\n## Active Tools\nUser tool instructions.\n\n## Other\nKeep this.\n";
    let snapshot = SessionToolCatalogSnapshot::new(
        7,
        9,
        false,
        true,
        Some(std::sync::Arc::new(vec![ToolDefinition::function(
            TOOL_EXEC_COMMAND.to_owned(),
            "Shell".to_owned(),
            serde_json::json!({"type": "object"}),
        )])),
        false,
    );
    let provider = OpenAIProvider::new("offline-fixture".into());
    for budget in [1, 100_000] {
        let mut config = crate::config::VTCodeConfig::default();
        config.agent.max_system_prompt_tokens = budget;
        config.context.max_context_tokens = 128_000;
        let mut prompt = base.to_owned();
        append_fresh_runtime_tool_prompt_sections_for_model(
            &mut prompt,
            &snapshot,
            true,
            ResolvedShellPromptProfile::UnixLike,
            &provider,
            crate::config::constants::models::openai::DEFAULT_MODEL,
            Some(&config),
        );
        assert!(prompt.starts_with(base), "workspace prefix changed for budget {budget}");
        assert_eq!(prompt.matches("## Active Tools").count(), 2);
        assert!(prompt.contains("Browse the repository with `exec_command.cmd`"));
        assert!(prompt.contains("[Runtime Tool Catalog]"));
    }
}

#[test]
fn runtime_tool_guidance_uses_explicit_powershell_profile() {
    let tools = vec![
        TOOL_APPLY_PATCH.to_string(),
        TOOL_EXEC_COMMAND.to_string(),
        TOOL_CODE_SEARCH.to_string(),
    ];
    let guidelines =
        generate_runtime_tool_guidelines_for_profile(&tools, false, ResolvedShellPromptProfile::PowerShell);

    // The native command examples live in the exec_command schema; the
    // prompt only names the dialect.
    assert!(guidelines.contains("native PowerShell syntax"));
    assert!(!guidelines.contains("`Get-ChildItem`"));
    // `Select-String` appears only in the code_search preference clause.
    assert!(!guidelines.contains("`Get-ChildItem`"));
    assert!(!guidelines.contains("`ls`, `rg`, `find`, `cat`, `sed`, and `awk`"));
}
#[test]
fn runtime_tool_guidance_uses_explicit_unix_like_profile() {
    let tools = vec![
        TOOL_APPLY_PATCH.to_string(),
        TOOL_EXEC_COMMAND.to_string(),
        TOOL_CODE_SEARCH.to_string(),
    ];
    let guidelines = generate_runtime_tool_guidelines_for_profile(&tools, false, ResolvedShellPromptProfile::UnixLike);

    assert!(guidelines.contains("Prefer `code_search` over `rg`/`grep` for code"));
    assert!(guidelines.contains("literal and smart-case"));
    // The browse command list and the code_search query shape are documented
    // by the tool schemas, which reach the model with the definitions.
    assert!(!guidelines.contains("`ls`, `find`, `cat`, `sed`, and `awk` for repository browsing"));
    assert!(!guidelines.contains("Advanced `code_search` takes `query`"));
    assert!(!guidelines.contains("native PowerShell commands"));
    assert!(!guidelines.contains("`Get-ChildItem`"));
}
#[test]
fn shell_browse_guidance_lists_rg_only_without_code_search() {
    // Asymmetric pair over `has_search`: without the dedicated search
    // tool the browse line must name `rg`; with it, `rg` drops out in
    // favor of the `code_search` preference suffix.
    let without_search = shell_browse_guidance(ResolvedShellPromptProfile::UnixLike, false);
    assert!(without_search.contains("Browse the repository with `exec_command.cmd`"));
    assert!(!without_search.contains("Prefer `code_search`"));

    let with_search = shell_browse_guidance(ResolvedShellPromptProfile::UnixLike, true);
    assert!(with_search.contains("Browse the repository with `exec_command.cmd`"));
    assert!(with_search.contains("Prefer `code_search` over `rg`/`grep` for code"));
}
#[test]
fn shell_browse_guidance_advises_wide_windows_first() {
    // Both profiles and both search states must steer the first read
    // wide up front: sessions otherwise degrade into overlapping
    // narrow slices that only the read-cap block coaches against.
    for profile in [
        ResolvedShellPromptProfile::UnixLike,
        ResolvedShellPromptProfile::PowerShell,
    ] {
        for has_search in [false, true] {
            let line = shell_browse_guidance(profile, has_search);
            assert!(line.contains("wide range covering the whole region of interest"), "{line}");
            assert!(line.contains("reuse visible evidence instead of re-slicing"), "{line}");
        }
    }
}
#[test]
fn runtime_tool_prompt_sections_use_explicit_profile_for_active_tools() {
    let mut powershell_prompt = "Base prompt".to_string();
    let mut unix_prompt = "Base prompt".to_string();
    let snapshot = SessionToolCatalogSnapshot::new(
        7,
        9,
        false,
        false,
        Some(std::sync::Arc::new(vec![
            ToolDefinition::function(
                TOOL_EXEC_COMMAND.to_string(),
                "Shell".to_string(),
                serde_json::json!({"type": "object"}),
            ),
            ToolDefinition::function(
                TOOL_CODE_SEARCH.to_string(),
                "Bounded source search".to_string(),
                serde_json::json!({"type": "object"}),
            ),
        ])),
        false,
    );

    append_runtime_tool_prompt_sections_for_profile(
        &mut powershell_prompt,
        &snapshot,
        false,
        ResolvedShellPromptProfile::PowerShell,
    );
    append_runtime_tool_prompt_sections_for_profile(
        &mut unix_prompt,
        &snapshot,
        false,
        ResolvedShellPromptProfile::UnixLike,
    );

    assert!(powershell_prompt.contains("## Active Tools"));
    assert!(powershell_prompt.contains("native PowerShell syntax"));
    assert!(!powershell_prompt.contains("`Get-ChildItem`"));
    assert!(!powershell_prompt.contains("`ls`, `rg`, `find`, `cat`, `sed`, and `awk`"));

    assert!(unix_prompt.contains("## Active Tools"));
    assert!(unix_prompt.contains("Browse the repository with `exec_command.cmd`"));
    assert!(unix_prompt.contains("Prefer `code_search` over `rg`/`grep` for code"));
    assert!(!unix_prompt.contains("Advanced `code_search` takes `query`"));
    assert!(unix_prompt.contains("literal and smart-case"));
    assert!(!unix_prompt.contains("`Get-ChildItem`"));
}
#[test]
fn runtime_tool_prompt_sections_include_catalog_metadata() {
    let mut prompt = "Base prompt".to_string();
    let snapshot = SessionToolCatalogSnapshot::new(
        7,
        9,
        true,
        false,
        Some(std::sync::Arc::new(vec![
            ToolDefinition::function(
                TOOL_EXEC_COMMAND.to_string(),
                "Search".to_string(),
                serde_json::json!({"type": "object"}),
            ),
            ToolDefinition::function(
                TOOL_APPLY_PATCH.to_string(),
                "File".to_string(),
                serde_json::json!({"type": "object"}),
            ),
        ])),
        false,
    );

    append_runtime_tool_prompt_sections_for_profile(
        &mut prompt,
        &snapshot,
        true,
        ShellPromptProfile::Auto.resolve_for_current_platform(),
    );

    assert!(prompt.contains("## Active Tools"));
    assert!(prompt.contains("[Runtime Tool Catalog]"));
    assert!(prompt.contains("catalog_tools: 2"));
    assert!(prompt.contains("currently_available_tools: exec_command, apply_patch"));
    assert!(prompt.contains("request_user_input_enabled: false"));
}

/// The catalog block is written by the prompt builder and read back by the
/// prompt/catalog alignment guard. The two sides live in different modules,
/// so a format change on either side would silently stop the guard from
/// detecting a stale prompt. This test drives the real writer and the real
/// reader, so the contract is checked end to end rather than against a
/// hand-written fixture that both sides happen to agree on.
#[test]
fn runtime_tool_catalog_metadata_round_trips_through_the_alignment_guard() {
    let mut prompt = "Base prompt".to_string();
    // A non-planning snapshot keeps the guard focused on the catalog block:
    // the planning path additionally requires the planning-interview policy
    // line, which is a separate contract.
    let snapshot = SessionToolCatalogSnapshot::new(
        7,
        9,
        false,
        false,
        Some(std::sync::Arc::new(vec![
            ToolDefinition::function(
                TOOL_EXEC_COMMAND.to_string(),
                "Search".to_string(),
                serde_json::json!({"type": "object"}),
            ),
            ToolDefinition::function(
                TOOL_APPLY_PATCH.to_string(),
                "File".to_string(),
                serde_json::json!({"type": "object"}),
            ),
        ])),
        false,
    );

    append_runtime_tool_prompt_sections_for_profile(
        &mut prompt,
        &snapshot,
        true,
        ShellPromptProfile::Auto.resolve_for_current_platform(),
    );

    // The block the writer produced satisfies the guard for its own snapshot.
    crate::core::agent::runner::prompt_alignment::validate_prompt_catalog_alignment(
        &prompt, &snapshot, false, false, 0,
    )
    .expect("the writer's catalog block must satisfy the alignment guard");

    // Asymmetric counterpart: the same block read against a snapshot with a
    // different epoch must be rejected. Without this, a format change that
    // made the block unparseable would pass both directions, because the
    // guard treats an unreadable field as "no value to compare".
    let drifted = SessionToolCatalogSnapshot::new(7, 10, false, false, snapshot.snapshot.clone(), false);
    let err = crate::core::agent::runner::prompt_alignment::validate_prompt_catalog_alignment(
        &prompt, &drifted, false, false, 0,
    )
    .expect_err("a mismatched epoch must be detected");
    assert!(
        matches!(
            err,
            crate::core::agent::runner::prompt_alignment::AlignmentError::PromptCatalogMetadataMismatch { field, .. }
                if field == "epoch"
        ),
        "unexpected alignment error: {err:?}"
    );
}
#[test]
fn runtime_tool_prompt_sections_replace_existing_runtime_sections() {
    let mut prompt = "Base prompt".to_string();
    let first = SessionToolCatalogSnapshot::new(
        1,
        2,
        false,
        false,
        Some(std::sync::Arc::new(vec![ToolDefinition::function(
            TOOL_EXEC_COMMAND.to_string(),
            "Search".to_string(),
            serde_json::json!({"type": "object"}),
        )])),
        false,
    );
    let second = SessionToolCatalogSnapshot::new(
        7,
        9,
        true,
        true,
        Some(std::sync::Arc::new(vec![ToolDefinition::function(
            TOOL_APPLY_PATCH.to_string(),
            "File".to_string(),
            serde_json::json!({"type": "object"}),
        )])),
        false,
    );

    let shell = ShellPromptProfile::Auto.resolve_for_current_platform();
    append_runtime_tool_prompt_sections_for_profile(&mut prompt, &first, true, shell);
    append_runtime_tool_prompt_sections_for_profile(&mut prompt, &second, true, shell);

    assert_eq!(prompt.matches("## Active Tools").count(), 1);
    assert_eq!(prompt.matches("[Runtime Tool Catalog]").count(), 1);
    assert!(prompt.contains("version: 7"));
    assert!(!prompt.contains("version: 1"));
    assert!(prompt.contains("request_user_input_enabled: true"));
    assert!(!prompt.contains("request_user_input_enabled: false"));
}
