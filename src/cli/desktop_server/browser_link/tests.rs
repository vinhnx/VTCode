use super::super::tests::{hermetic_workspace, test_service_context, test_startup_context};
use super::*;
use protocol::browser::BrowserRefusal;

struct Service {
    context: ServiceContext,
    outbound: mpsc::Receiver<OutboundNotification>,
    calls: mpsc::Sender<PaneCall>,
    _workspace: tempfile::TempDir,
}

async fn service() -> Service {
    let workspace = hermetic_workspace();
    let (context, outbound) =
        test_service_context(test_startup_context(workspace.path()), workspace.path().to_path_buf());
    {
        let mut state = context.state.lock().await;
        state.session_id = Some("session".into());
        state.active_turn_id = Some("turn".into());
    }
    let calls = spawn_browser_link(&context.state, context.notifications.clone());
    Service { context, outbound, calls, _workspace: workspace }
}

impl Service {
    async fn ask(&mut self, operation: BrowserOperation) -> (BrowserRequest, oneshot::Receiver<PaneAnswer>) {
        let (answer, answered) = oneshot::channel();
        let call = PaneCall { control_id: "control".into(), operation, answer };
        self.calls.send(call).await.unwrap();
        let sent = self.outbound.recv().await.unwrap();
        assert_eq!(sent.method(), protocol::method::BROWSER_REQUEST);
        (serde_json::from_value(sent.params()).unwrap(), answered)
    }

    async fn look(&mut self) -> (BrowserRequest, oneshot::Receiver<PaneAnswer>) {
        self.ask(BrowserOperation::Screenshot { origin: "https://example.com".into(), region: None })
            .await
    }

    async fn reply(&self, request: &BrowserRequest, outcome: BrowserOutcome) -> Result<()> {
        accept_reply(&self.context, reply_to(request, outcome)).await
    }

    async fn waiting(&self) -> usize {
        self.context.state.lock().await.browser_calls.waiting.len()
    }
}

fn reply_to(request: &BrowserRequest, outcome: BrowserOutcome) -> BrowserReply {
    BrowserReply {
        session_id: request.session_id.clone(),
        turn_id: request.turn_id.clone(),
        request_id: request.request_id.clone(),
        outcome,
    }
}

fn part(index: u32, total: u32, bytes: &[u8]) -> BrowserOutcome {
    BrowserOutcome::Part { index, total, data: STANDARD.encode(bytes) }
}

#[tokio::test]
async fn an_answer_reaches_its_request_once() {
    let mut service = service().await;
    let (first, first_answer) = service.look().await;
    let (second, second_answer) = service.look().await;
    assert_eq!((first.session_id.as_str(), first.turn_id.as_str()), ("session", "turn"));
    assert_ne!(first.request_id, second.request_id);

    let refused = BrowserOutcome::Refused { reason: BrowserRefusal::NoPage };
    service.reply(&second, refused.clone()).await.unwrap();
    service.reply(&first, BrowserOutcome::Done).await.unwrap();
    assert!(matches!(first_answer.await.unwrap(), PaneAnswer::Outcome(BrowserOutcome::Done)));
    assert!(matches!(second_answer.await.unwrap(), PaneAnswer::Outcome(outcome) if outcome == refused));
    assert!(service.reply(&first, BrowserOutcome::Done).await.is_err(), "a repeated answer is rejected");
}

#[tokio::test]
async fn screenshot_parts_join_in_order() {
    let mut service = service().await;
    let (request, answer) = service.look().await;
    service.reply(&request, part(0, 3, b"one-")).await.unwrap();
    service.reply(&request, part(1, 3, b"two-")).await.unwrap();
    service.reply(&request, part(2, 3, b"three")).await.unwrap();
    assert!(matches!(answer.await.unwrap(), PaneAnswer::Screenshot(png) if png == b"one-two-three"));
}

#[tokio::test]
async fn a_bad_part_loses_the_screenshot() {
    let largest = vec![7; MAX_BROWSER_PART_BYTES];
    let too_large = vec![7; MAX_BROWSER_PART_BYTES + 1];
    let raw = |data: &str| BrowserOutcome::Part { index: 0, total: 1, data: data.into() };
    let cases = [
        ("starts late", vec![part(1, 2, b"x")]),
        ("repeats", vec![part(0, 3, b"x"), part(0, 3, b"x")]),
        ("skips", vec![part(0, 3, b"x"), part(2, 3, b"x")]),
        ("changes its total", vec![part(0, 3, b"x"), part(1, 2, b"x")]),
        ("has no parts", vec![part(0, 0, b"x")]),
        ("has too many parts", vec![part(0, MAX_BROWSER_PARTS + 1, b"x")]),
        ("is too large", vec![part(0, 1, &too_large)]),
        ("is empty", vec![raw("")]),
        ("is not base64", vec![raw("***")]),
        ("ends early", vec![part(0, 2, b"x"), BrowserOutcome::Done]),
    ];
    for (name, outcomes) in cases {
        let mut service = service().await;
        let (request, answer) = service.look().await;
        let (last, before) = outcomes.split_last().unwrap();
        for outcome in before {
            service.reply(&request, outcome.clone()).await.unwrap();
        }
        assert!(service.reply(&request, last.clone()).await.is_err(), "a screenshot that {name} is rejected");
        assert!(answer.await.is_err(), "a screenshot that {name} is lost");
    }
    let mut service = service().await;
    let (request, answer) = service.look().await;
    service.reply(&request, part(0, 1, &largest)).await.unwrap();
    assert!(matches!(answer.await.unwrap(), PaneAnswer::Screenshot(png) if png == largest));
}

#[tokio::test]
async fn an_answer_for_another_turn_or_session_is_rejected() {
    let mut service = service().await;
    for field in ["session", "turn"] {
        let (request, answer) = service.look().await;
        let mut reply = reply_to(&request, BrowserOutcome::Done);
        match field {
            "session" => reply.session_id = "other".into(),
            _ => reply.turn_id = "other".into(),
        }
        assert!(accept_reply(&service.context, reply).await.is_err(), "wrong {field}");
        assert!(answer.await.is_err());
    }
    let (request, answer) = service.look().await;
    service.context.state.lock().await.active_turn_id = Some("next".into());
    assert!(service.reply(&request, BrowserOutcome::Done).await.is_err(), "the turn has moved on");
    assert!(answer.await.is_err());
}

#[tokio::test]
async fn ending_the_turn_loses_every_answer() {
    let mut service = service().await;
    let (request, answer) = service.look().await;
    assert_eq!(service.context.state.lock().await.take_active_turn("session").as_deref(), Some("turn"));
    assert!(answer.await.is_err());
    assert!(service.reply(&request, BrowserOutcome::Done).await.is_err());

    let (answer, answered) = oneshot::channel();
    let operation = BrowserOperation::Begin { url: None };
    service
        .calls
        .send(PaneCall { control_id: "control".into(), operation, answer })
        .await
        .unwrap();
    assert!(answered.await.is_err(), "no turn, no request");
    assert!(service.outbound.try_recv().is_err());
}

#[tokio::test]
async fn abandoned_requests_and_end_leave_nothing_waiting() {
    let mut service = service().await;
    let (_, answer) = service.look().await;
    assert_eq!(service.waiting().await, 1);
    drop(answer);
    let (request, _) = service.ask(BrowserOperation::End).await;
    assert_eq!(request.operation, BrowserOperation::End);
    assert_eq!(service.waiting().await, 0);
}

#[tokio::test]
async fn a_lost_app_loses_the_answer() {
    let service = service().await;
    drop(service.outbound);
    let (answer, answered) = oneshot::channel();
    let operation = BrowserOperation::Begin { url: None };
    service
        .calls
        .send(PaneCall { control_id: "control".into(), operation, answer })
        .await
        .unwrap();
    service.calls.closed().await;
    service.context.state.lock().await.browser_calls.clear();
    assert!(answered.await.is_err());
}
