//! Durable interjection records must never carry credentials: picker answers
//! are not conversation input, and pasted secrets are redacted.

use super::*;
use crate::agent::runloop::unified::inline_events::driver::{interjected_event, interjection_for_event};
use vtcode_core::exec::events::{InterjectionSource, ThreadEvent};

/// Runtime-assembled Gemini-shaped key (`AIza` + 35 chars) so repository
/// scanners do not flag the fixture.
fn gemini_key() -> String {
    concat!("AIza", "SyD3mo_k3y-0123456789abcdefghijklmn").to_owned()
}

fn recorded_text(event: &ThreadEvent) -> String {
    match event {
        ThreadEvent::Interjected(event) => event.text.as_deref().cloned().unwrap_or_default(),
        other => panic!("expected an interjection, got {other:?}"),
    }
}

#[test]
fn picker_answers_are_not_recorded_as_interjections() {
    // Session 20261126T102924Z: `/model` opened the picker and the pasted
    // API key was persisted as an interjection.
    let key_entry = InlineEvent::Submit(gemini_key().into());
    assert!(interjection_for_event(&key_entry, true).is_none());
    assert!(interjection_for_event(&InlineEvent::WebmcpSubmit(gemini_key().into()), true).is_none());
}

#[test]
fn conversation_input_is_still_recorded_when_no_picker_is_open() {
    let direct = interjection_for_event(&InlineEvent::Submit("hello".into()), false);
    assert!(matches!(direct, Some((InterjectionSource::Direct, 0))));
    let webmcp = interjection_for_event(&InlineEvent::WebmcpSubmit("hello".into()), false);
    assert!(matches!(webmcp, Some((InterjectionSource::Queue, 0))));
    assert!(interjection_for_event(&InlineEvent::Submit("".into()), false).is_none());
    assert!(interjection_for_event(&InlineEvent::Interrupt, false).is_none());
}

#[test]
fn pasted_secrets_are_redacted_in_the_durable_record() {
    let key = gemini_key();
    let text =
        recorded_text(&interjected_event(InterjectionSource::Direct, 0, Some(&format!("use this key {key} please"))));
    assert!(!text.contains(&key), "raw key leaked: {text}");
    assert_eq!(text, "use this key [REDACTED_SECRET] please");

    let plain = recorded_text(&interjected_event(InterjectionSource::Queue, 0, Some("what is this project")));
    assert_eq!(plain, "what is this project");
}
