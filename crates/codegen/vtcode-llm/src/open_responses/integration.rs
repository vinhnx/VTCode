//! Integration layer for Open Responses with VT Code agent infrastructure.
//!
//! This module provides the glue between VT Code's internal event system
//! and the Open Responses specification. It uses configuration from
//! `vtcode.toml` to control when and how Open Responses events are emitted.

use vtcode_config::OpenResponsesConfig;
use vtcode_exec_events::ThreadEvent;

use super::{OutputItem, Response, ResponseBuilder, ResponseStreamEvent, VecStreamEmitter};

/// Open Responses integration manager.
///
/// This struct manages the integration between VT Code's internal event system
/// and the Open Responses specification. It respects the configuration flags
/// to control event emission and item mapping.
pub struct OpenResponsesIntegration {
    config: OpenResponsesConfig,
    builder: Option<ResponseBuilder>,
    events: Vec<ResponseStreamEvent>,
}

impl std::fmt::Debug for OpenResponsesIntegration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenResponsesIntegration")
            .field("config", &self.config)
            .field("builder", &self.builder)
            .field("events_count", &self.events.len())
            .finish()
    }
}

impl OpenResponsesIntegration {
    /// Creates a new integration manager with the given configuration.
    pub fn new(config: OpenResponsesConfig) -> Self {
        Self { config, builder: None, events: Vec::new() }
    }

    /// Returns true if Open Responses integration is enabled.
    #[cfg(test)]
    fn is_enabled(&self) -> bool {
        self.config.enabled
    }

    /// Starts a new response session with the given model.
    ///
    /// This should be called when a new agent turn begins.
    pub fn start_response(&mut self, model: &str) {
        if !self.config.enabled {
            return;
        }

        self.builder = Some(ResponseBuilder::new(model));
        self.events.clear();
    }

    /// Processes a VT Code ThreadEvent and emits corresponding Open Responses events.
    pub fn process_event(&mut self, event: &ThreadEvent) {
        if !self.config.enabled || !self.config.emit_events {
            return;
        }

        let Some(builder) = self.builder.as_mut() else {
            return;
        };

        // Use a collecting emitter first
        let mut collector = VecStreamEmitter::new();
        builder.process_event(event, &mut collector);

        // Process collected events
        for stream_event in collector.into_events() {
            // Apply filtering based on config
            if self.should_emit_event(&stream_event) {
                self.events.push(stream_event);
            }
        }
    }

    /// Returns the current response, if any.
    #[cfg(test)]
    fn current_response(&self) -> Option<&Response> {
        self.builder.as_ref().map(|item| item.response())
    }

    /// Finishes the current response and returns it.
    pub fn finish_response(&mut self) -> Option<Response> {
        self.builder.take().map(|item| item.build())
    }

    /// Takes all collected events, leaving the internal buffer empty.
    pub fn take_events(&mut self) -> Vec<ResponseStreamEvent> {
        std::mem::take(&mut self.events)
    }

    fn should_emit_event(&self, event: &ResponseStreamEvent) -> bool {
        match event {
            // Always emit response lifecycle events
            ResponseStreamEvent::ResponseCreated { .. }
            | ResponseStreamEvent::ResponseInProgress { .. }
            | ResponseStreamEvent::ResponseCompleted { .. }
            | ResponseStreamEvent::ResponseFailed { .. }
            | ResponseStreamEvent::ResponseIncomplete { .. } => true,

            // Filter output items based on config
            ResponseStreamEvent::OutputItemAdded { item, .. } | ResponseStreamEvent::OutputItemDone { item, .. } => {
                self.should_include_item(item)
            }

            // Reasoning events
            ResponseStreamEvent::ReasoningDelta { .. } | ResponseStreamEvent::ReasoningDone { .. } => {
                self.config.include_reasoning
            }

            // Function call events
            ResponseStreamEvent::FunctionCallArgumentsDelta { .. }
            | ResponseStreamEvent::FunctionCallArgumentsDone { .. } => self.config.map_tool_calls,

            // Extension events
            ResponseStreamEvent::CustomEvent { .. } => self.config.include_extensions,

            // Text and content events are always emitted
            _ => true,
        }
    }

    fn should_include_item(&self, item: &OutputItem) -> bool {
        match item {
            OutputItem::Reasoning(_) => self.config.include_reasoning,
            OutputItem::FunctionCall(_) | OutputItem::FunctionCallOutput(_) => self.config.map_tool_calls,
            OutputItem::Custom(_) => self.config.include_extensions,
            OutputItem::Message(_) => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_integration_disabled_by_default() {
        let integration = OpenResponsesIntegration::new(OpenResponsesConfig::default());
        assert!(!integration.is_enabled());
    }

    #[test]
    fn test_integration_enabled() {
        let config = OpenResponsesConfig { enabled: true, ..Default::default() };
        let integration = OpenResponsesIntegration::new(config);
        assert!(integration.is_enabled());
    }

    #[test]
    fn test_start_response() {
        let config = OpenResponsesConfig { enabled: true, ..Default::default() };
        let mut integration = OpenResponsesIntegration::new(config);
        integration.start_response("gpt-5");
        assert!(integration.current_response().is_some());
    }

    #[test]
    fn test_disabled_skips_events() {
        let mut integration = OpenResponsesIntegration::new(OpenResponsesConfig::default());
        integration.start_response("gpt-5");
        // Should not create a builder when disabled
        assert!(integration.current_response().is_none());
    }
}
