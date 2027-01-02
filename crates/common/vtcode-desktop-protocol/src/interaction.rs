//! Runtime interaction request/response DTOs.

use serde::{Deserialize, Serialize};

/// Host hotkey signalled back to the service mid-interaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InteractionHotkey {
    /// Open the pending plan draft in the service-configured external editor.
    LaunchEditor,
}

/// User response to a pending runtime interaction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct InteractionResponse {
    /// Selected choice identities grouped by ordered wizard step.
    #[serde(default)]
    pub choice_id_groups: Vec<Vec<String>>,
    /// Session owning the interaction.
    pub session_id: String,
    /// Turn that raised the interaction.
    pub turn_id: String,
    /// Opaque interaction identity provided by the service.
    pub interaction_id: String,
    /// Opaque choice identity provided by the service, if selecting an option.
    pub choice_id: Option<String>,
    /// Opaque identities selected for each step in a wizard interaction.
    #[serde(default)]
    pub choice_ids: Vec<String>,
    /// Free-form answer for text questions.
    pub text: Option<String>,
    /// Free-form answers for each ordered wizard step.
    #[serde(default)]
    pub answer_texts: Vec<Option<String>>,
    /// Whether the interaction was explicitly cancelled by the user.
    #[serde(default)]
    pub cancelled: bool,
    /// Host hotkey signal for a mid-interaction action. `None` for ordinary
    /// choice/cancel responses; `Some` asks the service to act mid-interaction
    /// (e.g. open the plan editor) and follow up with a new request.
    #[serde(default)]
    pub hotkey: Option<InteractionHotkey>,
}

/// Interaction request sent from the service to the desktop client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InteractionRequest {
    /// Session owning the interaction.
    pub session_id: String,
    /// Turn that raised the interaction.
    pub turn_id: String,
    /// Opaque interaction identity.
    pub interaction_id: String,
    /// Kind of interaction required.
    pub kind: InteractionKind,
    /// Whether the runtime expects an ordered wizard response.
    #[serde(default)]
    pub wizard: bool,
    /// Dialog title or question prompt.
    pub title: String,
    /// Supporting text shown by the client.
    pub details: Vec<String>,
    /// Available choices, preserving each runtime's opaque identity.
    pub choices: Vec<InteractionChoice>,
    /// Ordered multi-step questions when the runtime request is a wizard.
    #[serde(default)]
    pub steps: Vec<InteractionStep>,
    /// Optional selected choice identity.
    pub selected_choice_id: Option<String>,
    /// Optional selected choice identities, one per wizard step.
    #[serde(default)]
    pub selected_choice_ids: Vec<String>,
    /// Full plan markdown for `PlanApproval` prompts, normalized the same
    /// way as the transcript copy. `None` for other kinds and for payloads
    /// from older services; clients hide plan-expansion UI rather than
    /// guessing.
    #[serde(default)]
    pub plan_markdown: Option<String>,
}

/// One ordered step in a question or approval wizard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InteractionStep {
    /// Allow independent checkbox selections.
    #[serde(default)]
    pub multi_select: bool,
    /// Initially checked identities for this step.
    #[serde(default)]
    pub selected_choice_ids: Vec<String>,
    /// Step label.
    pub title: String,
    /// Question or instruction for this step.
    pub question: String,
    /// Choices preserving exact service-issued identities.
    pub choices: Vec<InteractionChoice>,
    /// Optional selected identity.
    pub selected_choice_id: Option<String>,
    /// Whether the client may submit a free-form answer.
    pub allow_freeform: bool,
    /// Label for the free-form answer field (`None` keeps the client's own copy).
    #[serde(default)]
    pub freeform_label: Option<String>,
    /// Placeholder hint inside the free-form answer field.
    #[serde(default)]
    pub freeform_placeholder: Option<String>,
    /// Initial free-form answer pre-filled when the step first shows.
    #[serde(default)]
    pub freeform_default: Option<String>,
    /// Render the free-form answer masked (secret entry).
    #[serde(default)]
    pub mask_input: bool,
}

/// Interaction category understood by native clients.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InteractionKind {
    /// A tool or policy approval decision.
    Approval,
    /// Plan approval decision.
    PlanApproval,
    /// User-facing question requiring a response.
    Question,
    /// Non-security choice picker.
    Choice,
    /// Unsupported or informational transient request.
    Other,
}

/// One display label paired with a stable opaque identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InteractionChoice {
    /// Opaque identity returned unchanged by the client.
    pub id: String,
    /// User-facing label.
    pub label: String,
    /// Optional supporting description.
    pub description: Option<String>,
    /// Whether the service recommends this option.
    pub recommended: bool,
}

#[cfg(test)]
mod tests {
    use super::InteractionStep;

    /// Payloads from services predating the free-form presentation fields
    /// must still decode, with the new fields at their neutral defaults.
    #[test]
    fn step_payload_without_freeform_presentation_fields_defaults() {
        let legacy = r#"{
            "multiSelect": false,
            "selectedChoiceIds": [],
            "title": "Scope",
            "question": "Which scope?",
            "choices": [],
            "selectedChoiceId": null,
            "allowFreeform": true
        }"#;
        let step: InteractionStep = serde_json::from_str(legacy).expect("legacy payload decodes");
        assert_eq!(step.freeform_label, None);
        assert_eq!(step.freeform_placeholder, None);
        assert_eq!(step.freeform_default, None);
        assert!(!step.mask_input);
    }

    #[test]
    fn step_freeform_presentation_fields_round_trip() {
        let step = InteractionStep {
            multi_select: false,
            selected_choice_ids: Vec::new(),
            title: "Timeout".into(),
            question: "How long?".into(),
            choices: Vec::new(),
            selected_choice_id: None,
            allow_freeform: true,
            freeform_label: Some("Custom note".into()),
            freeform_placeholder: Some("Timeout ms".into()),
            freeform_default: Some("25600".into()),
            mask_input: true,
        };
        let encoded = serde_json::to_string(&step).expect("encode step");
        let decoded: InteractionStep = serde_json::from_str(&encoded).expect("decode step");
        assert_eq!(decoded, step);
    }
}
