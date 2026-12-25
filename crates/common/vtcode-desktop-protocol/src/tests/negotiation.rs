use super::*;

#[test]
fn negotiation_selects_server_version_and_rejects_major_mismatch() {
    let range = ProtocolRange {
        minimum: ProtocolVersion { major: 1, minor: 0 },
        maximum: PROTOCOL_VERSION,
    };
    assert_eq!(range.negotiate(PROTOCOL_VERSION), Ok(PROTOCOL_VERSION));
    let tracked_only: WorkspaceReviewParams =
        serde_json::from_value(serde_json::json!({"requestId":"old-client"})).unwrap();
    assert!(!tracked_only.include_untracked);
    assert_eq!(tracked_only.compare, WorkspaceReviewComparison::Uncommitted);
    let with_untracked: WorkspaceReviewParams =
        serde_json::from_value(serde_json::json!({"requestId":"new-client","includeUntracked":true})).unwrap();
    assert!(with_untracked.include_untracked);
    assert!(matches!(
        ProtocolRange {
            minimum: ProtocolVersion { major: 2, minor: 0 },
            maximum: ProtocolVersion { major: 2, minor: 1 }
        }
        .negotiate(PROTOCOL_VERSION),
        Err(ProtocolError::IncompatibleVersion { .. })
    ));
}

#[test]
fn neighbouring_releases_negotiate_the_older_version() {
    let version = |major, minor| ProtocolVersion { major, minor };
    let range = |minimum, maximum| ProtocolRange { minimum, maximum };
    let server = range(version(1, 56), version(1, 57));
    for (client, expected) in [
        (range(version(1, 56), version(1, 56)), Some(version(1, 56))),
        (range(version(1, 57), version(1, 57)), Some(version(1, 57))),
        (range(version(1, 0), version(1, 60)), Some(version(1, 57))),
        (range(version(1, 55), version(1, 55)), None),
        (range(version(1, 58), version(1, 60)), None),
        (range(version(2, 0), version(2, 0)), None),
        (range(version(1, 57), version(2, 0)), None),
    ] {
        assert_eq!(client.negotiate_range(server).ok(), expected, "{client:?}");
    }
    // The previous release's service answers with its only version.
    assert_eq!(SUPPORTED_PROTOCOLS.negotiate(version(1, 56)), Ok(version(1, 56)));
    assert!(!SUPPORTED_PROTOCOLS.contains(version(1, 55)));
}
