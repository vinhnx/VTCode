use super::*;

#[test]
fn load_regex() {
    // Verify all regex patterns compile without panicking
    let _ = redact_secrets("test".to_string());
}

#[test]
fn redacts_openai_key() {
    let input = format!("Found key: {}", concat!("sk-", "test1234567890abcdef"));
    let output = redact_secrets(input);
    assert_eq!(output, "Found key: [REDACTED_SECRET]");
}

#[test]
fn redacts_aws_access_key() {
    // Assemble the documentation fixture at runtime so repository scans do not
    // mistake it for a live credential.
    let aws_key = concat!("AKIA", "IOSFODNN7EXAMPLE");
    let input = format!(" creds: {aws_key} ");
    let output = redact_secrets(input);
    assert_eq!(output, " creds: [REDACTED_SECRET] ");
}

#[test]
fn redacts_google_api_key_but_not_short_lookalikes() {
    // Runtime-assembled fixture: `AIza` + 35 URL-safe chars.
    let key = concat!("AIza", "SyD3mo_k3y-0123456789abcdefghijklmn");
    assert_eq!(key.len(), 39);
    assert_eq!(redact_secrets(key.to_string()), "[REDACTED_SECRET]");
    assert_eq!(redact_secrets(format!("key {key} end")), "key [REDACTED_SECRET] end");
    // Shorter strings that merely start with the prefix stay intact.
    let short = "AIzaShortValue";
    assert_eq!(redact_secrets(short.to_string()), short);
}

#[test]
fn redacts_bearer_token() {
    let input = "Authorization: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9".to_string();
    let output = redact_secrets(input);
    assert_eq!(output, "Authorization: Bearer [REDACTED_SECRET]");
}

#[test]
fn redacts_github_app_installation_tokens() {
    // Legacy opaque format (~40 chars, no dots) and stateless JWT format
    // (~520 chars, two dots) per May/Oct 2026 changelogs. Both must be
    // treated as opaque and redacted even without a Bearer prefix.
    // Fixtures are assembled at runtime so scans do not flag them.
    let legacy = format!("ghs_{}", "a".repeat(36));
    let header = format!("ghs_{}", "b".repeat(20));
    let payload = format!("{}.", "c".repeat(250));
    let signature = "d".repeat(250);
    let stateless = format!("{header}.{payload}{signature}");
    assert!(stateless.len() >= 500, "fixture should model ~520-char token");
    assert_eq!(stateless.matches('.').count(), 2);

    for token in [&legacy, &stateless] {
        let bare = redact_secrets(format!("saw token {token} in logs"));
        assert_eq!(bare, "saw token [REDACTED_SECRET] in logs");
        assert!(!bare.contains(token.as_str()));

        let bearer = redact_secrets(format!("Authorization: Bearer {token}"));
        assert!(!bearer.contains(token.as_str()));
    }
}

#[test]
fn github_app_token_threshold_is_36_chars() {
    // Locks the GitHub-recommended `ghs_[A-Za-z0-9.\-_]{36,}` boundary:
    // 35 chars must not redact on its own, 36 chars must.
    let short = format!("ghs_{}", "a".repeat(35));
    let exact = format!("ghs_{}", "a".repeat(36));
    assert_eq!(redact_secrets(format!("saw {short} here")), format!("saw {short} here"));
    assert_eq!(redact_secrets(format!("saw {exact} here")), "saw [REDACTED_SECRET] here");
}

#[test]
fn redacts_github_token_family_besides_app_tokens() {
    // Fixtures are assembled at runtime so scans do not flag them.
    for prefix in ["ghp_", "gho_", "ghu_", "ghr_"] {
        let token = format!("{prefix}{}", "e".repeat(36));
        let output = redact_secrets(format!("pasted {token} in chat"));
        assert_eq!(output, "pasted [REDACTED_SECRET] in chat", "{prefix}");
        assert!(!output.contains(token.as_str()));
    }
    let fine_grained = format!("github_pat_{}", "f".repeat(22));
    let output = redact_secrets(format!("pasted {fine_grained} in chat"));
    assert_eq!(output, "pasted [REDACTED_SECRET] in chat");
    assert!(!output.contains(fine_grained.as_str()));
}

#[test]
fn github_token_family_thresholds_match_app_token_policy() {
    // `gh?_` prefixes need a 36+ char suffix, `github_pat_` needs 22+;
    // shorter lookalikes (docs, placeholders) must survive.
    let short_classic = format!("ghp_{}", "a".repeat(35));
    let exact_classic = format!("ghp_{}", "a".repeat(36));
    assert_eq!(redact_secrets(format!("saw {short_classic} here")), format!("saw {short_classic} here"));
    assert_eq!(redact_secrets(format!("saw {exact_classic} here")), "saw [REDACTED_SECRET] here");
    let short_pat = format!("github_pat_{}", "a".repeat(21));
    let exact_pat = format!("github_pat_{}", "a".repeat(22));
    assert_eq!(redact_secrets(format!("saw {short_pat} here")), format!("saw {short_pat} here"));
    assert_eq!(redact_secrets(format!("saw {exact_pat} here")), "saw [REDACTED_SECRET] here");
}

#[test]
fn redacts_github_app_token_split_across_stream_chunks() {
    // A ~526-char stateless token fits in the 1_024-byte carry window, so
    // halves split at an IO boundary must still redact on finish.
    let token = format!("ghs_{}.{}.{}", "b".repeat(20), "c".repeat(250), "d".repeat(250));
    let mid = token.floor_char_boundary(token.len() / 2);
    let (first, second) = token.split_at(mid);
    let mut redactor = StreamingSecretRedactor::default();
    let mut output = redactor.push(first);
    output.push_str(&redactor.push(&format!("{second}\n")));
    output.push_str(&redactor.finish());
    assert!(!output.contains(token.as_str()));
    assert!(output.contains("[REDACTED_SECRET]"));
}

#[test]
fn redacts_api_key_assignment() {
    let input = "api_key=sk-test12345678".to_string();
    let output = redact_secrets(input);
    assert_eq!(output, "api_key=[REDACTED_SECRET]");
}

#[test]
fn redacts_password_assignment() {
    let input = "password: mysecretvalue".to_string();
    let output = redact_secrets(input);
    assert_eq!(output, "password: [REDACTED_SECRET]");
}

#[test]
fn redacts_token_in_quotes() {
    let input = r#"token="abc123xyz789abcdef""#.to_string();
    let output = redact_secrets(input);
    assert_eq!(output, r#"token="[REDACTED_SECRET]""#);
}

#[test]
fn preserves_rust_option_constructor_values() {
    // Session session-vtcode-20261202T131652Z_409402-22559: `token_budget:
    // Some(1000)` was redacted, corrupting the agent's view of source and
    // breaking apply_patch with redacted-context refusals.
    for input in [
        "token_budget: Some(1000),",
        "token_budget: Option::from(1000),",
        "let snapshot = GoalSnapshot { token_budget: Some(1000) };",
    ] {
        assert_eq!(redact_secrets(input.to_string()), input, "{input}");
    }
    // Asymmetric pair: an opaque value after the same key family still redacts.
    assert_eq!(redact_secrets("token=abc123xyz789".to_string()), "token=[REDACTED_SECRET]");
}

#[test]
fn preserves_generic_type_annotation_values() {
    // Session session-vtcode-20261202T131652Z_409402-22559: field declarations
    // like `context_tokens: Option<u64>,` redacted as secret assignments,
    // breaking apply_patch context matching on status_line.rs.
    for input in [
        "context_tokens: Option<u64>,",
        "context_limit_tokens: Option<u32>,",
        "token_budget: Option<u64>,",
        "pub(crate) context_remaining_tokens: Option<u64>,",
        "token: Option<HashMap<String, u8>>,",
        "secret: Option<Vec<String>>;",
        "token: Option<u64>",
    ] {
        assert_eq!(redact_secrets(input.to_string()), input, "{input}");
    }
    // Asymmetric pairs: unbalanced angles still redact (fail closed).
    assert_eq!(redact_secrets("token: Option<notreallyatype".to_string()), "token: [REDACTED_SECRET]");
    assert_eq!(redact_secrets("token: abc<def(ghi)".to_string()), "token: [REDACTED_SECRET]");
}

#[test]
fn preserves_call_and_macro_shaped_values() {
    for input in [
        "secret: generate_key(),",
        "auth: &authenticate(user),",
        "token: self.refresh(),",
        "secret: format!(",
        "password: hash_password(pw)?,",
    ] {
        assert_eq!(redact_secrets(input.to_string()), input, "{input}");
    }
    // Asymmetric pair: a bare opaque value after the same keys still redacts.
    assert_eq!(redact_secrets("secret: generatekeyvalue123".to_string()), "secret: [REDACTED_SECRET]");
}

#[test]
fn preserves_bracket_constructor_values() {
    let input = "token: vec![1,2,3],";
    assert_eq!(redact_secrets(input.to_string()), input);
}

#[test]
fn preserves_generic_and_turbofish_call_values() {
    for input in [
        "token: collect::<Vec<_>>(),",
        "secret = resp.json::<Token>().await?,",
        "auth: parse::<u32>(),",
        "token: f::<Vec<HashMap<String,u8>>>(),",
        "secret: Vec<u8>::new(),",
    ] {
        assert_eq!(redact_secrets(input.to_string()), input, "{input}");
    }
    // Asymmetric pair: unbalanced angles fail closed.
    assert_eq!(redact_secrets("token: abc<def(ghi)".to_string()), "token: [REDACTED_SECRET]");
}

#[test]
fn preserves_bare_path_values() {
    // Field and scope paths are code even without a trailing call; only
    // values that positively validate as JWTs stay redacted (see below).
    for input in [
        "token: config.auth_token,",
        "secret = self.vault.read_key;",
        "auth: creds.store.load",
        "token: Option::None,",
        "secret: crate::auth::KEY,",
        "token: resp.json?,",
    ] {
        assert_eq!(redact_secrets(input.to_string()), input, "{input}");
    }
    // Asymmetric pairs: single segments without a call still redact,
    // even with trailing punctuation.
    assert_eq!(redact_secrets("token: abcdefgh,".to_string()), "token: [REDACTED_SECRET]");
    assert_eq!(redact_secrets("secret: hunter2?,".to_string()), "secret: [REDACTED_SECRET]");
    // Accepted recall trade-off (see `is_code_expression_value`): a
    // non-JWT dotted lowercase value passes through.
    assert_eq!(redact_secrets("secret: correct.horse.battery".to_string()), "secret: correct.horse.battery");
}

#[test]
fn still_redacts_jwt_shaped_values() {
    // Bare dotted paths preserve, so JWTs are fenced by positive
    // validation instead of shape alone. The jwt.io example token (John
    // Doe fixture, not a real credential) is assembled at runtime so
    // repository scans do not flag it.
    let jwt = concat!(
        "eyJhbGciOiJIUzI1NiJ9",
        ".",
        "eyJzdWIiOiIxMjM0NTY3ODkwIn0",
        ".",
        "SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c"
    );
    assert_eq!(redact_secrets(format!("token: {jwt}")), "token: [REDACTED_SECRET]");
}

#[test]
fn still_redacts_jwe_and_truncated_jwt_prefixes() {
    use base64::Engine as _;
    let encode = |json: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json);
    // JWE compact serialization: 5 segments, JSON header with `alg`.
    let jwe = format!("{}.e30.e30.e30.e30", encode(r#"{"alg":"RSA-OAEP","enc":"A256GCM"}"#));
    assert_eq!(redact_secrets(format!("token: {jwe}")), "token: [REDACTED_SECRET]");
    // `alg:none` and truncated two-segment prefixes validate the same
    // way, so streaming chunks of a secret still redact.
    for header in [r#"{"alg":"none"}"#, r#"{"alg":"HS256","typ":"JWT"}"#] {
        let prefix = format!("{}.e30", encode(header));
        assert_eq!(redact_secrets(format!("token: {prefix}")), "token: [REDACTED_SECRET]");
    }
}

#[test]
fn jwt_validation_requires_decodable_json_with_string_alg() {
    // Not base64url / not JSON / no `alg` / non-string `alg`: not a JWT.
    for value in ["config.auth_token", "e30.e30", "####.x", "a", ""] {
        assert!(!looks_like_jwt(value), "{value}");
    }
    use base64::Engine as _;
    let encode = |json: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json);
    assert!(!looks_like_jwt(&format!("{}.e30", encode(r#"{"alg":1}"#))));
    // Positive controls: HS256, none, and JWE headers validate.
    for header in [
        r#"{"alg":"HS256"}"#,
        r#"{"alg":"none"}"#,
        r#"{"alg":"ECDH-ES","enc":"A128CBC"}"#,
    ] {
        assert!(looks_like_jwt(&format!("{}.e30.e30", encode(header))), "{header}");
    }
}

#[test]
fn still_redacts_paren_values_without_call_shape() {
    // Fail closed: parens alone do not prove code. Only `Ident(::Ident)*`
    // (`.Ident`)* `!`? `(`/`[` values are excluded.
    assert_eq!(redact_secrets("password: p@ss(w0rd)!".to_string()), "password: [REDACTED_SECRET]");
    assert_eq!(redact_secrets("password: (hidden-value)".to_string()), "password: [REDACTED_SECRET]");
    // Quoted values stay opaque: a call lookalike in quotes still redacts.
    assert_eq!(redact_secrets(r#"token="Some(1000)opaque""#.to_string()), r#"token="[REDACTED_SECRET]""#);
}

#[test]
fn bare_value_length_boundary_is_eight_chars() {
    // Pins the `{8,}` quantifier on the group-4 capture path.
    assert_eq!(redact_secrets("token: abcdefgh".to_string()), "token: [REDACTED_SECRET]");
    assert_eq!(redact_secrets("token: abcdefg".to_string()), "token: abcdefg");
}

#[test]
fn code_expression_value_shapes() {
    for value in [
        "Some(1000),",
        "Option::from(1),",
        "a::b::c(",
        "a.b(",
        "&f(",
        "*f[",
        "f!(",
        "f ! (",
        "f<T>(x),",
        "a::<T>()",
        "Vec<u8>::new()",
        "a::<Vec<HashMap<String,u8>>>(),",
        "config.auth_token,",
        "a.b.c;",
        "a::B::C",
        "xxx.yyy.zzz",
        "Option<u64>,",
        "Option<u64>",
        "Option<Vec<String>>;",
    ] {
        assert!(is_code_expression_value(value), "{value}");
    }
    for value in [
        "",
        "(",
        "12345678",
        "mysecretvalue",
        "p@ss(w0rd)!",
        "(hidden)",
        "a.2(",
        "mut f(",
        "a::<T(x",
        "a<T",
        "Option<u64",
        "a::",
        "singleident,",
        "hunter2?,",
    ] {
        assert!(!is_code_expression_value(value), "{value}");
    }
}

#[test]
fn preserves_short_values() {
    // Values under 8 characters should not be redacted
    let input = "password: short".to_string();
    let output = redact_secrets(input);
    assert_eq!(output, "password: short");
}

#[test]
fn redacts_multiple_secrets() {
    let openai_key = concat!("sk-", "test1234567890abcdef");
    let aws_key = concat!("AKIA", "IOSFODNN7EXAMPLE");
    let input = format!("Keys: {openai_key} and {aws_key}");
    let output = redact_secrets(input);
    // Verify both secrets are redacted
    assert!(output.contains("[REDACTED_SECRET]"));
    assert!(!output.contains(openai_key));
    assert!(!output.contains(aws_key));
}

#[test]
fn preserves_non_secret_text() {
    let input = "Hello world, this is normal text".to_string();
    let output = redact_secrets(input);
    assert_eq!(output, "Hello world, this is normal text");
}

#[test]
fn redacts_secrets_split_across_stream_chunks() {
    let mut redactor = StreamingSecretRedactor::default();
    let mut output = redactor.push("password=superse");
    output.push_str(&redactor.push("cretvalue\n"));
    output.push_str(&redactor.finish());

    assert_eq!(output, "password=[REDACTED_SECRET]\n");
    assert!(!output.contains("supersecretvalue"));
}

#[test]
fn terminal_text_neutralizes_controls_and_bounds_length() {
    assert_eq!(sanitize_terminal_text("", 8), "");
    assert_eq!(sanitize_terminal_text("abc", 8), "abc");
    assert_eq!(sanitize_terminal_text("abcdefgh", 8), "abcdefgh");
    assert_eq!(sanitize_terminal_text("abcdefghi", 8), "abcdefgh…");
    assert_eq!(sanitize_terminal_text("ab", 0), "…");
}

#[test]
fn terminal_text_replaces_controls_but_preserves_shell_metachars() {
    assert_eq!(sanitize_terminal_text("a\nb\rc\td\0e\x07f\x1bg", 64), "a�b�c�d�e�f�g");
    assert_eq!(sanitize_terminal_text("price is $5 `code` ~user", 64), "price is $5 `code` ~user");
    assert_eq!(sanitize_terminal_text("ui://x/\u{7f}app", 64), "ui://x/�app");
}

#[test]
fn terminal_text_truncates_on_char_boundaries() {
    assert_eq!(sanitize_terminal_text("日本語テスト", 4), "日本語テ…");
    assert_eq!(sanitize_terminal_text("日本語", 4), "日本語");
}

#[test]
fn terminal_text_neutralizes_bidi_controls_but_preserves_joiners() {
    assert_eq!(sanitize_terminal_text("ui://\u{202e}evil/app", 64), "ui://�evil/app");
    assert_eq!(sanitize_terminal_text("a\u{2066}b\u{2069}c", 64), "a�b�c");
    assert_eq!(sanitize_terminal_text("x\u{200e}y\u{200f}z", 64), "x�y�z");
    // Arabic Letter Mark is an invisible directional mark too.
    assert_eq!(sanitize_terminal_text("a\u{061c}b", 64), "a�b");
    // Zero-width joiners keep emoji sequences intact.
    assert_eq!(sanitize_terminal_text("fam 👨\u{200d}👩\u{200d}👧 ok", 64), "fam 👨\u{200d}👩\u{200d}👧 ok");
}

#[test]
fn join_sanitized_truncated_folds_only_past_max() {
    let items: Vec<String> = (0..8).map(|n| format!("d{n}")).collect();
    assert_eq!(join_sanitized_truncated(&items, 8, usize::MAX), "d0, d1, d2, d3, d4, d5, d6, d7");
    let items: Vec<String> = (0..9).map(|n| format!("d{n}")).collect();
    assert_eq!(join_sanitized_truncated(&items, 8, usize::MAX), "d0, d1, d2, d3, d4, d5, d6, d7 … +1 more");
    let items: Vec<String> = (0..11).map(|n| format!("d{n}")).collect();
    assert_eq!(join_sanitized_truncated(&items, 8, usize::MAX), "d0, d1, d2, d3, d4, d5, d6, d7 … +3 more");
    // Per-item caps apply before joining; controls in any item are neutralized.
    let items = vec!["abcdefghij".to_string(), "x\ny".to_string()];
    assert_eq!(join_sanitized_truncated(&items, 8, 4), "abcd…, x�y");
    assert!(join_sanitized_truncated(&[], 8, usize::MAX).is_empty());
}

#[test]
fn provider_diagnostic_is_bounded_utf8_safe_and_redacted() {
    let mut input = b"api_key=diagnostic-secret-value Bearer abcdefghijklmnop ".to_vec();
    input.extend(std::iter::repeat_n(b'x', 20_000));
    input.extend_from_slice("終端".as_bytes());
    input.push(0xff);

    let output = sanitize_provider_diagnostic(input);

    assert!(output.len() <= PROVIDER_DIAGNOSTIC_MAX_BYTES);
    assert!(output.is_char_boundary(output.len()));
    assert!(!output.contains("diagnostic-secret-value"));
    assert!(!output.contains("abcdefghijklmnop"));
}

#[test]
fn redact_json_value_scrubs_nested_strings_and_preserves_shape() {
    let secret = format!("{}-{}", "sk-test1234567890abcdef", "payload");
    let mut value = serde_json::json!({
        "output": format!("result with {secret} inside"),
        "nested": { "args": [format!("token={secret}"), "clean"] },
        "count": 42,
        "ok": true,
        "nothing": null,
    });

    redact_json_value(&mut value);

    let serialized = value.to_string();
    assert!(!serialized.contains(&secret), "secret must not survive: {serialized}");
    assert!(serialized.contains("[REDACTED_SECRET]"), "{serialized}");
    assert_eq!(value["count"], 42);
    assert_eq!(value["ok"], true);
    assert!(value["nothing"].is_null());
    assert_eq!(value["nested"]["args"][1], "clean");
}

#[test]
fn redact_json_value_leaves_clean_payloads_untouched() {
    let mut value = serde_json::json!({"output": "plain text", "items": ["a", "b"]});
    let before = value.clone();
    redact_json_value(&mut value);
    assert_eq!(value, before);
}

#[test]
fn sanitize_terminal_block_keeps_layout_but_neutralizes_controls_and_bidi() {
    assert_eq!(sanitize_terminal_block("line one\n\tindented"), "line one\n\tindented");
    assert_eq!(
        sanitize_terminal_block("ok\r\x1b[2Jfake\x07\u{202e}txt.exe\u{0085}"),
        "ok\u{FFFD}\u{FFFD}[2Jfake\u{FFFD}\u{FFFD}txt.exe\u{FFFD}"
    );
    let long = "x".repeat(10_000);
    assert_eq!(sanitize_terminal_block(&long), long);
}
