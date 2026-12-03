use std::process::{Command, Stdio};

#[test]
fn help_lists_the_available_commands() {
    let output = Command::new(env!("CARGO_BIN_EXE_cli-video-clips"))
        .arg("--help")
        .output()
        .expect("application should start");
    assert!(output.status.success());
    let help = String::from_utf8_lossy(&output.stdout);
    for command in ["doctor", "cut", "multicut", "join"] {
        assert!(help.contains(command), "help does not contain {command}");
    }
}

#[test]
fn missing_interactive_arguments_return_usage_code() {
    let output = Command::new(env!("CARGO_BIN_EXE_cli-video-clips"))
        .stdin(Stdio::null())
        .output()
        .expect("application should start");
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("terminal interactiva"));
}

#[test]
fn missing_media_tools_return_tool_error_code() {
    let output = Command::new(env!("CARGO_BIN_EXE_cli-video-clips"))
        .env(
            "VIDEO_CLIPS_FFMPEG_DIR",
            "/nonexistent/cli-video-clips-tools",
        )
        .arg("doctor")
        .output()
        .expect("application should start");
    assert_eq!(output.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&output.stderr).contains("ffmpeg"));
}
