use super::*;

async fn discover_with_roots(workspace: &Path, home: Option<&Path>) -> Vec<PromptTemplate> {
    discover_prompt_templates_with_options(PromptResourceOptions {
        workspace_root: workspace,
        home_dir: home.map(Path::to_path_buf),
        system_prompt_file: None,
    })
    .await
}

async fn layers_with_roots(workspace: &Path, home: Option<&Path>) -> SystemPromptLayers {
    resolve_system_prompt_layers_with_options(PromptResourceOptions {
        workspace_root: workspace,
        home_dir: home.map(Path::to_path_buf),
        system_prompt_file: None,
    })
    .await
}

async fn find_with_roots(workspace: &Path, home: Option<&Path>, name: &str) -> Option<PromptTemplate> {
    find_prompt_template_with_options(
        PromptResourceOptions {
            workspace_root: workspace,
            home_dir: home.map(Path::to_path_buf),
            system_prompt_file: None,
        },
        name,
    )
    .await
}

/// Write `content` with a modification time old enough for the cache to trust.
fn write_aged(path: &Path, content: &str, age_secs: u64) {
    std::fs::write(path, content).expect("write prompt resource");
    std::fs::File::options()
        .write(true)
        .open(path)
        .expect("open prompt resource")
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(age_secs))
        .expect("set modification time");
}

#[tokio::test]
async fn system_layers_follow_replaced_and_deleted_override() {
    let workspace = tempfile::TempDir::new().expect("workspace");
    let prompts = workspace.path().join(PROMPTS_DIR);
    std::fs::create_dir_all(&prompts).expect("workspace prompts");
    let system = prompts.join(SYSTEM_PROMPT_FILENAME);
    let body = async || layers_with_roots(workspace.path(), None).await.override_body;

    write_aged(&system, "first", 60);
    assert_eq!(body().await.as_deref(), Some("first"));

    // Restoring a backup can move the modification time backwards.
    write_aged(&system, "older", 600);
    assert_eq!(body().await.as_deref(), Some("older"));

    std::fs::remove_file(&system).expect("remove override");
    assert_eq!(body().await, None);
}

#[tokio::test]
async fn templates_follow_in_place_edits_and_deletion() {
    let workspace = tempfile::TempDir::new().expect("workspace");
    let templates = workspace.path().join(PROMPTS_DIR).join(TEMPLATES_DIR);
    std::fs::create_dir_all(&templates).expect("workspace templates");
    let path = templates.join("cache-test.md");
    let body = async || {
        find_with_roots(workspace.path(), None, "cache-test")
            .await
            .map(|template| template.body)
    };

    write_aged(&path, "first", 60);
    assert_eq!(body().await.as_deref(), Some("first"));

    // An in-place edit leaves the directory's modification time unchanged.
    write_aged(&path, "second", 30);
    std::fs::File::open(&templates)
        .expect("open templates")
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60))
        .expect("age templates directory");
    assert_eq!(body().await.as_deref(), Some("second"));
    write_aged(&path, "third", 20);
    assert_eq!(body().await.as_deref(), Some("third"));

    std::fs::remove_file(&path).expect("remove template");
    assert_eq!(body().await, None);
}

/// A linked template is read through the link, so edits to its target count.
#[cfg(unix)]
#[tokio::test]
async fn templates_follow_edits_behind_a_symlink() {
    let workspace = tempfile::TempDir::new().expect("workspace");
    let templates = workspace.path().join(PROMPTS_DIR).join(TEMPLATES_DIR);
    std::fs::create_dir_all(&templates).expect("workspace templates");
    let target = workspace.path().join("shared.md");
    write_aged(&target, "first", 60);
    std::os::unix::fs::symlink(&target, templates.join("linked.md")).expect("link template");
    std::fs::File::open(&templates)
        .expect("open templates")
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60))
        .expect("age templates directory");
    let body = async || {
        find_with_roots(workspace.path(), None, "linked")
            .await
            .map(|template| template.body)
    };

    assert_eq!(body().await.as_deref(), Some("first"));
    write_aged(&target, "second", 30);
    assert_eq!(body().await.as_deref(), Some("second"));
}

#[tokio::test]
async fn system_layers_prefer_workspace_override_and_append_user_then_workspace() {
    let workspace = tempfile::TempDir::new().expect("workspace");
    let home = tempfile::TempDir::new().expect("home");

    let user_prompts = home.path().join(PROMPTS_DIR);
    let workspace_prompts = workspace.path().join(PROMPTS_DIR);
    std::fs::create_dir_all(&user_prompts).expect("user prompts");
    std::fs::create_dir_all(&workspace_prompts).expect("workspace prompts");

    std::fs::write(user_prompts.join(SYSTEM_PROMPT_FILENAME), "user system override").expect("write user system");
    std::fs::write(workspace_prompts.join(SYSTEM_PROMPT_FILENAME), "workspace system override")
        .expect("write workspace system");
    std::fs::write(user_prompts.join(APPEND_SYSTEM_PROMPT_FILENAME), "user append").expect("write user append");
    std::fs::write(workspace_prompts.join(APPEND_SYSTEM_PROMPT_FILENAME), "workspace append")
        .expect("write workspace append");

    let layers = layers_with_roots(workspace.path(), Some(home.path())).await;
    assert_eq!(layers.override_body.as_deref(), Some("workspace system override"));
    assert_eq!(layers.append_bodies, vec!["user append".to_string(), "workspace append".to_string()]);

    let composed = apply_system_prompt_layers("fallback base", &layers);
    assert_eq!(composed, "workspace system override\n\nuser append\n\nworkspace append");
}

#[test]
fn applied_text_matches_spliced_layer_bodies() {
    let layers = SystemPromptLayers {
        override_body: Some("  workspace override  ".to_string()),
        append_bodies: vec![
            "   ".to_string(),
            "user append".to_string(),
            " workspace append ".to_string(),
        ],
    };
    assert_eq!(layers.applied_text(), "workspace override\n\nuser append\n\nworkspace append");
    // The override replaces the base, so composition is exactly the applied text.
    assert_eq!(apply_system_prompt_layers("fallback base", &layers), layers.applied_text());
}

#[test]
fn applied_text_appends_follow_base_without_override() {
    let layers = SystemPromptLayers {
        override_body: None,
        append_bodies: vec!["first append".to_string(), "second append".to_string()],
    };
    assert_eq!(layers.applied_text(), "first append\n\nsecond append");
    let composed = apply_system_prompt_layers("BASE", &layers);
    assert_eq!(composed, "BASE\n\nfirst append\n\nsecond append");
}

#[test]
fn applied_text_is_empty_without_effective_layers() {
    let layers = SystemPromptLayers {
        override_body: Some("   ".to_string()),
        append_bodies: vec!["  ".to_string()],
    };
    assert!(layers.applied_text().is_empty());
    assert_eq!(apply_system_prompt_layers("fallback base", &layers), "fallback base");
    assert!(SystemPromptLayers::default().applied_text().is_empty());
}

#[tokio::test]
async fn template_discovery_prefers_workspace_and_derives_descriptions() {
    let workspace = tempfile::TempDir::new().expect("workspace");
    let home = tempfile::TempDir::new().expect("home");
    let user_templates = home.path().join(PROMPTS_DIR).join(TEMPLATES_DIR);
    let workspace_templates = workspace.path().join(PROMPTS_DIR).join(TEMPLATES_DIR);
    std::fs::create_dir_all(&user_templates).expect("user templates");
    std::fs::create_dir_all(&workspace_templates).expect("workspace templates");

    std::fs::write(user_templates.join("review.md"), "---\ndescription: User review template\n---\nReview $1")
        .expect("user review");
    std::fs::write(workspace_templates.join("review.md"), "# Workspace review\n\nReview workspace $1")
        .expect("workspace review");
    std::fs::write(workspace_templates.join("audit.md"), "First non-empty line becomes description.\n\nAudit $@")
        .expect("workspace audit");

    let templates = discover_with_roots(workspace.path(), Some(home.path())).await;
    assert_eq!(templates.len(), 2);
    assert_eq!(templates[0].name, "audit");
    assert_eq!(templates[0].description, "First non-empty line becomes description.");
    assert_eq!(templates[1].name, "review");
    assert_eq!(templates[1].description, "Workspace review");
    assert_eq!(templates[1].body, "# Workspace review\n\nReview workspace $1");
}

#[tokio::test]
async fn direct_template_lookup_uses_workspace_precedence() {
    let workspace = tempfile::TempDir::new().expect("workspace");
    let home = tempfile::TempDir::new().expect("home");
    let user_templates = home.path().join(PROMPTS_DIR).join(TEMPLATES_DIR);
    let workspace_templates = workspace.path().join(PROMPTS_DIR).join(TEMPLATES_DIR);
    std::fs::create_dir_all(&user_templates).expect("user templates");
    std::fs::create_dir_all(&workspace_templates).expect("workspace templates");

    std::fs::write(user_templates.join("review.md"), "User review body").expect("user template");
    std::fs::write(workspace_templates.join("review.md"), "Workspace review body").expect("workspace template");

    let template = find_with_roots(workspace.path(), Some(home.path()), "review")
        .await
        .expect("template");
    assert_eq!(template.body, "Workspace review body");
}

#[tokio::test]
async fn direct_template_lookup_rejects_unsafe_names() {
    let workspace = tempfile::TempDir::new().expect("workspace");
    let home = tempfile::TempDir::new().expect("home");

    let template = find_with_roots(workspace.path(), Some(home.path()), "../escape").await;
    assert!(template.is_none());
}

#[test]
fn template_expansion_supports_positional_and_all_arguments() {
    let expanded = expand_prompt_template(
        "Review $1 against $2.\nArgs: $@\nAgain: $ARGUMENTS\nMissing: '$3'",
        &["src/lib.rs".to_string(), "main".to_string()],
    );

    assert_eq!(
        expanded,
        "Review src/lib.rs against main.\nArgs: src/lib.rs main\nAgain: src/lib.rs main\nMissing: ''"
    );
}

#[tokio::test]
async fn explicit_system_prompt_file_takes_precedence_over_system_md_layers() {
    let workspace = tempfile::TempDir::new().expect("workspace");
    let home = tempfile::TempDir::new().expect("home");
    let workspace_prompts = workspace.path().join(PROMPTS_DIR);
    std::fs::create_dir_all(&workspace_prompts).expect("workspace prompts");
    std::fs::write(workspace_prompts.join(SYSTEM_PROMPT_FILENAME), "workspace system override")
        .expect("write workspace system");

    let explicit = home.path().join("explicit-system.md");
    std::fs::write(&explicit, "explicit system override").expect("write explicit system");

    let layers = resolve_system_prompt_layers_with_options(PromptResourceOptions {
        workspace_root: workspace.path(),
        home_dir: Some(home.path().to_path_buf()),
        system_prompt_file: Some(explicit),
    })
    .await;
    assert_eq!(layers.override_body.as_deref(), Some("explicit system override"));

    // A missing explicit file falls back to the workspace SYSTEM.md layer.
    let missing = home.path().join("does-not-exist.md");
    let fallback = resolve_system_prompt_layers_with_options(PromptResourceOptions {
        workspace_root: workspace.path(),
        home_dir: Some(home.path().to_path_buf()),
        system_prompt_file: Some(missing),
    })
    .await;
    assert_eq!(fallback.override_body.as_deref(), Some("workspace system override"));
}
