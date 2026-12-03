use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;
use tempfile::tempdir_in;

fn media_tools_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".local/ffmpeg")
}

fn run_join(binary: &Path, workdir: &Path, tools: &Path, arguments: &[&str]) -> Output {
    Command::new(binary)
        .current_dir(workdir)
        .env("VIDEO_CLIPS_FFMPEG_DIR", tools)
        .args(arguments)
        .output()
        .expect("application should start")
}

fn create_video(ffmpeg: &Path, input: &Path) {
    let result = Command::new(ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x180:rate=24",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-t",
            "4",
            "-c:v",
            "libx264",
            "-g",
            "24",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
        ])
        .arg(input)
        .output()
        .expect("packaged ffmpeg should start");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

fn create_silent_video(ffmpeg: &Path, input: &Path) {
    let result = Command::new(ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=160x90:rate=30",
            "-t",
            "2",
            "-c:v",
            "libx264",
            "-g",
            "30",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(input)
        .output()
        .expect("packaged ffmpeg should start");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

fn probe(ffprobe: &Path, input: &Path) -> Value {
    let result = Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-show_streams",
            "-show_format",
            "-of",
            "json",
        ])
        .arg(input)
        .output()
        .expect("packaged ffprobe should start");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    serde_json::from_slice(&result.stdout).expect("ffprobe output should be valid JSON")
}

#[test]
fn joins_compatible_inputs_by_copy_and_normalizes_mismatches() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let tools = media_tools_dir();
    let ffmpeg = tools.join("ffmpeg");
    let ffprobe = tools.join("ffprobe");
    if !ffmpeg.is_file() || !ffprobe.is_file() {
        eprintln!("media integration skipped: run start.sh once to prepare packaged FFmpeg");
        return;
    }

    let test_root = root.join(".local/test-runs");
    fs::create_dir_all(&test_root).expect("test directory should be writable");
    let workspace = tempdir_in(&test_root).expect("temporary workspace should be created");
    let input = workspace.path().join("input");
    let output = workspace.path().join("output");
    fs::create_dir_all(&input).expect("input directory should be created");
    fs::create_dir_all(&output).expect("output directory should be created");
    let first = input.join("clip one.mp4");
    let second = input.join("clip two.mp4");
    let silent = input.join("silent small.mp4");
    create_video(&ffmpeg, &first);
    fs::copy(&first, &second).expect("compatible input should be copied");
    create_silent_video(&ffmpeg, &silent);

    let packaged_binary = root.join("dist/cli-video-clips");
    let binary = if std::env::var_os("CLI_VIDEO_CLIPS_TEST_PACKAGED").is_some()
        && packaged_binary.is_file()
    {
        packaged_binary
    } else {
        PathBuf::from(env!("CARGO_BIN_EXE_cli-video-clips"))
    };
    let compatible = run_join(
        &binary,
        workspace.path(),
        &tools,
        &[
            "join",
            "clip one.mp4",
            "clip two.mp4",
            "--mode",
            "auto",
            "--yes",
            "--output",
            "copied.mp4",
        ],
    );
    assert!(
        compatible.status.success(),
        "{}",
        String::from_utf8_lossy(&compatible.stderr)
    );
    assert!(String::from_utf8_lossy(&compatible.stdout).contains("copia directa"));
    let copied = probe(&ffprobe, &output.join("copied.mp4"));
    let copied_duration = copied["format"]["duration"]
        .as_str()
        .unwrap()
        .parse::<f64>()
        .unwrap();
    assert!((copied_duration - 8.0).abs() <= 0.1);

    let copied_again = run_join(
        &binary,
        workspace.path(),
        &tools,
        &[
            "join",
            "clip one.mp4",
            "clip two.mp4",
            "--mode",
            "auto",
            "--yes",
            "--output",
            "copied.mp4",
        ],
    );
    assert!(
        copied_again.status.success(),
        "{}",
        String::from_utf8_lossy(&copied_again.stderr)
    );
    assert!(output.join("copied_2.mp4").is_file());

    let no_consent = run_join(
        &binary,
        workspace.path(),
        &tools,
        &["join", "clip one.mp4", "silent small.mp4", "--mode", "auto"],
    );
    assert_eq!(no_consent.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&no_consent.stderr).contains("r_frame_rate"));
    assert!(!output.join("union.mp4").exists());

    let forced_copy = run_join(
        &binary,
        workspace.path(),
        &tools,
        &[
            "join",
            "clip one.mp4",
            "silent small.mp4",
            "--mode",
            "copy",
            "--yes",
            "--output",
            "incompatible-copy.mp4",
        ],
    );
    assert_eq!(forced_copy.status.code(), Some(2));
    assert!(!output.join("incompatible-copy.mp4").exists());

    let normalized = run_join(
        &binary,
        workspace.path(),
        &tools,
        &[
            "join",
            "clip one.mp4",
            "silent small.mp4",
            "--mode",
            "auto",
            "--yes",
            "--width",
            "320",
            "--height",
            "180",
            "--fps",
            "24",
            "--output",
            "normalized.mp4",
        ],
    );
    assert!(
        normalized.status.success(),
        "{}",
        String::from_utf8_lossy(&normalized.stderr)
    );
    assert!(String::from_utf8_lossy(&normalized.stdout).contains("recodificación"));
    let normalized = probe(&ffprobe, &output.join("normalized.mp4"));
    let normalized_duration = normalized["format"]["duration"]
        .as_str()
        .unwrap()
        .parse::<f64>()
        .unwrap();
    assert!((normalized_duration - 6.0).abs() <= 0.15);
    let streams = normalized["streams"].as_array().unwrap();
    let video = streams
        .iter()
        .find(|stream| stream["codec_type"] == "video")
        .unwrap();
    assert_eq!(video["width"].as_u64(), Some(320));
    assert_eq!(video["height"].as_u64(), Some(180));
    assert!(streams.iter().any(|stream| stream["codec_type"] == "audio"));
}
