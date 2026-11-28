//! Layering guard: the TUI runtime builds on `vtcode-commons`, `vtcode-config`,
//! and `vtcode-ui` only. Depending on the `vtcode-core` hub would serialize the
//! runtime behind the largest crate and re-couple UI code to agent internals.

const FORBIDDEN_DEPENDENCIES: &[&str] = &["vtcode-core"];

/// Keys of every `name = ...` entry in a manifest, across all tables.
fn declared_names(manifest: &str) -> Vec<&str> {
    manifest
        .lines()
        .filter_map(|line| line.split_once('=').map(|(name, _)| name.trim()))
        .collect()
}

#[test]
fn manifest_does_not_depend_on_the_core_hub() {
    let declared = declared_names(include_str!("../Cargo.toml"));
    for forbidden in FORBIDDEN_DEPENDENCIES {
        assert!(
            !declared.contains(forbidden),
            "vtcode-tui-runtime must not depend on {forbidden}; import from vtcode-commons/vtcode-config/vtcode-ui"
        );
    }
}

#[test]
fn guard_detects_a_declared_dependency() {
    let declared = declared_names("[dependencies]\n  vtcode-core = { workspace = true }\nvtcode-ui = \"1\"\n");
    assert!(declared.contains(&"vtcode-core"));
    assert!(!declared.contains(&"vtcode-core-extra"));
}
