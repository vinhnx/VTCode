//! Questions the session asks through the wizard overlay.

use anyhow::Result;
use vtcode_tui_runtime::utils::ansi::MessageStyle;
use vtcode_ui::tui::app::{Freeform, InlineListSelection, WizardStep};

use crate::agent::runloop::ui_list::{self, Tone};
use crate::agent::runloop::unified::turn::Session;
use crate::agent::runloop::unified::wizard_modal::{WizardModalOutcome, show_wizard_modal_and_wait};

const TEXT_ANSWER_ID: &str = "session.text";
const CONFIRM_ACCEPT: &str = "session.confirm.accept";
const CONFIRM_CANCEL: &str = "session.confirm.cancel";

/// A question answered by typing.
pub(crate) struct TextQuestion<'a> {
    pub(crate) title: &'a str,
    pub(crate) question: &'a str,
    pub(crate) label: &'a str,
    pub(crate) placeholder: &'a str,
    /// Submitted when the field is left empty.
    pub(crate) default: Option<String>,
}

impl TextQuestion<'_> {
    fn into_step(self) -> WizardStep {
        let hint = if self.default.is_some() {
            "Press Enter to accept the default, or Tab to type a custom value."
        } else {
            "Press Tab to type text, then Enter to submit."
        };
        WizardStep {
            title: "Input".to_string(),
            question: self.question.to_string(),
            items: vec![ui_list::choice(
                "Submit",
                Some(hint.to_string()),
                Some(InlineListSelection::RequestUserInputAnswer {
                    question_id: TEXT_ANSWER_ID.to_string(),
                    selected: vec![],
                    other: Some(String::new()),
                }),
            )],
            freeform: Some(Freeform {
                label: Some(self.label.to_string()),
                placeholder: Some(self.placeholder.to_string()),
                default: self.default,
                mask: false,
            }),
            ..WizardStep::default()
        }
    }
}

impl Session<'_> {
    /// Ask every step in order. `None` when the user dismissed the wizard.
    pub(crate) async fn ask(
        &mut self,
        title: &str,
        steps: Vec<WizardStep>,
    ) -> Result<Option<Vec<InlineListSelection>>> {
        let outcome = show_wizard_modal_and_wait(
            &self.handle,
            &mut self.session,
            title.to_string(),
            steps,
            &self.ctrl_c_state,
            &self.ctrl_c_notify,
        )
        .await?;
        Ok(match outcome {
            WizardModalOutcome::Submitted(selections) => Some(selections),
            WizardModalOutcome::Cancelled { .. } => None,
        })
    }

    /// Ask for text. The trimmed answer may be empty; `None` means dismissed.
    pub(crate) async fn ask_text(&mut self, question: TextQuestion<'_>) -> Result<Option<String>> {
        let title = question.title;
        let selections = self.ask(title, vec![question.into_step()]).await?;
        Ok(selections.into_iter().flatten().find_map(|selection| match selection {
            InlineListSelection::RequestUserInputAnswer { other, .. } => {
                Some(other.unwrap_or_default().trim().to_string())
            }
            _ => None,
        }))
    }

    /// Ask for text and say so when the answer is empty.
    pub(crate) async fn ask_required_text(&mut self, question: TextQuestion<'_>) -> Result<Option<String>> {
        let answer = self.ask_text(question).await?;
        if answer.as_deref() == Some("") {
            self.renderer.line(MessageStyle::Info, "Input was empty. Nothing changed.")?;
            return Ok(None);
        }
        Ok(answer)
    }

    /// Ask for a yes. Dismissing the question counts as no.
    pub(crate) async fn confirm(
        &mut self,
        title: &str,
        question: String,
        accept: &str,
        accept_detail: &str,
    ) -> Result<bool> {
        let action = |id: &str| Some(InlineListSelection::ConfigAction(id.to_string()));
        let step = WizardStep {
            title: "Confirm".to_string(),
            question,
            items: vec![
                ui_list::action(
                    accept,
                    accept_detail.to_string(),
                    Some("Confirm".to_string()),
                    Tone::Accent,
                    action(CONFIRM_ACCEPT),
                ),
                ui_list::action(
                    "Cancel",
                    "Dismiss without changing anything.".to_string(),
                    None,
                    Tone::Neutral,
                    action(CONFIRM_CANCEL),
                ),
            ],
            ..WizardStep::default()
        };
        let selections = self.ask(title, vec![step]).await?.unwrap_or_default();
        Ok(selections
            .iter()
            .any(|selection| matches!(selection, InlineListSelection::ConfigAction(id) if id == CONFIRM_ACCEPT)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn freeform(default: Option<&str>) -> Freeform {
        TextQuestion {
            title: "Limit",
            question: "Enter the byte budget.",
            label: "Bytes",
            placeholder: "25600",
            default: default.map(str::to_string),
        }
        .into_step()
        .freeform
        .expect("text questions accept typing")
    }

    #[test]
    fn a_placeholder_is_shown_but_only_a_default_is_submitted() {
        assert_eq!(freeform(None).placeholder.as_deref(), Some("25600"));
        assert_eq!(freeform(None).default, None);
        assert_eq!(freeform(Some("512")).default.as_deref(), Some("512"));
    }
}
