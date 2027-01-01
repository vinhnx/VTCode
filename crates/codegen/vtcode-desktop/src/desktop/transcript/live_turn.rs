//! Identity of a turn that runs, or ran, in this window.

use gpui_kit::SharedString;

use super::TranscriptItem;

/// The rows of one live turn carry the id the service gave it, the id it was
/// recorded under, or both. A turn the agent starts on its own gets no service
/// id, and a turn started by an older service names no recorded one. The empty
/// identity is no turn and contains no row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::desktop) struct LiveTurn {
    service: Option<SharedString>,
    recorded: Option<SharedString>,
}

impl LiveTurn {
    pub(in crate::desktop) fn new(service: Option<&str>, recorded: Option<&str>) -> Self {
        let id = |id: Option<&str>| id.map(|id| id.to_owned().into());
        Self { service: id(service), recorded: id(recorded) }
    }

    pub(super) fn of(row: &TranscriptItem) -> Self {
        Self {
            service: row.turn_id.clone(),
            recorded: row.canonical_turn_id.clone(),
        }
    }

    pub(in crate::desktop) fn is_none(&self) -> bool {
        self.service.is_none() && self.recorded.is_none()
    }

    pub(super) fn service_id(&self) -> Option<&str> {
        self.service.as_deref()
    }

    pub(super) fn contains(&self, row: &TranscriptItem) -> bool {
        (self.service.is_some() && self.service == row.turn_id)
            || (self.recorded.is_some() && self.recorded == row.canonical_turn_id)
    }
}

/// A turn known by its service id alone.
impl From<&str> for LiveTurn {
    fn from(id: &str) -> Self {
        Self::new(Some(id), None)
    }
}
