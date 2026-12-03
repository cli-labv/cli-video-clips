use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::IsTerminal;
use std::io::{BufRead, BufReader, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use anyhow::{Context, anyhow};
use clap::ValueEnum;
use indicatif::{ProgressBar, ProgressDrawTarget, ProgressStyle};
use tempfile::{Builder as TempFileBuilder, NamedTempFile};

use crate::error::{AppError, AppResult};
use crate::media::{self, ProbeInfo};
use crate::time::{
    SegmentRange, format_ffmpeg_time, parse_range_spec, parse_timestamp, time_token,
};

static INTERRUPTED: AtomicBool = AtomicBool::new(false);
static ACTIVE_CHILD: OnceLock<Arc<Mutex<Option<Child>>>> = OnceLock::new();
static INTERRUPT_HANDLER: OnceLock<Result<(), String>> = OnceLock::new();

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum CutMode {
    #[default]
    Fast,
    Precise,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum Preset {
    Ultrafast,
    Superfast,
    Veryfast,
    Faster,
    Fast,
    #[default]
    Medium,
    Slow,
    Slower,
    Veryslow,
}

impl Preset {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Ultrafast => "ultrafast",
            Self::Superfast => "superfast",
            Self::Veryfast => "veryfast",
            Self::Faster => "faster",
            Self::Fast => "fast",
            Self::Medium => "medium",
            Self::Slow => "slow",
            Self::Slower => "slower",
            Self::Veryslow => "veryslow",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CutSettings {
    pub mode: CutMode,
    pub crf: u8,
    pub preset: Preset,
}

pub struct CutRequest<'a> {
    pub input: &'a Path,
    pub start: &'a str,
    pub end: Option<&'a str>,
    pub duration: Option<&'a str>,
    pub output: Option<&'a str>,
    pub settings: CutSettings,
}

pub struct MultiCutRequest<'a> {
    pub input: &'a Path,
    pub range_specs: &'a [String],
    pub join: bool,
    pub output: Option<&'a str>,
    pub settings: CutSettings,
}

pub fn clean_orphaned_partials() -> anyhow::Result<()> {
    let output = Path::new("output");
    for entry in std::fs::read_dir(output).context("no se pudo revisar output/")? {
        let entry = entry.context("no se pudo leer una entrada de output/")?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Some(pid) = name
            .strip_prefix(".cli-video-clips-part-")
            .and_then(|name| name.split('-').next())
            .and_then(|pid| pid.parse::<u32>().ok())
        else {
            continue;
        };
        if pid != std::process::id() && !Path::new("/proc").join(pid.to_string()).exists() {
            std::fs::remove_file(entry.path())
                .context("no se pudo retirar un temporal huérfano")?;
        }
    }
    Ok(())
}

pub fn cut_one(request: CutRequest<'_>) -> AppResult<PathBuf> {
    let CutRequest {
        input,
        start,
        end,
        duration,
        output,
        settings,
    } = request;
    let input = media::resolve_input(input)?;
    let probe = media::probe(&input)?;
    let range = parse_cut_range(start, end, duration, probe.duration)?;
    let output_name = output_name(&input, range, settings.mode, output)?;
    let extension = output_extension(&output_name)?;
    std::fs::create_dir_all("output").context("no se pudo crear output/")?;

    if settings.mode == CutMode::Fast {
        eprintln!(
            "Aviso: el corte rápido puede comenzar en el keyframe anterior; usa --mode precise para mayor precisión."
        );
    }
    let transaction = OutputTransaction::new(Path::new("output"), &extension)?;
    run_segment(
        &input,
        probe,
        range,
        settings,
        &transaction,
        "Cortando video",
    )?;
    transaction.publish(Path::new("output"), &output_name)
}

pub fn multicut(request: MultiCutRequest<'_>) -> AppResult<Vec<PathBuf>> {
    let MultiCutRequest {
        input,
        range_specs,
        join,
        output,
        settings,
    } = request;
    if range_specs.is_empty() {
        return Err(AppError::Usage(
            "multicut requiere al menos un --range INICIO..FIN".to_owned(),
        ));
    }
    let input = media::resolve_input(input)?;
    let probe = media::probe(&input)?;
    let ranges = range_specs
        .iter()
        .map(|spec| parse_range_spec(spec).map_err(AppError::Usage))
        .map(|range| {
            range.and_then(|range| {
                range
                    .validate_duration(probe.duration)
                    .map_err(AppError::Usage)
            })
        })
        .collect::<AppResult<Vec<_>>>()?;
    let extension = if let Some(output) = output {
        output_extension(&validate_output_name(output, settings.mode)?)?
    } else {
        default_extension(&input, settings.mode)?
    };
    let final_join_name = if join {
        Some(
            output_name(&input, ranges[0], settings.mode, output).map(|name| {
                if output.is_some() {
                    name
                } else {
                    let stem = safe_stem(&input);
                    format!("{stem}_multicut.{extension}")
                }
            })?,
        )
    } else {
        None
    };
    std::fs::create_dir_all("output").context("no se pudo crear output/")?;

    if settings.mode == CutMode::Fast {
        eprintln!(
            "Aviso: el corte rápido puede comenzar en el keyframe anterior; usa --mode precise para mayor precisión."
        );
    }

    let mut successful_temps = Vec::new();
    let mut published = Vec::new();
    let mut failures = Vec::new();
    for (index, range) in ranges.iter().copied().enumerate() {
        let segment_name = output_name(&input, range, settings.mode, output)?;
        let segment_extension = output_extension(&segment_name)?;
        let transaction = OutputTransaction::new(Path::new("output"), &segment_extension)?;
        let label = format!("Tramo {}/{}", index + 1, ranges.len());
        match run_segment(&input, probe, range, settings, &transaction, &label) {
            Ok(()) if join => successful_temps.push(transaction),
            Ok(()) => match transaction.publish(Path::new("output"), &segment_name) {
                Ok(path) => published.push(path),
                Err(error) => failures.push(format!("tramo {}: {error}", index + 1)),
            },
            Err(AppError::Cancelled) => return Err(AppError::Cancelled),
            Err(error) => failures.push(format!("tramo {}: {error}", index + 1)),
        }
    }

    if failures.is_empty() && join {
        let output_name = final_join_name.expect("join output name should exist");
        let transaction = OutputTransaction::new(Path::new("output"), &extension)?;
        let list = write_concat_list(Path::new("output"), &successful_temps)?;
        let arguments = build_concat_arguments(list.path(), transaction.path());
        let duration = ranges.iter().map(|range| range.duration()).sum();
        run_ffmpeg(&arguments, duration, "Uniendo tramos")?;
        validate_temporary_output(transaction.path())?;
        published.push(transaction.publish(Path::new("output"), &output_name)?);
    }

    for path in &published {
        println!("Generado: {}", path.display());
    }
    if !failures.is_empty() {
        return Err(AppError::Failure(anyhow!(
            "multicut terminó con {} fallo(s): {}",
            failures.len(),
            failures.join("; ")
        )));
    }
    Ok(published)
}

fn parse_cut_range(
    start: &str,
    end: Option<&str>,
    duration: Option<&str>,
    media_duration: f64,
) -> AppResult<SegmentRange> {
    let start = parse_timestamp(start).map_err(AppError::Usage)?;
    let end = match (end, duration) {
        (Some(end), None) => parse_timestamp(end).map_err(AppError::Usage)?,
        (None, Some(duration)) => {
            let duration = parse_timestamp(duration).map_err(AppError::Usage)?;
            start + duration
        }
        (Some(_), Some(_)) => {
            return Err(AppError::Usage(
                "usa --end o --duration, no ambos".to_owned(),
            ));
        }
        (None, None) => {
            return Err(AppError::Usage("indica --end o --duration".to_owned()));
        }
    };
    SegmentRange::new(start, end)
        .and_then(|range| range.validate_duration(media_duration))
        .map_err(AppError::Usage)
}

fn output_name(
    input: &Path,
    range: SegmentRange,
    mode: CutMode,
    output: Option<&str>,
) -> AppResult<String> {
    if let Some(output) = output {
        return validate_output_name(output, mode);
    }
    let extension = default_extension(input, mode)?;
    let stem = safe_stem(input);
    Ok(format!(
        "{stem}_cut_{}_{}.{}",
        time_token(range.start),
        time_token(range.end),
        extension
    ))
}

fn default_extension(input: &Path, mode: CutMode) -> AppResult<String> {
    match mode {
        CutMode::Precise => Ok("mp4".to_owned()),
        CutMode::Fast => input
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .ok_or_else(|| {
                AppError::Usage("no se pudo determinar la extensión de salida".to_owned())
            }),
    }
}

fn output_extension(output: &str) -> AppResult<String> {
    Path::new(output)
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| AppError::Usage("el nombre de salida debe incluir una extensión".to_owned()))
}

fn validate_output_name(output: &str, mode: CutMode) -> AppResult<String> {
    let path = Path::new(output);
    let mut components = path.components();
    if !matches!(components.next(), Some(Component::Normal(_))) || components.next().is_some() {
        return Err(AppError::Usage(
            "--output debe ser un nombre de archivo, no una ruta".to_owned(),
        ));
    }
    let extension = output_extension(output)?;
    let common = [
        "3gp", "avi", "flv", "m2ts", "m4v", "mkv", "mov", "mp4", "mpeg", "mpg", "mts", "mxf",
        "ogv", "ts", "vob", "webm", "wmv",
    ];
    if !common.contains(&extension.as_str())
        || (mode == CutMode::Precise && !["mkv", "mov", "mp4"].contains(&extension.as_str()))
    {
        return Err(AppError::Usage(format!(
            "contenedor de salida no admitido: .{extension}"
        )));
    }
    Ok(output.to_owned())
}

fn safe_stem(input: &Path) -> String {
    let stem = input.file_stem().unwrap_or_default().to_string_lossy();
    let sanitized = stem
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect::<String>();
    if sanitized.is_empty() {
        "video".to_owned()
    } else {
        sanitized
    }
}

fn run_segment(
    input: &Path,
    probe: ProbeInfo,
    range: SegmentRange,
    settings: CutSettings,
    transaction: &OutputTransaction,
    label: &str,
) -> AppResult<()> {
    let arguments =
        build_cut_arguments(input, transaction.path(), range, settings, probe.has_audio);
    run_ffmpeg(&arguments, range.duration(), label)?;
    validate_temporary_output(transaction.path())
}

fn build_cut_arguments(
    input: &Path,
    output: &Path,
    range: SegmentRange,
    settings: CutSettings,
    has_audio: bool,
) -> Vec<OsString> {
    let mut arguments = vec![
        "-hide_banner".into(),
        "-nostats".into(),
        "-loglevel".into(),
        "error".into(),
        "-progress".into(),
        "pipe:1".into(),
        "-n".into(),
        "-ss".into(),
        format_ffmpeg_time(range.start).into(),
        "-i".into(),
        input.as_os_str().to_owned(),
        "-t".into(),
        format_ffmpeg_time(range.duration()).into(),
    ];
    match settings.mode {
        CutMode::Fast => arguments.extend(
            ["-map", "0", "-c", "copy", "-avoid_negative_ts", "make_zero"]
                .into_iter()
                .map(OsString::from),
        ),
        CutMode::Precise => {
            arguments.extend(
                ["-map", "0:v:0", "-map_metadata", "0", "-c:v", "libx264"]
                    .into_iter()
                    .map(OsString::from),
            );
            arguments.push("-crf".into());
            arguments.push(settings.crf.to_string().into());
            arguments.push("-preset".into());
            arguments.push(settings.preset.as_str().into());
            arguments.push("-pix_fmt".into());
            arguments.push("yuv420p".into());
            if has_audio {
                arguments.extend(
                    ["-map", "0:a?", "-c:a", "aac", "-b:a", "192k"]
                        .into_iter()
                        .map(OsString::from),
                );
            }
            if matches!(
                output.extension().and_then(|extension| extension.to_str()),
                Some("mp4" | "mov")
            ) {
                arguments.extend(["-movflags".into(), "+faststart".into()]);
            }
        }
    }
    arguments.push(output.as_os_str().to_owned());
    arguments
}

pub(crate) fn build_concat_arguments(list: &Path, output: &Path) -> Vec<OsString> {
    let mut arguments = [
        "-hide_banner",
        "-nostats",
        "-loglevel",
        "error",
        "-progress",
        "pipe:1",
        "-n",
        "-f",
        "concat",
        "-safe",
        "0",
        "-i",
    ]
    .into_iter()
    .map(OsString::from)
    .collect::<Vec<_>>();
    arguments.push(list.as_os_str().to_owned());
    arguments.extend([
        "-c".into(),
        "copy".into(),
        "-avoid_negative_ts".into(),
        "make_zero".into(),
    ]);
    arguments.push(output.as_os_str().to_owned());
    arguments
}

fn write_concat_list(directory: &Path, segments: &[OutputTransaction]) -> AppResult<NamedTempFile> {
    let mut list = TempFileBuilder::new()
        .prefix(".concat-list-")
        .suffix(".txt")
        .tempfile_in(directory)
        .context("no se pudo crear la lista temporal de concat")?;
    for segment in segments {
        list.write_all(&concat_file_line(segment.path())?)
            .context("no se pudo escribir la lista temporal de concat")?;
    }
    list.flush()
        .context("no se pudo completar la lista de concat")?;
    Ok(list)
}

pub(crate) fn concat_file_line(path: &Path) -> AppResult<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;

    let absolute = path
        .canonicalize()
        .with_context(|| format!("no se pudo resolver el temporal {}", path.display()))?;
    let mut line = b"file '".to_vec();
    for byte in absolute.as_os_str().as_bytes() {
        match byte {
            b'\\' => line.extend_from_slice(b"\\\\"),
            b'\'' => line.extend_from_slice(b"'\\''"),
            byte => line.push(*byte),
        }
    }
    line.extend_from_slice(b"'\n");
    Ok(line)
}

pub(crate) fn validate_temporary_output(path: &Path) -> AppResult<()> {
    let metadata =
        std::fs::metadata(path).with_context(|| format!("FFmpeg no produjo {}", path.display()))?;
    if !metadata.is_file() || metadata.len() == 0 {
        return Err(AppError::Failure(anyhow!(
            "FFmpeg produjo un archivo vacío"
        )));
    }
    Ok(())
}

pub(crate) struct OutputTransaction {
    path: PathBuf,
    published: bool,
}

impl OutputTransaction {
    pub(crate) fn new(directory: &Path, extension: &str) -> AppResult<Self> {
        let temporary = TempFileBuilder::new()
            .prefix(&format!(".cli-video-clips-part-{}-", std::process::id()))
            .suffix(&format!(".{extension}"))
            .tempfile_in(directory)
            .with_context(|| {
                format!("no se pudo reservar un temporal en {}", directory.display())
            })?;
        let path = temporary.path().to_path_buf();
        drop(temporary);
        Ok(Self {
            path,
            published: false,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn publish(mut self, directory: &Path, base_name: &str) -> AppResult<PathBuf> {
        let path = Path::new(base_name);
        let stem = path
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or("video");
        let extension = path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("mp4");
        for suffix in 1..=10_000 {
            let name = if suffix == 1 {
                base_name.to_owned()
            } else {
                format!("{stem}_{suffix}.{extension}")
            };
            let destination = directory.join(name);
            match std::fs::hard_link(&self.path, &destination) {
                Ok(()) => {
                    self.published = true;
                    std::fs::remove_file(&self.path).with_context(|| {
                        format!("no se pudo retirar el temporal {}", self.path.display())
                    })?;
                    return Ok(destination);
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => {
                    return Err(AppError::Failure(anyhow!(
                        "no se pudo publicar {} sin sobrescribir: {error}",
                        destination.display()
                    )));
                }
            }
        }
        Err(AppError::Failure(anyhow!(
            "no se encontró un nombre de salida libre"
        )))
    }
}

impl Drop for OutputTransaction {
    fn drop(&mut self) {
        if !self.published {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

pub(crate) fn run_ffmpeg(arguments: &[OsString], duration: f64, label: &str) -> AppResult<()> {
    let ffmpeg = media::require_tool("ffmpeg")?;
    let active_child = install_interrupt_handler()?;
    let progress = make_progress(duration, label);
    let mut child = Command::new(&ffmpeg)
        .args(arguments)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            AppError::MissingTools(vec![format!("ffmpeg ({}: {error})", ffmpeg.display())])
        })?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| AppError::Failure(anyhow!("no se pudo leer el progreso de FFmpeg")))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| AppError::Failure(anyhow!("no se pudo leer el error de FFmpeg")))?;
    {
        let mut active = active_child
            .lock()
            .map_err(|_| AppError::Failure(anyhow!("no se pudo registrar el proceso FFmpeg")))?;
        *active = Some(child);
        if INTERRUPTED.load(Ordering::SeqCst) {
            if let Some(child) = active.as_mut() {
                let _ = child.kill();
            }
        }
    }

    let stderr_reader = thread::spawn(move || {
        let mut lines = VecDeque::with_capacity(20);
        for line in BufReader::new(stderr).lines() {
            let Ok(line) = line else { break };
            if lines.len() == 20 {
                lines.pop_front();
            }
            lines.push_back(line);
        }
        lines.into_iter().collect::<Vec<_>>().join("\n")
    });
    let mut stdout_error = None;
    for line in BufReader::new(stdout).lines() {
        match line {
            Ok(line) => {
                if let Some(value) = line
                    .strip_prefix("out_time_us=")
                    .or_else(|| line.strip_prefix("out_time_ms="))
                {
                    if let Ok(position) = value.parse::<u64>() {
                        progress.set_position(position.min(progress.length().unwrap_or(u64::MAX)));
                    }
                } else if let Some(speed) = line.strip_prefix("speed=") {
                    progress.set_message(format!("{label} · {speed}"));
                }
            }
            Err(error) => {
                stdout_error = Some(error);
                if let Ok(mut active) = active_child.lock() {
                    if let Some(child) = active.as_mut() {
                        let _ = child.kill();
                    }
                }
                break;
            }
        }
    }

    let status = {
        let mut active = active_child
            .lock()
            .map_err(|_| AppError::Failure(anyhow!("no se pudo esperar el proceso FFmpeg")))?;
        let mut child = active
            .take()
            .ok_or_else(|| AppError::Failure(anyhow!("el proceso FFmpeg ya no está disponible")))?;
        child.wait().context("no se pudo esperar a FFmpeg")?
    };
    let stderr = stderr_reader
        .join()
        .map_err(|_| AppError::Failure(anyhow!("falló la lectura de stderr de FFmpeg")))?;
    progress.finish_and_clear();

    if INTERRUPTED.load(Ordering::SeqCst) {
        return Err(AppError::Cancelled);
    }
    if let Some(error) = stdout_error {
        return Err(AppError::Failure(anyhow!(
            "no se pudo leer el progreso de FFmpeg: {error}"
        )));
    }
    if !status.success() {
        return Err(AppError::Failure(anyhow!(
            "FFmpeg terminó con {status}: {}",
            if stderr.is_empty() {
                "sin detalle de error"
            } else {
                &stderr
            }
        )));
    }
    Ok(())
}

fn make_progress(duration: f64, label: &str) -> ProgressBar {
    let total = (duration * 1_000_000.0).ceil().max(1.0) as u64;
    let progress = if std::io::stderr().is_terminal() {
        ProgressBar::new(total)
    } else {
        ProgressBar::with_draw_target(Some(total), ProgressDrawTarget::hidden())
    };
    progress.set_style(
        ProgressStyle::with_template(
            "{spinner:.green} {msg} [{wide_bar}] {percent}% elapsed {elapsed_precise} ETA {eta}",
        )
        .expect("progress template should be valid")
        .progress_chars("=>-"),
    );
    progress.set_message(label.to_owned());
    progress
}

fn install_interrupt_handler() -> AppResult<Arc<Mutex<Option<Child>>>> {
    let active_child = ACTIVE_CHILD
        .get_or_init(|| Arc::new(Mutex::new(None)))
        .clone();
    let result = INTERRUPT_HANDLER.get_or_init(|| {
        let active_child = Arc::clone(&active_child);
        ctrlc::set_handler(move || {
            INTERRUPTED.store(true, Ordering::SeqCst);
            if let Ok(mut active) = active_child.lock() {
                if let Some(child) = active.as_mut() {
                    let _ = child.kill();
                }
            }
        })
        .map_err(|error| error.to_string())
    });
    if let Err(error) = result {
        return Err(AppError::Failure(anyhow!(
            "no se pudo instalar el manejador de Ctrl+C: {error}"
        )));
    }
    Ok(active_child)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::{
        CutMode, CutSettings, OutputTransaction, Preset, build_cut_arguments, concat_file_line,
    };
    use crate::time::SegmentRange;
    use tempfile::Builder as TempFileBuilder;

    #[test]
    fn precise_arguments_encode_video_and_optional_audio() {
        let range = SegmentRange::new(0.5, 2.5).unwrap();
        let arguments = build_cut_arguments(
            Path::new("input clip.mp4"),
            Path::new("output.part.mp4"),
            range,
            CutSettings {
                mode: CutMode::Precise,
                crf: 20,
                preset: Preset::Medium,
            },
            true,
        );
        let arguments = arguments
            .iter()
            .map(|argument| argument.to_string_lossy())
            .collect::<Vec<_>>();
        assert!(arguments.iter().any(|argument| argument == "libx264"));
        assert!(arguments.iter().any(|argument| argument == "aac"));
        assert!(arguments.iter().any(|argument| argument == "+faststart"));
        assert!(arguments.iter().any(|argument| argument == "-n"));
    }

    #[test]
    fn fast_arguments_copy_streams_and_warn_mode_can_be_identified() {
        let arguments = build_cut_arguments(
            Path::new("input.mp4"),
            Path::new("output.part.mp4"),
            SegmentRange::new(1.0, 3.0).unwrap(),
            CutSettings {
                mode: CutMode::Fast,
                crf: 20,
                preset: Preset::Medium,
            },
            true,
        );
        let arguments = arguments
            .iter()
            .map(|argument| argument.to_string_lossy())
            .collect::<Vec<_>>();
        assert!(arguments.windows(2).any(|pair| pair == ["-c", "copy"]));
        assert!(
            arguments
                .windows(2)
                .any(|pair| pair == ["-avoid_negative_ts", "make_zero"])
        );
        assert!(!arguments.iter().any(|argument| argument == "libx264"));
    }

    #[test]
    fn concat_list_escapes_special_path_characters() {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".local/test-runs");
        fs::create_dir_all(&directory).unwrap();
        let path = TempFileBuilder::new()
            .prefix("a'b\\c-")
            .tempfile_in(directory)
            .unwrap();
        let line = concat_file_line(path.path()).unwrap();
        assert!(String::from_utf8_lossy(&line).contains("a'\\''b\\\\c-"));
    }

    #[test]
    fn dropping_an_unpublished_partial_removes_it() {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".local/test-runs");
        fs::create_dir_all(&directory).unwrap();
        let transaction = OutputTransaction::new(&directory, "mp4").unwrap();
        let path = transaction.path().to_path_buf();
        fs::write(&path, b"unfinished").unwrap();
        drop(transaction);
        assert!(!path.exists());
    }
}
