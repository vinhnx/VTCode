use super::*;
use vtcode_core::exec::events::{
    AgentMessageItem, ItemCompletedEvent, ItemStartedEvent, ItemUpdatedEvent, ThreadEvent, ThreadItem,
    ThreadItemDetails, VersionedThreadEvent,
};

fn message(text: &str) -> ThreadItem {
    ThreadItem {
        id: "message".into(),
        context: None,
        details: ThreadItemDetails::AgentMessage(AgentMessageItem { text: text.into() }),
    }
}

/// A client that applies frames in order holds exactly the provider's text,
/// and a snapshot that repeats held text costs only its new suffix.
#[tokio::test]
async fn streamed_text_reaches_the_client_once() {
    let state = std::sync::Arc::new(Mutex::new(ServerState {
        session_id: Some("session".into()),
        active_turn_id: Some("turn".into()),
        ..Default::default()
    }));
    let (commands, command_receiver) = mpsc::channel(1);
    let (events, event_receiver) = protocol::live_event_channel(8);
    let (notifications, mut received) = mpsc::channel(8);
    let _pump = spawn_session_pump(
        "session".into(),
        command_receiver,
        event_receiver,
        state,
        notifications,
        std::sync::Arc::new(Notify::new()),
        None,
    );
    let mut next = async || {
        let notification = timeout(Duration::from_secs(5), received.recv())
            .await
            .expect("a frame is due")
            .expect("open queue");
        (notification.method().to_owned(), notification.params())
    };
    let publish = |event| events.publish(VersionedThreadEvent::new(event)).expect("live channel");

    publish(ThreadEvent::ItemStarted(ItemStartedEvent { item: message("caf\u{e9} opening text") }));
    assert_eq!(next().await.0, protocol::method::THREAD_EVENT);

    events.publish_text_delta("message", 18, " and").expect("live channel");
    let (method, params) = next().await;
    assert_eq!(method, protocol::method::ITEM_TEXT_DELTA);
    assert_eq!(
        params,
        json!({ "sessionId": "session", "turnId": "turn", "itemId": "message", "offset": 18, "delta": " and" })
    );

    publish(ThreadEvent::ItemUpdated(ItemUpdatedEvent { item: message("caf\u{e9} opening text and more") }));
    let (method, params) = next().await;
    assert_eq!(method, protocol::method::ITEM_TEXT_DELTA, "the client already holds the rest");
    assert_eq!((&params["offset"], &params["delta"]), (&json!(22), &json!(" more")));

    publish(ThreadEvent::ItemCompleted(ItemCompletedEvent { item: message("caf\u{e9} opening text and more") }));
    let (method, params) = next().await;
    assert_eq!(method, protocol::method::THREAD_EVENT, "completion always carries the full message");
    assert_eq!(params["event"]["event"]["item"]["text"], "caf\u{e9} opening text and more");
    drop(commands);
}
