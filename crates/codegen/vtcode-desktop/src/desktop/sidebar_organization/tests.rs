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
        needs_attention: None,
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

fn context<'a>(
    pins: &'a PinnedState,
    tags: &'a ProjectTagsState,
    current: Option<&'a str>,
) -> SidebarSectionContext<'a> {
    SidebarSectionContext {
        pins,
        tags,
        current_workspace: current,
        attention: &|session| session.needs_attention,
    }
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
    let rows = sidebar_rows(&visible, &context(&pins, &tags, None), &organization);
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
    let rows = sidebar_rows(&visible, &context(&pins, &tags, None), &organization);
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
    let rows = sidebar_rows(&visible, &context(&pins, &tags, None), &organization);
    assert!(rows.iter().all(|row| matches!(row, SidebarRow::Session { .. })));
}

#[test]
fn section_headers_keep_keyboard_scroll_alignment() {
    let all = sessions();
    let pins = pinned();
    let tags = ProjectTagsState::default();
    let organization = SidebarOrganization::default();
    let visible = visible_sessions(&all, &pins, &tags, None, &organization);
    let rows = sidebar_rows(&visible, &context(&pins, &tags, None), &organization);
    assert_eq!(rows.len(), visible.len() + 2, "pinned and recent headers are interleaved");
    assert_eq!(row_index_for_session(&rows, 0), 1, "first session starts after the pinned header");
    assert_eq!(row_index_for_session(&rows, 2), 4, "recent section adds another header");
    assert_eq!(rows[4].element_id(), "sidebar-session-2");
}

#[test]
fn custom_sections_partition_sessions_and_keep_keyboard_alignment() {
    let all = sessions();
    let pins = pinned();
    let tags = ProjectTagsState::default();
    let organization = SidebarOrganization {
        custom_sections: vec![
            CustomSection {
                id: "pins".to_owned(),
                label: "Pinned".to_owned(),
                filter: CustomSectionFilter::Pinned,
            },
            CustomSection {
                id: "current".to_owned(),
                label: "Current".to_owned(),
                filter: CustomSectionFilter::CurrentWorkspace,
            },
        ],
        ..Default::default()
    };
    let visible = visible_sessions(&all, &pins, &tags, None, &organization);
    let ctx = context(&pins, &tags, Some("beta"));
    let rows = sidebar_rows(&visible, &ctx, &organization);

    let session_rows = rows
        .iter()
        .filter_map(|row| match row {
            SidebarRow::Session { index, ordinal } => Some((*index, *ordinal)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(session_rows.len(), visible.len(), "every session appears exactly once");
    assert_eq!(
        session_rows.iter().map(|(_, ordinal)| *ordinal).collect::<Vec<_>>(),
        (0..visible.len()).collect::<Vec<_>>(),
        "aria ordinals remain contiguous across section headers"
    );
    assert_eq!(
        rows.iter()
            .filter(|row| matches!(row, SidebarRow::CustomSection { .. }))
            .count(),
        2
    );
    for (index, _) in session_rows {
        assert!(row_index_for_session(&rows, index) < rows.len());
    }
    assert!(rows.iter().any(|row| matches!(
        row,
        SidebarRow::CustomSection { id, count: 2, .. } if id == "pins"
    )));
    assert!(rows.iter().any(|row| matches!(
        row,
        SidebarRow::CustomSection { id, count: 1, .. } if id == "current"
    )));
}

#[test]
fn existing_preferences_without_custom_sections_keep_their_defaults() {
    let organization: SidebarOrganization = serde_json::from_str(
        r#"{"pinned_only":true,"current_workspace_only":false,"grouping":"flat","sort":"last_updated"}"#,
    )
    .expect("older preferences deserialize");
    assert!(organization.pinned_only);
    assert!(!organization.current_workspace_only);
    assert_eq!(organization.grouping, ThreadGrouping::Flat);
    assert_eq!(organization.sort, ThreadSort::LastUpdated);
    assert!(organization.custom_sections.is_empty());
}

#[test]
fn needs_attention_section_collects_flagged_threads_before_later_sections() {
    use vtcode_desktop_protocol::SessionAttentionKind;

    let mut all = sessions();
    for (session, kind) in all.iter_mut().filter_map(|session| match session.session_id.as_str() {
        "old-unpinned" => Some((session, SessionAttentionKind::Failed)),
        // Pinned, so the earlier attention section must win ownership.
        "pinned-one" => Some((session, SessionAttentionKind::AwaitingInput)),
        _ => None,
    }) {
        session.needs_attention = Some(kind);
    }
    let pins = pinned();
    let tags = ProjectTagsState::default();
    let organization = SidebarOrganization {
        custom_sections: vec![
            CustomSection {
                id: "inbox".to_owned(),
                label: "Needs attention".to_owned(),
                filter: CustomSectionFilter::NeedsAttention,
            },
            CustomSection {
                id: "pins".to_owned(),
                label: "Pinned".to_owned(),
                filter: CustomSectionFilter::Pinned,
            },
        ],
        ..Default::default()
    };
    let visible = visible_sessions(&all, &pins, &tags, None, &organization);
    let rows = sidebar_rows(&visible, &context(&pins, &tags, None), &organization);

    let header = rows
        .iter()
        .position(|row| matches!(row, SidebarRow::CustomSection { id, count: 2, .. } if id == "inbox"))
        .expect("attention section is rendered first with both flagged threads");
    assert_eq!(header, 0, "the first configured section leads the sidebar");
    let mut flagged = rows[header + 1..header + 3]
        .iter()
        .filter_map(|row| match row {
            SidebarRow::Session { index, .. } => visible.get(*index).map(|session| session.session_id.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    flagged.sort_unstable();
    assert_eq!(flagged, ["old-unpinned", "pinned-one"]);
    assert!(rows.iter().any(|row| matches!(
        row,
        SidebarRow::CustomSection { id, count: 1, .. } if id == "pins"
    )));
    assert!(
        serde_json::to_string(&CustomSectionFilter::NeedsAttention).is_ok_and(|json| json == "\"needs_attention\"")
    );
}

#[test]
fn a_lone_group_gets_no_heading_of_its_own() {
    let all = sessions();
    let pins = PinnedState::default();
    let tags = ProjectTagsState::default();
    let organization = SidebarOrganization::default();
    let visible = visible_sessions(&all, &pins, &tags, None, &organization);
    let rows = sidebar_rows(&visible, &context(&pins, &tags, None), &organization);
    assert_eq!(rows.len(), visible.len());
    assert!(rows.iter().all(|row| matches!(row, SidebarRow::Session { .. })));
    assert_eq!(row_index_for_session(&rows, 3), 3, "keyboard scroll follows the headerless list");
}
