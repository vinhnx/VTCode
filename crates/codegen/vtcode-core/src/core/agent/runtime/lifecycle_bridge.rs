//! Bridge from streaming model progress to lifecycle events.

use super::*;

/// Receives `(item id, byte offset, text)` for text that no snapshot carried.
///
/// Snapshots are throttled because each one repeats the whole message. A live
/// surface that sets this sink shows every delta in between.
#[doc(hidden)]
pub type TextDeltaSink = Box<dyn FnMut(&str, usize, &str) + Send>;

/// Bridges streaming model progress events to the lifecycle event sink for real-time UI updates.
#[doc(hidden)]
pub struct StreamingLifecycleBridge {
    event_sink: Option<EventSink>,
    text_delta_sink: Option<TextDeltaSink>,
    assistant_item_id: String,
    reasoning_item_id: String,
    lifecycle: SharedLifecycleEmitter,
    /// Streamed tool calls keyed by provider call id, valued as
    /// `(harness item id, tool name)` so turn teardown can close items whose
    /// dispatch never happened with their real tool label.
    tool_call_item_ids: hashbrown::HashMap<String, (String, String)>,
    reasoning_stage: Option<String>,
    output: UpdateThrottle,
    reasoning: UpdateThrottle,
}

impl StreamingLifecycleBridge {
    /// Stable identity used for the assistant item emitted by this bridge.
    pub fn assistant_item_id(&self) -> &str {
        &self.assistant_item_id
    }

    /// Create a new bridge that emits lifecycle events to the provided sink.
    #[must_use]
    pub fn new(event_sink: Option<EventSink>, turn_id: &str, step: usize, attempt: usize) -> Self {
        Self {
            event_sink,
            text_delta_sink: None,
            assistant_item_id: format!("{turn_id}-step-{step}-assistant-stream-{attempt}"),
            reasoning_item_id: format!("{turn_id}-step-{step}-reasoning-stream-{attempt}"),
            lifecycle: SharedLifecycleEmitter::default(),
            tool_call_item_ids: hashbrown::HashMap::new(),
            reasoning_stage: None,
            output: UpdateThrottle::new(),
            reasoning: UpdateThrottle::new(),
        }
    }

    /// Send text between snapshots to `sink`.
    #[must_use]
    pub fn with_text_delta_sink(mut self, sink: Option<TextDeltaSink>) -> Self {
        self.text_delta_sink = sink;
        self
    }

    /// Forward a streaming progress event to the lifecycle emitter and sink.
    pub fn on_progress(&mut self, event: RuntimeModelProgress) {
        match event {
            RuntimeModelProgress::OutputDelta(delta) => self.push_assistant_delta(&delta),
            RuntimeModelProgress::ReasoningDelta(delta) => self.push_reasoning_delta(&delta),
            RuntimeModelProgress::ReasoningStage(stage) => self.update_reasoning_stage(stage),
            RuntimeModelProgress::ProviderActivity => {}
            RuntimeModelProgress::ToolCallStarted { call_id, name } => {
                self.start_tool_call(call_id, name);
            }
            RuntimeModelProgress::ToolCallDelta { call_id, delta } => {
                self.push_tool_call_delta(call_id, &delta);
            }
        }
    }

    /// Abort the streaming turn, marking all open items as failed and flushing events.
    pub fn abort(&mut self) {
        self.lifecycle.complete_open_text_items();
        self.lifecycle.complete_open_tool_calls_with_status(ToolCallStatus::Failed);
        self.emit_pending_events();
    }

    /// Complete all open text items gracefully and flush pending events.
    pub fn complete_open_items(&mut self) {
        // Flush the authoritative accumulated tool-call arguments before
        // closing text items so the UI sees the full streamed arguments even
        // when intermediate deltas were throttled (small tool calls).
        self.lifecycle.flush_open_tool_call_arguments();
        self.lifecycle.complete_open_text_items();
        self.emit_pending_events();
    }

    /// Take the mapping of tool call IDs to their `(lifecycle item id, tool
    /// name)`, leaving the map empty.
    #[must_use]
    pub fn take_streamed_tool_call_items(&mut self) -> hashbrown::HashMap<String, (String, String)> {
        std::mem::take(&mut self.tool_call_item_ids)
    }

    fn push_assistant_delta(&mut self, delta: &str) {
        if !self.lifecycle.append_assistant_delta(delta) {
            return;
        }

        let len = self.lifecycle.assistant_len();
        let now = Instant::now();
        let eager = self.output.is_first();
        if self.output.should_emit(len, eager, MIN_OUTPUT_UPDATE_BYTES, None, now)
            && self.lifecycle.emit_assistant_snapshot(Some(self.assistant_item_id.clone()))
        {
            self.output.record_at(len, now, eager);
            self.emit_pending_events();
        } else if self.lifecycle.assistant_started()
            && let Some(sink) = &mut self.text_delta_sink
        {
            sink(&self.assistant_item_id, len.saturating_sub(delta.len()), delta);
        }
    }

    fn push_reasoning_delta(&mut self, delta: &str) {
        if !self.lifecycle.append_reasoning_delta(delta) {
            return;
        }

        if !self.lifecycle.reasoning_started() {
            if self.lifecycle.emit_reasoning_snapshot(Some(self.reasoning_item_id.clone())) {
                self.reasoning.advance_to(self.lifecycle.reasoning_len());
                self.emit_pending_events();
            }
            return;
        }

        let len = self.lifecycle.reasoning_len();
        let now = Instant::now();
        if self
            .reasoning
            .should_emit(len, false, MIN_REASONING_UPDATE_BYTES, Some(MAX_REASONING_UPDATE_EVENTS), now)
            && self.lifecycle.emit_reasoning_snapshot(Some(self.reasoning_item_id.clone()))
        {
            self.reasoning.record_at(len, now, false);
            self.emit_pending_events();
        } else if let Some(sink) = &mut self.text_delta_sink {
            sink(&self.reasoning_item_id, len.saturating_sub(delta.len()), delta);
        }
    }

    fn update_reasoning_stage(&mut self, stage: String) {
        let stage_changed = self.reasoning_stage.as_deref() != Some(stage.as_str());
        if !stage_changed || !self.lifecycle.set_reasoning_stage(Some(stage.clone())) {
            self.reasoning_stage = Some(stage);
            return;
        }
        self.reasoning_stage = Some(stage);

        if !self.lifecycle.reasoning_started() {
            return;
        }

        let len = self.lifecycle.reasoning_len();
        let now = Instant::now();
        if self
            .reasoning
            .should_emit(len, true, MIN_REASONING_UPDATE_BYTES, Some(MAX_REASONING_UPDATE_EVENTS), now)
            && self.lifecycle.emit_reasoning_stage_update()
        {
            self.reasoning.record_at(len, now, true);
            self.emit_pending_events();
        }
    }

    fn start_tool_call(&mut self, call_id: String, name: Option<String>) {
        let item_id = format!("{}-tool-call-{call_id}", self.assistant_item_id);
        let tool_name = name.clone().unwrap_or_default();
        self.tool_call_item_ids.insert(call_id.clone(), (item_id.clone(), tool_name));
        let _ = self.lifecycle.start_tool_call(&call_id, name, Some(item_id));
        self.emit_pending_events();
    }

    fn push_tool_call_delta(&mut self, call_id: String, delta: &str) {
        if !self.lifecycle.append_tool_call_delta(
            &call_id,
            delta,
            None,
            Some(format!("{}-tool-call-{call_id}", self.assistant_item_id)),
        ) {
            return;
        }
        self.emit_pending_events();
    }

    fn emit_pending_events(&mut self) {
        let Some(sink) = &self.event_sink else {
            let _ = self.lifecycle.drain_events();
            return;
        };

        for event in self.lifecycle.drain_events() {
            let mut callback = sink.lock();
            callback(&event);
        }
    }
}
