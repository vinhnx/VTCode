#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
use assert_fs::TempDir;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::json;
use std::io::Write;
use std::sync::Arc;
use vtcode_core::tools::file_ops::FileOpsTool;
use vtcode_core::tools::grep_file::GrepSearchManager;

#[tokio::test]
async fn read_file_returns_base64_for_images() {
    let workspace = TempDir::new().expect("temp workspace");
    let image_path = workspace.path().join("sample.png");

    // Minimal PNG header to mimic binary content
    let mut file = std::fs::File::create(&image_path).expect("create png");
    file.write_all(&[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, // PNG header
        0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, // IHDR chunk start
    ])
    .expect("write png header");

    let grep_manager = Arc::new(GrepSearchManager::new(workspace.path().to_path_buf()));
    let file_tool = FileOpsTool::new(workspace.path().to_path_buf(), grep_manager);

    let args = json!({
        "path": image_path.to_string_lossy(),
    });

    let value = file_tool.read_file(args).await.expect("read file");
    assert_eq!(value["success"].as_bool(), Some(true));
    assert_eq!(value["binary"].as_bool(), Some(true));
    assert_eq!(value["encoding"].as_str(), Some("base64"));
    // Fields surfaced top-level are not duplicated into metadata.data.
    assert_eq!(value["content_kind"].as_str(), Some("image"));
    assert_eq!(value["mime_type"].as_str(), Some("image/png"));
    assert!(value["metadata"]["data"].get("content_kind").is_none());
    assert!(value["metadata"]["data"].get("mime_type").is_none());

    let base64_payload = value["content"].as_str().expect("base64 payload");
    let decoded = BASE64.decode(base64_payload).expect("decode base64 image");
    assert_eq!(decoded.len(), 16);
}

#[tokio::test]
async fn read_file_reports_text_metadata() {
    let workspace = TempDir::new().expect("temp workspace");
    let text_path = workspace.path().join("note.txt");
    std::fs::write(&text_path, b"hello world\n").expect("write text file");

    let grep_manager = Arc::new(GrepSearchManager::new(workspace.path().to_path_buf()));
    let file_tool = FileOpsTool::new(workspace.path().to_path_buf(), grep_manager);

    let args = json!({
        "path": text_path.to_string_lossy(),
    });

    let value = file_tool.read_file(args).await.expect("read file");
    assert_eq!(value["success"].as_bool(), Some(true));
    assert_eq!(value["content_kind"].as_str(), Some("text"));
    assert_eq!(value["encoding"].as_str(), Some("utf8"));
    // Fields surfaced top-level are not duplicated into metadata.data.
    assert!(value["metadata"]["data"].get("content_kind").is_none());
    assert!(value["metadata"]["data"].get("encoding").is_none());
}

#[tokio::test]
async fn read_file_reads_svg_as_text_instead_of_an_image_part() {
    // SVG is XML text: providers refuse it as `input_image` (400), so the
    // read tool must return it as text rather than base64 image content.
    let workspace = TempDir::new().expect("temp workspace");
    let svg_path = workspace.path().join("logo.svg");
    std::fs::write(&svg_path, b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>\n").expect("write svg");

    let grep_manager = Arc::new(GrepSearchManager::new(workspace.path().to_path_buf()));
    let file_tool = FileOpsTool::new(workspace.path().to_path_buf(), grep_manager);

    let args = json!({
        "path": svg_path.to_string_lossy(),
    });

    let value = file_tool.read_file(args).await.expect("read file");
    assert_eq!(value["success"].as_bool(), Some(true));
    assert_eq!(value["binary"].as_bool(), None);
    let content = value["content"].as_str().expect("text content");
    assert!(content.contains("<svg"), "svg source should be readable as text, got: {content}");
}

/// Generate a tiny real video with ffmpeg's lavfi source. Returns `None`
/// when ffmpeg cannot encode here (missing binary or codec), so the test
/// skips instead of failing on hosts without a decoder toolchain.
fn generate_test_video(path: &std::path::Path) -> bool {
    std::process::Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=2:size=320x240:rate=10",
            "-c:v",
            "mpeg4",
            "-pix_fmt",
            "yuv420p",
            "-q:v",
            "5",
        ])
        .arg(path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success() && path.is_file())
}

#[allow(
    clippy::expect_used,
    reason = "test helper outside a test fn: malformed fixture output should panic with context"
)]
fn content_items(value: &serde_json::Value) -> Vec<serde_json::Value> {
    let content = value["content"].as_str().expect("video content is JSON array text");
    serde_json::from_str(content).expect("video content must parse as an item array")
}

#[tokio::test]
async fn read_file_video_returns_metadata_then_sampled_frames() {
    let workspace = TempDir::new().expect("temp workspace");
    let video_path = workspace.path().join("clip.mp4");
    if !generate_test_video(&video_path) {
        eprintln!("skipping video read test: ffmpeg cannot generate a fixture video here");
        return;
    }

    let grep_manager = Arc::new(GrepSearchManager::new(workspace.path().to_path_buf()));
    let file_tool = FileOpsTool::new(workspace.path().to_path_buf(), grep_manager);
    let path_arg = video_path.to_string_lossy();

    // Metadata-only read: no segment parameters, no frames.
    let metadata = file_tool
        .read_file(json!({ "path": path_arg }))
        .await
        .expect("metadata read must succeed");
    assert_eq!(metadata["success"].as_bool(), Some(true));
    assert_eq!(metadata["content_kind"].as_str(), Some("video"));
    assert_eq!(metadata["binary"].as_bool(), Some(true));
    assert_eq!(metadata["mime_type"].as_str(), Some("video/mp4"));
    let metadata_items = content_items(&metadata);
    assert_eq!(metadata_items.len(), 1, "metadata read returns one text item");
    let metadata_text = metadata_items[0]["text"].as_str().expect("text item");
    assert!(metadata_text.contains("duration 2s"), "probe header expected: {metadata_text}");
    assert!(metadata_text.contains("320x240"), "source size expected: {metadata_text}");

    // Segment read: 0..1s at 2 fps yields frames at t=0s and t=0.5s.
    let frames = file_tool
        .read_file(json!({
            "path": video_path.to_string_lossy(),
            "start_seconds": 0.0,
            "end_seconds": 1.0,
            "fps": 2.0,
        }))
        .await
        .expect("segment read must succeed");
    assert_eq!(frames["success"].as_bool(), Some(true));
    let items = content_items(&frames);
    assert_eq!(items[0]["type"], "input_text");
    let header = items[0]["text"].as_str().expect("header text");
    assert!(header.contains("2 frame(s) at t=0s, 0.5s"), "frame timestamps expected: {header}");
    let images: Vec<&serde_json::Value> = items.iter().filter(|item| item["type"] == "input_image").collect();
    assert_eq!(images.len(), 2, "two sampled frames expected");
    for image in images {
        let url = image["image_url"].as_str().expect("image url");
        let encoded = url.strip_prefix("data:image/jpeg;base64,").expect("jpeg data url");
        let decoded = BASE64.decode(encoded).expect("frame base64");
        assert_eq!(&decoded[..2], &[0xFF, 0xD8], "frame must start with JPEG SOI");
        assert_eq!(&decoded[decoded.len() - 2..], &[0xFF, 0xD9], "frame must end with JPEG EOI");
    }
}

#[tokio::test]
async fn read_file_video_segment_beyond_duration_explains_instead_of_failing() {
    let workspace = TempDir::new().expect("temp workspace");
    let video_path = workspace.path().join("clip.mp4");
    if !generate_test_video(&video_path) {
        eprintln!("skipping video read test: ffmpeg cannot generate a fixture video here");
        return;
    }

    let grep_manager = Arc::new(GrepSearchManager::new(workspace.path().to_path_buf()));
    let file_tool = FileOpsTool::new(workspace.path().to_path_buf(), grep_manager);

    let value = file_tool
        .read_file(json!({
            "path": video_path.to_string_lossy(),
            "start_seconds": 99.0,
        }))
        .await
        .expect("out-of-range segment must explain, not error");
    assert_eq!(value["success"].as_bool(), Some(true));
    let items = content_items(&value);
    assert_eq!(items.len(), 1, "no frames beyond the duration");
    assert!(
        items[0]["text"].as_str().expect("text").contains("No frames"),
        "explanation expected: {}",
        items[0]["text"]
    );
}

#[tokio::test]
async fn read_file_video_rejects_end_not_after_start() {
    let workspace = TempDir::new().expect("temp workspace");
    let video_path = workspace.path().join("clip.mp4");
    if !generate_test_video(&video_path) {
        eprintln!("skipping video read test: ffmpeg cannot generate a fixture video here");
        return;
    }

    let grep_manager = Arc::new(GrepSearchManager::new(workspace.path().to_path_buf()));
    let file_tool = FileOpsTool::new(workspace.path().to_path_buf(), grep_manager);

    let outcome = file_tool
        .read_file(json!({
            "path": video_path.to_string_lossy(),
            "start_seconds": 1.0,
            "end_seconds": 1.0,
        }))
        .await;
    let message = match outcome {
        Ok(value) => value.to_string(),
        Err(error) => error.to_string(),
    };
    assert!(message.contains("end_seconds"), "unexpected outcome: {message}");
}

#[tokio::test]
async fn read_file_rejects_bmp_with_an_actionable_error() {
    // BMP is binary but no vision API accepts it: fail loudly instead of
    // returning mojibake text or a payload providers reject with 400.
    let workspace = TempDir::new().expect("temp workspace");
    let bmp_path = workspace.path().join("bitmap.bmp");
    std::fs::write(&bmp_path, b"BM binary-image-bytes").expect("write bmp");

    let grep_manager = Arc::new(GrepSearchManager::new(workspace.path().to_path_buf()));
    let file_tool = FileOpsTool::new(workspace.path().to_path_buf(), grep_manager);

    let args = json!({
        "path": bmp_path.to_string_lossy(),
    });

    let outcome = file_tool.read_file(args).await;
    let message = match outcome {
        Ok(value) => {
            assert_eq!(value["success"].as_bool(), Some(false), "bmp read must not succeed");
            value.to_string()
        }
        Err(error) => error.to_string(),
    };
    assert!(message.contains("Unsupported image format"), "unexpected outcome: {message}");
}
