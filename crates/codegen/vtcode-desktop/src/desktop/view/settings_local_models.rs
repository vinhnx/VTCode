use super::*;
use vtcode_commons::local_backends;

/// Local-model setup lives entirely on the shared backend catalog, the same
/// source `/local configure` renders in the CLI. No I/O in render: the page
/// shows install, model, selection, and environment guidance, while live
/// server status stays in `/local status`.
pub(super) fn render_local_models_settings_content(cx: &mut App) -> AnyElement {
    // English literals: new strings stay untranslated until every locale has
    // a native-quality translation (desktop crate guidance).
    let intro = "Choose a local backend, install it, download a model, then select it in VT Code. Use /local status to check a running server.";
    let colors = cx.theme().colors;
    let mut groups = Vec::with_capacity(local_backends::ALL.len());
    for backend in local_backends::ALL {
        let title = backend.name.to_string();
        let env_names: Vec<&str> = backend.env_vars.iter().map(|var| var.name).collect();
        let select = backend.select.to_string();
        let group = settings_group_box(title.clone(), &colors)
            .child(settings_row(
                "Endpoint".to_string(),
                "Default server address".to_string(),
                div().child(backend.base_url.to_string()),
                &colors,
            ))
            .child(settings_row(
                "Install".to_string(),
                "Install or download the server".to_string(),
                div().child(backend.install.to_string()),
                &colors,
            ))
            .child(settings_row(
                "Model".to_string(),
                "Download the recommended local model".to_string(),
                div().child(backend.pull.to_string()),
                &colors,
            ))
            .child(settings_row(
                "Select".to_string(),
                "Start VT Code with this provider and model".to_string(),
                desktop_ghost_button(format!("local-models-copy-{id}", id = backend.key))
                    .label("Copy command".to_string())
                    .small()
                    .on_click(move |_, _window: &mut Window, cx: &mut App| {
                        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(select.clone()));
                    }),
                &colors,
            ))
            .child(settings_row(
                "Environment".to_string(),
                "Optional overrides read by the CLI and Desktop".to_string(),
                div().child(env_names.join(", ")),
                &colors,
            ))
            .child(settings_row(
                "Docs".to_string(),
                "Backend documentation".to_string(),
                div().child(backend.docs.to_string()),
                &colors,
            ))
            .child(settings_row(
                "Models".to_string(),
                "Browse models for this backend".to_string(),
                div().child(backend.model_catalog.to_string()),
                &colors,
            ))
            .child(settings_row("Note".to_string(), String::new(), div().child(backend.note.to_string()), &colors));
        let group_id = match backend.key {
            "ollama" => "local-models-group-ollama",
            "lmstudio" => "local-models-group-lmstudio",
            _ => "local-models-group-llamacpp",
        };
        groups.push(accessible_group_box(group_id, title, group));
    }

    div()
        .id("local-models-settings")
        .test_support()
        .flex()
        .flex_col()
        .gap(themes::layout::settings::GROUP_GAP)
        .child(row_description(intro.to_string(), &colors))
        .children(groups)
        .into_any_element()
}

impl DesktopView {
    pub(super) fn render_local_models_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        render_local_models_settings_content(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_models_page_covers_every_shared_backend() {
        for backend in local_backends::ALL {
            assert!(!backend.name.is_empty(), "backend name must be renderable");
            assert!(!backend.select.is_empty(), "backend needs a selection command");
        }
        assert_eq!(local_backends::ALL.len(), 3);
    }
}
