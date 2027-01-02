//! Closed preference choices: saved by id, picked from a settings dropdown.

use gpui_kit::component::IndexPath;
use gpui_kit::component::searchable_list::SearchableListItem;
use gpui_kit::component::select::{SearchableVec, SelectState};
use gpui_kit::{App, IntoElement, SharedString, Window};

/// One of a fixed set of values that a preference can hold.
pub(crate) trait SavedChoice: Copy + Default + PartialEq + 'static {
    /// Every choice, in display order.
    const CHOICES: &'static [Self];
    /// Element id prefix of the dropdown rows.
    const ROW: &'static str;

    /// The id written to the preferences file.
    fn id(self) -> &'static str;

    /// Display label. Brand names are proper nouns and stay as they are.
    fn label(self) -> String;

    /// Parse a saved id. Missing or unknown values fall back to the default,
    /// so a corrupt preference never breaks the feature that reads it.
    fn from_saved(value: Option<&str>) -> Self {
        let id = value.unwrap_or_default().trim();
        Self::CHOICES
            .iter()
            .copied()
            .find(|choice| choice.id().eq_ignore_ascii_case(id))
            .unwrap_or_default()
    }
}

/// A dropdown row for one choice.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ChoiceOption<T>(pub(crate) T);

pub(crate) type ChoiceSelectState<T> = SelectState<SearchableVec<ChoiceOption<T>>>;

pub(crate) fn choice_options<T: SavedChoice>(choices: &[T]) -> SearchableVec<ChoiceOption<T>> {
    SearchableVec::new(choices.iter().copied().map(ChoiceOption).collect::<Vec<_>>())
}

pub(crate) fn choice_index<T: SavedChoice>(choices: &[T], selected: T) -> Option<IndexPath> {
    choices.iter().position(|choice| *choice == selected).map(IndexPath::new)
}

impl<T: SavedChoice> SearchableListItem for ChoiceOption<T> {
    type Value = T;

    fn title(&self) -> SharedString {
        self.0.label().into()
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        super::super::accessible_select_option(T::ROW, self.0.id(), self.title())
    }

    fn value(&self) -> &Self::Value {
        &self.0
    }

    fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        self.0.label().to_lowercase().contains(&query) || self.0.id().to_lowercase().contains(&query)
    }
}
