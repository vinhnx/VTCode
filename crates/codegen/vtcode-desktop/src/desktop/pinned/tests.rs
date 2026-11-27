use super::*;

#[test]
fn workspace_pins_are_ordered_and_keep_paths_absent_from_recents() {
    let mut state = PinnedState::default();
    assert!(state.toggle_workspace("/work/alpha"));
    assert!(state.toggle_workspace("/work/beta"));
    assert!(state.is_workspace_pinned("/work/beta"));

    // Pin order leads; an aged-out pinned project stays ahead of the MRU list.
    let recent = vec!["/work/gamma".to_owned(), "/work/beta".to_owned()];
    assert_eq!(state.ordered_workspaces(&recent), ["/work/beta", "/work/alpha", "/work/gamma"]);

    // Unpinning removes only the named project and leaves the recent list whole.
    assert!(state.toggle_workspace("/work/beta"));
    assert!(!state.is_workspace_pinned("/work/beta"));
    // Unpinning drops the preference, not the recent-list row: the path still
    // appears in its original MRU position.
    assert_eq!(state.ordered_workspaces(&recent), ["/work/alpha", "/work/gamma", "/work/beta"]);
    assert!(state.toggle_workspace("/work/gamma"));
    assert!(state.is_workspace_pinned("/work/gamma"));
}

#[test]
fn thread_pins_are_isolated_by_workspace_and_removed_on_delete() {
    let mut state = PinnedState::default();
    assert!(state.toggle_thread("/work/alpha", "thread-a"));
    assert!(state.toggle_thread("/work/beta", "thread-b"));
    assert!(state.toggle_thread("/work/alpha", "thread-c"));

    assert!(state.is_thread_pinned("/work/alpha", "thread-a"));
    assert!(!state.is_thread_pinned("/work/beta", "thread-a"));
    assert_eq!(state.threads["/work/alpha"], ["thread-c", "thread-a"]);

    assert!(state.remove_thread("thread-a"));
    assert!(!state.is_thread_pinned("/work/alpha", "thread-a"));
    assert!(state.is_thread_pinned("/work/beta", "thread-b"));
    assert!(!state.remove_thread("thread-a"), "a second delete is a no-op");

    assert!(state.toggle_thread("/work/alpha", "thread-c"));
    assert!(!state.threads.contains_key("/work/alpha"), "empty workspace keys are dropped");
}

#[test]
fn empty_pin_keys_are_refused() {
    let mut state = PinnedState::default();
    assert!(!state.toggle_thread("", "thread-a"));
    assert!(!state.toggle_thread("/ws/alpha", "  "));
    assert!(state.threads.is_empty());
}

#[test]
fn tag_pins_normalize_and_follow_rename_and_delete() {
    let mut state = PinnedState::default();
    assert!(state.toggle_tag("# Work"));
    assert!(state.toggle_tag("infra"));
    assert!(state.is_tag_pinned("work"));
    assert!(!state.toggle_tag("bad,tag"), "invalid tags are refused");

    let all = BTreeMap::from([("work".to_owned(), 2usize), ("infra".to_owned(), 1)]);
    assert_eq!(state.existing_tags(&all).collect::<Vec<_>>(), ["infra", "work"]);
    let stale = BTreeMap::from([("other".to_owned(), 1usize)]);
    assert_eq!(state.existing_tags(&stale).count(), 0);

    assert!(state.rename_tag("work", "Deep Work"));
    assert!(state.is_tag_pinned("deep work"));
    assert!(!state.is_tag_pinned("work"));
    assert!(state.delete_tag("deep work"));
    assert!(!state.delete_tag("deep work"));
}

#[test]
fn old_preferences_without_pins_load_as_defaults_and_round_trip() {
    use super::super::preferences::Preferences;

    let legacy: Preferences = serde_json::from_str(r#"{"recentWorkspaces":["/ws/a"]}"#).expect("legacy JSON");
    assert_eq!(legacy.pinned, PinnedState::default());

    let mut current = legacy;
    assert!(current.pinned.toggle_workspace("/ws/a"));
    assert!(current.pinned.toggle_tag("work"));
    let saved = serde_json::to_string(&current).expect("serialize preferences");
    assert!(saved.contains("\"pinned\""), "the new field is persisted once written");
    let reloaded: Preferences = serde_json::from_str(&saved).expect("reload preferences");
    assert_eq!(reloaded.pinned, current.pinned);
    assert_eq!(reloaded.recent_workspaces, ["/ws/a".to_owned()]);
}

#[test]
fn caps_bound_each_persisted_collection() {
    let mut state = PinnedState::default();
    for index in 0..MAX_PINNED_WORKSPACES {
        assert!(state.toggle_workspace(&format!("/p/{index}")));
    }
    assert!(!state.toggle_workspace("/p/overflow"));
    assert!(state.toggle_workspace("/p/0"), "unpinning at the cap still works");
    assert!(state.toggle_workspace("/p/overflow"));

    let mut threads = PinnedState::default();
    for index in 0..MAX_PINNED_THREADS {
        assert!(threads.toggle_thread("/work", &format!("t-{index}")));
    }
    assert!(!threads.toggle_thread("/other", "overflow"));
    assert!(threads.toggle_thread("/work", "t-0"));
    assert!(threads.toggle_thread("/other", "overflow"));
}
