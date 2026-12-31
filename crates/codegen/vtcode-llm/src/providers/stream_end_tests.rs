//! How a stream ends, checked once for every decoder that reads one: a cut-off
//! answer is retryable, and an error sent inside the stream keeps its cause.

use futures::StreamExt;
use vtcode_commons::ErrorCategory;
use wiremock::matchers::{method, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::{
    AnthropicProvider, GeminiProvider, HuggingFaceProvider, MergeGatewayProvider, MistralProvider, OllamaProvider,
    OpenAIProvider, OpenResponsesProvider, OpenRouterProvider, StepFunProvider,
};
use crate::provider::{LLMError, LLMProvider, LLMRequest, LLMStreamEvent, Message};

const CHAT_TEXT: &str = r#"data: {"choices":[{"index":0,"delta":{"content":"half"}}]}"#;
const CHAT_FINISH: &str = r#"data: {"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#;
const RESPONSES_TEXT: &str = r#"data: {"type":"response.output_text.delta","item_id":"m","output_index":0,"content_index":0,"sequence_number":1,"delta":"half"}"#;
const RESPONSES_FINISH: &str = r#"data: {"type":"response.completed","response":{"id":"r","status":"completed","output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"half"}]}]}}"#;
const DONE: &str = "data: [DONE]";

/// Every provider with its own decoder. `chat` picks the wire format; the
/// server has no Responses endpoint then, so OpenResponses falls back.
fn providers(url: &str, chat: bool) -> Vec<(&'static str, Box<dyn LLMProvider>)> {
    let key = || Some("fixture-key".to_string());
    let url = || Some(url.to_string());
    let open_responses = OpenResponsesProvider::from_config(key(), None, url(), None, None, None, None);
    let mut providers: Vec<(&'static str, Box<dyn LLMProvider>)> = vec![("openresponses", Box::new(open_responses))];
    if chat {
        let router = OpenRouterProvider::from_config(key(), None, url(), None, None, None, None);
        let hugging_face = HuggingFaceProvider::from_config(key(), None, url(), None, None, None, None);
        providers.push(("openrouter", Box::new(router)));
        let open_ai = OpenAIProvider::from_config(key(), None, url(), None, None, None, None, None);
        let compatible = MistralProvider::from_config(key(), None, url(), None, None, None, None);
        providers.push(("huggingface", Box::new(hugging_face)));
        providers.push(("openai", Box::new(open_ai)));
        providers.push(("openai-compatible", Box::new(compatible)));
    } else {
        let step_fun = StepFunProvider::from_config(key(), None, url(), None, None, None, None);
        providers.push(("stepfun", Box::new(step_fun)));
        let merge = MergeGatewayProvider::from_config(key(), None, url(), None, None, None, None);
        providers.push(("merge gateway", Box::new(merge)));
    }
    providers
}

async fn stream_failure(provider: &dyn LLMProvider, normalized: bool) -> Option<LLMError> {
    let request = LLMRequest {
        messages: vec![Message::user("hello".to_string())].into(),
        stream: true,
        ..Default::default()
    };
    if normalized {
        match provider.stream_normalized(request).await {
            Ok(stream) => stream.collect::<Vec<_>>().await.into_iter().find_map(Result::err),
            Err(error) => Some(error),
        }
    } else {
        match provider.stream(request).await {
            Ok(stream) => stream.collect::<Vec<_>>().await.into_iter().find_map(Result::err),
            Err(error) => Some(error),
        }
    }
}

/// Answer every request with `events`.
async fn serve(chat: bool, events: &[&str]) -> MockServer {
    let server = MockServer::start().await;
    if chat {
        Mock::given(method("POST"))
            .and(path_regex("/responses$"))
            .respond_with(ResponseTemplate::new(404))
            .with_priority(1)
            .mount(&server)
            .await;
    }
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(events.iter().map(|event| format!("{event}\n\n")).collect::<String>()),
        )
        .mount(&server)
        .await;
    server
}

/// Send `events` through every decoder of the wire format and check its failure.
async fn check(chat: bool, events: &[&str], accept: impl Fn(Option<&LLMError>) -> bool) {
    let server = serve(chat, events).await;
    let mut wrong = Vec::new();
    for (name, provider) in providers(&server.uri(), chat) {
        for normalized in [false, true] {
            let failure = stream_failure(provider.as_ref(), normalized).await;
            if !accept(failure.as_ref()) {
                wrong.push(format!("{name}, normalized {normalized}: {failure:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{events:?}\n{}", wrong.join("\n"));
}

#[tokio::test]
async fn a_stream_that_closes_early_is_retryable() {
    for (chat, text) in [(true, CHAT_TEXT), (false, RESPONSES_TEXT)] {
        check(chat, &[text], |failure| matches!(failure, Some(LLMError::Network { .. }))).await;
    }
}

#[tokio::test]
async fn a_stream_that_reports_its_end_is_complete() {
    for (chat, events) in [
        (true, [CHAT_TEXT, CHAT_FINISH]),
        (true, [CHAT_TEXT, DONE]),
        (false, [RESPONSES_TEXT, RESPONSES_FINISH]),
        (false, [RESPONSES_TEXT, DONE]),
    ] {
        check(chat, &events, |failure| failure.is_none()).await;
    }
}

/// The same rule for the decoders that have a wire format of their own.
#[tokio::test]
async fn native_formats_tell_a_cut_off_stream_from_a_complete_one() {
    let anthropic = [
        r#"data: {"type":"message_start","message":{"id":"m","type":"message","role":"assistant","model":"c","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":1,"output_tokens":1}}}"#,
        r#"data: {"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
        r#"data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"half"}}"#,
    ]
    .join("\n\n");
    let gemini = r#"data: {"candidates":[{"content":{"role":"model","parts":[{"text":"half"}]},"index":0}]}"#;
    let interaction = [
        r#"data: {"event_type":"content.start","index":0,"content":{"type":"text"}}"#,
        r#"data: {"event_type":"content.delta","index":0,"delta":{"type":"text","text":"half"}}"#,
    ]
    .join("\n\n");
    let ollama = r#"{"model":"m","message":{"role":"assistant","content":"half"},"done":false}"#;
    let cases = [
        ("anthropic", anthropic.as_str(), r#"data: {"type":"message_stop"}"#),
        (
            "gemini",
            gemini,
            r#"data: {"candidates":[{"content":{"role":"model","parts":[{"text":"."}]},"finishReason":"STOP","index":0}]}"#,
        ),
        (
            "gemini tool call",
            r#"data: {"candidates":[{"content":{"role":"model","parts":[{"functionCall":{"name":"f","args":{}}}]},"index":0}]}"#,
            r#"data: {"candidates":[{"content":{"role":"model","parts":[]},"finishReason":"STOP","index":0}]}"#,
        ),
        (
            "gemini interactions",
            interaction.as_str(),
            r#"data: {"event_type":"interaction.complete","interaction":{"id":"i","status":"completed"}}"#,
        ),
        (
            "ollama",
            ollama,
            r#"{"model":"m","message":{"role":"assistant","content":""},"done":true,"done_reason":"stop"}"#,
        ),
    ];

    let mut wrong = Vec::new();
    for (name, partial, end) in cases {
        for complete in [false, true] {
            let events = if complete { vec![partial, end] } else { vec![partial] };
            let server = serve(false, &events).await;
            // Ollama checks that the local server is up first.
            Mock::given(method("GET"))
                .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({ "models": [] })))
                .mount(&server)
                .await;
            let key = Some("fixture-key".to_string());
            let url = Some(server.uri());
            let provider: Box<dyn LLMProvider> = match name {
                "anthropic" => Box::new(AnthropicProvider::from_config(key, None, url, None, None, None, None)),
                "ollama" => Box::new(OllamaProvider::from_config(key, None, url, None, None, None, None)),
                _ => Box::new(GeminiProvider::from_config(key, None, url, None, None, None, None)),
            };
            let request = LLMRequest {
                messages: vec![Message::user("hello".to_string())].into(),
                stream: true,
                previous_response_id: (name == "gemini interactions").then(|| "i0".to_string()),
                ..Default::default()
            };
            let failure = match provider.stream(request).await {
                Ok(stream) => stream.collect::<Vec<_>>().await.into_iter().find_map(Result::err),
                Err(error) => Some(error),
            };
            let accepted = match &failure {
                None => complete,
                Some(LLMError::Network { .. }) => !complete,
                Some(_) => false,
            };
            if !accepted {
                wrong.push(format!("{name}, complete {complete}: {failure:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[tokio::test]
async fn an_error_inside_a_stream_keeps_its_cause() {
    let quota = r#"data: {"type":"error","sequence_number":2,"code":"insufficient_quota","message":"You exceeded your current quota, please check your plan and billing details.","param":null,"error":{"message":"You exceeded your current quota, please check your plan and billing details.","code":"insufficient_quota"}}"#;
    for (chat, text) in [(true, CHAT_TEXT), (false, RESPONSES_TEXT)] {
        check(chat, &[text, quota], |failure| {
            failure.is_some_and(|error| {
                error.to_string().contains("exceeded your current quota")
                    && ErrorCategory::from(error) == ErrorCategory::ResourceExhausted
            })
        })
        .await;
    }
}

/// JSON escapes newlines and quotes, so nearly every code answer has them.
#[tokio::test]
async fn text_with_escaped_characters_reaches_the_answer() {
    let expected = "let a = \"b\";\n";
    let escaped = serde_json::to_string(expected).unwrap();
    for (chat, text) in [(true, CHAT_TEXT), (false, RESPONSES_TEXT)] {
        let text = text.replace("\"half\"", &escaped);
        let server = serve(chat, &[&text, DONE]).await;
        for (name, provider) in providers(&server.uri(), chat) {
            let request = LLMRequest {
                messages: vec![Message::user("hello".to_string())].into(),
                stream: true,
                ..Default::default()
            };
            let mut stream = provider.stream(request).await.unwrap();
            let mut answer = None;
            while let Some(event) = stream.next().await {
                if let LLMStreamEvent::Completed { response } = event.unwrap() {
                    answer = response.content;
                }
            }
            assert_eq!(answer.as_deref(), Some(expected), "{name}");
        }
    }
}

/// OpenRouter reports the upstream HTTP status as the error's code.
#[tokio::test]
async fn an_overloaded_upstream_inside_a_stream_is_retryable() {
    let overloaded = r#"data: {"error":{"code":503,"message":"Provider returned error"},"choices":[{"index":0,"delta":{"content":""},"finish_reason":"error"}]}"#;
    check(true, &[CHAT_TEXT, overloaded], |failure| {
        failure.map(ErrorCategory::from) == Some(ErrorCategory::ServiceUnavailable)
    })
    .await;
    let failed = r#"data: {"type":"response.failed","response":{"id":"r","status":"failed","error":{"code":503,"message":"Details"}}}"#;
    check(false, &[RESPONSES_TEXT, failed], |failure| {
        failure.map(ErrorCategory::from) == Some(ErrorCategory::ServiceUnavailable)
    })
    .await;
}

/// Anthropic names the cause in `error.type`, whatever the message says.
#[tokio::test]
async fn an_anthropic_error_inside_a_stream_is_classified_by_its_type() {
    let mut wrong = Vec::new();
    for (kind, expected) in [
        ("overloaded_error", ErrorCategory::ServiceUnavailable),
        ("api_error", ErrorCategory::ServiceUnavailable),
        ("rate_limit_error", ErrorCategory::RateLimit),
        ("authentication_error", ErrorCategory::Authentication),
        ("invalid_request_error", ErrorCategory::InvalidParameters),
    ] {
        let event = format!(r#"data: {{"type":"error","error":{{"type":"{kind}","message":"Details"}}}}"#);
        let server = serve(false, &[&event]).await;
        let provider = AnthropicProvider::from_config(
            Some("fixture-key".to_string()),
            None,
            Some(server.uri()),
            None,
            None,
            None,
            None,
        );
        let request = LLMRequest {
            messages: vec![Message::user("hello".to_string())].into(),
            stream: true,
            ..Default::default()
        };
        let events: Vec<_> = provider.stream(request).await.unwrap().collect().await;
        let category = events
            .into_iter()
            .find_map(Result::err)
            .map(|error| ErrorCategory::from(&error));
        if category != Some(expected) {
            wrong.push(format!("{kind}: {category:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Both Gemini formats put the HTTP status in `error.code`.
#[tokio::test]
async fn a_gemini_error_inside_a_stream_is_classified_by_its_code() {
    let event = r#"data: {"event_type":"error","error":{"code":503,"message":"Details","status":"UNAVAILABLE"}}"#;
    for interactions in [false, true] {
        let server = serve(false, &[event]).await;
        let provider = GeminiProvider::from_config(
            Some("fixture-key".to_string()),
            None,
            Some(server.uri()),
            None,
            None,
            None,
            None,
        );
        let request = LLMRequest {
            messages: vec![Message::user("hello".to_string())].into(),
            stream: true,
            previous_response_id: interactions.then(|| "i0".to_string()),
            ..Default::default()
        };
        let events: Vec<_> = provider.stream(request).await.unwrap().collect().await;
        let error = events.into_iter().find_map(Result::err);
        assert_eq!(
            error.as_ref().map(ErrorCategory::from),
            Some(ErrorCategory::ServiceUnavailable),
            "interactions {interactions}: {error:?}"
        );
    }
}

/// Not in `providers`: OpenAI's Responses route needs a completion event, so a
/// bare `[DONE]` does not end it.
#[tokio::test]
async fn openai_responses_follows_the_same_rules() {
    let failed = r#"data: {"type":"response.failed","response":{"id":"r","status":"failed","error":{"code":503,"message":"Details"}}}"#;
    let error = r#"data: {"type":"error","error":{"code":503,"message":"Details"}}"#;
    for (events, expected) in [
        (vec![RESPONSES_TEXT, RESPONSES_FINISH], None),
        (vec![RESPONSES_TEXT], Some(ErrorCategory::Network)),
        (vec![RESPONSES_TEXT, failed], Some(ErrorCategory::ServiceUnavailable)),
        (vec![RESPONSES_TEXT, error], Some(ErrorCategory::ServiceUnavailable)),
    ] {
        let server = serve(false, &events).await;
        let key = Some("fixture-key".to_string());
        let provider = OpenAIProvider::from_config(key, None, Some(server.uri()), None, None, None, None, None);
        for normalized in [false, true] {
            let failure = stream_failure(&provider, normalized).await;
            assert_eq!(
                failure.as_ref().map(ErrorCategory::from),
                expected,
                "normalized {normalized}, {events:?}: {failure:?}"
            );
        }
    }
}
