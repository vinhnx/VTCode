//! Text deltas on the live stream, and reads that survive cancellation.
use std::error::Error;
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use tokio::io::BufReader;
use vtcode_exec_events::{ThreadEvent, ThreadItemDetails};

use super::super::*;
use super::item_update;

fn thread_text(event: &LiveEvent) -> Option<&str> {
    let LiveEvent::Thread(event) = event else { return None };
    let ThreadEvent::ItemUpdated(update) = event.event() else {
        return None;
    };
    match &update.item.details {
        ThreadItemDetails::AgentMessage(message) => Some(&message.text),
        _ => None,
    }
}

/// The next entry if it is available without waiting.
fn ready(receiver: &LiveEventReceiver) -> Option<LiveEvent> {
    match pin!(receiver.recv_live()).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(event) => event,
        Poll::Pending => None,
    }
}

#[tokio::test]
async fn text_deltas_merge_within_the_interval_and_need_no_later_event() {
    let (sender, receiver) = live_event_channel(4);
    sender.publish_text_delta("item", 3, "a").expect("publish");
    let first = LiveEvent::TextDelta {
        item_id: "item".into(),
        offset: 3,
        delta: "a".into(),
    };
    assert_eq!(ready(&receiver), Some(first), "the first delta leaves at once");

    sender.publish_text_delta("item", 4, "b").expect("publish");
    assert_eq!(ready(&receiver), None, "a delta inside the interval waits for more text");
    sender.publish_text_delta("item", 5, "cd").expect("publish");
    let merged = LiveEvent::TextDelta {
        item_id: "item".into(),
        offset: 4,
        delta: "bcd".into(),
    };
    let received = tokio::time::timeout(std::time::Duration::from_secs(5), receiver.recv_live()).await;
    assert_eq!(received.expect("the interval releases the text"), Some(merged));
}

#[tokio::test]
async fn queued_event_releases_the_text_before_it() {
    let (sender, receiver) = live_event_channel(4);
    sender.publish_text_delta("item", 0, "a").expect("publish");
    assert!(ready(&receiver).is_some());
    sender.publish_text_delta("item", 1, "b").expect("publish");
    sender.publish(item_update("other", "text")).expect("publish");
    assert!(matches!(ready(&receiver), Some(LiveEvent::TextDelta { offset: 1, .. })));
    assert_eq!(ready(&receiver).as_ref().and_then(thread_text), Some("text"));
}

#[tokio::test]
async fn pending_snapshot_and_text_delta_share_one_entry() {
    let (sender, receiver) = live_event_channel(4);
    sender.publish(item_update("item", "abc")).expect("publish");
    sender.publish_text_delta("item", 3, "de").expect("publish");
    sender.publish_text_delta("item", 9, "lost").expect("a gap is not an error");
    assert_eq!(receiver.recv_live().await.as_ref().and_then(thread_text), Some("abcde"));

    sender.publish_text_delta("item", 5, "f").expect("publish");
    sender.publish(item_update("item", "abcdefg")).expect("publish");
    assert_eq!(receiver.recv_live().await.as_ref().and_then(thread_text), Some("abcdefg"));
    drop(sender);
    assert_eq!(receiver.recv_live().await, None);
}

#[test]
fn cursor_sends_only_text_the_client_lacks() {
    let suffix = |offset, text| TextDelivery::Suffix { item_id: "item", offset, text };
    let mut cursor = TextStreamCursor::default();
    assert_eq!(cursor.extend("item", 0, "early"), None, "no snapshot announced the item");
    assert_eq!(cursor.observe(item_update("item", "abcd").event()), TextDelivery::Event);
    assert_eq!(cursor.extend("item", 4, "e"), Some((4, "e")));
    assert_eq!(cursor.extend("item", 4, "ef"), Some((5, "f")), "text already sent is cut");
    assert_eq!(cursor.extend("item", 9, "x"), None, "a gap waits for a snapshot");
    assert_eq!(cursor.observe(item_update("item", "abcdef").event()), suffix(6, ""), "the client holds this text");
    assert_eq!(cursor.observe(item_update("item", "abcdefg").event()), suffix(6, "g"), "only new text is sent");
    assert_eq!(
        cursor.observe(item_update("item", "abcXefg").event()),
        TextDelivery::Event,
        "rewritten text is resent"
    );
    assert_eq!(cursor.extend("item", 7, "hijklmn"), Some((7, "hijklmn")));
    let doubled = item_update("item", "abcXefghijklmn");
    assert_eq!(cursor.observe(doubled.event()), TextDelivery::Event, "a doubled message is resent");
}

#[tokio::test]
async fn frame_reader_keeps_a_partial_line_when_a_read_is_cancelled() -> Result<(), Box<dyn Error>> {
    use tokio::io::AsyncWriteExt;
    let (mut writer, reader) = tokio::io::duplex(64);
    let mut frames = FrameReader::new(BufReader::new(reader));
    writer.write_all(b"{\"first\":").await?;
    let cancelled = tokio::time::timeout(std::time::Duration::from_millis(5), frames.read()).await;
    assert!(cancelled.is_err(), "the line is incomplete");
    writer.write_all(b"1}\n{}\n").await?;
    assert_eq!(frames.read().await?, Some(br#"{"first":1}"#.to_vec()));
    assert_eq!(frames.read().await?, Some(b"{}".to_vec()));
    Ok(())
}
