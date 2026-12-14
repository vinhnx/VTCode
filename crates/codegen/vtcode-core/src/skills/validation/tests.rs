use super::*;
use tempfile::TempDir;

#[test]
fn test_validation_config_default() {
    let config = ValidationConfig::default();
    assert!(config.enable_security_checks);
    assert!(config.enable_performance_checks);
    assert_eq!(config.max_validation_time, 30);
}

#[tokio::test]
async fn test_validator_creation() {
    let _validator = SkillValidator::new();
    // assert_eq!(validator.schema_cache.len(), 0); // Commented out since schema_cache is disabled
}

#[tokio::test]
async fn test_invalid_skill_directory() {
    let mut validator = SkillValidator::new();
    let temp_dir = TempDir::new().unwrap();
    let non_existent = temp_dir.path().join("non_existent");

    let result = validator.validate_skill_directory(&non_existent).await;
    assert!(result.is_ok());

    let report = result.unwrap();
    assert_eq!(report.status, ValidationStatus::Invalid);
}

#[tokio::test]
async fn test_skill_validation_rejects_hooks() {
    let temp_dir = TempDir::new().unwrap();
    let skill_dir = temp_dir.path().join("hook-skill");
    std::fs::create_dir_all(&skill_dir).unwrap();

    let skill_md = r#"---
name: hook-skill
description: Skill with hooks
hooks:
  pre_tool_use:
    - command: "echo pre"
---
# Hook Skill
"#;
    std::fs::write(skill_dir.join("SKILL.md"), skill_md).unwrap();

    let mut validator = SkillValidator::new();
    let report = validator.validate_skill_directory(&skill_dir).await.unwrap();

    assert_eq!(report.status, ValidationStatus::Invalid);
    let check = report.checks.get("skill_file_valid").unwrap();
    assert_eq!(check.status, CheckStatus::Failed);
    assert!(check.message.contains("hooks"));
}
