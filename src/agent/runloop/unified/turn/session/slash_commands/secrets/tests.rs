use super::*;
use std::time::Duration;
use vtcode_ui::tui::app::new_host_session;

/// The UI closes the masked prompt before it emits the value, which releases
/// input deferred before the prompt opened. That input must not be taken for
/// the secret, and the secret must not stay behind to be sent as a prompt.
#[tokio::test]
async fn deferred_prompt_is_never_stored_as_the_secret() {
    let mut host = new_host_session();
    let handle = host.session.handle.clone();
    handle
        .defer_event(InlineEvent::QueueSubmit("queued prompt".into()))
        .expect("defer prompt");
    handle.show_modal("Add or replace a key".into(), Vec::new(), None);
    handle.close_modal();
    host.input
        .send(InlineEvent::Submit("typed-value".into()))
        .expect("submit masked value");

    let value = tokio::time::timeout(
        Duration::from_secs(5),
        wait_for_secure_prompt_input(&handle, &mut host.session, &CtrlCState::new(), &Notify::new()),
    )
    .await
    .expect("the masked value must resolve the prompt");

    assert_eq!(value.as_deref(), Some("typed-value"));
    assert!(host.session.events.try_recv().is_err(), "the secret must not remain queued as input");
    assert!(
        matches!(host.session.next_event().await, Some(InlineEvent::QueueSubmit(input)) if input.text == "queued prompt"),
        "the deferred prompt must survive for the idle loop"
    );
}
