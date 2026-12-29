use super::*;
use crate::agent::runloop::unified::turn::session::slash_commands::{
    GoalOverrideConsent, SharedGoalTracker, commit_goal_command,
};
use vtcode_core::core::agent::steering::{FollowUpSteer, SteeringMessage};
use vtcode_desktop_protocol::slash_command::GoalSlashCommand;

/// Answers every request with the next scripted reply; the last one repeats.
#[derive(Clone)]
struct ScriptedProvider {
    requests: Arc<AtomicUsize>,
    replies: Arc<Vec<&'static str>>,
    /// Goal to stop before the first reply, as `update_goal` or `/goal pause` does.
    stops: Option<SharedGoalTracker>,
}

#[async_trait::async_trait]
impl uni::LLMProvider for ScriptedProvider {
    fn name(&self) -> &str {
        "openai"
    }

    fn supports_streaming(&self) -> bool {
        false
    }

    async fn generate(&self, request: uni::LLMRequest) -> Result<uni::LLMResponse, uni::LLMError> {
        if let Some(goal) = &self.stops {
            goal.lock()
                .await
                .pause_with_message(vtcode_memory::GoalPauseReason::ModelBlocked, "pick a color".into());
        }
        let index = self.requests.fetch_add(1, Ordering::SeqCst).min(self.replies.len() - 1);
        Ok(uni::LLMResponse {
            content: Some(self.replies[index].to_string()),
            model: request.model,
            tool_calls: None,
            usage: None,
            finish_reason: uni::FinishReason::Stop,
            reasoning: None,
            reasoning_details: None,
            organization_id: None,
            request_id: None,
            tool_references: Vec::new(),
            compaction: None,
        })
    }

    fn supported_models(&self) -> Vec<String> {
        vec!["noop-model".to_string()]
    }

    fn validate_request(&self, _request: &uni::LLMRequest) -> Result<(), uni::LLMError> {
        Ok(())
    }
}

struct GoalTurnRun {
    outcome: super::super::TurnLoopOutcome,
    requests: usize,
    history: Vec<uni::Message>,
    rendered: String,
}

/// Run a turn that `/goal` joins while it is busy, with open tracker steps:
/// the state of `session-vtcode-20261229T065408Z`. `recovered` marks a turn in
/// which the harness had already paused tools and given them back.
async fn run_turn_steered_into_a_goal(replies: Vec<&'static str>, recovered: bool) -> GoalTurnRun {
    run_goal_turn(replies, recovered, false).await
}

async fn run_goal_turn(replies: Vec<&'static str>, recovered: bool, goal_stops: bool) -> GoalTurnRun {
    let requests = Arc::new(AtomicUsize::new(0));
    let mut backing = TestTurnProcessingBacking::new().await;
    backing.set_vt_cfg_for_test(vtcode_core::config::loader::VTCodeConfig::default());
    backing.set_provider(Box::new(ScriptedProvider {
        requests: requests.clone(),
        replies: Arc::new(replies),
        stops: goal_stops.then(|| backing.goal_tracker().clone()),
    }));
    let prompt = commit_goal_command(
        &mut *backing.goal_tracker().lock().await,
        &GoalSlashCommand::Set { objective: "ship it".into() },
        0,
        GoalOverrideConsent::Unconfirmed,
    )
    .expect("set goal")
    .submit
    .expect("activation prompt");
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    backing.set_steering_receiver(receiver);
    sender
        .send(SteeringMessage::FollowUpInput(FollowUpSteer::new(prompt)))
        .expect("steer the goal");

    let mut history = vec![uni::Message::user("fix the header".to_string())];
    let outcome = {
        let ctx = backing.turn_loop_context();
        ctx.tool_registry.begin_tracker_request(true);
        ctx.tool_registry
            .execute_tool(
                "task_tracker",
                json!({"action": "create", "title": "Header", "items": ["Patch header", "Run tests"]}),
            )
            .await
            .expect("adopted tracker");
        if recovered {
            ctx.harness_state.activate_recovery("navigation churn");
            ctx.harness_state.resume_after_navigation_synthesis();
        }
        run_turn_loop(&mut history, ctx).await.expect("goal turn")
    };
    GoalTurnRun {
        outcome,
        requests: requests.load(Ordering::SeqCst),
        history,
        rendered: backing.rendered_inline_output(),
    }
}

#[tokio::test]
async fn goal_blocked_reply_ends_the_turn_instead_of_looping_into_the_text_cap() {
    const BLOCKED: &str = "GOAL BLOCKED: choose which header color ships";
    let run = run_turn_steered_into_a_goal(vec![BLOCKED], false).await;

    assert!(matches!(run.outcome.result, TurnLoopResult::Completed { .. }));
    assert_eq!(run.requests, 1, "an explicit blocked claim must not be re-prompted");
    assert_eq!(run.outcome.final_model_response.as_deref(), Some(BLOCKED), "settlement must see the claim");
    assert_eq!(run.rendered.matches(BLOCKED).count(), 1, "{}", run.rendered);
    assert!(run.outcome.capped_model_response.is_none());
}

#[tokio::test]
async fn blocked_claim_after_a_tool_pause_is_questioned_once_then_settles() {
    const STALE: &str = "GOAL BLOCKED: repository editing became unavailable this turn";
    let run = run_turn_steered_into_a_goal(vec![STALE], true).await;

    assert!(matches!(run.outcome.result, TurnLoopResult::Completed { .. }));
    assert_eq!(run.requests, 2, "one retry, then the claim stands");
    assert_eq!(run.outcome.final_model_response.as_deref(), Some(STALE), "the repeated claim settles the goal");
    let question = run
        .history
        .iter()
        .position(|message| {
            message.role == uni::MessageRole::System
                && message.content.as_text().starts_with("Tools are available now.")
        })
        .expect("the retry must tell the model what changed");
    assert_eq!(run.history[question - 1].content.as_text(), STALE, "the correction follows the claim it answers");
    assert!(
        !run.rendered.contains("repeated replies"),
        "a settled claim is not a runaway loop: {}",
        run.rendered
    );
}

#[tokio::test]
async fn achieved_claim_with_open_tracker_steps_is_questioned_once_then_settles() {
    const ACHIEVED: &str = "GOAL ACHIEVED: header patched";
    let run = run_turn_steered_into_a_goal(vec![ACHIEVED], false).await;

    assert_eq!(run.requests, 2);
    assert_eq!(run.outcome.final_model_response.as_deref(), Some(ACHIEVED));
}

#[tokio::test]
async fn capped_commentary_is_kept_apart_from_completion_evidence() {
    const STATUS: &str = "Let me continue with the header patch.";
    let run = run_turn_steered_into_a_goal(vec![STATUS], false).await;

    assert_eq!(run.requests, 2);
    assert!(run.outcome.final_model_response.is_none());
    assert_eq!(run.outcome.capped_model_response.as_deref(), Some(STATUS));
}

#[tokio::test]
async fn a_goal_stopped_mid_turn_is_not_re_prompted_for_tracker_steps() {
    const HANDOFF: &str = "The header needs a color choice before it ships.";
    let run = run_goal_turn(vec![HANDOFF], false, true).await;

    assert!(matches!(run.outcome.result, TurnLoopResult::Completed { .. }));
    assert_eq!(run.requests, 1, "the goal already stopped; open steps must not restart it");
    assert_eq!(run.outcome.final_model_response.as_deref(), Some(HANDOFF));
}
