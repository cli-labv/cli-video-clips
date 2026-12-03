use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::Duration;

use tempfile::tempdir_in;

fn media_tools_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".local/ffmpeg")
}

fn run_app(binary: &Path, workdir: &Path, tools: &Path, arguments: &[&str]) -> Output {
    Command::new(binary)
        .current_dir(workdir)
        .env("VIDEO_CLIPS_FFMPEG_DIR", tools)
        .args(arguments)
        .output()
        .expect("application should start")
}

fn files_in(directory: &Path) -> Vec<PathBuf> {
    fs::read_dir(directory)
        .expect("output directory should exist")
        .map(|entry| entry.expect("directory entry should be readable").path())
        .filter(|path| path.is_file())
        .collect()
}

fn media_duration(ffprobe: &Path, input: &Path) -> f64 {
    let probe = Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "json",
        ])
        .arg(input)
        .output()
        .expect("packaged ffprobe should start");
    assert!(
        probe.status.success(),
        "{}",
        String::from_utf8_lossy(&probe.stderr)
    );
    let metadata: serde_json::Value =
        serde_json::from_slice(&probe.stdout).expect("ffprobe JSON should parse");
    metadata["format"]["duration"]
        .as_str()
        .expect("duration should be reported")
        .parse::<f64>()
        .expect("duration should be numeric")
}

fn write_executable(path: &Path, contents: &str) {
    fs::write(path, contents).expect("test executable should be written");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .expect("test executable should be executable");
}

#[test]
fn precise_cut_creates_verified_output_without_overwriting() {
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
    let output_dir = workspace.path().join("output");
    fs::create_dir_all(&input).expect("input directory should be created");
    fs::create_dir_all(&output_dir).expect("output directory should be created");
    let source = input.join("clip with spaces.mp4");

    let generated = Command::new(&ffmpeg)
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
        .arg(&source)
        .output()
        .expect("packaged ffmpeg should start");
    assert!(
        generated.status.success(),
        "{}",
        String::from_utf8_lossy(&generated.stderr)
    );

    let packaged_binary = root.join("dist/cli-video-clips");
    let binary = if packaged_binary.is_file() {
        packaged_binary
    } else {
        PathBuf::from(env!("CARGO_BIN_EXE_cli-video-clips"))
    };
    let stale_partial = output_dir.join(".cli-video-clips-part-4294967295-orphan.mp4");
    fs::write(&stale_partial, b"unfinished").expect("orphan marker should be created");
    let doctor = run_app(&binary, workspace.path(), &tools, &["doctor"]);
    assert!(
        doctor.status.success(),
        "{}",
        String::from_utf8_lossy(&doctor.stderr)
    );
    assert!(!stale_partial.exists());

    let first = run_app(
        &binary,
        workspace.path(),
        &tools,
        &[
            "cut",
            "clip with spaces.mp4",
            "--start",
            "0.5",
            "--end",
            "2.5",
            "--mode",
            "precise",
        ],
    );
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let outputs = files_in(&output_dir);
    assert_eq!(outputs.len(), 1);

    let duration = media_duration(&ffprobe, &outputs[0]);
    assert!(
        (duration - 2.0).abs() <= 0.1,
        "unexpected cut duration: {duration}"
    );

    let second = run_app(
        &binary,
        workspace.path(),
        &tools,
        &[
            "cut",
            "clip with spaces.mp4",
            "--start",
            "0.5",
            "--end",
            "2.5",
            "--mode",
            "precise",
        ],
    );
    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    assert_eq!(files_in(&output_dir).len(), 2);

    let fast = run_app(
        &binary,
        workspace.path(),
        &tools,
        &[
            "cut",
            "clip with spaces.mp4",
            "--start",
            "1",
            "--duration",
            "1",
            "--mode",
            "fast",
        ],
    );
    assert!(
        fast.status.success(),
        "{}",
        String::from_utf8_lossy(&fast.stderr)
    );
    assert!(String::from_utf8_lossy(&fast.stderr).contains("keyframe"));
    assert_eq!(files_in(&output_dir).len(), 3);

    let multicut = run_app(
        &binary,
        workspace.path(),
        &tools,
        &[
            "multicut",
            "clip with spaces.mp4",
            "--range",
            "0.5..1.5",
            "--range",
            "2..3",
            "--mode",
            "precise",
        ],
    );
    assert!(
        multicut.status.success(),
        "{}",
        String::from_utf8_lossy(&multicut.stderr)
    );
    assert_eq!(files_in(&output_dir).len(), 5);

    let joined = run_app(
        &binary,
        workspace.path(),
        &tools,
        &[
            "multicut",
            "clip with spaces.mp4",
            "--range",
            "0.5..1.5",
            "--range",
            "2..3",
            "--mode",
            "precise",
            "--join",
            "--output",
            "joined clips.mp4",
        ],
    );
    assert!(
        joined.status.success(),
        "{}",
        String::from_utf8_lossy(&joined.stderr)
    );
    assert_eq!(files_in(&output_dir).len(), 6);
    let joined_path = output_dir.join("joined clips.mp4");
    let joined_duration = media_duration(&ffprobe, &joined_path);
    assert!((joined_duration - 2.0).abs() <= 0.1);

    let invalid_range = run_app(
        &binary,
        workspace.path(),
        &tools,
        &["cut", "clip with spaces.mp4", "--start", "2", "--end", "9"],
    );
    assert_eq!(invalid_range.status.code(), Some(2));
    assert_eq!(files_in(&output_dir).len(), 6);

    let unsafe_output = run_app(
        &binary,
        workspace.path(),
        &tools,
        &[
            "cut",
            "clip with spaces.mp4",
            "--start",
            "0",
            "--end",
            "1",
            "--output",
            "../escape.mp4",
        ],
    );
    assert_eq!(unsafe_output.status.code(), Some(2));
    assert_eq!(files_in(&output_dir).len(), 6);

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&source, input.join("linked.mp4"))
            .expect("input symlink should be created");
        let linked_input = run_app(
            &binary,
            workspace.path(),
            &tools,
            &["cut", "linked.mp4", "--start", "0", "--end", "1"],
        );
        assert_eq!(linked_input.status.code(), Some(2));
        assert_eq!(files_in(&output_dir).len(), 6);
    }

    let failed_cut = run_app(
        &binary,
        workspace.path(),
        &tools,
        &[
            "cut",
            "clip with spaces.mp4",
            "--start",
            "0.5",
            "--end",
            "2",
            "--mode",
            "fast",
            "--output",
            "failed.webm",
        ],
    );
    assert!(!failed_cut.status.success());
    assert_eq!(files_in(&output_dir).len(), 6);
    assert!(!fs::read_dir(&output_dir).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".cli-video-clips-part-")
    }));
}

fn interrupt_app(
    binary: &Path,
    workdir: &Path,
    tools: &Path,
    marker: &Path,
    count_file: &Path,
    multicut: bool,
    arguments: &[&str],
) -> Output {
    let child = Command::new(binary)
        .current_dir(workdir)
        .env("VIDEO_CLIPS_FFMPEG_DIR", tools)
        .env("CANCEL_MARKER", marker)
        .env("CANCEL_COUNT", count_file)
        .env("MULTICUT_TEST", if multicut { "1" } else { "0" })
        .args(arguments)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("application should start");

    for _ in 0..200 {
        if marker.exists() {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    if !marker.exists() {
        let pid = child.id().to_string();
        let _ = Command::new("bash")
            .args(["-c", "kill -KILL \"$1\"", "signal-test", &pid])
            .status();
        panic!("FFmpeg process should have started");
    }
    let pid = child.id().to_string();
    let signal = Command::new("bash")
        .args(["-c", "kill -INT \"$1\"", "signal-test", &pid])
        .status()
        .expect("signal command should start");
    assert!(signal.success());
    child.wait_with_output().expect("application should exit")
}

#[test]
fn interrupt_cancels_cut_and_multicut_temporary_outputs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let test_root = root.join(".local/test-runs");
    fs::create_dir_all(&test_root).expect("test directory should be writable");
    let workspace = tempdir_in(&test_root).expect("temporary workspace should be created");
    let input = workspace.path().join("input");
    let output = workspace.path().join("output");
    let tools = workspace.path().join("tools");
    fs::create_dir_all(&input).expect("input directory should be created");
    fs::create_dir_all(&output).expect("output directory should be created");
    fs::create_dir_all(&tools).expect("tool directory should be created");
    fs::write(input.join("cancel.mp4"), b"test input")
        .expect("input placeholder should be created");

    write_executable(
        &tools.join("ffprobe"),
        "#!/bin/sh\nprintf '%s\\n' '{\"format\":{\"duration\":\"5\"},\"streams\":[{\"codec_type\":\"video\"}]}'\n",
    );
    write_executable(
        &tools.join("ffmpeg"),
        "#!/bin/sh\ncount=0\nif [ -f \"$CANCEL_COUNT\" ]; then read -r count < \"$CANCEL_COUNT\"; fi\ncount=$((count + 1))\nprintf '%s' \"$count\" > \"$CANCEL_COUNT\"\nif [ \"$MULTICUT_TEST\" = 1 ] && [ \"$count\" -eq 1 ]; then\n  for output do :; done\n  printf fake > \"$output\"\n  exit 0\nfi\nprintf started > \"$CANCEL_MARKER\"\nexec sleep 30\n",
    );

    let binary = PathBuf::from(env!("CARGO_BIN_EXE_cli-video-clips"));
    let marker = workspace.path().join("ffmpeg-started");
    let count_file = workspace.path().join("ffmpeg-count");
    let cancelled_cut = interrupt_app(
        &binary,
        workspace.path(),
        &tools,
        &marker,
        &count_file,
        false,
        &[
            "cut",
            "cancel.mp4",
            "--start",
            "0",
            "--end",
            "2",
            "--mode",
            "precise",
        ],
    );
    assert_eq!(cancelled_cut.status.code(), Some(130));
    assert!(files_in(&output).is_empty());

    fs::remove_file(&marker).expect("first marker should be removed");
    fs::remove_file(&count_file).expect("first count should be removed");
    let cancelled_multicut = interrupt_app(
        &binary,
        workspace.path(),
        &tools,
        &marker,
        &count_file,
        true,
        &[
            "multicut",
            "cancel.mp4",
            "--range",
            "0..1",
            "--range",
            "2..3",
            "--mode",
            "precise",
            "--join",
        ],
    );
    assert_eq!(cancelled_multicut.status.code(), Some(130));
    assert!(files_in(&output).is_empty());
}

#[test]
fn multicut_reports_partial_failure_and_keeps_completed_segment() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let test_root = root.join(".local/test-runs");
    fs::create_dir_all(&test_root).expect("test directory should be writable");
    let workspace = tempdir_in(&test_root).expect("temporary workspace should be created");
    let input = workspace.path().join("input");
    let output = workspace.path().join("output");
    let tools = workspace.path().join("tools");
    fs::create_dir_all(&input).expect("input directory should be created");
    fs::create_dir_all(&output).expect("output directory should be created");
    fs::create_dir_all(&tools).expect("tool directory should be created");
    fs::write(input.join("partial.mp4"), b"test input")
        .expect("input placeholder should be created");

    write_executable(
        &tools.join("ffprobe"),
        "#!/bin/sh\nprintf '%s\\n' '{\"format\":{\"duration\":\"5\"},\"streams\":[{\"codec_type\":\"video\"}]}'\n",
    );
    write_executable(
        &tools.join("ffmpeg"),
        "#!/bin/sh\ncount=0\nif [ -f \"$CANCEL_COUNT\" ]; then read -r count < \"$CANCEL_COUNT\"; fi\ncount=$((count + 1))\nprintf '%s' \"$count\" > \"$CANCEL_COUNT\"\nfor output do :; done\nif [ \"$count\" -eq 1 ]; then printf complete > \"$output\"; exit 0; fi\nprintf 'simulated ffmpeg failure\\n' >&2\nexit 1\n",
    );

    let result = Command::new(env!("CARGO_BIN_EXE_cli-video-clips"))
        .current_dir(workspace.path())
        .env("VIDEO_CLIPS_FFMPEG_DIR", &tools)
        .env("CANCEL_COUNT", workspace.path().join("ffmpeg-count"))
        .args([
            "multicut",
            "partial.mp4",
            "--range",
            "0..1",
            "--range",
            "2..3",
            "--mode",
            "precise",
        ])
        .output()
        .expect("application should start");
    assert_eq!(result.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&result.stdout).contains("Generado:"));
    assert!(String::from_utf8_lossy(&result.stderr).contains("1 fallo(s)"));
    assert_eq!(files_in(&output).len(), 1);
    assert!(!fs::read_dir(&output).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".cli-video-clips-part-")
    }));
}

#[test]
fn symbolic_work_directory_is_rejected_as_invalid_usage() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let test_root = root.join(".local/test-runs");
    fs::create_dir_all(&test_root).expect("test directory should be writable");
    let workspace = tempdir_in(&test_root).expect("temporary workspace should be created");
    let real_input = workspace.path().join("real-input");
    fs::create_dir_all(&real_input).expect("input target should be created");
    fs::create_dir_all(workspace.path().join("output"))
        .expect("output directory should be created");
    std::os::unix::fs::symlink(&real_input, workspace.path().join("input"))
        .expect("input symlink should be created");

    let binary = PathBuf::from(env!("CARGO_BIN_EXE_cli-video-clips"));
    let result = run_app(&binary, workspace.path(), &media_tools_dir(), &["doctor"]);
    assert_eq!(result.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&result.stderr).contains("enlace simbólico"));
}
