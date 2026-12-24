//! Whether the running turn can still take a live steer.
//!
//! A turn drains the steering channel only while it runs. A steer sent after
//! that drain would wait in the channel, unanswered, until some later turn
//! starts. Handing off and closing share one lock, so every steer is either in
//! the channel before the close (and answered by the drain that follows it) or
//! refused here, which sends it to the ordinary queue.

use std::sync::{Mutex, PoisonError};

use super::CtrlCState;

#[derive(Default)]
pub(super) struct SteeringWindow(Mutex<bool>);

impl CtrlCState {
    pub(crate) fn open_steering_window(&self) {
        *self.steering_window.0.lock().unwrap_or_else(PoisonError::into_inner) = true;
    }

    /// Refuse later handoffs. The caller then drains and rejects what is
    /// already in the channel.
    pub(crate) fn close_steering_window(&self) {
        *self.steering_window.0.lock().unwrap_or_else(PoisonError::into_inner) = false;
    }

    /// Run `send` only while a turn can still answer the steer.
    pub(crate) fn hand_off_steer<T>(&self, send: impl FnOnce() -> T) -> Option<T> {
        let open = self.steering_window.0.lock().unwrap_or_else(PoisonError::into_inner);
        (*open).then(send)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steers_are_handed_off_only_while_the_window_is_open() {
        let state = CtrlCState::new();
        assert_eq!(state.hand_off_steer(|| 1), None, "no turn runs yet");
        state.open_steering_window();
        assert_eq!(state.hand_off_steer(|| 2), Some(2));
        state.close_steering_window();
        assert_eq!(state.hand_off_steer(|| 3), None, "the turn already drained the channel");
    }
}
