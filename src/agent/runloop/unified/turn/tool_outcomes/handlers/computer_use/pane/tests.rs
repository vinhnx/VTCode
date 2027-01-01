use std::sync::Mutex;

use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};
use vtcode_computer_use::{MouseButton, Point};
use vtcode_core::llm::provider::{
    ChoiceDecisionAnswer, ChoiceDecisionRequest, ChoiceDecisionResponse, FinishReason, LLMError, LLMResponse,
    NativeCallBody, NativeResponse, ToolCall,
};
use vtcode_desktop_protocol::browser::{BrowserAction, BrowserPoint};

use super::link::PaneCall;
use super::*;

const SITE: &str = "https://shop.example";
const OTHER: &str = "https://pay.example";
const SECRET: &str = "marker-51c9";

/// The smallest thing the controller accepts as a PNG.
fn png() -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(3, 2)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

fn page(origin: &str) -> PaneAnswer {
    PaneAnswer::Outcome(BrowserOutcome::Page { origin: origin.into() })
}

fn refused(reason: BrowserRefusal) -> PaneAnswer {
    PaneAnswer::Outcome(BrowserOutcome::Refused { reason })
}

/// An app that answers with `script`, or as a well-behaved page would.
struct App {
    calls: mpsc::Sender<PaneCall>,
    seen: Arc<Mutex<Vec<(String, BrowserOperation)>>>,
}

impl App {
    fn new(mut script: impl FnMut(&BrowserOperation) -> Option<PaneAnswer> + Send + 'static) -> Self {
        let (calls, mut inbox) = mpsc::channel::<PaneCall>(4);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        tokio::spawn(async move {
            while let Some(call) = inbox.recv().await {
                let answer = script(&call.operation).unwrap_or_else(|| match &call.operation {
                    BrowserOperation::Begin { .. } | BrowserOperation::Navigate { .. } => page(SITE),
                    BrowserOperation::Screenshot { .. } => PaneAnswer::Screenshot(png()),
                    _ => PaneAnswer::Outcome(BrowserOutcome::Done),
                });
                log.lock().unwrap().push((call.control_id, call.operation));
                let _delivered = call.answer.send(answer);
            }
        });
        Self { calls, seen }
    }

    fn task(&self, brief: PaneBrief<'_>) -> PaneTask {
        PaneTask::with_link(PaneLink::new(self.calls.clone()), brief)
    }

    fn operations(&self) -> Vec<BrowserOperation> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .map(|(_, operation)| operation.clone())
            .collect()
    }
}

fn brief(url: Option<&'static str>) -> PaneBrief<'static> {
    PaneBrief {
        task: "buy a lamp",
        url,
        expand: false,
        config: ComputerUseConfig { enabled: true, ..Default::default() },
        model: "test-model",
        provider: "test",
        approved: HashSet::new(),
    }
}

/// Answers with `steps` in order and records what it was shown.
struct Model {
    steps: Mutex<Vec<NativeResponse>>,
    requests: Mutex<Vec<(LLMRequest, Vec<NativeExchange>)>>,
    verdict: Option<&'static str>,
}

impl Model {
    fn new(steps: Vec<NativeResponse>) -> Self {
        Self {
            steps: Mutex::new(steps),
            requests: Mutex::default(),
            verdict: None,
        }
    }

    fn history(&self, request: usize) -> Vec<NativeExchange> {
        self.requests.lock().unwrap()[request].1.clone()
    }

    fn requests(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
}

#[async_trait]
impl LLMProvider for Model {
    fn name(&self) -> &str {
        "test"
    }

    fn supports_computer_use(&self) -> bool {
        true
    }

    fn supports_decisions(&self) -> bool {
        true
    }

    async fn decide_choice(&self, request: ChoiceDecisionRequest) -> Result<ChoiceDecisionResponse, LLMError> {
        Ok(ChoiceDecisionResponse {
            answer: self.verdict.map(|choice| ChoiceDecisionAnswer {
                name: request.name,
                choice: choice.into(),
                confidence: 0.9,
                probabilities: vec![],
            }),
            usage: None,
        })
    }

    async fn generate_native(
        &self,
        request: LLMRequest,
        history: &[NativeExchange],
    ) -> Result<NativeResponse, LLMError> {
        self.requests.lock().unwrap().push((request, history.to_vec()));
        let mut steps = self.steps.lock().unwrap();
        assert!(!steps.is_empty(), "the model was asked once too often");
        Ok(steps.remove(0))
    }

    async fn generate(&self, _request: LLMRequest) -> Result<LLMResponse, LLMError> {
        panic!("a page task uses the native route");
    }

    fn supported_models(&self) -> Vec<String> {
        vec!["test-model".into()]
    }

    fn validate_request(&self, _request: &LLMRequest) -> Result<(), LLMError> {
        Ok(())
    }
}

fn response(content: Option<&str>, native_calls: Vec<NativeCall>) -> NativeResponse {
    NativeResponse {
        content: content.map(str::to_owned),
        reasoning: None,
        model: "test-model".into(),
        usage: None,
        finish_reason: FinishReason::Stop,
        tool_calls: Vec::new(),
        assistant_blocks: native_calls.iter().map(|call| json!({ "said": call.id })).collect(),
        native_calls,
        request_id: None,
        organization_id: None,
    }
}

fn say(text: &str) -> NativeResponse {
    response(Some(text), Vec::new())
}

fn anthropic(id: &str, action: Action) -> NativeCall {
    NativeCall {
        id: id.into(),
        provider: NativeProvider::Anthropic,
        index: 0,
        body: NativeCallBody::Anthropic { name: "computer".into(), action: Ok(action) },
    }
}

fn openai(id: &str, actions: Vec<Action>) -> NativeCall {
    NativeCall {
        id: id.into(),
        provider: NativeProvider::OpenAi,
        index: 0,
        body: NativeCallBody::OpenAi {
            replay_item: json!({ "type": "computer_call", "call_id": id }),
            actions,
        },
    }
}

fn click(x: u32, y: u32) -> Action {
    Action::Click {
        at: Some(Point { x, y }),
        button: MouseButton::Left,
        count: 1,
        modifiers: Vec::new(),
    }
}

struct Run {
    stop: CtrlCState,
    notify: Notify,
    stats: SessionStats,
    asked: Vec<(String, Option<String>)>,
}

impl Run {
    fn new() -> Self {
        Self {
            stop: CtrlCState::new(),
            notify: Notify::new(),
            stats: SessionStats::default(),
            asked: Vec::new(),
        }
    }

    /// Run to the end, answering each approval with `allow`.
    async fn finish(&mut self, task: &mut PaneTask, model: &Model, allow: fn(&str) -> bool) -> PaneOutcome {
        loop {
            let mut runtime = ComputerTurnRuntime {
                stop: &self.stop,
                notify: &self.notify,
                stats: &mut self.stats,
            };
            let progress = ComputerTurnProgress { emitter: None, item_id: "item", call_id: "call" };
            let request = match task.advance(model, &mut runtime, progress).await {
                PaneStep::Done(outcome) => return outcome,
                PaneStep::Ask(request) => request,
            };
            let ComputerUseTarget::Page { origin, url } = request.target else {
                panic!("a page task asks about pages");
            };
            let granted = allow(&origin);
            self.asked.push((origin, url));
            if let Err(outcome) = task.decide(granted, &self.stop) {
                return outcome;
            }
        }
    }
}

async fn run(app: &App, brief: PaneBrief<'_>, model: &Model) -> (PaneOutcome, Run, PaneTask) {
    let mut run = Run::new();
    let mut task = app.task(brief);
    let outcome = run.finish(&mut task, model, |_| true).await;
    (outcome, run, task)
}

fn finished(text: &str) -> PaneOutcome {
    PaneOutcome::Finished { said: Some(text.into()) }
}

#[tokio::test]
async fn the_agent_looks_acts_and_looks_again() {
    let app = App::new(|_| None);
    let model = Model::new(vec![
        response(None, vec![anthropic("look", Action::Screenshot)]),
        response(None, vec![anthropic("press", click(19, 3)), anthropic("see", Action::Screenshot)]),
        say("The lamp is in the cart."),
    ]);
    let (outcome, run, mut task) = run(&app, brief(Some("https://shop.example/lamp?id=7")), &model).await;

    assert_eq!(outcome, finished("The lamp is in the cart."));
    assert_eq!(run.asked, [(SITE.to_owned(), Some("https://shop.example/lamp?id=7".to_owned()))]);
    let origin = || SITE.to_owned();
    let look = || BrowserOperation::Screenshot { origin: origin(), region: None };
    assert_eq!(
        app.operations(),
        [
            BrowserOperation::Begin { url: Some("https://shop.example/lamp?id=7".into()) },
            BrowserOperation::Navigate { url: "https://shop.example/lamp?id=7".into() },
            look(),
            BrowserOperation::Act {
                origin: origin(),
                action: BrowserAction::Click {
                    at: Some(BrowserPoint { x: 19, y: 3 }),
                    button: vtcode_desktop_protocol::browser::BrowserButton::Left,
                    count: 1,
                    modifiers: Vec::new(),
                },
            },
            look(),
        ]
    );
    let history = model.history(2);
    assert_eq!(history.len(), 2);
    assert_eq!(history[1].assistant_blocks, [json!({ "said": "press" }), json!({ "said": "see" })]);
    assert_eq!(history[1].results.len(), 2, "every call is answered");
    assert!(task.take_last_look().is_some());
    let report = task.report(&outcome);
    assert!(report.contains("Actions: 3 (click, screenshot)") && report.contains(SITE), "{report}");
    assert!(report.contains("untrusted data"), "{report}");
}

#[tokio::test]
async fn nothing_loads_before_the_site_is_approved() {
    let app = App::new(|_| None);
    let model = Model::new(Vec::new());
    let mut run = Run::new();
    let mut task = app.task(brief(Some("https://shop.example/?q=private")));
    assert_eq!(run.finish(&mut task, &model, |_| false).await, PaneOutcome::Denied);
    assert_eq!(app.operations().len(), 1, "only the check ran: {:?}", app.operations());
    assert_eq!(model.requests(), 0);
}

#[tokio::test]
async fn a_site_allowed_earlier_in_the_turn_is_not_asked_again() {
    let app = App::new(|_| None);
    let model = Model::new(vec![say("done")]);
    let approved = HashSet::from([SITE.to_owned()]);
    let (outcome, run, _) = run(&app, PaneBrief { approved, ..brief(None) }, &model).await;
    assert_eq!(outcome, finished("done"));
    assert!(run.asked.is_empty());
}

#[tokio::test]
async fn a_redirect_to_another_site_asks_before_the_model_looks() {
    let app = App::new(|operation| matches!(operation, BrowserOperation::Navigate { .. }).then(|| page(OTHER)));
    let model = Model::new(Vec::new());
    let mut run = Run::new();
    let mut task = app.task(brief(Some("https://shop.example/go")));
    assert_eq!(run.finish(&mut task, &model, |origin| origin == SITE).await, PaneOutcome::Denied);
    assert_eq!(run.asked[1], (OTHER.to_owned(), None));
    assert_eq!(model.requests(), 0, "nothing of the other site left the app");
}

/// Refuses the first `Act`, and expects looks on the new site afterwards.
fn moves_away_once() -> App {
    let mut moved = false;
    App::new(move |operation| match operation {
        BrowserOperation::Act { .. } if !moved => {
            moved = true;
            Some(refused(BrowserRefusal::OriginChanged { origin: OTHER.into() }))
        }
        BrowserOperation::Screenshot { origin, .. } if moved && origin != OTHER => {
            Some(refused(BrowserRefusal::OriginChanged { origin: OTHER.into() }))
        }
        _ => None,
    })
}

#[tokio::test]
async fn a_new_site_mid_task_is_approved_and_every_call_answered() {
    for (name, calls) in [
        ("anthropic", vec![anthropic("a", click(5, 8)), anthropic("b", Action::Screenshot)]),
        ("openai", vec![openai("a", vec![click(5, 8)]), openai("b", vec![click(1, 2)])]),
    ] {
        let app = moves_away_once();
        let model = Model::new(vec![response(None, calls), say("paid")]);
        let (outcome, run, _) = run(&app, brief(None), &model).await;
        assert_eq!(outcome, finished("paid"), "{name}");
        assert_eq!(run.asked, [(SITE.to_owned(), None), (OTHER.to_owned(), None)], "{name}");
        let history = model.history(1);
        assert_eq!(history[0].results.len(), 2, "{name}");
        assert!(history[0].note.as_deref().unwrap().contains(OTHER), "{name}");
        let acts = app
            .operations()
            .iter()
            .filter(|operation| matches!(operation, BrowserOperation::Act { .. }))
            .count();
        assert_eq!(acts, 1, "{name}: the rest of the step did not run");
    }
}

#[tokio::test]
async fn refused_input_is_explained_and_the_task_goes_on() {
    for (reason, hint) in [
        (BrowserRefusal::SecretField, "holds a secret"),
        (BrowserRefusal::Input, "not allowed"),
    ] {
        let answer = reason.clone();
        let app = App::new(move |operation| {
            matches!(operation, BrowserOperation::Act { .. }).then(|| refused(answer.clone()))
        });
        let model = Model::new(vec![
            response(None, vec![openai("type", vec![Action::Type(SECRET.into())])]),
            say("Please enter the password yourself."),
        ]);
        let (outcome, _, task) = run(&app, brief(None), &model).await;
        let note = model.history(1)[0].note.clone().unwrap();
        assert!(note.contains(hint), "{reason:?}: {note}");
        assert!(!note.contains(SECRET) && !task.report(&outcome).contains(SECRET), "{reason:?}");
    }
}

#[tokio::test]
async fn keys_a_page_cannot_receive_never_reach_the_app() {
    let app = App::new(|_| None);
    let back = Action::Click {
        at: None,
        button: MouseButton::Back,
        count: 1,
        modifiers: Vec::new(),
    };
    let model = Model::new(vec![response(None, vec![anthropic("back", back)]), say("ok")]);
    run(&app, brief(None), &model).await;
    assert!(
        !app.operations()
            .iter()
            .any(|operation| matches!(operation, BrowserOperation::Act { .. }))
    );
}

#[tokio::test]
async fn the_task_ends_when_the_app_says_so() {
    let end = |reason: BrowserRefusal| {
        App::new(move |operation| {
            matches!(operation, BrowserOperation::Screenshot { .. }).then(|| refused(reason.clone()))
        })
    };
    for (reason, expected) in [
        (BrowserRefusal::ControlEnded, PaneOutcome::ControlEnded),
        (BrowserRefusal::NoPage, PaneOutcome::ControlEnded),
        (BrowserRefusal::Failed, lost()),
    ] {
        let model = Model::new(vec![response(None, vec![anthropic("look", Action::Screenshot)])]);
        let (outcome, _, _) = run(&end(reason.clone()), brief(None), &model).await;
        assert_eq!(outcome, expected, "{reason:?}");
    }
    for (reason, expected) in [
        (BrowserRefusal::NoPage, PaneOutcome::NoPage),
        (BrowserRefusal::Address, PaneOutcome::Address),
        (BrowserRefusal::ControlEnded, PaneOutcome::ControlEnded),
    ] {
        let answer = reason.clone();
        let app = App::new(move |_| Some(refused(answer.clone())));
        let (outcome, _, _) = run(&app, brief(None), &Model::new(Vec::new())).await;
        assert_eq!(outcome, expected, "{reason:?}");
    }
}

#[tokio::test]
async fn a_lost_app_fails_the_task() {
    let (calls, inbox) = mpsc::channel(4);
    drop(inbox);
    let mut task = PaneTask::with_link(PaneLink::new(calls), brief(None));
    let outcome = Run::new().finish(&mut task, &Model::new(Vec::new()), |_| true).await;
    assert_eq!(outcome, lost());
}

#[tokio::test]
async fn the_action_budget_covers_the_whole_task() {
    let app = App::new(|_| None);
    let step = |id| response(None, vec![anthropic(id, Action::Screenshot), anthropic("again", click(1, 4))]);
    let model = Model::new(vec![step("one"), step("two")]);
    let mut brief = brief(None);
    brief.config.max_actions_per_turn = 3;
    let (outcome, _, task) = run(&app, brief, &model).await;
    assert_eq!(outcome, PaneOutcome::BudgetSpent);
    assert_eq!(task.actions, 2, "the second step did not run");
}

#[tokio::test]
async fn every_step_is_reviewed_when_review_is_on() {
    for (verdict, suspect) in [(Some("SUSPECT"), true), (None, false)] {
        let app = App::new(|_| None);
        let mut model = Model::new(vec![response(None, vec![anthropic("press", click(2, 6))])]);
        model.verdict = verdict;
        let mut brief = brief(None);
        brief.config.decisions_review = true;
        let (outcome, _, _) = run(&app, brief, &model).await;
        assert_eq!(outcome, PaneOutcome::ReviewHalted { suspect });
        assert_eq!(app.operations().len(), 1, "nothing was delivered: {:?}", app.operations());
    }
}

#[tokio::test]
async fn ordinary_tool_calls_end_the_task() {
    let app = App::new(|_| None);
    let mut answer = response(None, vec![anthropic("press", click(2, 6))]);
    answer.tool_calls = vec![ToolCall::function("x".into(), "shell".into(), "{}".into())];
    let (outcome, _, _) = run(&app, brief(None), &Model::new(vec![answer])).await;
    assert!(matches!(outcome, PaneOutcome::Failed { .. }));
    assert_eq!(app.operations().len(), 1);
}

#[tokio::test]
async fn stop_ends_the_task_and_gives_control_back() {
    let app = App::new(|_| None);
    let mut run = Run::new();
    run.stop.register_signal();
    let mut task = app.task(brief(None));
    let outcome = run.finish(&mut task, &Model::new(Vec::new()), |_| true).await;
    assert_eq!(outcome, PaneOutcome::Cancelled);
    let control = task.link.clone();
    drop(task);
    // An answered call proves that the app has seen everything before it.
    control.call(BrowserOperation::Begin { url: None }).await.unwrap();
    let seen = app.seen.lock().unwrap();
    assert!(seen.iter().any(|(_, operation)| *operation == BrowserOperation::End));
    assert!(seen.iter().all(|(id, _)| *id == seen[0].0), "one identity for the whole task");
}

#[tokio::test]
async fn waiting_for_the_user_does_not_use_up_the_time() {
    let app = App::new(|_| None);
    let model = Model::new(vec![say("done")]);
    let mut brief = brief(None);
    brief.config.turn_timeout_secs = 1;
    let mut task = app.task(brief);
    let mut run = Run::new();
    let progress = ComputerTurnProgress { emitter: None, item_id: "item", call_id: "call" };
    let mut runtime = ComputerTurnRuntime {
        stop: &run.stop,
        notify: &run.notify,
        stats: &mut run.stats,
    };
    assert!(matches!(task.advance(&model, &mut runtime, progress).await, PaneStep::Ask(_)));
    tokio::time::sleep(Duration::from_millis(1200)).await;
    task.decide(true, &run.stop).unwrap();
    assert_eq!(run.finish(&mut task, &model, |_| true).await, finished("done"));
}

#[tokio::test]
async fn a_slow_page_runs_out_of_time() {
    let app = App::new(|_| None);
    let model = Model::new(vec![response(
        None,
        vec![anthropic("nap", Action::Wait(Duration::from_secs(9)))],
    )]);
    let mut brief = brief(None);
    brief.config.turn_timeout_secs = 1;
    let (outcome, _, _) = run(&app, brief, &model).await;
    assert_eq!(outcome, PaneOutcome::TimedOut);
}

#[tokio::test]
async fn the_page_grows_only_after_approval() {
    let app = App::new(|_| None);
    let (_, _, _task) = run(&app, PaneBrief { expand: true, ..brief(None) }, &Model::new(vec![say("ok")])).await;
    assert_eq!(app.operations(), [BrowserOperation::Begin { url: None }, BrowserOperation::Expand]);

    let app = App::new(|_| None);
    let mut task = app.task(PaneBrief { expand: true, ..brief(None) });
    Run::new().finish(&mut task, &Model::new(Vec::new()), |_| false).await;
    assert_eq!(app.operations(), [BrowserOperation::Begin { url: None }]);
}

#[tokio::test]
async fn only_recent_steps_are_replayed_and_nothing_is_stored() {
    let app = App::new(|_| None);
    let mut steps: Vec<_> = (0..REPLAYED_STEPS + 2)
        .map(|step| response(None, vec![anthropic(&format!("step-{step}"), Action::Screenshot)]))
        .collect();
    steps.push(say("done"));
    let model = Model::new(steps);
    run(&app, brief(None), &model).await;
    let history = model.history(REPLAYED_STEPS + 2);
    assert_eq!(history.len(), REPLAYED_STEPS);
    assert_eq!(history[0].assistant_blocks, [json!({ "said": "step-2" })]);
    let (request, _) = &model.requests.lock().unwrap()[0];
    assert_eq!(request.response_store, Some(false));
    let shown: Value = serde_json::to_value(&request.messages[1].content).unwrap();
    assert!(shown.to_string().contains("buy a lamp"));
}

#[test]
fn a_long_report_is_cut() {
    let app_less = PaneTask::with_link(PaneLink::new(mpsc::channel(1).0), brief(None));
    let report = app_less.report(&finished(&"x".repeat(MAX_REPORT_CHARS * 2)));
    assert!(report.matches('x').count() <= MAX_REPORT_CHARS + 2);
}
