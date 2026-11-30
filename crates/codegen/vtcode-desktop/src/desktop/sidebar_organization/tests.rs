use super::*;

fn session(id: &str, workspace: &str, updated_at: Option<u64>) -> SessionSummary {
    SessionSummary {
        session_id: id.to_owned(),
        title: None,
        workspace: workspace.to_owned(),
        completed: true,
        resumable: true,
        size_bytes: 0,
        updated_at,
    }
}

fn sessions() -> Vec<SessionSummary> {
    vec![
        session("fresh-unpinned", "beta", Some(50)),
        session("old-unpinned", "alpha", Some(10)),
        session("pinned-one", "alpha", Some(20)),
        session("pinned-two", "alpha", Some(40)),
        session("unknown", "alpha", None),
    ]
}

fn pinned() -> PinnedState {
    let mut pins = PinnedState::default();
    assert!(pins.toggle_thread("alpha", "pinned-one"));
    assert!(pins.toggle_thread("alpha", "pinned-two"));
    pins
}

#[test]
fn default_projection_leads_pins_in_pin_order_and_borrows_without_pins() {
    let all = sessions();
    let pins = pinned();
    let tags = ProjectTagsState::default();
    let organization = SidebarOrganization::default();

    let visible = visible_sessions(&all, &pins, &tags, None, &organization);
    let ids = visible.iter().map(|session| session.session_id.as_str()).collect::<Vec<_>>();
    assert_eq!(
        ids,
        ["pinned-two", "pinned-one", "fresh-unpinned", "old-unpinned", "unknown"],
        "pins lead in most-recently-pinned order, then server recency"
    );

    let empty_pins = PinnedState::default();
    let borrowed = visible_sessions(&all, &empty_pins, &tags, None, &organization);
    assert!(matches!(borrowed, Cow::Borrowed(_)), "common path must not clone");
}

#[test]
fn last_updated_sort_reorders_pins_without_changing_the_pin_section() {
    let all = sessions();
    let pins = pinned();
    let tags = ProjectTagsState::default();
    let organization = SidebarOrganization {
        sort: ThreadSort::LastUpdated,
        ..Default::default()
    };

    let visible = visible_sessions(&all, &pins, &tags, None, &organization);
    let ids = visible.iter().map(|session| session.session_id.as_str()).collect::<Vec<_>>();
    assert_eq!(&ids[..2], &["pinned-two", "pinned-one"], "pinned threads stay in one section but follow recency");
    assert_eq!(ids[2], "fresh-unpinned", "unpinned threads still follow the pins");
    let rows = sidebar_rows(&visible, &pins, &organization);
    assert!(
        rows.first()
            .is_some_and(|row| matches!(row, SidebarRow::PinnedSection { count: 2, start: 0 })),
        "sort must not break the pinned section boundary"
    );
}

#[test]
fn filters_intersect_tags_pins_and_workspace_scope() {
    let all = sessions();
    let mut pins = pinned();
    assert!(pins.toggle_thread("beta", "fresh-unpinned"));
    let mut tags = ProjectTagsState::default();
    assert!(tags.add_tag("alpha", "work"));
    assert!(tags.add_tag("beta", "work"));
    assert!(tags.add_tag("beta", "personal"));
    let mut organization = SidebarOrganization {
        pinned_only: true,
        current_workspace_only: true,
        ..Default::default()
    };
    tags.active.push("personal".to_owned());

    let visible = visible_sessions(&all, &pins, &tags, Some("beta"), &organization);
    let ids = visible.iter().map(|session| session.session_id.as_str()).collect::<Vec<_>>();
    assert_eq!(ids, ["fresh-unpinned"], "all three filters must agree");
    assert!(organization.has_filters(true));

    assert!(organization.clear_filters(&mut tags));
    assert!(tags.active.is_empty());
    let visible = visible_sessions(&all, &pins, &tags, Some("beta"), &organization);
    assert_eq!(visible.len(), all.len(), "cleared filters restore every thread");
    assert!(!organization.clear_filters(&mut tags), "a second clear is a no-op");
}

#[test]
fn by_project_puts_current_workspace_first_and_flat_has_no_headers() {
    let all = sessions();
    let pins = pinned();
    let tags = ProjectTagsState::default();
    let mut organization = SidebarOrganization {
        grouping: ThreadGrouping::ByProject,
        ..Default::default()
    };

    let visible = visible_sessions(&all, &pins, &tags, Some("alpha"), &organization);
    let rows = sidebar_rows(&visible, &pins, &organization);
    let sections = rows.iter().filter_map(|row| match row {
        SidebarRow::ProjectSection { workspace, count, .. } => Some((workspace.as_str(), *count)),
        _ => None,
    });
    assert_eq!(
        sections.collect::<Vec<_>>(),
        vec![("alpha", 4), ("beta", 1)],
        "grouping must merge workspaces that are not adjacent in the server list"
    );
    let ids = visible.iter().map(|session| session.session_id.as_str()).collect::<Vec<_>>();
    assert_eq!(
        ids,
        ["pinned-two", "pinned-one", "old-unpinned", "unknown", "fresh-unpinned"],
        "current workspace leads and pins lead inside it"
    );

    organization.grouping = ThreadGrouping::Flat;
    let visible = visible_sessions(&all, &pins, &tags, Some("alpha"), &organization);
    let rows = sidebar_rows(&visible, &pins, &organization);
    assert!(rows.iter().all(|row| matches!(row, SidebarRow::Session { .. })));
}

#[test]
fn section_headers_keep_keyboard_scroll_alignment() {
    let all = sessions();
    let pins = pinned();
    let tags = ProjectTagsState::default();
    let organization = SidebarOrganization::default();
    let visible = visible_sessions(&all, &pins, &tags, None, &organization);
    let rows = sidebar_rows(&visible, &pins, &organization);
    assert_eq!(rows.len(), visible.len() + 2, "pinned and recent headers are interleaved");
    assert_eq!(row_index_for_session(&rows, 0), 1, "first session starts after the pinned header");
    assert_eq!(row_index_for_session(&rows, 2), 4, "recent section adds another header");
    assert_eq!(rows[4].element_id(), "sidebar-session-2");
}
