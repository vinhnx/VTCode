//! Static catalog of local inference backends.
//!
//! This is the single home for backend identity, aliases, default endpoints,
//! and setup copy shared by the CLI (`/local`) and Desktop (Settings →
//! Local Models). It holds no runtime state and performs no I/O: callers pass
//! their own environment reader when they want current values in the guide.

/// One environment variable shown in a backend's setup guide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalBackendEnvVar {
    pub name: &'static str,
    pub description: &'static str,
    /// Secret values are reported as set/not set, never printed.
    pub secret: bool,
}

/// Identity and setup metadata for a local inference server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalBackend {
    pub key: &'static str,
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub base_url: &'static str,
    pub env_vars: &'static [LocalBackendEnvVar],
    pub install: &'static str,
    pub pull: &'static str,
    pub select: &'static str,
    pub docs: &'static str,
    /// Where to browse/download models for this backend.
    pub model_catalog: &'static str,
    pub note: &'static str,
}

const OLLAMA_ENV: &[LocalBackendEnvVar] = &[
    LocalBackendEnvVar {
        name: "OLLAMA_BASE_URL",
        description: "Ollama server base URL (default: http://localhost:11434)",
        secret: false,
    },
    LocalBackendEnvVar {
        name: "OLLAMA_NUM_CTX",
        description: "Optional Ollama context size in tokens (for example 65536)",
        secret: false,
    },
    LocalBackendEnvVar {
        name: "OLLAMA_KEEP_ALIVE",
        description: "Optional Ollama model keep-alive duration or seconds",
        secret: false,
    },
];

const LM_STUDIO_ENV: &[LocalBackendEnvVar] = &[
    LocalBackendEnvVar {
        name: "LMSTUDIO_BASE_URL",
        description: "LM Studio server base URL (default: http://localhost:1234/v1)",
        secret: false,
    },
    LocalBackendEnvVar {
        name: "LMSTUDIO_API_KEY",
        description: "Optional LM Studio API token",
        secret: true,
    },
];

const LLAMA_CPP_ENV: &[LocalBackendEnvVar] = &[
    LocalBackendEnvVar {
        name: "LLAMACPP_BASE_URL",
        description: "llama.cpp server base URL (default: http://localhost:8080/v1; 9931 is auto-detected when unset)",
        secret: false,
    },
    LocalBackendEnvVar {
        name: "LLAMACPP_MODEL_PATH",
        description: "Path to .gguf model file for auto-start",
        secret: false,
    },
    LocalBackendEnvVar {
        name: "LLAMACPP_BINARY_PATH",
        description: "Path to llama-server binary (default: search PATH)",
        secret: false,
    },
    LocalBackendEnvVar {
        name: "LLAMACPP_EXTRA_ARGS",
        description: "Extra arguments passed to llama-server",
        secret: false,
    },
    LocalBackendEnvVar {
        name: "LLAMACPP_API_KEY",
        description: "Optional llama.cpp API key",
        secret: true,
    },
];

/// Canonical backend order: the one `/local` and the Desktop settings rail
/// both present to the user.
pub const ALL: &[LocalBackend] = &[
    LocalBackend {
        key: "ollama",
        name: "Ollama",
        aliases: &["ollama"],
        base_url: "http://localhost:11434",
        env_vars: OLLAMA_ENV,
        install: "brew install ollama  (or https://ollama.com/download)",
        pull: "ollama pull inkling-2-mini:26b-a5b",
        select: "vtcode --provider ollama --model inkling-2-mini:26b-a5b",
        docs: "https://docs.ollama.com/",
        model_catalog: "https://ollama.com/library",
        note: "Cloud models use the :cloud suffix; the local default is Inkling 2 Mini.",
    },
    LocalBackend {
        key: "lmstudio",
        name: "LM Studio",
        aliases: &["lmstudio", "lm-studio", "lm_studio"],
        base_url: "http://localhost:1234/v1",
        env_vars: LM_STUDIO_ENV,
        install: "Download from https://lmstudio.ai/download",
        pull: "lms get unsloth/Inkling-2-Mini-GGUF",
        select: "vtcode --provider lmstudio --model unsloth/Inkling-2-Mini-GGUF",
        docs: "https://lmstudio.ai/docs",
        model_catalog: "https://lmstudio.ai/models",
        note: "Start the server from the Developer tab, or run `lms server start`.",
    },
    LocalBackend {
        key: "llamacpp",
        name: "llama.cpp",
        aliases: &[
            "llamacpp",
            "llama.cpp",
            "llama-cpp",
            "llama_cpp",
            "llama.app",
            "llama-app",
        ],
        base_url: "http://localhost:8080/v1",
        env_vars: LLAMA_CPP_ENV,
        install: "llama.app (https://llama.app) or llama.cpp (https://github.com/ggml-org/llama.cpp)",
        pull: "llama serve -hf unsloth/Inkling-2-Mini-GGUF:Q4_0",
        select: "vtcode --provider llamacpp --model inkling-2-mini",
        docs: "https://llama.app/docs/introduction",
        model_catalog: "https://llama.app/models",
        note: "llama.app serves on http://127.0.0.1:9931/v1; leave the base URL unset to auto-detect it. Server setup: https://llama.app/docs/serve",
    },
];

/// Named handles for the closed set of backends. They keep downstream
/// identity matches panic-free while staying tied to the catalog order.
/// The panic arms are compile-time invariants: they fire while evaluating
/// these consts if the catalog ever shrinks below three entries.
pub const OLLAMA: &LocalBackend = match ALL {
    [first, ..] => first,
    [] => panic!("local backend catalog must contain at least three entries"),
};
pub const LM_STUDIO: &LocalBackend = match ALL {
    [_, second, ..] => second,
    _ => panic!("local backend catalog must contain at least three entries"),
};
pub const LLAMA_CPP: &LocalBackend = match ALL {
    [_, _, third, ..] => third,
    _ => panic!("local backend catalog must contain at least three entries"),
};

/// Resolve a canonical key, alias, or display spelling to its backend.
#[must_use]
pub fn from_key(key: &str) -> Option<&'static LocalBackend> {
    let needle = key.trim().to_ascii_lowercase();
    ALL.iter()
        .find(|backend| backend.key == needle || backend.aliases.iter().any(|alias| *alias == needle))
}

/// Whether a provider code + model id name a *local* route eligible for the
/// premium local-models badge: a configured local backend serving a
/// non-`:cloud` model. Ollama Cloud models are remote and never qualify.
/// Classification only — callers pass the already-resolved provider code
/// (aliases accepted) and model id.
pub fn is_local_model_route(provider_code: &str, model_id: &str) -> bool {
    let Some(backend) = from_key(provider_code) else {
        return false;
    };
    if !(backend.key == "ollama" || backend.key == "lmstudio" || backend.key == "llamacpp") {
        return false;
    }
    let trimmed = model_id.trim();
    !(trimmed.ends_with(":cloud") || trimmed.ends_with("-cloud"))
}

/// Badge label for a running local model route — one string, two surfaces.
pub const PREMIUM_LOCAL_BADGE: &str = "Local";

/// Resolve the backend that owns a canonical key.
#[must_use]
pub fn by_key(key: &str) -> Option<&'static LocalBackend> {
    ALL.iter().find(|backend| backend.key == key)
}

/// Render the shared setup guide. `current_value` lets callers show the
/// effective environment without this module reading the process environment.
#[must_use]
pub fn setup_guide(backend: &LocalBackend, current_value: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let mut lines = vec![
        format!("{} setup", backend.name),
        format!("Endpoint:  {}", backend.base_url),
        String::new(),
        format!("Install:   {}", backend.install),
        format!("Model:     {}", backend.pull),
        format!("Select:    {}", backend.select),
        format!("Docs:      {}", backend.docs),
        format!("Models:    {}", backend.model_catalog),
    ];
    if !backend.note.is_empty() {
        lines.push(format!("Note:      {}", backend.note));
    }
    lines.push(String::new());
    lines.push("Environment:".to_string());
    for var in backend.env_vars {
        let value = match current_value(var.name) {
            Some(value) if var.secret => format!("(set, {} chars)", value.trim().len()),
            Some(value) => value,
            None => "(not set)".to_string(),
        };
        lines.push(format!("  {} = {}", var.name, value));
        lines.push(format!("    {}", var.description));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_canonical_key_resolves_once() {
        for backend in ALL {
            assert_eq!(from_key(backend.key), Some(backend));
            assert_eq!(by_key(backend.key), Some(backend));
            assert!(backend.aliases.iter().all(|alias| from_key(alias) == Some(backend)));
        }
    }

    #[test]
    fn named_handles_are_the_catalog_entries() {
        let mut entries = ALL.iter();
        assert!(std::ptr::eq(OLLAMA, entries.next().expect("ollama entry")));
        assert!(std::ptr::eq(LM_STUDIO, entries.next().expect("lm-studio entry")));
        assert!(std::ptr::eq(LLAMA_CPP, entries.next().expect("llama-cpp entry")));
        assert_eq!(entries.next(), None);
    }

    #[test]
    fn llama_app_is_an_alias_of_llama_cpp() {
        let backend = from_key("llama.app").expect("llama.app alias");
        assert_eq!(backend.key, "llamacpp");
        assert_eq!(from_key("LLAMA-APP"), Some(backend));
        let lines = setup_guide(backend, |_| None);
        assert!(lines.iter().any(|line| line.contains("127.0.0.1:9931")));
        assert!(lines.iter().any(|line| line.contains("https://llama.app/models")));
        assert!(lines.iter().any(|line| line.contains("https://llama.app/docs/introduction")));
    }

    #[test]
    fn setup_guide_shows_current_environment_values() {
        let backend = from_key("ollama").expect("ollama backend");
        let lines =
            setup_guide(backend, |name| (name == "OLLAMA_BASE_URL").then(|| "http://localhost:11434".to_string()));
        assert!(
            lines
                .iter()
                .any(|line| line.contains("OLLAMA_BASE_URL = http://localhost:11434"))
        );
        assert!(lines.iter().any(|line| line.contains("inkling-2-mini")));
    }

    #[test]
    fn local_route_classification_covers_aliases_and_excludes_cloud() {
        assert!(is_local_model_route("ollama", "inkling-2-mini:26b-a5b"));
        assert!(is_local_model_route("llama.app", "inkling-2-mini"));
        assert!(is_local_model_route("LM-Studio", "unsloth/Inkling-2-Mini-GGUF"));
        assert!(!is_local_model_route("ollama", "gpt-oss:120b-cloud"), "cloud models are remote");
        assert!(!is_local_model_route("ollama-cloud", "inkling-2-small:cloud"));
        assert!(!is_local_model_route("openai", "gpt-5.6-sol"));
        assert!(!is_local_model_route("custom-gateway", "qwen3"));
    }

    #[test]
    fn setup_guide_never_prints_secret_values() {
        let backend = from_key("llamacpp").expect("llama.cpp backend");
        let lines = setup_guide(backend, |name| (name == "LLAMACPP_API_KEY").then(|| "super-secret-token".to_string()));
        assert!(!lines.iter().any(|line| line.contains("super-secret-token")));
        assert!(lines.iter().any(|line| line.contains("LLAMACPP_API_KEY = (set, 18 chars)")));
    }
}
