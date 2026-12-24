//! `.gitignore` handling.

use super::*;

#[test]
fn gitignore_applies_outside_git_repositories() -> Result<()> {
    let temp = tempdir()?;
    let workspace = temp.path();
    fs::write(workspace.join(".gitignore"), "secret.txt\n")?;
    fs::write(workspace.join("secret.txt"), "x")?;
    fs::write(workspace.join("kept.txt"), "x")?;

    let indexer = SimpleIndexer::with_config(SimpleIndexerConfig::new(workspace.to_path_buf()));
    let names: Vec<String> = indexer
        .discover_dir_entries(workspace)
        .iter()
        .map(|(path, _)| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();

    assert!(names.contains(&"kept.txt".to_string()), "{names:?}");
    assert!(!names.contains(&"secret.txt".to_string()), "{names:?}");
    Ok(())
}
