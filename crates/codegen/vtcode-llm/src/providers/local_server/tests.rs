use super::*;

#[tokio::test]
#[cfg(unix)]
async fn store_managed_child_recovers_poisoned_lock() {
    let child = tokio::process::Command::new("true").spawn().expect("spawn test child");
    let pid = child.id();

    // Poison the registry the way a panic in a holder would.
    let poisoned = std::thread::spawn(|| {
        let _guard = MANAGED_PROCESSES.lock().unwrap();
        panic!("simulated panic while holding managed processes lock");
    });
    assert!(poisoned.join().is_err());
    assert!(MANAGED_PROCESSES.is_poisoned());

    // A poisoned lock must not silently skip registration: the registry
    // has to reflect the process that `stop_*` and status paths manage.
    store_managed_child(LocalProvider::LmStudio, child);

    let mut taken = take_managed_child(LocalProvider::LmStudio).expect("child must be registered despite poison");
    assert_eq!(taken.id(), pid);
    let _ = taken.wait().await;
}

#[test]
fn test_provider_from_key() {
    assert_eq!(LocalProvider::from_key("ollama"), Some(LocalProvider::Ollama));
    assert_eq!(LocalProvider::from_key("lmstudio"), Some(LocalProvider::LmStudio));
    assert_eq!(LocalProvider::from_key("lm-studio"), Some(LocalProvider::LmStudio));
    assert_eq!(LocalProvider::from_key("lm_studio"), Some(LocalProvider::LmStudio));
    assert_eq!(LocalProvider::from_key("llama_cpp"), Some(LocalProvider::LlamaCpp));
    assert_eq!(LocalProvider::from_key("llamacpp"), Some(LocalProvider::LlamaCpp));
    assert_eq!(LocalProvider::from_key("llama.cpp"), Some(LocalProvider::LlamaCpp));
    assert_eq!(LocalProvider::from_key("llama.app"), Some(LocalProvider::LlamaCpp));
    assert_eq!(LocalProvider::from_key("LLAMA-APP"), Some(LocalProvider::LlamaCpp));
    assert_eq!(LocalProvider::from_key("unknown"), None);
}

#[test]
fn test_provider_key_roundtrip() {
    for &p in LocalProvider::all() {
        assert_eq!(LocalProvider::from_key(p.key()), Some(p));
    }
}

#[test]
fn env_config_uses_the_shared_catalog_and_canonical_names() {
    for &provider in LocalProvider::all() {
        let documented: Vec<&str> = provider.backend().env_vars.iter().map(|var| var.name).collect();
        let runtime: Vec<&str> = env_config(provider).iter().map(|var| var.name).collect();
        assert_eq!(documented, runtime, "env docs drifted for {provider:?}");
    }
    let ollama: Vec<&str> = env_config(LocalProvider::Ollama).iter().map(|var| var.name).collect();
    assert!(ollama.contains(&env_vars::OLLAMA_BASE_URL));
    assert!(ollama.contains(&env_vars::OLLAMA_NUM_CTX));
    assert!(ollama.contains(&env_vars::OLLAMA_KEEP_ALIVE));
    let llamacpp: Vec<&str> = env_config(LocalProvider::LlamaCpp).iter().map(|var| var.name).collect();
    assert!(llamacpp.contains(&env_vars::LLAMACPP_MODEL_PATH));
}

#[test]
fn setup_guide_is_shared_with_the_desktop_settings_page() {
    let lines = setup_guide(LocalProvider::LlamaCpp);
    assert!(lines.iter().any(|line| line.contains("127.0.0.1:9931")));
    assert!(lines.iter().any(|line| line.contains("LLAMACPP_BASE_URL =")));
}

#[test]
fn test_provider_display_names() {
    assert_eq!(LocalProvider::Ollama.display_name(), "Ollama");
    assert_eq!(LocalProvider::LmStudio.display_name(), "LM Studio");
    assert_eq!(LocalProvider::LlamaCpp.display_name(), "llama.cpp");
}

#[test]
fn test_strip_path_suffix() {
    assert_eq!(strip_path_suffix("http://localhost:11434/v1"), "http://localhost:11434");
    assert_eq!(strip_path_suffix("http://localhost:1234/v1/"), "http://localhost:1234");
    assert_eq!(strip_path_suffix("http://localhost:8080"), "http://localhost:8080");
}

#[test]
fn test_is_local_base_url_accepts_loopback() {
    for url in [
        "http://localhost:11434",
        "https://localhost:1234/v1",
        "http://127.0.0.1:8080/v1",
        "http://127.1.2.3:9999",
        "http://0.0.0.0:8080",
        "http://[::1]:1234/v1",
    ] {
        assert!(is_local_base_url(url), "expected local: {url}");
    }
}

#[test]
fn test_is_local_base_url_rejects_remote() {
    for url in [
        "http://192.168.1.10:11434",
        "https://api.openai.com/v1",
        "http://example.com:8080/v1",
        "http://10.0.0.5:1234",
    ] {
        assert!(!is_local_base_url(url), "expected remote: {url}");
    }
}
