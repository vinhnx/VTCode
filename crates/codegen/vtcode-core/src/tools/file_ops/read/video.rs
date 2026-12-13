//! Video reads for `read_file`: metadata probe plus sampled frames.
//!
//! This mirrors the client-side `video_read` pattern (metadata first, then a
//! narrow segment of frames): the video stays on disk, only the requested
//! frames travel to the model as `input_image` items, and every source is
//! bounded (frame count, width, per-frame and total inline size). Audio is
//! reported in metadata but not extracted: no provider content part in VT
//! Code carries audio yet. Frames are decoded locally by `ffprobe`/`ffmpeg`
//! resolved from `PATH`; when either is missing the read fails with an
//! actionable error instead of dumping binary text into context.

use crate::tools::error_helpers::with_file_context;
use crate::tools::types::Input;
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use serde_json::{Value, json};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Extensions treated as video files by `read_file`.
pub(super) const VIDEO_EXTENSIONS: &[&str] = &["mp4", "mov", "webm", "mkv", "m4v"];

const DEFAULT_FPS: f64 = 1.0;
const MIN_FPS: f64 = 0.1;
const MAX_FPS: f64 = 10.0;
const DEFAULT_MAX_FRAMES: usize = 8;
const MAX_FRAMES: usize = 16;
const DEFAULT_WIDTH: u32 = 768;
const MIN_WIDTH: u32 = 160;
const MAX_WIDTH: u32 = 1920;
/// Per-frame decoded JPEG cap; one 1920px frame at high quality stays far below.
const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;
/// Total inline (base64) budget for one read, so a segment cannot flood context.
const MAX_TOTAL_BASE64_BYTES: usize = 24 * 1024 * 1024;
const SUBPROCESS_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) fn is_video_path(path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(|ext| ext.to_str()) else {
        return false;
    };
    VIDEO_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str())
}

pub(super) fn video_mime_type(path: &Path) -> &'static str {
    let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or("");
    match extension.to_ascii_lowercase().as_str() {
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        _ => "video/mp4",
    }
}

/// A validated frame-sampling request. Numeric knobs are clamped into their
/// supported ranges (the model keeps calling); only a malformed segment
/// (negative start, `end <= start`, non-finite values) is an error.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct SegmentRequest {
    pub(super) start_seconds: f64,
    pub(super) end_seconds: Option<f64>,
    pub(super) fps: f64,
    pub(super) max_frames: usize,
    pub(super) width: u32,
}

impl SegmentRequest {
    /// `Ok(None)` means the caller supplied no segment parameters and wants
    /// metadata only. `Ok(Some(_))` is a clamped, validated segment.
    fn from_input(input: &Input) -> Result<Option<Self>> {
        let supplied = input.start_seconds.is_some()
            || input.end_seconds.is_some()
            || input.fps.is_some()
            || input.max_frames.is_some()
            || input.width.is_some();
        if !supplied {
            return Ok(None);
        }
        let start_seconds = input.start_seconds.unwrap_or(0.0);
        if !start_seconds.is_finite() || start_seconds < 0.0 {
            bail!("start_seconds must be a finite number >= 0, got {start_seconds}");
        }
        let end_seconds = input.end_seconds;
        if let Some(end) = end_seconds
            && (!end.is_finite() || end <= start_seconds)
        {
            bail!("end_seconds must be finite and greater than start_seconds ({start_seconds}), got {end}");
        }
        let fps_raw = input.fps.unwrap_or(DEFAULT_FPS);
        if !fps_raw.is_finite() {
            bail!("fps must be finite");
        }
        let fps = fps_raw.clamp(MIN_FPS, MAX_FPS);
        let max_frames = input.max_frames.unwrap_or(DEFAULT_MAX_FRAMES).clamp(1, MAX_FRAMES);
        let width = input.width.unwrap_or(DEFAULT_WIDTH).clamp(MIN_WIDTH, MAX_WIDTH);
        Ok(Some(Self { start_seconds, end_seconds, fps, max_frames, width }))
    }
}

/// Facts `ffprobe` reports about one video file.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct VideoProbe {
    pub(super) duration_seconds: f64,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) source_fps: f64,
    pub(super) has_audio: bool,
}

fn parse_rational_fps(raw: &str) -> f64 {
    let mut parts = raw.split('/');
    let numerator: f64 = parts.next().and_then(|p| p.trim().parse().ok()).unwrap_or(0.0);
    let denominator: f64 = parts.next().and_then(|p| p.trim().parse().ok()).unwrap_or(1.0);
    if denominator == 0.0 || !numerator.is_finite() || !denominator.is_finite() {
        return 0.0;
    }
    numerator / denominator
}

/// Parse `ffprobe -show_entries stream=...,format=duration -of json` output.
/// Pure so probe handling is testable without ffmpeg.
pub(super) fn parse_probe_json(value: &Value) -> Result<VideoProbe> {
    let streams = value
        .get("streams")
        .and_then(Value::as_array)
        .context("ffprobe output has no streams array")?;
    let video = streams
        .iter()
        .find(|stream| stream.get("codec_type").and_then(Value::as_str) == Some("video"))
        .context("ffprobe found no video stream")?;
    let width = video.get("width").and_then(Value::as_u64).unwrap_or(0);
    let height = video.get("height").and_then(Value::as_u64).unwrap_or(0);
    let source_fps = video
        .get("avg_frame_rate")
        .and_then(Value::as_str)
        .map(parse_rational_fps)
        .unwrap_or(0.0);
    let duration_seconds = value
        .get("format")
        .and_then(|format| format.get("duration"))
        .and_then(Value::as_str)
        .and_then(|raw| raw.trim().parse::<f64>().ok())
        .filter(|duration| duration.is_finite() && *duration > 0.0)
        .context("ffprobe reported no usable duration")?;
    let has_audio = streams
        .iter()
        .any(|stream| stream.get("codec_type").and_then(Value::as_str) == Some("audio"));
    Ok(VideoProbe {
        duration_seconds,
        width: u32::try_from(width).unwrap_or(u32::MAX),
        height: u32::try_from(height).unwrap_or(u32::MAX),
        source_fps,
        has_audio,
    })
}

/// Frame timestamps for a segment: `start + k/fps` while strictly before the
/// effective end (`end_seconds`, clamped to the duration; the end is
/// exclusive). Pure so sampling bounds are testable without ffmpeg.
pub(super) fn plan_frame_timestamps(probe: &VideoProbe, request: &SegmentRequest) -> Vec<f64> {
    let effective_end = request
        .end_seconds
        .map_or(probe.duration_seconds, |end| end.min(probe.duration_seconds));
    let mut timestamps = Vec::new();
    for k in 0..request.max_frames {
        let t = request.start_seconds + (k as f64) / request.fps;
        if t >= effective_end {
            break;
        }
        timestamps.push(t);
    }
    timestamps
}

/// Resolve `name` against `PATH` entries, skipping candidates inside the
/// workspace so a repository cannot plant a fake decoder on `PATH`. The
/// program name is always a fixed literal from this module, never caller
/// input.
fn resolve_program(name: &str, path_entries: impl Iterator<Item = PathBuf>, workspace_root: &Path) -> Option<PathBuf> {
    // Windows installs `ffmpeg.exe`; batch/cmd shims are deliberately not
    // resolved because spawning them would require a shell.
    #[cfg(windows)]
    let candidate_names = vec![name.to_string(), format!("{name}.exe")];
    #[cfg(not(windows))]
    let candidate_names = vec![name.to_string()];
    for dir in path_entries {
        if dir.as_os_str().is_empty() {
            continue;
        }
        for candidate_name in &candidate_names {
            let candidate = dir.join(candidate_name);
            if !candidate.is_file() {
                continue;
            }
            if candidate.starts_with(workspace_root) {
                continue;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let executable = std::fs::metadata(&candidate)
                    .map(|metadata| metadata.permissions().mode() & 0o111 != 0)
                    .unwrap_or(false);
                if !executable {
                    continue;
                }
            }
            return Some(candidate);
        }
    }
    None
}

fn path_env_entries() -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|value| std::env::split_paths(&value).collect())
        .unwrap_or_default()
}

fn missing_tool_error(program: &str) -> anyhow::Error {
    anyhow!(
        "{program} not found on PATH; install ffmpeg (which ships ffprobe) to read video files. \
         Frames are extracted locally - the video itself is never uploaded."
    )
}

/// Run one decoder subprocess argv-only (no shell), with a scrubbed
/// environment and a hard timeout. The input path and validated numbers are
/// single argv entries, so metacharacters in file names cannot inject.
async fn run_bounded(program: &Path, args: &[OsString]) -> Result<std::process::Output> {
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .env_clear()
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let child = command
        .spawn()
        .with_context(|| format!("failed to launch {}", program.display()))?;
    match tokio::time::timeout(SUBPROCESS_TIMEOUT, child.wait_with_output()).await {
        Ok(result) => result.context("decoder subprocess failed"),
        Err(_) => Err(anyhow!("decoder {} timed out after {}s", program.display(), SUBPROCESS_TIMEOUT.as_secs())),
    }
}

fn stderr_excerpt(output: &std::process::Output) -> String {
    let text = String::from_utf8_lossy(&output.stderr);
    let trimmed = text.trim();
    let mut excerpt: String = trimmed.chars().take(300).collect();
    if trimmed.chars().count() > 300 {
        excerpt.push('…');
    }
    excerpt
}

async fn probe_video(path: &Path, ffprobe: &Path) -> Result<VideoProbe> {
    let args: Vec<OsString> = [
        "-v",
        "error",
        "-show_entries",
        "stream=codec_type,width,height,avg_frame_rate:format=duration",
        "-of",
        "json",
    ]
    .iter()
    .map(OsString::from)
    .chain(std::iter::once(path.as_os_str().to_os_string()))
    .collect();
    let output = run_bounded(ffprobe, &args).await?;
    if !output.status.success() {
        bail!("ffprobe could not read {}: {}", path.display(), stderr_excerpt(&output));
    }
    let parsed: Value = serde_json::from_slice(&output.stdout)
        .with_context(|| format!("ffprobe returned invalid JSON for {}", path.display()))?;
    parse_probe_json(&parsed).with_context(|| format!("could not parse probe for {}", path.display()))
}

async fn extract_frame(path: &Path, ffmpeg: &Path, timestamp: f64, width: u32) -> Result<Vec<u8>> {
    // The comma inside `min(...)` must be escaped: unescaped it would end
    // the scale filter and start a new (nonexistent) filter in the graph.
    let scale = format!(r"scale=min({width}\,iw):-2");
    let args: Vec<OsString> = [
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
        "-nostdin".to_string(),
        "-ss".to_string(),
        format!("{timestamp:.3}"),
        "-i".to_string(),
        path.to_string_lossy().into_owned(),
        "-frames:v".to_string(),
        "1".to_string(),
        "-vf".to_string(),
        scale,
        "-q:v".to_string(),
        "3".to_string(),
        "-f".to_string(),
        "mjpeg".to_string(),
        "pipe:1".to_string(),
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    let output = run_bounded(ffmpeg, &args).await?;
    let looks_like_jpeg = output.stdout.len() >= 4
        && output.stdout[0] == 0xFF
        && output.stdout[1] == 0xD8
        && output.stdout[output.stdout.len() - 2] == 0xFF
        && output.stdout[output.stdout.len() - 1] == 0xD9;
    if !output.status.success() || !looks_like_jpeg {
        bail!("ffmpeg produced no frame at t={timestamp:.2}s for {}: {}", path.display(), stderr_excerpt(&output));
    }
    if output.stdout.len() > MAX_FRAME_BYTES {
        bail!(
            "frame at t={timestamp:.2}s exceeds the {MAX_FRAME_BYTES}-byte per-frame limit ({} bytes)",
            output.stdout.len()
        );
    }
    Ok(output.stdout)
}

fn format_seconds(value: f64) -> String {
    let rendered = format!("{value:.2}");
    rendered.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn audio_label(has_audio: bool) -> &'static str {
    if has_audio { "yes" } else { "none" }
}

/// Extract a probe header line shared by metadata-only and segment reads.
fn probe_summary(name: &str, probe: &VideoProbe) -> String {
    format!(
        "Video {name}: duration {}s, {}x{}, source {:.2} fps, audio {}.",
        format_seconds(probe.duration_seconds),
        probe.width,
        probe.height,
        probe.source_fps,
        audio_label(probe.has_audio)
    )
}

/// Build the model-facing content array text: one `input_text` item followed
/// by `input_image` items in timestamp order. Providers parse this shape
/// into multimodal tool output; frame timestamps ride in the text item.
fn build_content_items(header: String, frames: &[(f64, Vec<u8>)]) -> Result<String> {
    let mut items = vec![json!({ "type": "input_text", "text": header })];
    for (_, jpeg) in frames {
        let data_url = format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(jpeg));
        items.push(json!({ "type": "input_image", "image_url": data_url }));
    }
    serde_json::to_string(&items).context("failed to serialize video frames")
}

fn base64_len(byte_len: usize) -> usize {
    byte_len.div_ceil(3) * 4
}

/// Read one video file: metadata only, or metadata plus sampled frames.
/// Returns the same `(content, metadata, truncated)` triple as the legacy
/// text/image paths.
pub(super) async fn read_video_file(
    file_path: &Path,
    workspace_root: &Path,
    input: &Input,
) -> Result<(String, Value, bool)> {
    let file_metadata = with_file_context(tokio::fs::metadata(file_path).await, "read metadata for", file_path)?;
    let name = file_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "video".to_string());

    let ffprobe = resolve_program("ffprobe", path_env_entries().into_iter(), workspace_root)
        .ok_or_else(|| missing_tool_error("ffprobe"))?;
    let probe = probe_video(file_path, &ffprobe).await?;

    let base_metadata = |extra: Value| {
        let mut metadata = json!({
            "size_bytes": file_metadata.len(),
            "content_kind": "video",
            "mime_type": video_mime_type(file_path),
            "encoding": "base64",
            "duration_seconds": probe.duration_seconds,
            "width": probe.width,
            "height": probe.height,
            "source_fps": probe.source_fps,
            "has_audio": probe.has_audio,
        });
        if let (Some(target), Some(extra_obj)) = (metadata.as_object_mut(), extra.as_object()) {
            for (key, value) in extra_obj {
                target.insert(key.clone(), value.clone());
            }
        }
        metadata
    };

    let Some(request) = SegmentRequest::from_input(input)? else {
        let header = format!(
            "{} No frames extracted. Call read_file again with start_seconds/end_seconds/fps/max_frames/width \
             to sample frames from a segment (end is exclusive).",
            probe_summary(&name, &probe)
        );
        let content = build_content_items(header, &[])?;
        return Ok((content, base_metadata(json!({ "frame_count": 0 })), false));
    };

    let timestamps = plan_frame_timestamps(&probe, &request);
    if timestamps.is_empty() {
        let range_note = match request.end_seconds {
            Some(end) => {
                format!(
                    "No frames in segment {}s..{}s: the segment starts at or after the {}s duration. \
                     Narrow start_seconds/end_seconds inside the video.",
                    format_seconds(request.start_seconds),
                    format_seconds(end),
                    format_seconds(probe.duration_seconds)
                )
            }
            None => {
                format!(
                    "No frames at or after start_seconds={}: the video duration is {}s. \
                     Lower start_seconds.",
                    format_seconds(request.start_seconds),
                    format_seconds(probe.duration_seconds)
                )
            }
        };
        let header = format!("{} {range_note}", probe_summary(&name, &probe));
        let content = build_content_items(header, &[])?;
        return Ok((content, base_metadata(json!({ "frame_count": 0 })), false));
    }

    let ffmpeg = resolve_program("ffmpeg", path_env_entries().into_iter(), workspace_root)
        .ok_or_else(|| missing_tool_error("ffmpeg"))?;

    let mut frames: Vec<(f64, Vec<u8>)> = Vec::new();
    let mut inline_base64_bytes = 0usize;
    let mut failed_timestamps: Vec<f64> = Vec::new();
    let mut capped = false;
    for timestamp in &timestamps {
        match extract_frame(file_path, &ffmpeg, *timestamp, request.width).await {
            Ok(jpeg) => {
                let encoded_len = base64_len(jpeg.len());
                if inline_base64_bytes + encoded_len > MAX_TOTAL_BASE64_BYTES {
                    capped = true;
                    break;
                }
                inline_base64_bytes += encoded_len;
                frames.push((*timestamp, jpeg));
            }
            Err(_) => failed_timestamps.push(*timestamp),
        }
    }
    if frames.is_empty() {
        bail!(
            "ffmpeg extracted no frames from {} (tried {} timestamp(s) in {}s..{}s)",
            file_path.display(),
            timestamps.len(),
            format_seconds(request.start_seconds),
            format_seconds(request.end_seconds.unwrap_or(probe.duration_seconds))
        );
    }

    let frame_list = frames
        .iter()
        .map(|(timestamp, _)| format!("{}s", format_seconds(*timestamp)))
        .collect::<Vec<_>>()
        .join(", ");
    let mut header = format!(
        "{} {} frame(s) at t={} (segment {}s..{}s at {} fps, width {}px). Frames follow in timestamp order.",
        probe_summary(&name, &probe),
        frames.len(),
        frame_list,
        format_seconds(request.start_seconds),
        format_seconds(request.end_seconds.unwrap_or(probe.duration_seconds)),
        format_seconds(request.fps),
        request.width
    );
    if capped {
        header
            .push_str(" Additional planned frames were omitted to bound the inline size; request a narrower segment.");
    }
    if !failed_timestamps.is_empty() {
        let failed = failed_timestamps
            .iter()
            .map(|timestamp| format!("{}s", format_seconds(*timestamp)))
            .collect::<Vec<_>>()
            .join(", ");
        header.push_str(&format!(" Frame extraction failed at t={failed}."));
    }
    if frames.len() < timestamps.len() && !capped && failed_timestamps.is_empty() {
        header.push_str(" The segment continues past the last frame; narrow end_seconds or lower fps to sample it.");
    }

    let content = build_content_items(header, &frames)?;
    let frame_timestamps: Vec<Value> = frames.iter().map(|(timestamp, _)| json!(timestamp)).collect();
    let metadata = base_metadata(json!({
        "frame_count": frames.len(),
        "frame_timestamps_seconds": frame_timestamps,
        "segment_start_seconds": request.start_seconds,
        "segment_end_seconds": request.end_seconds,
        "segment_fps": request.fps,
        "frame_width": request.width,
    }));
    Ok((content, metadata, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input_from_json(value: Value) -> Input {
        serde_json::from_value(value).expect("test input must deserialize")
    }

    fn probe(duration_seconds: f64) -> VideoProbe {
        VideoProbe {
            duration_seconds,
            width: 1920,
            height: 1080,
            source_fps: 30.0,
            has_audio: true,
        }
    }

    fn request(start_seconds: f64, end_seconds: Option<f64>, fps: f64, max_frames: usize) -> SegmentRequest {
        SegmentRequest {
            start_seconds,
            end_seconds,
            fps,
            max_frames,
            width: DEFAULT_WIDTH,
        }
    }

    #[test]
    fn video_extension_matching_is_case_insensitive_and_scoped() {
        for path in ["a.mp4", "B.MOV", "c.WebM", "d.mkv", "e.m4v"] {
            assert!(is_video_path(Path::new(path)), "{path} should be video");
        }
        for path in ["a.png", "notes.txt", "archive.tar.gz", "noext"] {
            assert!(!is_video_path(Path::new(path)), "{path} should not be video");
        }
    }

    #[test]
    fn mime_type_follows_container_extension() {
        assert_eq!(video_mime_type(Path::new("a.mp4")), "video/mp4");
        assert_eq!(video_mime_type(Path::new("a.mov")), "video/quicktime");
        assert_eq!(video_mime_type(Path::new("a.webm")), "video/webm");
        assert_eq!(video_mime_type(Path::new("a.mkv")), "video/x-matroska");
        assert_eq!(video_mime_type(Path::new("a.m4v")), "video/mp4");
    }

    #[test]
    fn probe_json_parses_rational_fps_and_audio_presence() {
        let parsed = parse_probe_json(&json!({
            "streams": [
                {"codec_type": "video", "width": 1280, "height": 720, "avg_frame_rate": "30000/1001"},
                {"codec_type": "audio"}
            ],
            "format": {"duration": "12.500000"}
        }))
        .expect("probe must parse");
        assert_eq!(parsed.duration_seconds, 12.5);
        assert_eq!(parsed.width, 1280);
        assert!((parsed.source_fps - 29.97).abs() < 0.01, "fps was {}", parsed.source_fps);
        assert!(parsed.has_audio);
    }

    #[test]
    fn probe_json_rejects_missing_video_stream_and_duration() {
        let audio_only = json!({
            "streams": [{"codec_type": "audio"}],
            "format": {"duration": "3.0"}
        });
        assert!(parse_probe_json(&audio_only).is_err(), "audio-only file must be rejected");
        let no_duration = json!({
            "streams": [{"codec_type": "video", "width": 640, "height": 480, "avg_frame_rate": "0/0"}],
            "format": {"duration": "N/A"}
        });
        assert!(parse_probe_json(&no_duration).is_err(), "unknown duration must be rejected");
    }

    #[test]
    fn timestamp_plan_excludes_end_and_clamps_to_duration() {
        let probe = probe(12.0);
        // End exclusive: 1..3 at 2 fps yields t=1.0, 1.5, 2.0, 2.5.
        assert_eq!(plan_frame_timestamps(&probe, &request(1.0, Some(3.0), 2.0, 16)), vec![1.0, 1.5, 2.0, 2.5]);
        // End past the duration clamps to the duration.
        assert_eq!(plan_frame_timestamps(&probe, &request(11.0, Some(99.0), 1.0, 16)), vec![11.0]);
        // No end: runs to the duration, still exclusive.
        assert_eq!(plan_frame_timestamps(&probe, &request(11.5, None, 1.0, 16)), vec![11.5]);
    }

    #[test]
    fn timestamp_plan_caps_frames_and_stops_after_duration() {
        let probe = probe(3600.0);
        let planned = plan_frame_timestamps(&probe, &request(0.0, None, 30.0, 4));
        assert_eq!(planned.len(), 4, "max_frames must cap the plan");
        assert!(plan_frame_timestamps(&probe, &request(3600.0, None, 1.0, 8)).is_empty());
        assert!(plan_frame_timestamps(&probe, &request(7200.0, Some(7300.0), 1.0, 8)).is_empty());
    }

    #[test]
    fn segment_none_without_parameters_and_defaults_with_any() {
        let none =
            SegmentRequest::from_input(&input_from_json(json!({ "path": "a.mp4" }))).expect("no params must validate");
        assert!(none.is_none(), "metadata-only read needs no segment");

        let defaulted = SegmentRequest::from_input(&input_from_json(json!({
            "path": "a.mp4",
            "start_seconds": 5.0
        })))
        .expect("start-only must validate")
        .expect("start-only is a segment");
        assert_eq!(defaulted.start_seconds, 5.0);
        assert_eq!(defaulted.end_seconds, None);
        assert!((defaulted.fps - DEFAULT_FPS).abs() < f64::EPSILON);
        assert_eq!(defaulted.max_frames, DEFAULT_MAX_FRAMES);
        assert_eq!(defaulted.width, DEFAULT_WIDTH);
    }

    #[test]
    fn segment_values_clamp_into_supported_ranges() {
        let clamped = SegmentRequest::from_input(&input_from_json(json!({
            "path": "a.mp4",
            "fps": 999.0,
            "max_frames": 500,
            "width": 10000
        })))
        .expect("oversized knobs must clamp, not fail")
        .expect("segment present");
        assert!((clamped.fps - MAX_FPS).abs() < f64::EPSILON);
        assert_eq!(clamped.max_frames, MAX_FRAMES);
        assert_eq!(clamped.width, MAX_WIDTH);
    }

    #[test]
    fn segment_rejects_malformed_ranges() {
        for args in [
            json!({ "path": "a.mp4", "start_seconds": -1.0 }),
            json!({ "path": "a.mp4", "start_seconds": 3.0, "end_seconds": 3.0 }),
            json!({ "path": "a.mp4", "start_seconds": 3.0, "end_seconds": 2.0 }),
        ] {
            assert!(SegmentRequest::from_input(&input_from_json(args.clone())).is_err(), "must reject {args}");
        }
    }

    #[test]
    fn content_items_carry_text_then_jpeg_data_urls_in_order() {
        let jpeg = vec![0xFF, 0xD8, 0x00, 0xFF, 0xD9];
        let content = build_content_items("header".to_string(), &[(1.5, jpeg.clone()), (2.0, jpeg)])
            .expect("items must serialize");
        let items: Value = serde_json::from_str(&content).expect("content must be a JSON array");
        let items = items.as_array().expect("array");
        assert_eq!(items.len(), 3);
        assert_eq!(items[0]["type"], "input_text");
        assert_eq!(items[1]["type"], "input_image");
        let url = items[1]["image_url"].as_str().expect("image url");
        assert!(url.starts_with("data:image/jpeg;base64,/9gA"), "jpeg magic in base64: {url}");
        assert_eq!(items[2]["type"], "input_image");
    }

    #[test]
    fn base64_len_matches_encoded_size() {
        assert_eq!(base64_len(0), 0);
        assert_eq!(base64_len(1), 4);
        assert_eq!(base64_len(3), 4);
        assert_eq!(base64_len(4), 8);
    }

    #[cfg(unix)]
    #[test]
    fn resolve_program_skips_workspace_and_non_executable_candidates() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().expect("tempdir");
        let workspace = root.path().join("ws");
        let outside = root.path().join("bin");
        std::fs::create_dir_all(&workspace).expect("ws dir");
        std::fs::create_dir_all(&outside).expect("bin dir");

        let planted = workspace.join("ffmpeg");
        std::fs::write(&planted, b"#!/bin/sh\n").expect("planted");
        std::fs::set_permissions(&planted, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        assert_eq!(
            resolve_program("ffmpeg", vec![workspace.clone()].into_iter(), &workspace),
            None,
            "workspace-planted decoy must be skipped"
        );

        let real = outside.join("ffmpeg");
        std::fs::write(&real, b"#!/bin/sh\n").expect("real");
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        assert_eq!(
            resolve_program("ffmpeg", vec![workspace.clone(), outside.clone()].into_iter(), &workspace),
            Some(real.clone())
        );

        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        assert_eq!(
            resolve_program("ffmpeg", vec![outside].into_iter(), &workspace),
            None,
            "non-executable candidate must be skipped"
        );
    }
}
