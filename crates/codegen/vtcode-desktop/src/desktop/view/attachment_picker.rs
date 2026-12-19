//! Attachment files: native picker attach/remove and bounded reads.
//! The tree picker surface was removed with the files panel; attaching
//! goes through the OS file dialog only.

use super::*;

pub(super) fn is_image_path(path: &str) -> bool {
    vtcode_commons::image::has_supported_image_extension(Path::new(path))
}

/// Maximum text-attachment size. Reads stop one byte past the cap so an
/// oversized (or non-regular) dropped file is rejected without loading it
/// whole into memory.
const MAX_ATTACHMENT_TEXT_BYTES: usize = 64 * 1024;

/// Read an attachment bounded to the workspace: canonicalization keeps
/// symlinks inside the root, images pass by path only, text is capped at
/// 64 KiB of UTF-8.
pub(super) fn read_attachment(root: &Path, path: &Path) -> Result<vtcode_desktop_protocol::TurnAttachment, String> {
    let root = vtcode_commons::paths::canonicalize(root).map_err(|error| error.to_string())?;
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    let Ok(resolved) = vtcode_commons::paths::canonicalize(&candidate) else {
        return Err("missing".to_string());
    };
    // Dropped files may live outside the workspace (Finder drags); relative
    // paths stay confined to the workspace root.
    let relative = match resolved.strip_prefix(&root) {
        Ok(relative) => relative.to_string_lossy().replace('\\', "/"),
        Err(_) if path.is_absolute() => resolved.to_string_lossy().replace('\\', "/"),
        Err(_) => return Err("outside workspace".to_string()),
    };
    if is_image_path(&relative) {
        return Ok(vtcode_desktop_protocol::TurnAttachment { path: relative, text: String::new() });
    }
    let lower = relative.to_ascii_lowercase();
    if vtcode_commons::image::UNSUPPORTED_BINARY_IMAGE_EXTENSIONS
        .iter()
        .any(|extension| lower.ends_with(&format!(".{extension}")))
    {
        return Err(format!("\"{relative}\" is a binary image format (BMP/TIFF) that the providers do not accept."));
    }
    // Bounded read mirroring the deleted files-panel preview reader: only
    // regular files, at most cap+1 bytes (the extra byte detects oversize
    // without trusting metadata), and NUL-bearing content is binary, not
    // text — even when it happens to be valid UTF-8.
    let reject =
        |relative: &str| format!("\u{201c}{relative}\u{201d} must be a UTF-8 text file no larger than 64 KiB.");
    let file = match std::fs::File::open(&resolved) {
        Ok(file) => file,
        Err(_) => return Err(reject(&relative)),
    };
    if !file.metadata().is_ok_and(|metadata| metadata.is_file()) {
        return Err(reject(&relative));
    }
    use std::io::Read as _;
    let mut bytes = Vec::new();
    match file.take((MAX_ATTACHMENT_TEXT_BYTES + 1) as u64).read_to_end(&mut bytes) {
        Ok(_) => {}
        Err(_) => return Err(reject(&relative)),
    }
    if bytes.len() > MAX_ATTACHMENT_TEXT_BYTES || bytes.contains(&0_u8) {
        return Err(reject(&relative));
    }
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(_) => return Err(reject(&relative)),
    };
    Ok(vtcode_desktop_protocol::TurnAttachment { path: relative, text })
}

impl DesktopView {
    pub(super) fn attach_files(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        const MAX_ATTACHMENTS: usize = 5;

        if self.attachment_panel.attachments_picker_open
            || self.workspace.is_none()
            || self.session_load.session_request.is_some()
        {
            return;
        }
        self.attachment_panel.attachments_picker_open = true;
        let Some(workspace) = self.workspace.clone() else {
            self.attachment_panel.attachments_picker_open = false;
            return;
        };
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(rust_i18n::t!("app.composer.attach_files").to_string().into()),
        });
        cx.notify();
        let session_id = self.selected_session_id.clone();
        self.attachment_panel.attachments_task = Some(cx.spawn(async move |view, cx| {
            let result = picked.await;
            let result = match result {
                Ok(Ok(Some(paths))) => {
                    let root = workspace.clone();
                    // Bound both work and retained data, even for a very large native selection.
                    Ok(cx
                        .background_spawn(async move {
                            let overflow = paths.len() > MAX_ATTACHMENTS;
                            let results = paths
                                .into_iter()
                                .take(MAX_ATTACHMENTS)
                                .map(|path| read_attachment(&root, &path))
                                .collect::<Vec<_>>();
                            (results, overflow)
                        })
                        .await)
                }
                Ok(Ok(None)) => Ok((Vec::new(), false)),
                Ok(Err(error)) => Err(rust_i18n::t!("app.files.picker_failed", error = error.to_string()).to_string()),
                Err(_) => Err(rust_i18n::t!("app.files.picker_disconnected").to_string()),
            };
            let _updated = view.update(cx, |view, cx| {
                view.attachment_panel.attachments_picker_open = false;
                if view.workspace.as_ref() != Some(&workspace) || view.selected_session_id != session_id {
                    cx.notify();
                    return;
                }
                match result {
                    Err(error) => view.error = Some(error),
                    Ok((results, overflow)) => {
                        if overflow {
                            view.error =
                                Some(rust_i18n::t!(i18n::COMPOSER_ATTACHMENTS_LIMIT, n = MAX_ATTACHMENTS).to_string());
                        }
                        for result in results {
                            match result {
                                Ok(attachment) => {
                                    if view
                                        .attachment_panel
                                        .attachments
                                        .iter()
                                        .any(|existing| existing.path == attachment.path)
                                    {
                                        continue;
                                    }
                                    if view.attachment_panel.attachments.len() >= MAX_ATTACHMENTS {
                                        view.error = Some(
                                            rust_i18n::t!(i18n::COMPOSER_ATTACHMENTS_LIMIT, n = MAX_ATTACHMENTS)
                                                .to_string(),
                                        );
                                        break;
                                    }
                                    view.attachment_panel.attachments.push(attachment);
                                }
                                Err(error) => view.error = Some(error),
                            }
                        }
                    }
                }
                cx.notify();
            });
        }));
    }
    pub(super) fn remove_attachment(&mut self, path: String, cx: &mut Context<Self>) {
        self.attachment_panel.attachments.retain(|attachment| attachment.path != path);
        let _ = self.attachment_panel.attachment_thumbnails.remove(&path);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace_with(name: &str, bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::TempDir::new().expect("temp workspace");
        let path = root.path().join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent dirs");
        }
        std::fs::write(&path, bytes).expect("write fixture");
        (root, path)
    }

    #[test]
    fn text_at_exact_cap_is_accepted_and_one_byte_over_is_rejected() {
        let at_cap = vec![b'a'; MAX_ATTACHMENT_TEXT_BYTES];
        let (root, _) = workspace_with("at-cap.txt", &at_cap);
        let attachment = read_attachment(root.path(), Path::new("at-cap.txt")).expect("exactly 64 KiB must attach");
        assert_eq!(attachment.text.len(), MAX_ATTACHMENT_TEXT_BYTES);

        let over_cap = vec![b'a'; MAX_ATTACHMENT_TEXT_BYTES + 1];
        let (root, _) = workspace_with("over-cap.txt", &over_cap);
        let error = read_attachment(root.path(), Path::new("over-cap.txt")).expect_err("64 KiB + 1 must be rejected");
        assert!(error.contains("64 KiB"), "{error}");
    }

    #[test]
    fn binary_and_non_utf8_text_is_rejected() {
        let (root, _) = workspace_with("nul.txt", b"text\x00with-nul");
        let error = read_attachment(root.path(), Path::new("nul.txt")).expect_err("NUL content is binary");
        assert!(error.contains("64 KiB"), "{error}");

        let (root, _) = workspace_with("latin.txt", &[0xff, 0xfe, b'a']);
        assert!(read_attachment(root.path(), Path::new("latin.txt")).is_err());
    }

    #[test]
    fn directory_and_relative_escape_are_rejected() {
        let (root, _) = workspace_with("dir/inner.txt", b"inner");
        let error = read_attachment(root.path(), Path::new("dir")).expect_err("a directory is not a text file");
        assert!(error.contains("64 KiB"), "{error}");

        let outside = tempfile::TempDir::new().expect("outside tempdir");
        std::fs::write(outside.path().join("secret.txt"), b"secret").expect("write outside fixture");
        let relative = Path::new("../")
            .join(outside.path().file_name().expect("tempdir name"))
            .join("secret.txt");
        let error = read_attachment(root.path(), &relative).expect_err("relative escape must be rejected");
        assert_eq!(error, "outside workspace");
    }

    #[test]
    fn absolute_path_outside_workspace_attaches_like_a_dropped_file() {
        let (root, _) = workspace_with("inside.txt", b"inside");
        let outside = tempfile::TempDir::new().expect("outside tempdir");
        let dropped = outside.path().join("dropped.txt");
        std::fs::write(&dropped, b"dropped text").expect("write dropped fixture");

        let attachment = read_attachment(root.path(), &dropped).expect("absolute dropped file must attach");
        assert_eq!(attachment.text, "dropped text");
        assert!(attachment.path.ends_with("dropped.txt"), "{}", attachment.path);
    }

    #[test]
    fn stemless_dotfile_is_text_not_an_image() {
        assert!(!is_image_path(".png"));
        assert!(is_image_path("shot.png"));
        assert!(is_image_path("dir/photo.JPG"));

        let (root, _) = workspace_with(".png", b"not actually a png");
        let attachment = read_attachment(root.path(), Path::new(".png")).expect("stemless dotfile reads as text");
        assert_eq!(attachment.text, "not actually a png");
    }

    #[test]
    fn supported_images_attach_by_path_and_binary_images_are_rejected() {
        let (root, _) = workspace_with("shot.png", &[0x89, b'P', b'N', b'G']);
        let attachment = read_attachment(root.path(), Path::new("shot.png")).expect("png attaches by path");
        assert_eq!(attachment.path, "shot.png");
        assert!(attachment.text.is_empty());

        let (root, _) = workspace_with("scan.bmp", b"BMxxxx");
        let error = read_attachment(root.path(), Path::new("scan.bmp")).expect_err("bmp must be rejected");
        assert!(error.contains("binary image"), "{error}");
    }
}
