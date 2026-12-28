use super::streaming::{MAX_GENERIC_HOLD_BYTES, STREAMING_REDACTION_CARRY_BYTES};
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
fn streaming_redaction_matches_one_shot_past_the_carry_window() {
    // A line longer than the carry window is released before it ends, so a
    // secret in it must be redacted with its surroundings wherever the cut
    // falls. The lead-in lengths sweep the cut across a bearer token, a glued
    // assignment and one with spaces around its separator, for every chunk
    // size; the trailer keeps them a window away from the end.
    let token = "t".repeat(40);
    for chunk_len in [1usize, 7, 41, 64, 300, 1024, 5000] {
        for lead_in in (600..720).step_by(16) {
            let line = format!(
                "{}Authorization: Bearer {token} api_key=sk-live0123456789abcdef token : hunter2secret {}",
                "x".repeat(lead_in),
                "y".repeat(1500)
            );
            let mut redactor = StreamingSecretRedactor::default();
            let mut output = String::new();
            let mut rest = line.as_str();
            while !rest.is_empty() {
                let (chunk, tail) = rest.split_at(rest.floor_char_boundary(chunk_len));
                output.push_str(&redactor.push(chunk));
                rest = tail;
            }
            output.push_str(&redactor.finish());

            assert_eq!(
                output,
                redact_secrets(line.clone()),
                "chunks of {chunk_len} bytes after {lead_in} bytes of lead-in"
            );
        }
    }
}

#[test]
fn streaming_redaction_keeps_a_value_assigned_on_the_next_line() {
    // YAML-style output puts the value after the key's line end, which is
    // where the last complete line would otherwise be released.
    let text = "config:\n  password:\n    hunter2secret\nnext: value\n";
    let mut redactor = StreamingSecretRedactor::default();
    let mut output = redactor.push("config:\n  password:\n");
    output.push_str(&redactor.push("    hunter2secret\nnext: value\n"));
    output.push_str(&redactor.finish());

    assert_eq!(output, redact_secrets(text.to_string()));
    assert!(!output.contains("hunter2secret"));
}

#[test]
fn streaming_redaction_spares_a_code_value_like_one_shot() {
    // A code-shaped value is spared only once its generic is complete, so a
    // cut at the space inside `Option<HashMap<String, u8>>` must wait.
    let line = format!("{}token: Option<HashMap<String, u8>>, {}", "z".repeat(1030), "w".repeat(1500));
    for chunk_len in [1usize, 64, 1024] {
        let mut redactor = StreamingSecretRedactor::default();
        let mut output = String::new();
        let mut rest = line.as_str();
        while !rest.is_empty() {
            let (chunk, tail) = rest.split_at(rest.floor_char_boundary(chunk_len));
            output.push_str(&redactor.push(chunk));
            rest = tail;
        }
        output.push_str(&redactor.finish());

        assert_eq!(output, line, "chunks of {chunk_len} bytes");
    }
}

#[test]
fn streaming_redaction_redacts_a_token_longer_than_the_carry_window() {
    // A JWT-style bearer token outlives the carry window: its head is
    // redacted long before its tail arrives, and the tail must not slip out.
    let token = "eyJhbGciOiJIUzI1NiJ9.".to_string() + &"A".repeat(3000);
    let text = format!("Authorization: Bearer {token}\nnext line\n");
    let mut redactor = StreamingSecretRedactor::default();
    let mut output = String::new();
    for chunk in text.as_bytes().chunks(64) {
        output.push_str(&redactor.push(std::str::from_utf8(chunk).expect("ASCII")));
    }
    output.push_str(&redactor.finish());

    assert_eq!(output, redact_secrets(text.clone()));
    assert!(!output.contains("AAAAAAAAAA"), "no run of the token's tail survives");
    assert!(output.contains("next line"));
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
fn provider_diagnostic_drops_escapes_before_redacting() {
    let split_key = format!("key {}\u{1b}[31mklmnopqrstuvwxyz0123456789 end", concat!("sk-", "proj-abcdefghij"));
    assert_eq!(sanitize_provider_diagnostic(split_key), "key [REDACTED_SECRET] end");
    assert_eq!(sanitize_provider_diagnostic("\u{1b}]0;title\u{7}plain\ttext\n"), "plain\ttext\n");
}

#[test]
fn provider_diagnostic_cleans_json_strings_in_decoded_form() {
    let head = concat!("sk-", "proj-abcdefghij");
    let body =
        format!(r#"{{"errors":["\u001b[1mfirst","{head}\u001b[31mklmnopqrstuvwxyz0123456789"],"plain":"last"}}"#);
    assert_eq!(sanitize_provider_diagnostic(body), r#"{"errors":["first","[REDACTED_SECRET]"],"plain":"last"}"#);

    // Nothing to clean: spacing and escapes stay as the provider sent them.
    let untouched = "{ \"message\" :  \"caf\\u00e9\\nline\" }";
    assert_eq!(sanitize_provider_diagnostic(untouched), untouched);
}

#[test]
fn provider_diagnostic_cleans_escaped_sequences_in_a_cut_json_body() {
    // Providers' bodies are cut to a size limit upstream, so a long one never parses.
    let head = concat!("sk-", "proj-abcdefghij");
    for escape in [r"\u001b[31m", r"\u001B[31m", r"\u001b]0;title\u0007"] {
        let cut = format!(r#"{{"error":{{"message":"caf\u00e9 {head}{escape}klmnopqrstuvwxyz0123456789 end"#);
        assert_eq!(
            sanitize_provider_diagnostic(cut),
            r#"{"error":{"message":"caf\u00e9 [REDACTED_SECRET] end"#,
            "{escape}"
        );
    }

    let long = format!(
        r#"{{"error":"{head}\u001b[31mklmnopqrstuvwxyz0123456789 {}"}}"#,
        "x".repeat(2 * PROVIDER_DIAGNOSTIC_MAX_BYTES)
    );
    let output = sanitize_provider_diagnostic(long);
    assert!(output.starts_with(r#"{"error":"[REDACTED_SECRET] xxx"#), "{}", &output[..80]);
    assert!(output.len() <= PROVIDER_DIAGNOSTIC_MAX_BYTES);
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

#[test]
fn streaming_redaction_waits_for_a_generic_closed_on_a_later_line() {
    // The closing `>` of a code-shaped value can be on the next line. One-shot
    // redaction spares the value only as a whole, so a cut at the line break
    // in between has to wait for it. Found by the `untrusted_byte_streams` fuzzer.
    let text = "i_key = sk-live0123456789abcdef\ntoken: Option<Hashn<HashMap<String, uMap<Str8>ing, >,\nu8>>,\n";
    for chunk_len in [1usize, 7, 64] {
        let mut redactor = StreamingSecretRedactor::default();
        let mut output = String::new();
        let mut rest = text;
        while !rest.is_empty() {
            let (chunk, tail) = rest.split_at(rest.floor_char_boundary(chunk_len));
            output.push_str(&redactor.push(chunk));
            rest = tail;
        }
        output.push_str(&redactor.finish());

        assert_eq!(output, redact_secrets(text.to_string()), "chunks of {chunk_len} bytes");
        assert!(output.contains("Option<Hashn<HashMap<String, uMap<Str8>ing, >,\nu8>>,"), "the value is spared");
    }
}

/// Feed `text` one character at a time and return how many bytes were released
/// before `finish`, with the whole output.
fn streamed_by_characters(text: &str) -> (usize, String) {
    let mut redactor = StreamingSecretRedactor::default();
    let mut output = String::new();
    for character in text.chars() {
        output.push_str(&redactor.push(&character.to_string()));
    }
    let released = output.len();
    output.push_str(&redactor.finish());
    (released, output)
}

#[test]
fn streaming_redaction_holds_every_shape_of_head_at_every_boundary() {
    // The head a cut must not follow is whatever runs the secret still needs:
    // the key and a separator of its own, `Bearer` and its token, or a key
    // whose quoted value comes on the next line.
    let value = "hunter2secretvalue";
    for text in [
        format!("token : {value}\n"),
        format!("Bearer {value}\n"),
        format!("password:\n  \"{value}\"\n"),
    ] {
        let (_, output) = streamed_by_characters(&text);

        assert_eq!(output, redact_secrets(text.clone()), "{text:?}");
    }
}

#[test]
fn streaming_redaction_holds_a_key_of_any_length() {
    // A key is recognised by its keyword, which lies further back than any
    // fixed-size head once the key is long enough. The cut then fell between
    // the separator and the value, and the value went out on its own.
    let text = format!("token{} = {} {}", "a".repeat(1000), "v".repeat(1000), "t".repeat(100) + "\n");
    let (_, output) = streamed_by_characters(&text);

    assert_eq!(output, redact_secrets(text.clone()));
    assert!(!output.contains("vvvv"), "the value must not be released on its own");
}

#[test]
fn streaming_redaction_holds_a_bearer_token_behind_long_whitespace() {
    // `Bearer\s+` spans any amount of whitespace, so the hold for the token
    // must too.
    let text = format!("Bearer{}{}\n", " ".repeat(1200), "t".repeat(40));
    let (_, output) = streamed_by_characters(&text);

    assert_eq!(output, "Bearer [REDACTED_SECRET]\n");
}

#[test]
fn streaming_redaction_is_not_held_by_comparisons() {
    // None of these `<` is ever closed, and none lies in a value that starts
    // as a generic type. Holding the stream for them held everything back
    // until the end.
    for line in [
        "if a < b and c < d then\n",
        "if (a<b&&c<d){return e;}\n",
        "x < y; cost > budget\n",
    ] {
        let text = line.repeat(300);
        let (released, output) = streamed_by_characters(&text);

        assert_eq!(output, redact_secrets(text.clone()));
        assert!(
            released >= text.len() - 2 * STREAMING_REDACTION_CARRY_BYTES,
            "{line:?}: {released} of {} bytes released before the end",
            text.len()
        );
    }
}

#[test]
fn streaming_redaction_bounds_the_hold_on_generics_that_never_close() {
    // Each value here starts like a generic type that never closes, so any of
    // them could still be spared as code. Past `MAX_RELEASE_PASSES`
    // look-aheads the redactor gives up on them and redacts.
    let text = "x = aaaa<bbbb\n".repeat(15_000);
    let mut redactor = StreamingSecretRedactor::default();
    let mut output = String::new();
    for chunk in text.as_bytes().chunks(4096) {
        output.push_str(&redactor.push(std::str::from_utf8(chunk).expect("ASCII")));
    }
    let released = output.len();
    output.push_str(&redactor.finish());

    assert_eq!(output, redact_secrets(text.clone()));
    assert!(
        released >= text.len() - MAX_GENERIC_HOLD_BYTES - 4 * STREAMING_REDACTION_CARRY_BYTES,
        "{released} of {} bytes released before the end",
        text.len()
    );
}

#[test]
fn streaming_redaction_holds_a_generic_after_an_assignment_separator() {
    // The code-shaped value starts after `=`, not after whitespace: the
    // stream has to recognize the `<` in `password=B<...` as opening a generic
    // that closes on the next line. Found by the generative stream test.
    let text = "password=B<ing.._\n>";
    let (_, output) = streamed_by_characters(text);

    assert_eq!(output, text);
}

#[test]
fn streaming_redaction_redacts_a_generic_that_closes_beyond_a_replaced_token() {
    // The look-ahead that balances a generic runs on text the earlier passes
    // have shrunk. Measured past a replaced 300-character bearer token it
    // reached `>`s more than 512 characters of input away, so one-shot
    // redaction spared a value the stream had already had to redact. Found by
    // the `untrusted_byte_streams` fuzzer.
    let text = format!(
        "i_key = sk-live0123456789abcdef\ntoken: Option<Hash\n  Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.{}\n{}\nu8>>\n",
        "A".repeat(300),
        "y".repeat(300)
    );
    let one_shot = redact_secrets(text.clone());
    assert!(
        one_shot.contains("token: [REDACTED_SECRET]\n"),
        "a generic that closes beyond a credential is not code: {one_shot}"
    );

    let (_, output) = streamed_by_characters(&text);
    assert_eq!(output, one_shot);
}
