use super::*;

#[tokio::test]
async fn resolved_listing_matches_individual_lookups() {
    let workspace = TempDir::new().expect("workspace");
    let codex_home = TempDir::new().expect("codex home");
    grant_bundled_skills(workspace.path());
    let skills_dir = workspace.path().join(".agents/skills");
    write_skill(&skills_dir.join("local-helper"), "local-helper", "Local helper");
    write_skill(&skills_dir.join("cmd-review"), "cmd-review", "Stale workspace shadow");
    let mut loader =
        EnhancedSkillLoader::with_codex_home(workspace.path().to_path_buf(), codex_home.path().to_path_buf());

    fn describe(skill: &anyhow::Result<EnhancedSkill>) -> String {
        match skill {
            Ok(EnhancedSkill::Traditional(skill)) => format!("traditional {}", skill.path.display()),
            Ok(EnhancedSkill::BuiltInCommand(skill)) => format!("built-in {}", skill.usage()),
            Ok(other) => format!("{other:?}"),
            Err(error) => format!("error {error}"),
        }
    }

    let names = |skills: &[crate::skills::types::SkillContext]| {
        skills.iter().map(|ctx| ctx.manifest().name.clone()).collect::<Vec<_>>()
    };
    let plain = loader.discover_all_skills().await.expect("discover skills");
    let listing = loader.discover_all_resolved().await.expect("resolve skills");
    let contexts = listing.skills.iter().map(|entry| entry.context.clone()).collect::<Vec<_>>();
    assert_eq!(names(&contexts), names(&plain.skills));

    let mut kinds = std::collections::BTreeMap::new();
    for entry in &listing.skills {
        let name = entry.context.manifest().name.clone();
        let individual = loader.get_skill(&name).await;
        assert_eq!(describe(&entry.skill), describe(&individual), "{name}");
        kinds.insert(name, describe(&entry.skill));
    }
    assert!(kinds["local-helper"].starts_with("traditional "));
    assert!(kinds["cmd-review"].contains(".system"), "bundled copy must win: {}", kinds["cmd-review"]);
    assert!(kinds.values().any(|kind| kind.starts_with("built-in ")));
}

#[tokio::test]
async fn resolving_a_skill_that_broke_after_discovery_reports_an_error() {
    let workspace = TempDir::new().expect("workspace");
    let codex_home = TempDir::new().expect("codex home");
    decline_bundled_skills(workspace.path());
    let skill_dir = workspace.path().join(".agents/skills/local-helper");
    write_skill(&skill_dir, "local-helper", "Local helper");
    let mut loader =
        EnhancedSkillLoader::with_codex_home(workspace.path().to_path_buf(), codex_home.path().to_path_buf());
    let discovered = loader.discover_all_skills().await.expect("discover skills");

    fs::write(skill_dir.join("SKILL.md"), "no frontmatter").expect("break skill");

    loader
        .resolve_skill(&discovered, "local-helper")
        .expect_err("a broken skill must be reported, not dropped");
}
