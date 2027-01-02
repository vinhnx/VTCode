use super::*;
use crate::agent::runloop::unified::state::CtrlCSignal;
use crate::agent::runloop::unified::turn::turn_processing::test_support::TestTurnProcessingBacking;

#[tokio::test]
async fn openrouter_login_returns_continue_when_ctrl_c_is_pending() {
    let mut backing = TestTurnProcessingBacking::new().await;
    assert!(matches!(backing.session.ctrl_c_state.register_signal(), CtrlCSignal::Cancel));

    let control = handle_oauth_login(&mut backing.session, OPENROUTER_PROVIDER)
        .await
        .expect("openrouter login should continue after cancel");

    assert!(matches!(control, SlashCommandControl::Continue));
}
