//! One changes card per request. A request is a turn the user started plus the
//! turns the agent then started on its own (continuations, corrections,
//! retries, plan approvals).

use super::recorded::RowTurn;
use super::turn::summarize_turn_files;
use super::*;
use std::collections::HashSet;

/// The files behind one changes card.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::desktop) struct ChangedFiles {
    pub(in crate::desktop) files: Vec<TurnFile>,
    pub(in crate::desktop) totals: Option<(u64, u64)>,
    pub(in crate::desktop) incomplete: bool,
}

impl Transcript {
    /// A turn started. `None` is a turn whose origin was not recorded, which
    /// joins no request.
    pub(in crate::desktop) fn begin_request_turn(&mut self, turn: Option<(&str, bool)>) {
        self.current_request = turn.map(|(turn_id, from_user)| {
            self.current_request
                .take()
                .filter(|_| !from_user)
                .unwrap_or_else(|| turn_id.to_owned().into())
        });
    }

    /// The live turn ended: its rows belong to the request it worked on.
    pub(in crate::desktop) fn end_request_turn(&mut self, turn: &LiveTurn) {
        let Some(request) = self.current_request.clone() else {
            return;
        };
        for item in self.items.iter_mut().filter(|item| turn.contains(item)) {
            item.request_id = Some(request.clone());
        }
    }

    /// Restored rows join the request of their turn. A live turn that starts
    /// next can still belong to the last one.
    pub(in crate::desktop) fn restore_requests(&mut self, requests: &HashMap<&str, &str>, last: Option<&str>) {
        for item in &mut self.items {
            if let Some(request) = item.canonical_turn_id.as_deref().and_then(|turn| requests.get(turn)) {
                item.request_id = Some((*request).to_owned().into());
            }
        }
        if self.current_request.is_none() {
            self.current_request = last.map(|request| request.to_owned().into());
        }
    }

    /// Whether another row's card lists the edits of this row's whole request.
    pub(super) fn has_request_card(&self, row: &TranscriptItem) -> bool {
        row.request_id.is_some()
            && self
                .items
                .iter()
                .any(|item| item.request_files.is_some() && item.request_id == row.request_id)
    }

    /// Show one card, on its newest answer, for each request whose edits span
    /// several turns. The turn that still runs waits for its answer.
    pub(in crate::desktop) fn combine_request_cards(&mut self, running_turn: &LiveTurn, incomplete: bool) {
        let mut requests: HashMap<&str, (Vec<usize>, Vec<usize>)> = HashMap::new();
        for (index, item) in self.items.iter().enumerate() {
            let Some(request) = item.request_id.as_deref() else {
                continue;
            };
            if running_turn.contains(item) {
                continue;
            }
            if item.diff.as_ref().is_some_and(|diff| !diff.failed) {
                requests.entry(request).or_default().1.push(index);
            } else if !item.turn_files.is_empty() {
                requests.entry(request).or_default().0.push(index);
            }
        }
        let combined: Vec<_> = requests
            .into_values()
            .filter_map(|(mut answers, changes)| {
                let newest = answers.pop()?;
                let turn = RowTurn::of(self.items.get(newest)?);
                let rows = || changes.iter().filter_map(|index| self.items.get(*index));
                if rows().all(|row| turn.contains(row)) {
                    return None;
                }
                let incomplete = incomplete
                    || answers
                        .iter()
                        .chain([&newest])
                        .filter_map(|index| self.items.get(*index))
                        .any(|answer| answer.turn_files_incomplete);
                let (files, totals, incomplete) = summarize_turn_files(rows(), incomplete);
                Some((newest, answers, changes, ChangedFiles { files, totals, incomplete }))
            })
            .collect();
        for (newest, answers, changes, files) in combined {
            for index in answers.into_iter().chain(changes) {
                if let Some(item) = self.items.get_mut(index) {
                    item.request_files = None;
                    if item.is_diff() {
                        item.turn_files.clear();
                    }
                }
                self.set_card_covered(index, true);
            }
            self.set_card_covered(newest, false);
            if let Some(item) = self.items.get_mut(newest)
                && item.request_files.as_deref() != Some(&files)
            {
                item.request_files = Some(Box::new(files));
                self.bump_revision();
                self.layout_changes
                    .push(TranscriptLayoutChange::RemeasureItems(newest..newest + 1));
            }
        }
    }

    /// Give each restored request without a summarized answer one card for its
    /// applied edits, on the last of them. Such requests were blocked, failed
    /// or interrupted. The turn that still runs, `running_turn`, waits for its
    /// answer.
    ///
    /// Restored edits follow every loaded message, so those of a `displaced`
    /// turn, which ended before the newest loaded one, would sit below an
    /// answer they do not belong to. They get no card; the Changes tab lists
    /// them, and so does their answer once its history page loads.
    pub(in crate::desktop) fn share_unanswered_change_cards(
        &mut self,
        running_turn: &LiveTurn,
        displaced: &HashSet<&str>,
        incomplete: bool,
    ) {
        let running: Vec<_> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.is_applied_change() && running_turn.contains(item))
            .map(|(index, _)| index)
            .collect();
        for index in running {
            self.set_card_covered(index, true);
        }
        let mut answered: HashSet<&str> = HashSet::new();
        let mut unanswered: HashMap<&str, (Vec<usize>, bool)> = HashMap::new();
        for (index, item) in self.items.iter().enumerate() {
            let Some(turn) = item.canonical_turn_id.as_deref() else {
                continue;
            };
            let request = item.request_id.as_deref().unwrap_or(turn);
            if running_turn.contains(item) {
                let _new = answered.insert(request);
            }
            if item.is_applied_change() {
                let (changes, in_place) = unanswered.entry(request).or_default();
                changes.push(index);
                *in_place |= !displaced.contains(turn);
            } else if !item.turn_files.is_empty() {
                let _new = answered.insert(request);
            }
        }
        let shared: Vec<_> = unanswered
            .into_iter()
            .filter(|(request, (changes, in_place))| !answered.contains(request) && (changes.len() > 1 || !in_place))
            .map(|(_, (changes, in_place))| {
                let summary = in_place.then(|| {
                    let rows = changes.iter().filter_map(|index| self.items.get(*index));
                    let (files, totals, incomplete) = summarize_turn_files(rows, incomplete);
                    ChangedFiles { files, totals, incomplete }
                });
                (changes, summary)
            })
            .collect();
        for (changes, summary) in shared {
            self.share_card(changes, summary);
        }
    }

    /// A live turn ended. Without an answer to sum them up, its applied edits
    /// share one card on the last of them. A lone edit needs none when its tool
    /// row links to it. Settling a turn again rebuilds its card.
    pub(in crate::desktop) fn settle_unanswered_turn(&mut self, turn: &LiveTurn) {
        let rows = || self.items.iter().enumerate().filter(|(_, item)| turn.contains(item));
        let changes: Vec<_> = rows()
            .filter(|(_, item)| item.is_applied_change())
            .map(|(index, _)| index)
            .collect();
        let Some(first) = changes.first() else {
            return;
        };
        let request = rows().find_map(|(_, item)| item.request_id.clone());
        let summarized = self.later_request_card(request.as_ref(), *first).is_some()
            || rows().any(|(_, item)| !item.is_diff() && !item.turn_files.is_empty());
        for index in &changes {
            let Some(item) = self.items.get_mut(*index) else {
                continue;
            };
            if item.request_id.is_none() {
                item.request_id.clone_from(&request);
            }
            if !item.turn_files.is_empty() {
                item.turn_files.clear();
                item.turn_file_totals = None;
                item.turn_files_incomplete = false;
                self.layout_changes
                    .push(TranscriptLayoutChange::RemeasureItems(*index..*index + 1));
            }
        }
        self.bump_revision();
        if summarized {
            self.share_card(changes, None);
            return;
        }
        if let [index] = changes[..] {
            let linked = self
                .items
                .get(index)
                .and_then(|change| change.id.strip_suffix(":changes"))
                .and_then(|call| self.position_by_id(call))
                .and_then(|call| self.items.get(call))
                .is_some_and(|call| call.edit_path.is_some());
            self.set_card_covered(index, linked);
            return;
        }
        let rows = changes.iter().filter_map(|index| self.items.get(*index));
        let (files, totals, incomplete) = summarize_turn_files(rows, false);
        self.share_card(changes, Some(ChangedFiles { files, totals, incomplete }));
    }

    /// A row changed. When it reports an edit of a turn that already ended, the
    /// card that turn left behind has to list the edit too.
    pub(in crate::desktop) fn settle_late_change(&mut self, row_id: &str, running_turn: &LiveTurn) {
        let Some(change) = self
            .change_row(row_id)
            .filter(|row| row.is_applied_change() && !running_turn.contains(row))
        else {
            return;
        };
        let turn = LiveTurn::of(change);
        self.settle_unanswered_turn(&turn);
        self.refresh_answer_summary(&turn);
        let first = self
            .items
            .iter()
            .position(|item| item.is_applied_change() && turn.contains(item));
        let card = first.and_then(|first| {
            let request = self.items.get(first)?.request_id.as_ref();
            self.later_request_card(request, first)
        });
        if let Some(incomplete) = card.map(|card| card.incomplete) {
            self.combine_request_cards(running_turn, incomplete);
        }
    }

    /// The request's card, when its answer follows the row at `index`. Such a
    /// card lists that row's turn; an earlier answer knows nothing of it.
    fn later_request_card(&self, request: Option<&SharedString>, index: usize) -> Option<&ChangedFiles> {
        let request = request?;
        self.items
            .iter()
            .skip(index)
            .filter(|item| item.request_id.as_ref() == Some(request))
            .find_map(|item| item.request_files.as_deref())
    }

    /// Cover `changes`, except that the last one shows `summary` when given.
    fn share_card(&mut self, mut changes: Vec<usize>, summary: Option<ChangedFiles>) {
        let last = summary.and_then(|summary| Some((changes.pop()?, summary)));
        for index in changes {
            self.set_card_covered(index, true);
        }
        let Some((last, ChangedFiles { files, totals, incomplete })) = last else {
            return;
        };
        // Its tool row may link to this edit, but the card now shows them all.
        self.set_card_covered(last, false);
        if let Some(item) = self.items.get_mut(last) {
            item.turn_files = files;
            item.turn_file_totals = totals;
            item.turn_files_incomplete = incomplete;
        }
        self.bump_revision();
        self.layout_changes.push(TranscriptLayoutChange::RemeasureItems(last..last + 1));
    }
}
