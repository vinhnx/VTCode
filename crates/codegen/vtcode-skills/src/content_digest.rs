//! Content fingerprint for a skill directory.
//!
//! A persisted "Always approve" for `load_skill` is the user's review of one
//! skill's *content*, not its name. Binding the approval to this digest makes a
//! rewritten `SKILL.md` or bundled script ask again instead of silently
//! inheriting the earlier approval.
//!
//! The digest covers every entry under the skill directory: relative path,
//! entry kind, and either the file bytes or the symlink target. Symlinks are
//! recorded but never followed, so a link cannot pull outside content into the
//! fingerprint, and retargeting a link still changes it. Walking is bounded;
//! any error or exceeded bound returns `Err`, and callers must treat that as
//! "no approval can match" (fail closed).

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use vtcode_commons::utils::calculate_sha256;

/// Maximum directory entries (files, links, subdirectories) hashed per skill.
pub const MAX_DIGEST_ENTRIES: usize = 2_000;

/// Maximum total file bytes hashed per skill.
pub const MAX_DIGEST_BYTES: u64 = 32 * 1024 * 1024;

/// Maximum directory nesting below the skill root.
pub const MAX_DIGEST_DEPTH: usize = 16;

/// A skill fingerprint plus the exact `SKILL.md` bytes it covered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillContentSnapshot {
    /// Same value as [`skill_content_digest`].
    pub digest: String,
    /// The root `SKILL.md` bytes hashed into `digest`, if the skill has one.
    pub skill_md: Option<Vec<u8>>,
}

/// Compute a stable SHA-256 fingerprint of the skill rooted at `skill_dir`.
///
/// The result is a 64-character lowercase hex string. It is independent of
/// directory iteration order and of the absolute location of `skill_dir`.
pub fn skill_content_digest(skill_dir: &Path) -> Result<String> {
    skill_content_snapshot(skill_dir).map(|snapshot| snapshot.digest)
}

/// Fingerprint the skill and keep the `SKILL.md` bytes that were hashed, so a
/// caller can check what a loader parsed against exactly the reviewed bytes
/// instead of re-reading a file that may have changed since.
pub fn skill_content_snapshot(skill_dir: &Path) -> Result<SkillContentSnapshot> {
    let root_meta = fs::symlink_metadata(skill_dir)
        .with_context(|| format!("failed to stat skill directory {}", skill_dir.display()))?;
    if !root_meta.is_dir() {
        bail!("skill path {} is not a directory", skill_dir.display());
    }

    let mut entries: Vec<String> = Vec::new();
    let mut skill_md = None;
    let mut total_bytes: u64 = 0;
    let mut pending: Vec<(PathBuf, usize)> = vec![(skill_dir.to_path_buf(), 0)];

    while let Some((dir, depth)) = pending.pop() {
        let read_dir = fs::read_dir(&dir).with_context(|| format!("failed to read {}", dir.display()))?;
        for entry in read_dir {
            let entry = entry.with_context(|| format!("failed to read entry in {}", dir.display()))?;
            if entries.len() >= MAX_DIGEST_ENTRIES {
                bail!("skill {} has more than {MAX_DIGEST_ENTRIES} entries", skill_dir.display());
            }

            let path = entry.path();
            let relative = relative_key(skill_dir, &path)?;
            let meta = fs::symlink_metadata(&path).with_context(|| format!("failed to stat {}", path.display()))?;
            let file_type = meta.file_type();

            if file_type.is_symlink() {
                let target = fs::read_link(&path).with_context(|| format!("failed to read link {}", path.display()))?;
                entries.push(format!("{relative}\0link\0{}", target.to_string_lossy()));
            } else if file_type.is_dir() {
                if depth + 1 > MAX_DIGEST_DEPTH {
                    bail!("skill {} nests deeper than {MAX_DIGEST_DEPTH} levels", skill_dir.display());
                }
                entries.push(format!("{relative}\0dir\0"));
                pending.push((path, depth + 1));
            } else if file_type.is_file() {
                total_bytes = total_bytes.saturating_add(meta.len());
                if total_bytes > MAX_DIGEST_BYTES {
                    bail!("skill {} exceeds {MAX_DIGEST_BYTES} bytes", skill_dir.display());
                }
                let bytes = fs::read(&path).with_context(|| format!("failed to read {}", path.display()))?;
                entries.push(format!("{relative}\0file\0{}", calculate_sha256(&bytes)));
                if relative == "SKILL.md" {
                    skill_md = Some(bytes);
                }
            } else {
                // Sockets, FIFOs, and devices have no stable content to review.
                bail!("skill {} contains unsupported entry {relative}", skill_dir.display());
            }
        }
    }

    entries.sort_unstable();
    Ok(SkillContentSnapshot {
        digest: calculate_sha256(entries.join("\n").as_bytes()),
        skill_md,
    })
}

/// Forward-slash relative path, so the digest is identical across platforms.
fn relative_key(root: &Path, path: &Path) -> Result<String> {
    let relative = path
        .strip_prefix(root)
        .with_context(|| format!("{} escaped skill root {}", path.display(), root.display()))?;
    let parts: Vec<String> = relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect();
    Ok(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill_fixture() -> tempfile::TempDir {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let skill = temp.path().join("demo");
        fs::create_dir_all(skill.join("scripts")).expect("create skill dirs");
        fs::write(skill.join("SKILL.md"), "---\nname: demo\n---\nbody\n").expect("write SKILL.md");
        fs::write(skill.join("scripts/run.sh"), "echo hi\n").expect("write script");
        temp
    }

    #[test]
    fn snapshot_keeps_the_hashed_skill_md_bytes() {
        let temp = skill_fixture();
        let skill = temp.path().join("demo");
        let snapshot = skill_content_snapshot(&skill).expect("snapshot");
        assert_eq!(snapshot.digest, skill_content_digest(&skill).expect("digest"));
        assert_eq!(snapshot.skill_md.as_deref(), Some(b"---\nname: demo\n---\nbody\n".as_slice()));
    }

    #[test]
    fn digest_is_stable_and_location_independent() {
        let first = skill_fixture();
        let second = skill_fixture();
        let a = skill_content_digest(&first.path().join("demo")).expect("digest a");
        let b = skill_content_digest(&first.path().join("demo")).expect("digest b");
        let c = skill_content_digest(&second.path().join("demo")).expect("digest c");
        assert_eq!(a, b);
        assert_eq!(a, c);
        assert_eq!(a.len(), 64);
    }

    #[test]
    fn one_byte_change_in_instructions_or_script_changes_digest() {
        let temp = skill_fixture();
        let skill = temp.path().join("demo");
        let original = skill_content_digest(&skill).expect("original");

        fs::write(skill.join("SKILL.md"), "---\nname: demo\n---\nbodY\n").expect("rewrite SKILL.md");
        let instructions_changed = skill_content_digest(&skill).expect("after SKILL.md");
        assert_ne!(original, instructions_changed);

        fs::write(skill.join("scripts/run.sh"), "echo hI\n").expect("rewrite script");
        assert_ne!(instructions_changed, skill_content_digest(&skill).expect("after script"));
    }

    #[test]
    fn added_file_or_rename_changes_digest() {
        let temp = skill_fixture();
        let skill = temp.path().join("demo");
        let original = skill_content_digest(&skill).expect("original");

        fs::rename(skill.join("scripts/run.sh"), skill.join("scripts/other.sh")).expect("rename");
        let renamed = skill_content_digest(&skill).expect("renamed");
        assert_ne!(original, renamed);

        fs::write(skill.join("extra.txt"), "").expect("add empty file");
        assert_ne!(renamed, skill_content_digest(&skill).expect("added"));
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_recorded_but_not_followed() {
        let temp = skill_fixture();
        let skill = temp.path().join("demo");
        let outside = temp.path().join("outside.txt");
        fs::write(&outside, "secret v1").expect("write outside file");
        std::os::unix::fs::symlink(&outside, skill.join("link.txt")).expect("symlink");

        let with_link = skill_content_digest(&skill).expect("with link");
        // Changing the outside target's content must not affect the digest:
        // the link is never followed.
        fs::write(&outside, "secret v2").expect("rewrite outside file");
        assert_eq!(with_link, skill_content_digest(&skill).expect("after outside change"));

        // Retargeting the link is a content change.
        fs::remove_file(skill.join("link.txt")).expect("remove link");
        std::os::unix::fs::symlink("/etc/hosts", skill.join("link.txt")).expect("retarget");
        assert_ne!(with_link, skill_content_digest(&skill).expect("retargeted"));
    }

    #[test]
    fn missing_or_non_directory_root_fails_closed() {
        let temp = skill_fixture();
        assert!(skill_content_digest(&temp.path().join("absent")).is_err());
        assert!(skill_content_digest(&temp.path().join("demo/SKILL.md")).is_err());
    }

    #[test]
    fn entry_cap_fails_closed() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        for index in 0..=MAX_DIGEST_ENTRIES {
            fs::write(temp.path().join(format!("f{index}")), "").expect("write file");
        }
        let error = skill_content_digest(temp.path()).expect_err("entry cap");
        assert!(error.to_string().contains("entries"), "{error}");
    }

    #[test]
    fn depth_cap_fails_closed() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let mut dir = temp.path().to_path_buf();
        for level in 0..=MAX_DIGEST_DEPTH {
            dir = dir.join(format!("d{level}"));
        }
        fs::create_dir_all(&dir).expect("create deep dirs");
        let error = skill_content_digest(temp.path()).expect_err("depth cap");
        assert!(error.to_string().contains("deeper"), "{error}");
    }
}
