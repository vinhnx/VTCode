use std::sync::Mutex;
use std::time::Duration;

use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use vtcode_ui::tui::app::{InlineCommand, InlineListSelection};

use super::*;
use crate::agent::runloop::unified::url_guard::{URL_GUARD_APPROVE_ACTION, URL_GUARD_DENY_ACTION};

/// Links opened by the test that approves one.
static OPENED: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[expect(clippy::unnecessary_wraps, reason = "stands in for the fallible URL opener")]
fn record_open(url: &str) -> anyhow::Result<()> {
    OPENED.lock().expect("opened").push(url.to_owned());
    Ok(())
}

fn never_open(url: &str) -> anyhow::Result<()> {
    panic!("{url} was not approved");
}

struct Fixture {
    state: Arc<CtrlCState>,
    url: BusyUrl,
    handle: InlineHandle,
    renderer: AnsiRenderer,
    commands: UnboundedReceiver<InlineCommand>,
}

fn fixture(open: fn(&str) -> anyhow::Result<()>) -> Fixture {
    let state = Arc::new(CtrlCState::new());
    let (sender, commands) = unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    Fixture {
        url: BusyUrl { open, ..BusyUrl::new(Arc::clone(&state)) },
        renderer: AnsiRenderer::with_inline_ui_aside(handle.clone()),
        state,
        handle,
        commands,
    }
}

impl Fixture {
    fn ask(&mut self, url: &str) -> bool {
        self.url.ask(url.to_owned(), &mut self.renderer, &self.handle)
    }

    fn dialog_shown(&mut self) -> bool {
        std::iter::from_fn(|| self.commands.try_recv().ok())
            .any(|command| matches!(command, InlineCommand::ShowTransient { .. }))
    }
}

fn choose(action: &str) -> InlineEvent {
    InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Selection(
        InlineListSelection::ConfigAction(action.to_owned()),
    )))
}

#[tokio::test]
async fn an_approved_link_opens_while_the_turn_still_runs() {
    let mut fixture = fixture(record_open);
    let _turn = fixture.state.begin_turn();
    assert!(fixture.ask("https://example.com/approved"));
    assert!(fixture.dialog_shown());
    assert!(fixture.url.answer(&choose(URL_GUARD_APPROVE_ACTION), &fixture.handle));
    assert!(!fixture.state.is_mid_turn_dialog_open());
    tokio::time::timeout(Duration::from_secs(5), async {
        while OPENED.lock().expect("opened").is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the link opens");
    assert_eq!(*OPENED.lock().expect("opened"), ["https://example.com/approved"]);
}

#[tokio::test]
async fn anything_but_approval_closes_the_dialog_unopened() {
    for answer in [
        choose(URL_GUARD_DENY_ACTION),
        choose("other"),
        InlineEvent::Transient(TransientEvent::Cancelled),
        InlineEvent::Interrupt,
    ] {
        let mut fixture = fixture(never_open);
        let _turn = fixture.state.begin_turn();
        assert!(fixture.ask("https://example.com"));
        assert!(fixture.url.answer(&answer, &fixture.handle), "{answer:?}");
        assert!(!fixture.state.is_mid_turn_dialog_open(), "{answer:?}");
    }
}

#[tokio::test]
async fn a_link_clicked_behind_a_prompt_is_asked_about_after_it() {
    let mut fixture = fixture(never_open);
    let _turn = fixture.state.begin_turn();
    let prompt = fixture.state.begin_prompt().await;
    assert!(!fixture.ask("https://example.com"));
    assert!(!fixture.dialog_shown(), "the prompt keeps the input");
    let early = tokio::time::timeout(Duration::from_millis(20), fixture.url.retry()).await;
    assert!(early.is_err());
    drop(prompt);
    let url = tokio::time::timeout(Duration::from_secs(5), fixture.url.retry())
        .await
        .expect("the surface is free");
    assert!(fixture.ask(&url));
}

#[tokio::test]
async fn a_link_that_outlives_the_turn_goes_back_to_the_loop() {
    let mut fixture = fixture(never_open);
    assert!(!fixture.ask("https://example.com"));
    assert!(fixture.handle.has_deferred_event());
}

#[tokio::test]
async fn an_unsupported_link_is_refused() {
    let mut fixture = fixture(never_open);
    let _turn = fixture.state.begin_turn();
    assert!(!fixture.ask("javascript:alert(1)"));
    assert!(!fixture.dialog_shown());
}
