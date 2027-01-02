use super::*;

#[test]
fn native_routes_keep_openai_and_anthropic_supported() {
    assert_eq!(NATIVE_ROUTES.len(), 2, "only the two implemented native routes may be admitted");
    assert!(native_route_supported(Provider::OpenAI, OPENAI_COMPUTER_PROTOCOL));
    assert!(native_route_supported(Provider::Anthropic, ANTHROPIC_COMPUTER_PROTOCOL));
    for (provider, protocol) in NATIVE_ROUTES {
        assert!(native_route_supported(*provider, protocol), "{provider}/{protocol}");
    }
}

#[test]
fn native_route_admission_denies_unknown_routes_before_io() {
    // Admission does not depend on model or endpoint, but it does depend on a
    // declared provider/protocol pair. Unknown routes stay fail-closed.
    for (provider, protocol) in [
        (Provider::Gemini, "computer"),
        (Provider::OpenAI, "computer_20251124"),
        (Provider::Anthropic, "computer"),
        (Provider::OpenAI, ANTHROPIC_COMPUTER_PROTOCOL),
    ] {
        assert!(!native_route_supported(provider, protocol), "admitted {provider}/{protocol}");
    }
}
