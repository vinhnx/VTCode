use super::*;

#[test]
fn format_bytes_scales_through_units() {
    assert_eq!(format_bytes(0), "0 bytes");
    assert_eq!(format_bytes(1), "1 byte");
    assert_eq!(format_bytes(172), "172 bytes");
    assert_eq!(format_bytes(1024), "1 KB");
    assert_eq!(format_bytes(1536), "1.5 KB");
    assert_eq!(format_bytes(172 * 1024 * 1024 + 1024 * 103), "172.1 MB");
    assert_eq!(format_bytes(15 * 1024 * 1024 * 1024 + 1024 * 1024 * 103), "15.1 GB");
    assert_eq!(format_bytes(2 * 1024 * 1024 * 1024 * 1024), "2 TB");
}

#[test]
fn storage_usage_data_pairs_each_label_value_and_color_once() {
    let summary = protocol::StorageSummary {
        state_dir: String::new(),
        workspace: String::new(),
        sessions_bytes: 11,
        sessions_count: 1,
        worktrees_bytes: 22,
        worktrees_count: 2,
        memory_bytes: 33,
        other_bytes: 44,
        total_bytes: 110,
    };
    let series = [
        Hsla { h: 0.0, s: 1.0, l: 0.5, a: 1.0 },
        Hsla { h: 0.25, s: 1.0, l: 0.5, a: 1.0 },
        Hsla { h: 0.5, s: 1.0, l: 0.5, a: 1.0 },
        Hsla { h: 0.75, s: 1.0, l: 0.5, a: 1.0 },
    ];
    let data = storage_usage_data(&summary, series);
    assert_eq!(
        data.iter().map(|datum| datum.label.as_str()).collect::<Vec<_>>(),
        ["Sessions", "Worktrees", "Session memory", "Other"]
    );
    assert_eq!(data.iter().map(|datum| datum.bytes).collect::<Vec<_>>(), [11, 22, 33, 44]);
    assert_eq!(data.iter().map(|datum| datum.color).collect::<Vec<_>>(), series);
    assert_eq!(data.iter().map(|datum| datum.bytes).sum::<u64>(), summary.total_bytes);
}

#[test]
fn review_order_sorts_oldest_first_with_unknown_last() {
    let sessions = [
        SessionSummary {
            session_id: "new".into(),
            title: None,
            workspace: String::new(),
            completed: true,
            resumable: true,
            size_bytes: 0,
            updated_at: Some(200),
            needs_attention: None,
        },
        SessionSummary {
            session_id: "unknown".into(),
            title: None,
            workspace: String::new(),
            completed: true,
            resumable: true,
            size_bytes: 0,
            updated_at: None,
            needs_attention: None,
        },
        SessionSummary {
            session_id: "old".into(),
            title: None,
            workspace: String::new(),
            completed: true,
            resumable: true,
            size_bytes: 0,
            updated_at: Some(100),
            needs_attention: None,
        },
    ];
    let ordered: Vec<_> = review_order(&sessions)
        .into_iter()
        .map(|session| session.session_id.as_str())
        .collect();
    assert_eq!(ordered, ["old", "new", "unknown"]);
}

#[test]
fn format_archive_date_renders_iso_or_placeholder() {
    assert_eq!(format_archive_date(None), "—");
    assert_eq!(format_archive_date(Some(1_792_022_400)), "2026-10-15");
}
