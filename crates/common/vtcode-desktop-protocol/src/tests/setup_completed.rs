use super::*;

#[test]
fn setup_completed_defaults_to_false_for_older_services() -> Result<(), Box<dyn Error>> {
    let snapshot: ConfigurationSnapshot = serde_json::from_value(serde_json::json!({
        "provider": "openai",
        "model": "gpt-6.2-astra",
        "authenticated": true,
        "credentialSetupCommand": "vtcode secret add openai"
    }))?;
    assert!(!snapshot.setup_completed, "absent field must keep the setup panel behaviour");
    Ok(())
}

#[test]
fn setup_completed_survives_a_round_trip() -> Result<(), Box<dyn Error>> {
    let value = serde_json::to_value(ConfigurationSnapshot {
        provider: "openai".into(),
        model: "gpt-6.2-astra".into(),
        authenticated: true,
        credential_setup_command: "vtcode secret add openai".into(),
        sandbox: None,
        context_window: None,
        shared_ui: None,
        secret_store: None,
        session_options: None,
        bundled_skills_consent: None,
        workspace_trust: Default::default(),
        setup_completed: true,
    })?;
    assert_eq!(value["setupCompleted"], serde_json::json!(true));
    let parsed: ConfigurationSnapshot = serde_json::from_value(value)?;
    assert!(parsed.setup_completed);
    Ok(())
}
