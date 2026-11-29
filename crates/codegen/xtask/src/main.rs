#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
use std::{
    env, fs, panic,
    path::{Path, PathBuf},
    process::Command,
};

use clap::{CommandFactory, Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(about = "Repository automation tasks")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Generate man pages (main + all subcommands) into a directory.
    GenMan(GenManArgs),
    /// Build a release archive with man page and shell completions.
    PackageRelease(PackageReleaseArgs),
    /// Compute and write the next workspace version.
    BumpVersion(BumpVersionArgs),
    /// Verify all inter-crate version pins match the workspace version.
    CheckVersions,
}

#[derive(Debug, Parser)]
struct PackageReleaseArgs {
    /// Rust target triple used to name the output archive.
    #[arg(long)]
    target: String,

    /// Version string without the leading v.
    #[arg(long)]
    version: String,

    /// Path to the already-built release binary for the selected target.
    #[arg(long)]
    binary: PathBuf,

    /// Output directory for generated artifacts and final archives.
    #[arg(long, default_value = "dist")]
    out_dir: PathBuf,
}

#[derive(Debug, Parser)]
struct GenManArgs {
    /// Directory to write man pages into (created if missing).
    #[arg(long, default_value = "dist/man")]
    out_dir: PathBuf,
}

#[derive(Debug, Parser)]
struct BumpVersionArgs {
    /// Increment the given component (mutually exclusive with --set).
    #[arg(long, value_enum, conflicts_with = "set")]
    bump: Option<BumpKind>,

    /// Set an explicit version string (e.g. "1.2.3").
    #[arg(long, conflicts_with = "bump")]
    set: Option<semver::Version>,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum BumpKind {
    Major,
    Minor,
    Patch,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();

    match cli.command {
        Commands::GenMan(args) => gen_man(args)?,
        Commands::PackageRelease(args) => package_release(args)?,
        Commands::BumpVersion(args) => bump_version(args)?,
        Commands::CheckVersions => check_versions()?,
    }

    Ok(())
}

fn gen_man(args: GenManArgs) -> Result<(), Box<dyn std::error::Error>> {
    let count = vtcode_core::cli::ManPageGenerator::generate_all_man_pages(&args.out_dir)?;
    println!("wrote {count} man pages to {}", args.out_dir.display());
    Ok(())
}

fn package_release(args: PackageReleaseArgs) -> Result<(), Box<dyn std::error::Error>> {
    let workspace_root = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?).join("..");
    let out_dir = workspace_root.join(&args.out_dir);
    let stage_dir = out_dir.join(format!("vtcode-{}-v{}", args.target, args.version));

    if stage_dir.exists() {
        fs::remove_dir_all(&stage_dir)?;
    }
    fs::create_dir_all(&stage_dir)?;

    // Keep the binary at archive root so the native updater can discover it.
    let _ = fs::copy(workspace_root.join(&args.binary), stage_dir.join("vtcode"))?;

    // Extra files in subdirectories for cargo-binstall and install.sh.
    fs::create_dir_all(stage_dir.join("man/man1"))?;
    fs::create_dir_all(stage_dir.join("completions/bash"))?;
    fs::create_dir_all(stage_dir.join("completions/fish"))?;
    fs::create_dir_all(stage_dir.join("completions/zsh"))?;

    let page_count = vtcode_core::cli::ManPageGenerator::generate_all_man_pages(&stage_dir.join("man/man1"))?;
    println!("staged {page_count} man pages");

    match generate_completions(&stage_dir) {
        Ok(()) => {}
        Err(e) => {
            eprintln!("warning: skipping shell completions: {e}");
            if let Err(cleanup_err) = fs::remove_dir_all(stage_dir.join("completions")) {
                eprintln!("warning: failed to clean up completions dir: {cleanup_err}");
            }
        }
    }

    let archive = out_dir.join(format!("vtcode-{}-v{}.tar.gz", args.target, args.version));

    if archive.exists() {
        fs::remove_file(&archive)?;
    }

    create_archive(&workspace_root, &out_dir, &archive, &stage_dir)?;
    println!("{}", archive.display());
    Ok(())
}

fn generate_completions(stage_dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let result = panic::catch_unwind(|| {
        let mut cmd = vtcode_core::Cli::command();
        cmd.build();
        cmd
    });

    let mut cmd = match result {
        Ok(cmd) => cmd,
        Err(_) => {
            return Err("completion generation not supported with current CLI definition".into());
        }
    };

    for (shell, dir, filename) in [
        (clap_complete::Shell::Bash, "completions/bash", "vtcode"),
        (clap_complete::Shell::Fish, "completions/fish", "vtcode.fish"),
        (clap_complete::Shell::Zsh, "completions/zsh", "_vtcode"),
    ] {
        let mut output = Vec::new();
        clap_complete::generate(shell, &mut cmd, "vtcode", &mut output);
        fs::write(stage_dir.join(dir).join(filename), output)?;
    }

    Ok(())
}

const RELEASE_ROOT_ENTRIES: &[&str] = &["completions", "man", "vtcode"];

fn reject_workspace_instruction_files(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    if !path.is_dir() {
        return Ok(());
    }

    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let entry_path = entry.path();
        if matches!(entry.file_name().to_str(), Some("AGENTS.md" | "CLAUDE.md")) {
            return Err(format!("workspace instruction file in release stage: {}", entry_path.display()).into());
        }
        if entry.file_type()?.is_dir() {
            reject_workspace_instruction_files(&entry_path)?;
        }
    }

    Ok(())
}

fn create_archive(
    _workspace_root: &Path,
    out_dir: &Path,
    archive: &Path,
    stage_dir: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    // Build list of entries from the stage directory.
    let mut entries: Vec<String> = Vec::new();
    for entry in fs::read_dir(stage_dir)? {
        let name = entry?.file_name().to_string_lossy().to_string();
        entries.push(name);
    }
    entries.sort();

    for entry in &entries {
        if !RELEASE_ROOT_ENTRIES.contains(&entry.as_str()) {
            return Err(format!("unexpected release entry `{entry}`").into());
        }
    }
    reject_workspace_instruction_files(stage_dir)?;

    // Archive from stage_dir parent so entries have no directory prefix.
    // The native updater discovers the executable by its exact name.
    let mut cmd = Command::new("tar");
    let _ = cmd.current_dir(out_dir).arg("-czf").arg(archive).arg("-C").arg(stage_dir);
    for entry in &entries {
        let _ = cmd.arg(entry);
    }

    let status = cmd.status()?;
    if status.success() {
        Ok(())
    } else {
        Err("tar command failed".into())
    }
}

fn bump_version(args: BumpVersionArgs) -> Result<(), Box<dyn std::error::Error>> {
    let workspace_root = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?).join("..");
    bump_version_inner(&workspace_root, args.bump, args.set)
}

/// Core bump logic, separated so tests can exercise a synthetic workspace.
fn bump_version_inner(
    workspace_root: &Path,
    bump: Option<BumpKind>,
    set: Option<semver::Version>,
) -> Result<(), Box<dyn std::error::Error>> {
    let cargo_toml_path = workspace_root.join("Cargo.toml");

    let content = fs::read_to_string(&cargo_toml_path)?;
    let mut doc: toml_edit::DocumentMut = content.parse().map_err(|e| format!("Failed to parse Cargo.toml: {e}"))?;

    let current_str = doc
        .get("workspace")
        .and_then(|workspace| workspace.get("package"))
        .and_then(|package| package.get("version"))
        .and_then(|version| version.as_str())
        .map(str::to_string)
        .ok_or("[workspace.package] version not found in root Cargo.toml")?;
    let current = semver::Version::parse(&current_str)?;

    let new_version = match (bump, set) {
        (Some(kind), None) => {
            let mut v = current.clone();
            match kind {
                BumpKind::Major => {
                    v.major += 1;
                    v.minor = 0;
                    v.patch = 0;
                }
                BumpKind::Minor => {
                    v.minor += 1;
                    v.patch = 0;
                }
                BumpKind::Patch => {
                    v.patch += 1;
                }
            }
            v.pre = semver::Prerelease::EMPTY;
            v.build = semver::BuildMetadata::EMPTY;
            v
        }
        (None, Some(v)) => v,
        _ => return Err("Specify exactly one of --bump or --set".into()),
    };

    let new_str = new_version.to_string();

    // Update both version locations: [package].version and [workspace.package].version.
    let workspace_package = doc
        .get_mut("workspace")
        .and_then(|item| item.as_table_like_mut())
        .and_then(|workspace| workspace.get_mut("package"))
        .and_then(|item| item.as_table_like_mut())
        .ok_or("[workspace.package] table not found in root Cargo.toml")?;
    let _ = workspace_package.insert("version", toml_edit::value(&new_str));
    let package_table = doc
        .get_mut("package")
        .and_then(|item| item.as_table_like_mut())
        .ok_or("[package] table not found in root Cargo.toml")?;
    let _ = package_table.insert("version", toml_edit::value(&new_str));

    // Workspace members inherit their version pins from [workspace.dependencies],
    // so it must move with the workspace version. The root's own [dependencies]
    // can still hold hardcoded path pins; update both with one helper.
    if let Some(deps) = doc.get_mut("dependencies").and_then(|item| item.as_table_like_mut()) {
        update_version_pins(deps, &current_str, &new_str);
    }
    if let Some(deps) = doc
        .get_mut("workspace")
        .and_then(|item| item.as_table_like_mut())
        .and_then(|workspace| workspace.get_mut("dependencies"))
        .and_then(|item| item.as_table_like_mut())
    {
        update_version_pins(deps, &current_str, &new_str);
    }

    fs::write(&cargo_toml_path, doc.to_string())?;

    println!("{current_str} -> {new_str}");

    // Verify the bump produced consistent version pins.
    check_versions_inner(workspace_root)
}

/// Rewrite path dependency pins that still point at `current`.
fn update_version_pins(table: &mut dyn toml_edit::TableLike, current: &str, new: &str) {
    for (_name, entry) in table.iter_mut() {
        if let Some(dep) = entry.as_table_like_mut() {
            let has_path = dep.get("path").and_then(|v| v.as_str()).is_some();
            if has_path && dep.get("version").and_then(|v| v.as_str()) == Some(current) {
                let _ = dep.insert("version", toml_edit::value(new));
            }
        }
    }
}

fn check_versions() -> Result<(), Box<dyn std::error::Error>> {
    let workspace_root = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?).join("..");
    check_versions_inner(&workspace_root)
}

/// Core version consistency check. Used by both `check-versions` and `bump-version`.
fn check_versions_inner(workspace_root: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let root_cargo_toml = workspace_root.join("Cargo.toml");

    let content = fs::read_to_string(&root_cargo_toml)?;
    let doc: toml_edit::DocumentMut = content.parse()?;

    let workspace_version_str = doc
        .get("workspace")
        .and_then(|workspace| workspace.get("package"))
        .and_then(|package| package.get("version"))
        .and_then(|version| version.as_str())
        .ok_or("[workspace.package] version not found in root Cargo.toml")?;
    let workspace_version = semver::Version::parse(workspace_version_str)?;

    // Collect member paths from [workspace].members.
    let members: Vec<String> = doc
        .get("workspace")
        .and_then(|workspace| workspace.get("members"))
        .and_then(|members| members.as_array())
        .ok_or("[workspace].members not found in root Cargo.toml")?
        .iter()
        .filter_map(|v| v.as_str().map(String::from))
        .collect();

    let mut mismatches: Vec<String> = Vec::new();

    // Check root Cargo.toml dependencies.
    check_file_deps(&root_cargo_toml, &workspace_version, &mut mismatches)?;

    // Check each member crate.
    for member in &members {
        let member_path = workspace_root.join(member).join("Cargo.toml");
        if member_path.exists() {
            check_file_deps(&member_path, &workspace_version, &mut mismatches)?;
        }
    }

    if mismatches.is_empty() {
        println!("All inter-crate version pins match workspace version {workspace_version}");
        Ok(())
    } else {
        for m in &mismatches {
            eprintln!("ERROR: {m}");
        }
        Err(format!(
            "{} version mismatch(es) found. Expected all pins to match {workspace_version}.",
            mismatches.len(),
        )
        .into())
    }
}

/// Scan `[dependencies]`, `[dev-dependencies]`, and `[build-dependencies]` in a
/// Cargo.toml file for inter-crate path dependencies whose `version` pin does
/// not match the expected workspace version.
fn check_file_deps(
    path: &Path,
    workspace_version: &semver::Version,
    mismatches: &mut Vec<String>,
) -> Result<(), Box<dyn std::error::Error>> {
    let toml_content = fs::read_to_string(path)?;
    let toml_doc: toml_edit::DocumentMut = toml_content.parse()?;

    for section in &["dependencies", "dev-dependencies", "build-dependencies"] {
        let Some(table) = toml_doc.get(section).and_then(|item| item.as_table_like()) else {
            continue;
        };
        for (dep_name, entry) in table.iter() {
            // Handle inline tables: vtcode-core = { path = "...", version = "..." }
            // Handle standard tables: [dependencies.vtcode-core] with path/version keys.
            let dep_table = entry
                .as_inline_table()
                .map(|t| t as &dyn toml_edit::TableLike)
                .or_else(|| entry.as_table_like());

            let Some(dep_table) = dep_table else {
                continue;
            };

            let has_path = dep_table.get("path").and_then(|v| v.as_str()).is_some();
            if !has_path {
                continue;
            }

            let version_item = dep_table.get("version");

            // Skip `version.workspace = true` entries -- they auto-track and
            // cannot drift. In TOML this appears as a subtable { workspace = true }
            // rather than a plain string value.
            if let Some(item) = version_item
                && item.as_table_like().and_then(|t| t.get("workspace")).and_then(|v| v.as_bool()) == Some(true)
            {
                continue;
            }

            if let Some(ver_str) = version_item.and_then(|v| v.as_str()) {
                let req = semver::VersionReq::parse(ver_str).map_err(|e| {
                    format!("Invalid version req '{ver_str}' for {dep_name} in {}: {e}", path.display())
                })?;
                if !req.matches(workspace_version) {
                    mismatches.push(format!(
                        "{}: {} version \"{ver_str}\" does not match workspace version \
                         {workspace_version}",
                        path.display(),
                        dep_name,
                    ));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn test_root(label: &str) -> PathBuf {
        let timestamp = SystemTime::now().duration_since(UNIX_EPOCH).expect("system clock").as_nanos();
        env::temp_dir().join(format!("vtcode-xtask-{label}-{}-{timestamp}", std::process::id()))
    }

    #[test]
    fn release_archive_contains_only_distribution_assets() {
        let root = test_root("archive-smoke");
        let stage_dir = root.join("stage");
        let out_dir = root.join("out");
        fs::create_dir_all(stage_dir.join("man/man1")).expect("man directory");
        fs::create_dir_all(stage_dir.join("completions/bash")).expect("completion directory");
        fs::create_dir_all(&out_dir).expect("output directory");
        fs::write(stage_dir.join("vtcode"), "binary").expect("binary");
        fs::write(stage_dir.join("man/man1/vtcode.1"), "man page").expect("man page");
        fs::write(stage_dir.join("completions/bash/vtcode"), "completion").expect("completion");

        let archive = out_dir.join("vtcode-smoke.tar.gz");
        create_archive(&root, &out_dir, &archive, &stage_dir).expect("archive");

        let listing = Command::new("tar")
            .args(["-tzf", archive.to_str().expect("archive path")])
            .output()
            .expect("tar listing");
        assert!(listing.status.success(), "tar listing failed: {:?}", listing.status);
        let entries = String::from_utf8_lossy(&listing.stdout);
        let normalized_entries = entries.lines().map(|entry| entry.trim_end_matches('/'));
        for entry in normalized_entries {
            assert!(
                RELEASE_ROOT_ENTRIES
                    .iter()
                    .any(|root_entry| { entry == *root_entry || entry.starts_with(&format!("{root_entry}/")) }),
                "unexpected archive entry: {entry}"
            );
            assert!(!entry.ends_with("AGENTS.md"));
        }
        assert!(entries.lines().any(|entry| entry.trim_end_matches('/') == "vtcode"));
        assert!(entries.lines().any(|entry| entry.ends_with("man/man1/vtcode.1")));
        assert!(entries.lines().any(|entry| entry.ends_with("completions/bash/vtcode")));

        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn release_archive_rejects_unexpected_instruction_files() {
        let root = test_root("archive-allowlist");
        let stage_dir = root.join("stage");
        let out_dir = root.join("out");
        fs::create_dir_all(&stage_dir).expect("stage directory");
        fs::create_dir_all(&out_dir).expect("output directory");
        fs::write(stage_dir.join("vtcode"), "binary").expect("binary");
        fs::write(stage_dir.join("AGENTS.md"), "maintainer guidance").expect("instruction file");

        let archive = out_dir.join("vtcode-allowlist.tar.gz");
        let error = create_archive(&root, &out_dir, &archive, &stage_dir).expect_err("unexpected file must fail");
        assert!(error.to_string().contains("unexpected release entry `AGENTS.md`"));

        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn release_archive_rejects_nested_instruction_files() {
        let root = test_root("archive-nested-allowlist");
        let stage_dir = root.join("stage");
        let out_dir = root.join("out");
        fs::create_dir_all(stage_dir.join("man/man1")).expect("man directory");
        fs::create_dir_all(&out_dir).expect("output directory");
        fs::write(stage_dir.join("vtcode"), "binary").expect("binary");
        fs::write(stage_dir.join("man/AGENTS.md"), "maintainer guidance").expect("instruction file");

        let archive = out_dir.join("vtcode-nested-allowlist.tar.gz");
        let error = create_archive(&root, &out_dir, &archive, &stage_dir).expect_err("nested file must fail");
        assert!(error.to_string().contains("workspace instruction file in release stage"));

        fs::remove_dir_all(root).expect("cleanup");
    }

    fn bump_manifest(current: &str) -> String {
        format!(
            "[workspace.package]\nversion = \"{current}\"\n\n\
             [workspace]\nmembers = []\n\n\
             [workspace.dependencies]\n\
             vtcode-core = {{ path = \"../vtcode-core\", version = \"{current}\" }}\n\
             unrelated = {{ path = \"../unrelated\", version = \"9.9.9\" }}\n\n\
             [package]\nname = \"root\"\nversion = \"{current}\"\n\n\
             [dependencies]\n\
             vtcode-core = {{ path = \"../vtcode-core\", version = \"{current}\" }}\n"
        )
    }

    #[test]
    fn bump_version_moves_workspace_pins_and_leaves_unrelated_ones_alone() {
        let root = test_root("bump-pins");
        fs::create_dir_all(&root).expect("root directory");
        fs::write(root.join("Cargo.toml"), bump_manifest("0.1.0")).expect("manifest");

        bump_version_inner(&root, None, Some(semver::Version::parse("0.2.0").expect("version"))).expect("bump");

        let bumped = fs::read_to_string(root.join("Cargo.toml")).expect("bumped manifest");
        let doc: toml_edit::DocumentMut = bumped.parse().expect("parse bumped manifest");
        assert_eq!(doc["workspace"]["package"]["version"].as_str(), Some("0.2.0"));
        assert_eq!(doc["workspace"]["dependencies"]["vtcode-core"]["version"].as_str(), Some("0.2.0"));
        assert_eq!(doc["dependencies"]["vtcode-core"]["version"].as_str(), Some("0.2.0"));
        // Asymmetric control: a pin at a different version must not be rewritten.
        assert_eq!(doc["workspace"]["dependencies"]["unrelated"]["version"].as_str(), Some("9.9.9"));

        fs::remove_dir_all(root).expect("cleanup");
    }
}
