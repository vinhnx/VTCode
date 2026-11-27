use super::*;

#[test]
fn tree_expansion_guard_skips_equal_writes_but_keeps_siblings() {
    let mut expanded = HashSet::new();
    let expand = TreeEvent::Expanded("src/lib.rs".into());
    assert!(track_tree_expansion(&mut expanded, &expand));
    assert!(!track_tree_expansion(&mut expanded, &expand));
    assert!(expanded.contains("src/lib.rs"));

    let other = TreeEvent::Expanded("src/main.rs".into());
    assert!(track_tree_expansion(&mut expanded, &other));
    assert!(!track_tree_expansion(&mut expanded, &other));

    let collapse = TreeEvent::Collapsed("src/lib.rs".into());
    assert!(track_tree_expansion(&mut expanded, &collapse));
    assert!(!track_tree_expansion(&mut expanded, &collapse));
    assert!(!expanded.contains("src/lib.rs"));
    assert!(expanded.contains("src/main.rs"));
}

