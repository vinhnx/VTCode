use super::*;

fn summary(id: &str, workspace: &str, updated_at: Option<u64>) -> SessionSummary {
    SessionSummary {
        session_id: id.to_string(),
        title: None,
        workspace: workspace.to_string(),
        completed: false,
        resumable: true,
        size_bytes: 0,
        updated_at,
        needs_attention: None,
    }
}

fn org(grouping: ThreadGrouping) -> SidebarOrganization {
    SidebarOrganization { grouping, ..Default::default() }
}

#[test]
fn rows_pin_current_workspace_first_then_sort_alphabetical() {
    let sessions = vec![
        summary("zeta-old", "/work/zeta", Some(3)),
        summary("alpha-old", "/work/alpha", Some(2)),
        summary("cur-old", "/work/current", Some(1)),
    ];
    let rows = browser_rows(&sessions, Some("/work/current"), &org(ThreadGrouping::ByProject), &PinnedState::default());
    let groups: Vec<&str> = rows
        .iter()
        .filter_map(|row| match row {
            BrowserRow::Group { label: BrowserGroup::Workspace(workspace), .. } => Some(workspace.as_str()),
            BrowserRow::Group { .. } => None,
            BrowserRow::Session { .. } => None,
        })
        .collect();
    assert_eq!(groups, vec!["/work/current", "/work/alpha", "/work/zeta"]);
}

#[test]
fn flat_grouping_drops_browser_section_headers() {
    let sessions = vec![
        summary("zeta-old", "/work/zeta", Some(3)),
        summary("alpha-old", "/work/alpha", Some(2)),
        summary("cur-old", "/work/current", Some(1)),
    ];
    let rows =
        visible_browser_rows(&sessions, Some("/work/current"), &org(ThreadGrouping::Flat), &PinnedState::default());
    assert_eq!(rows.len(), sessions.len(), "one list has no header rows");
    assert!(rows.iter().all(|row| matches!(row, BrowserRow::Session { .. })));
    assert_eq!(
        browser_session_order(&sessions, Some("/work/current"), &org(ThreadGrouping::Flat), &PinnedState::default())
            .len(),
        sessions.len(),
        "keyboard order skips nothing when there are no headers"
    );
}

#[test]
fn pinned_first_grouping_follows_the_shared_projection_order() {
    // Sessions arrive in the sidebar projection's order: pinned first.
    let sessions = vec![
        summary("pin-new", "/work/alpha", Some(20)),
        summary("pin-old", "/work/alpha", Some(10)),
        summary("plain-new", "/work/beta", Some(30)),
        summary("plain-old", "/work/beta", Some(5)),
    ];
    let mut pins = PinnedState::default();
    assert!(pins.toggle_thread("/work/alpha", "pin-old"));
    assert!(pins.toggle_thread("/work/alpha", "pin-new"));
    let rows = visible_browser_rows(&sessions, None, &org(ThreadGrouping::PinnedFirst), &pins);
    assert_eq!(
        rows,
        vec![
            BrowserRow::Group { label: BrowserGroup::Pinned, count: 2 },
            BrowserRow::Session { index: 0, ordinal: 0 },
            BrowserRow::Session { index: 1, ordinal: 1 },
            BrowserRow::Group { label: BrowserGroup::All, count: 2 },
            BrowserRow::Session { index: 2, ordinal: 2 },
            BrowserRow::Session { index: 3, ordinal: 3 },
        ],
        "pinned threads lead in pin order inside the browser, like the sidebar"
    );
}

#[test]
fn by_project_grouping_honors_the_shared_sort_inside_a_group() {
    let sessions = vec![
        summary("pinned-older", "/work/alpha", Some(20)),
        summary("pinned-newer", "/work/alpha", Some(10)),
    ];
    let mut pins = PinnedState::default();
    assert!(pins.toggle_thread("/work/alpha", "pinned-older"));
    assert!(pins.toggle_thread("/work/alpha", "pinned-newer"));
    let manual = SidebarOrganization {
        grouping: ThreadGrouping::ByProject,
        sort: ThreadSort::ManualOrder,
        ..Default::default()
    };
    let updated = SidebarOrganization {
        grouping: ThreadGrouping::ByProject,
        sort: ThreadSort::LastUpdated,
        ..Default::default()
    };
    let ids = |organization: &SidebarOrganization| -> Vec<&str> {
        browser_rows(&sessions, None, organization, &pins)
            .into_iter()
            .filter_map(|row| match row {
                BrowserRow::Session { index, .. } => Some(sessions[index].session_id.as_str()),
                BrowserRow::Group { .. } => None,
            })
            .collect()
    };
    assert_eq!(ids(&manual), ["pinned-newer", "pinned-older"]);
    assert_eq!(ids(&updated), ["pinned-older", "pinned-newer"]);
}

#[test]
fn rows_sort_newest_first_with_unknown_timestamps_last() {
    let sessions = vec![
        summary("unknown", "/work/main", None),
        summary("old", "/work/main", Some(10)),
        summary("new", "/work/main", Some(30)),
    ];
    let rows = browser_rows(&sessions, None, &org(ThreadGrouping::ByProject), &PinnedState::default());
    let order: Vec<&str> = rows
        .iter()
        .filter_map(|row| match row {
            BrowserRow::Session { index, .. } => Some(sessions[*index].session_id.as_str()),
            BrowserRow::Group { .. } => None,
        })
        .collect();
    assert_eq!(order, vec!["new", "old", "unknown"]);
}

#[test]
fn rows_break_recency_ties_by_session_id() {
    let sessions = vec![
        summary("b-id", "/work/main", Some(7)),
        summary("a-id", "/work/main", Some(7)),
    ];
    let rows = browser_rows(&sessions, None, &org(ThreadGrouping::ByProject), &PinnedState::default());
    let order: Vec<&str> = rows
        .iter()
        .filter_map(|row| match row {
            BrowserRow::Session { index, .. } => Some(sessions[*index].session_id.as_str()),
            BrowserRow::Group { .. } => None,
        })
        .collect();
    assert_eq!(order, vec!["a-id", "b-id"]);
}

#[test]
fn rows_count_groups_and_number_sessions_across_them() {
    let sessions = vec![
        summary("a1", "/work/alpha", Some(2)),
        summary("b1", "/work/beta", Some(1)),
        summary("a2", "/work/alpha", Some(3)),
    ];
    let rows = browser_rows(&sessions, None, &org(ThreadGrouping::ByProject), &PinnedState::default());
    assert_eq!(
        rows,
        vec![
            BrowserRow::Group {
                label: BrowserGroup::Workspace("/work/alpha".into()),
                count: 2
            },
            BrowserRow::Session { index: 2, ordinal: 0 },
            BrowserRow::Session { index: 0, ordinal: 1 },
            BrowserRow::Group {
                label: BrowserGroup::Workspace("/work/beta".into()),
                count: 1
            },
            BrowserRow::Session { index: 1, ordinal: 2 },
        ]
    );
}

#[test]
fn rows_stay_empty_without_sessions() {
    assert!(
        browser_rows(&[], Some("/work/current"), &org(ThreadGrouping::ByProject), &PinnedState::default()).is_empty()
    );
}

#[test]
fn compact_age_steps_through_units_at_both_sides_of_each_boundary() {
    const NOW: u64 = 10_000_000;
    let cases = [
        (0, "0s"),
        (59, "59s"),
        (60, "1m"),
        (3_599, "59m"),
        (3_600, "1h"),
        (86_399, "23h"),
        (86_400, "1d"),
        (86_400 * 45, "45d"),
    ];
    for (age, expected) in cases {
        assert_eq!(compact_age(Some(NOW - age), NOW).as_deref(), Some(expected), "age {age}");
    }
}

#[test]
fn compact_age_hides_unknown_timestamps_and_saturates_future_skew() {
    assert_eq!(compact_age(None, 1_000_000), None);
    assert_eq!(compact_age(Some(1_000_001), 1_000_000).as_deref(), Some("0s"));
}

#[test]
fn session_order_skips_group_headers_but_keeps_row_indices() {
    // Asymmetric groups (2 vs 1) so a header/index slip cannot hide.
    let sessions = vec![
        summary("a-old", "/work/alpha", Some(10)),
        summary("b-only", "/work/beta", Some(20)),
        summary("a-new", "/work/alpha", Some(30)),
    ];
    let order = browser_session_order(&sessions, None, &org(ThreadGrouping::ByProject), &PinnedState::default());
    assert_eq!(order, vec![(1, "a-new"), (2, "a-old"), (4, "b-only")]);
}

#[test]
fn session_order_pins_current_workspace_first() {
    let sessions = vec![
        summary("a-old", "/work/alpha", Some(10)),
        summary("b-only", "/work/beta", Some(20)),
        summary("a-new", "/work/alpha", Some(30)),
    ];
    let order =
        browser_session_order(&sessions, Some("/work/beta"), &org(ThreadGrouping::ByProject), &PinnedState::default());
    assert_eq!(order, vec![(1, "b-only"), (3, "a-new"), (4, "a-old")]);
}

#[test]
fn session_order_stays_empty_without_sessions() {
    assert!(
        browser_session_order(&[], Some("/work/current"), &org(ThreadGrouping::Flat), &PinnedState::default())
            .is_empty()
    );
}
