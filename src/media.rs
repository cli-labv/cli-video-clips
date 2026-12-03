use std::path::{Component, Path, PathBuf};
use std::process::Command;

use anyhow::{Context, anyhow};
use serde_json::Value;

use crate::error::{AppError, AppResult};

pub const FFMPEG_DIR_ENV: &str = "VIDEO_CLIPS_FFMPEG_DIR";

#[derive(Clone, Copy, Debug)]
pub struct ProbeInfo {
    pub duration: f64,
    pub has_audio: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamInfo {
    pub codec_type: String,
    pub codec_name: Option<String>,
    pub profile: Option<String>,
    pub width: Option<u64>,
    pub height: Option<u64>,
    pub pix_fmt: Option<String>,
    pub r_frame_rate: Option<String>,
    pub time_base: Option<String>,
    pub sample_rate: Option<u64>,
    pub channels: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct MediaInfo {
    pub duration: f64,
    pub size_bytes: Option<u64>,
    pub streams: Vec<StreamInfo>,
}

impl MediaInfo {
    pub fn video_stream(&self) -> Option<&StreamInfo> {
        self.streams
            .iter()
            .find(|stream| stream.codec_type == "video")
    }

    pub fn audio_stream(&self) -> Option<&StreamInfo> {
        self.streams
            .iter()
            .find(|stream| stream.codec_type == "audio")
    }
}

pub fn resolve_tool(name: &str) -> Option<PathBuf> {
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|executable| executable.parent().map(|directory| directory.join(name)));
    if let Some(path) = sibling.filter(|path| path.is_file()) {
        return Some(path);
    }
    let directory = std::env::var_os(FFMPEG_DIR_ENV)?;
    let path = PathBuf::from(directory).join(name);
    path.is_file().then_some(path)
}

pub fn require_tool(name: &str) -> AppResult<PathBuf> {
    resolve_tool(name).ok_or_else(|| {
        AppError::MissingTools(vec![format!(
            "{name} (junto al ejecutable o en {FFMPEG_DIR_ENV})"
        )])
    })
}

pub fn resolve_input(input: &Path) -> AppResult<PathBuf> {
    let current = std::env::current_dir().context("no se pudo leer el directorio actual")?;
    let input_directory = current
        .join("input")
        .canonicalize()
        .context("no se pudo acceder a input/")?;
    let candidate = if input.is_absolute() {
        input.to_path_buf()
    } else if matches!(input.components().next(), Some(Component::Normal(name)) if name == "input")
    {
        current.join(input)
    } else {
        input_directory.join(input)
    };

    let metadata = std::fs::symlink_metadata(&candidate)
        .with_context(|| format!("no se pudo acceder al video {}", candidate.display()))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(AppError::Usage(
            "la entrada debe ser un archivo regular, no un enlace".to_owned(),
        ));
    }
    let canonical = candidate
        .canonicalize()
        .with_context(|| format!("no se pudo resolver {}", candidate.display()))?;
    if canonical.parent() != Some(input_directory.as_path()) {
        return Err(AppError::Usage(
            "solo se admiten archivos del primer nivel de input/".to_owned(),
        ));
    }
    if !is_video_file(&canonical) {
        return Err(AppError::Usage(format!(
            "extensión de video no admitida: {}",
            canonical.display()
        )));
    }
    Ok(canonical)
}

pub fn list_input_videos() -> anyhow::Result<Vec<PathBuf>> {
    let directory = Path::new("input");
    let mut files = std::fs::read_dir(directory)
        .with_context(|| format!("no se pudo leer {}/", directory.display()))?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let file_type = entry.file_type().ok()?;
            (file_type.is_file() && is_video_file(&entry.path()))
                .then(|| PathBuf::from(entry.file_name()))
        })
        .collect::<Vec<_>>();
    files.sort();
    Ok(files)
}

pub fn probe(input: &Path) -> AppResult<ProbeInfo> {
    let media = probe_media(input)?;
    let has_audio = media.audio_stream().is_some();
    Ok(ProbeInfo {
        duration: media.duration,
        has_audio,
    })
}

pub fn probe_media(input: &Path) -> AppResult<MediaInfo> {
    let ffprobe = require_tool("ffprobe")?;
    let output = Command::new(&ffprobe)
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
        .map_err(|error| {
            AppError::MissingTools(vec![format!("ffprobe ({}: {error})", ffprobe.display())])
        })?;
    if !output.status.success() {
        return Err(AppError::Failure(anyhow!(
            "ffprobe no pudo leer {}: {}",
            input.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let metadata: Value = serde_json::from_slice(&output.stdout)
        .with_context(|| format!("ffprobe devolvió JSON no válido para {}", input.display()))?;
    let format = &metadata["format"];
    let duration = format["duration"]
        .as_str()
        .and_then(|value| value.parse::<f64>().ok())
        .or_else(|| format["duration"].as_f64())
        .filter(|value| value.is_finite() && *value > 0.0)
        .ok_or_else(|| {
            AppError::Failure(anyhow!(
                "no se pudo determinar la duración de {}",
                input.display()
            ))
        })?;
    let streams = metadata["streams"].as_array().ok_or_else(|| {
        AppError::Failure(anyhow!(
            "ffprobe no informó streams para {}",
            input.display()
        ))
    })?;
    let streams = streams
        .iter()
        .filter_map(|stream| {
            Some(StreamInfo {
                codec_type: stream["codec_type"].as_str()?.to_owned(),
                codec_name: optional_text(&stream["codec_name"]),
                profile: optional_text(&stream["profile"]),
                width: optional_number(&stream["width"]),
                height: optional_number(&stream["height"]),
                pix_fmt: optional_text(&stream["pix_fmt"]),
                r_frame_rate: optional_text(&stream["r_frame_rate"]),
                time_base: optional_text(&stream["time_base"]),
                sample_rate: optional_number(&stream["sample_rate"]),
                channels: optional_number(&stream["channels"]),
            })
        })
        .collect::<Vec<_>>();
    if !streams.iter().any(|stream| stream.codec_type == "video") {
        return Err(AppError::Failure(anyhow!(
            "el archivo no contiene un stream de video"
        )));
    }
    Ok(MediaInfo {
        duration,
        size_bytes: optional_number(&format["size"]),
        streams,
    })
}

fn optional_text(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::to_owned)
        .or_else(|| value.as_u64().map(|number| number.to_string()))
}

fn optional_number(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str().and_then(|text| text.parse::<u64>().ok()))
}

pub fn is_video_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "3gp"
                    | "avi"
                    | "flv"
                    | "m2ts"
                    | "m4v"
                    | "mkv"
                    | "mov"
                    | "mp4"
                    | "mpeg"
                    | "mpg"
                    | "mts"
                    | "mxf"
                    | "ogv"
                    | "ts"
                    | "vob"
                    | "webm"
                    | "wmv"
            )
        })
}
