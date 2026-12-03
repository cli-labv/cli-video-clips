use std::ffi::OsString;
use std::io::{IsTerminal, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, anyhow};
use clap::ValueEnum;
use dialoguer::Confirm;
use tempfile::Builder as TempFileBuilder;

use crate::cut::{
    CutSettings, OutputTransaction, build_concat_arguments, concat_file_line, run_ffmpeg,
    validate_temporary_output,
};
use crate::error::{AppError, AppResult};
use crate::media::{self, MediaInfo};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum JoinMode {
    #[default]
    Auto,
    Copy,
    Normalize,
}

pub struct JoinRequest<'a> {
    pub inputs: &'a [PathBuf],
    pub output: Option<&'a str>,
    pub mode: JoinMode,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<&'a str>,
    pub yes: bool,
    pub settings: CutSettings,
}

pub fn join(request: JoinRequest<'_>) -> AppResult<PathBuf> {
    if request.inputs.len() < 2 {
        return Err(AppError::Usage(
            "join requiere al menos dos videos".to_owned(),
        ));
    }
    if request.width.is_some() != request.height.is_some() {
        return Err(AppError::Usage(
            "--width y --height deben indicarse juntos".to_owned(),
        ));
    }
    if request.mode == JoinMode::Copy && (request.width.is_some() || request.fps.is_some()) {
        return Err(AppError::Usage(
            "--width, --height y --fps solo se usan con recodificación".to_owned(),
        ));
    }

    let inputs = request
        .inputs
        .iter()
        .map(|path| media::resolve_input(path))
        .collect::<AppResult<Vec<_>>>()?;
    let metadata = inputs
        .iter()
        .map(|path| media::probe_media(path))
        .collect::<AppResult<Vec<_>>>()?;
    let differences = compatibility_differences(&inputs, &metadata);
    if !differences.is_empty() {
        eprintln!("Incompatibilidades de streams:");
        for difference in &differences {
            eprintln!("- {difference}");
        }
    }

    let target_requested = request.width.is_some() || request.fps.is_some();
    let normalize = match request.mode {
        JoinMode::Copy if !differences.is_empty() => {
            return Err(AppError::Usage(
                "los streams no son compatibles; usa --mode normalize o auto".to_owned(),
            ));
        }
        JoinMode::Copy => false,
        JoinMode::Normalize => true,
        JoinMode::Auto => !differences.is_empty() || target_requested,
    };
    let output_name = output_name(&inputs[0], normalize, request.output)?;
    let total_duration = metadata.iter().map(|item| item.duration).sum::<f64>();
    let estimated_size = metadata
        .iter()
        .map(|item| item.size_bytes)
        .try_fold(0_u64, |total, size| total.checked_add(size?));

    println!("Orden de unión:");
    for (index, path) in inputs.iter().enumerate() {
        println!(
            "{}. {}",
            index + 1,
            path.file_name().unwrap_or_default().to_string_lossy()
        );
    }
    println!("Duración total estimada: {:.2}s", total_duration);
    match estimated_size {
        Some(size) => println!("Tamaño total de entradas: {}", format_bytes(size)),
        None => println!("Tamaño total de entradas: no disponible"),
    }
    println!(
        "Estrategia: {}",
        if normalize {
            "recodificación normalizada"
        } else {
            "copia directa"
        }
    );
    if normalize {
        eprintln!(
            "Aviso: la normalización conserva la primera pista de video/audio; omite pistas adicionales, subtítulos y adjuntos."
        );
    }

    if !request.yes {
        if !std::io::stdin().is_terminal() {
            return Err(AppError::Usage(
                "la unión requiere confirmación; usa --yes para aceptar en modo no interactivo"
                    .to_owned(),
            ));
        }
        let confirmed = Confirm::new()
            .with_prompt("¿Continuar con esta unión?")
            .default(false)
            .interact()
            .map_err(anyhow::Error::from)?;
        if !confirmed {
            return Err(AppError::Cancelled);
        }
    }

    let extension = output_extension(&output_name)?;
    std::fs::create_dir_all("output").context("no se pudo crear output/")?;
    let transaction = OutputTransaction::new(Path::new("output"), &extension)?;
    if !normalize {
        ensure_concat_demuxer()?;
        let list = write_concat_list(Path::new("output"), &inputs)?;
        let arguments = build_concat_arguments(list.path(), transaction.path());
        run_ffmpeg(&arguments, total_duration, "Uniendo videos")?;
    } else {
        let (width, height) = target_dimensions(&metadata[0], request.width, request.height)?;
        let fps = target_fps(&metadata[0], request.fps)?;
        ensure_normalize_capabilities()?;
        let arguments = build_normalize_arguments(
            &inputs,
            &metadata,
            transaction.path(),
            width,
            height,
            &fps,
            request.settings,
        );
        run_ffmpeg(&arguments, total_duration, "Normalizando y uniendo videos")?;
    }
    validate_temporary_output(transaction.path())?;
    let output = transaction.publish(Path::new("output"), &output_name)?;
    println!("Generado: {}", output.display());
    Ok(output)
}

fn compatibility_differences(inputs: &[PathBuf], metadata: &[MediaInfo]) -> Vec<String> {
    let Some(reference) = metadata.first() else {
        return vec!["no hay videos de referencia".to_owned()];
    };
    let mut differences = Vec::new();
    for (path, current) in inputs.iter().zip(metadata.iter()).skip(1) {
        if reference.streams.len() != current.streams.len() {
            differences.push(format!(
                "{}: cantidad de streams {} frente a {}",
                path.display(),
                reference.streams.len(),
                current.streams.len()
            ));
        }
        for (index, (left, right)) in reference
            .streams
            .iter()
            .zip(current.streams.iter())
            .enumerate()
        {
            compare_field(
                &mut differences,
                path,
                index,
                "codec_type",
                &left.codec_type,
                &right.codec_type,
            );
            compare_field(
                &mut differences,
                path,
                index,
                "codec_name",
                &left.codec_name,
                &right.codec_name,
            );
            compare_field(
                &mut differences,
                path,
                index,
                "profile",
                &left.profile,
                &right.profile,
            );
            compare_field(
                &mut differences,
                path,
                index,
                "time_base",
                &left.time_base,
                &right.time_base,
            );
            match left.codec_type.as_str() {
                "video" => {
                    compare_field(
                        &mut differences,
                        path,
                        index,
                        "width",
                        &left.width,
                        &right.width,
                    );
                    compare_field(
                        &mut differences,
                        path,
                        index,
                        "height",
                        &left.height,
                        &right.height,
                    );
                    compare_field(
                        &mut differences,
                        path,
                        index,
                        "pix_fmt",
                        &left.pix_fmt,
                        &right.pix_fmt,
                    );
                    compare_field(
                        &mut differences,
                        path,
                        index,
                        "r_frame_rate",
                        &left.r_frame_rate,
                        &right.r_frame_rate,
                    );
                }
                "audio" => {
                    compare_field(
                        &mut differences,
                        path,
                        index,
                        "sample_rate",
                        &left.sample_rate,
                        &right.sample_rate,
                    );
                    compare_field(
                        &mut differences,
                        path,
                        index,
                        "channels",
                        &left.channels,
                        &right.channels,
                    );
                }
                _ => {}
            }
        }
    }
    differences
}

fn compare_field<T: std::fmt::Debug + PartialEq>(
    differences: &mut Vec<String>,
    path: &Path,
    stream: usize,
    field: &str,
    reference: &T,
    current: &T,
) {
    if reference != current {
        differences.push(format!(
            "{}: stream {stream} {field}: {reference:?} frente a {current:?}",
            path.display()
        ));
    }
}

fn output_name(first_input: &Path, normalize: bool, output: Option<&str>) -> AppResult<String> {
    if let Some(output) = output {
        return validate_output_name(output, normalize);
    }
    let extension = if normalize {
        "mp4".to_owned()
    } else {
        first_input
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_else(|| "mp4".to_owned())
    };
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    Ok(format!("union_{timestamp}.{extension}"))
}

fn validate_output_name(output: &str, normalize: bool) -> AppResult<String> {
    let path = Path::new(output);
    let mut components = path.components();
    if !matches!(components.next(), Some(Component::Normal(_))) || components.next().is_some() {
        return Err(AppError::Usage(
            "--output debe ser un nombre de archivo, no una ruta".to_owned(),
        ));
    }
    let extension = output_extension(output)?;
    let supported = [
        "3gp", "avi", "flv", "m2ts", "m4v", "mkv", "mov", "mp4", "mpeg", "mpg", "mts", "mxf",
        "ogv", "ts", "vob", "webm", "wmv",
    ];
    if !supported.contains(&extension.as_str())
        || (normalize && !["mkv", "mov", "mp4"].contains(&extension.as_str()))
    {
        return Err(AppError::Usage(format!(
            "contenedor de salida no admitido: .{extension}"
        )));
    }
    Ok(output.to_owned())
}

fn output_extension(output: &str) -> AppResult<String> {
    Path::new(output)
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| AppError::Usage("el nombre de salida debe incluir una extensión".to_owned()))
}

fn target_dimensions(
    first: &MediaInfo,
    width: Option<u32>,
    height: Option<u32>,
) -> AppResult<(u32, u32)> {
    let video = first
        .video_stream()
        .ok_or_else(|| AppError::Failure(anyhow!("el primer video no tiene stream de video")))?;
    let width = match width {
        Some(width) => width,
        None => u32::try_from(video.width.ok_or_else(|| {
            AppError::Usage("no se pudo determinar el ancho objetivo".to_owned())
        })?)
        .map_err(|_| AppError::Usage("ancho objetivo fuera de rango".to_owned()))?,
    };
    let height =
        match height {
            Some(height) => height,
            None => u32::try_from(video.height.ok_or_else(|| {
                AppError::Usage("no se pudo determinar el alto objetivo".to_owned())
            })?)
            .map_err(|_| AppError::Usage("alto objetivo fuera de rango".to_owned()))?,
        };
    if !(16..=7680).contains(&width)
        || !(16..=4320).contains(&height)
        || width % 2 != 0
        || height % 2 != 0
    {
        return Err(AppError::Usage(
            "la resolución objetivo debe ser par, ancho 16–7680 y alto 16–4320".to_owned(),
        ));
    }
    Ok((width, height))
}

fn target_fps(first: &MediaInfo, requested: Option<&str>) -> AppResult<String> {
    if let Some(fps) = requested {
        return validate_fps(fps);
    }
    let video = first
        .video_stream()
        .ok_or_else(|| AppError::Failure(anyhow!("el primer video no tiene stream de video")))?;
    video
        .r_frame_rate
        .as_deref()
        .filter(|fps| *fps != "0/0" && *fps != "0/1")
        .map(validate_fps)
        .unwrap_or_else(|| Ok("25".to_owned()))
}

fn validate_fps(fps: &str) -> AppResult<String> {
    let valid_chars = fps
        .bytes()
        .all(|byte| byte.is_ascii_digit() || matches!(byte, b'.' | b'/'));
    if !valid_chars {
        return Err(AppError::Usage(
            "--fps debe ser una tasa numérica o una fracción".to_owned(),
        ));
    }
    let value = if let Some((numerator, denominator)) = fps.split_once('/') {
        if denominator.contains('/') {
            return Err(AppError::Usage("fracción --fps no válida".to_owned()));
        }
        let numerator = numerator
            .parse::<f64>()
            .map_err(|_| AppError::Usage("fracción --fps no válida".to_owned()))?;
        let denominator = denominator
            .parse::<f64>()
            .map_err(|_| AppError::Usage("fracción --fps no válida".to_owned()))?;
        if denominator == 0.0 {
            return Err(AppError::Usage(
                "el denominador de --fps no puede ser cero".to_owned(),
            ));
        }
        numerator / denominator
    } else {
        fps.parse::<f64>()
            .map_err(|_| AppError::Usage("--fps no es numérico".to_owned()))?
    };
    if !value.is_finite() || !(0.1..=240.0).contains(&value) {
        return Err(AppError::Usage(
            "--fps debe estar entre 0.1 y 240".to_owned(),
        ));
    }
    Ok(fps.to_owned())
}

fn build_normalize_arguments(
    inputs: &[PathBuf],
    metadata: &[MediaInfo],
    output: &Path,
    width: u32,
    height: u32,
    fps: &str,
    settings: CutSettings,
) -> Vec<OsString> {
    let has_audio = metadata.iter().any(|item| item.audio_stream().is_some());
    let mut arguments = vec![
        OsString::from("-hide_banner"),
        OsString::from("-nostats"),
        OsString::from("-loglevel"),
        OsString::from("error"),
        OsString::from("-progress"),
        OsString::from("pipe:1"),
        OsString::from("-n"),
    ];
    for input in inputs {
        arguments.push(OsString::from("-i"));
        arguments.push(input.as_os_str().to_owned());
    }
    let mut filters = Vec::new();
    for (index, info) in metadata.iter().enumerate() {
        filters.push(format!(
            "[{index}:v:0]scale={width}:{height}:force_original_aspect_ratio=decrease:force_divisible_by=2,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2:color=black,setsar=1,fps={fps},format=yuv420p,setpts=PTS-STARTPTS[v{index}]"
        ));
        if has_audio {
            if info.audio_stream().is_some() {
                filters.push(format!(
                    "[{index}:a:0]aresample=48000,aformat=sample_fmts=fltp:sample_rates=48000:channel_layouts=stereo,asetpts=PTS-STARTPTS[a{index}]"
                ));
            } else {
                filters.push(format!(
                    "anullsrc=r=48000:cl=stereo,atrim=duration={:.6},asetpts=PTS-STARTPTS[a{index}]",
                    info.duration
                ));
            }
        }
    }
    let mut concat_inputs = Vec::new();
    for index in 0..inputs.len() {
        concat_inputs.push(format!("[v{index}]"));
        if has_audio {
            concat_inputs.push(format!("[a{index}]"));
        }
    }
    let audio_option = if has_audio { 1 } else { 0 };
    let outputs = if has_audio { "[outv][outa]" } else { "[outv]" };
    filters.push(format!(
        "{}concat=n={}:v=1:a={audio_option}{outputs}",
        concat_inputs.join(""),
        inputs.len()
    ));
    arguments.push(OsString::from("-filter_complex"));
    arguments.push(filters.join(";").into());
    arguments.extend([OsString::from("-map"), OsString::from("[outv]")]);
    arguments.extend([
        OsString::from("-c:v"),
        OsString::from("libx264"),
        OsString::from("-crf"),
        settings.crf.to_string().into(),
        OsString::from("-preset"),
        settings.preset.as_str().into(),
        OsString::from("-pix_fmt"),
        OsString::from("yuv420p"),
    ]);
    if has_audio {
        arguments.extend([
            OsString::from("-map"),
            OsString::from("[outa]"),
            OsString::from("-c:a"),
            OsString::from("aac"),
            OsString::from("-b:a"),
            OsString::from("192k"),
            OsString::from("-ar"),
            OsString::from("48000"),
            OsString::from("-ac"),
            OsString::from("2"),
        ]);
    }
    arguments.extend([OsString::from("-map_metadata"), OsString::from("0")]);
    if matches!(
        output.extension().and_then(|extension| extension.to_str()),
        Some("mp4" | "mov")
    ) {
        arguments.extend([OsString::from("-movflags"), OsString::from("+faststart")]);
    }
    arguments.push(output.as_os_str().to_owned());
    arguments
}

fn write_concat_list(directory: &Path, inputs: &[PathBuf]) -> AppResult<tempfile::NamedTempFile> {
    let mut list = TempFileBuilder::new()
        .prefix(".join-list-")
        .suffix(".txt")
        .tempfile_in(directory)
        .context("no se pudo crear la lista temporal de concat")?;
    for input in inputs {
        list.write_all(&concat_file_line(input)?)
            .context("no se pudo escribir la lista de concat")?;
    }
    list.flush()
        .context("no se pudo completar la lista de concat")?;
    Ok(list)
}

fn ensure_concat_demuxer() -> AppResult<()> {
    ensure_capability("-demuxers", "concat")
}

fn ensure_normalize_capabilities() -> AppResult<()> {
    for filter in [
        "scale",
        "pad",
        "setsar",
        "fps",
        "format",
        "aresample",
        "aformat",
        "anullsrc",
        "concat",
    ] {
        ensure_capability("-filters", filter)?;
    }
    for encoder in ["libx264", "aac"] {
        ensure_capability("-encoders", encoder)?;
    }
    Ok(())
}

fn ensure_capability(list: &str, name: &str) -> AppResult<()> {
    let ffmpeg = media::require_tool("ffmpeg")?;
    let output = Command::new(&ffmpeg)
        .args(["-hide_banner", list])
        .output()
        .map_err(|error| {
            AppError::MissingTools(vec![format!("ffmpeg ({}: {error})", ffmpeg.display())])
        })?;
    if !output.status.success() {
        return Err(AppError::Failure(anyhow!("ffmpeg no pudo enumerar {list}")));
    }
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let available = text
        .lines()
        .any(|line| line.split_whitespace().any(|field| field == name));
    if !available {
        return Err(AppError::Failure(anyhow!(
            "el FFmpeg empaquetado no incluye {list} {name}"
        )));
    }
    Ok(())
}

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.2} GB", bytes as f64 / 1_000_000_000.0)
    } else if bytes >= 1_000_000 {
        format!("{:.2} MB", bytes as f64 / 1_000_000.0)
    } else {
        format!("{:.2} KB", bytes as f64 / 1_000.0)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{compatibility_differences, validate_fps};
    use crate::media::{MediaInfo, StreamInfo};

    fn info(width: u64, fps: &str, audio: bool) -> MediaInfo {
        let mut streams = vec![StreamInfo {
            codec_type: "video".to_owned(),
            codec_name: Some("h264".to_owned()),
            profile: Some("High".to_owned()),
            width: Some(width),
            height: Some(180),
            pix_fmt: Some("yuv420p".to_owned()),
            r_frame_rate: Some(fps.to_owned()),
            time_base: Some("1/12288".to_owned()),
            sample_rate: None,
            channels: None,
        }];
        if audio {
            streams.push(StreamInfo {
                codec_type: "audio".to_owned(),
                codec_name: Some("aac".to_owned()),
                profile: Some("LC".to_owned()),
                width: None,
                height: None,
                pix_fmt: None,
                r_frame_rate: None,
                time_base: Some("1/48000".to_owned()),
                sample_rate: Some(48_000),
                channels: Some(2),
            });
        }
        MediaInfo {
            duration: 1.0,
            size_bytes: Some(100),
            streams,
        }
    }

    #[test]
    fn reports_video_rate_dimension_and_audio_stream_differences() {
        let inputs = vec![PathBuf::from("first.mp4"), PathBuf::from("second.mp4")];
        let metadata = vec![info(320, "24/1", true), info(160, "30/1", false)];
        let differences = compatibility_differences(&inputs, &metadata);
        assert!(
            differences
                .iter()
                .any(|difference| difference.contains("width"))
        );
        assert!(
            differences
                .iter()
                .any(|difference| difference.contains("r_frame_rate"))
        );
        assert!(
            differences
                .iter()
                .any(|difference| difference.contains("cantidad de streams"))
        );
    }

    #[test]
    fn compares_codec_profile_pixel_format_time_base_and_audio_properties() {
        let inputs = vec![PathBuf::from("first.mp4"), PathBuf::from("second.mp4")];
        let reference = info(320, "24/1", true);
        let mut current = info(320, "24/1", true);
        current.streams[0].codec_name = Some("hevc".to_owned());
        current.streams[0].profile = Some("Main".to_owned());
        current.streams[0].pix_fmt = Some("yuv444p".to_owned());
        current.streams[0].time_base = Some("1/15360".to_owned());
        current.streams[1].sample_rate = Some(44_100);
        current.streams[1].channels = Some(1);
        let differences = compatibility_differences(&inputs, &[reference, current]);
        for field in [
            "codec_name",
            "profile",
            "pix_fmt",
            "time_base",
            "sample_rate",
            "channels",
        ] {
            assert!(
                differences
                    .iter()
                    .any(|difference| difference.contains(field)),
                "missing compatibility difference for {field}"
            );
        }
    }

    #[test]
    fn accepts_positive_decimal_and_rational_fps_only() {
        assert_eq!(validate_fps("24000/1001").unwrap(), "24000/1001");
        assert_eq!(validate_fps("23.976").unwrap(), "23.976");
        for value in ["0", "300", "24/0", "24/-1", "abc"] {
            assert!(validate_fps(value).is_err(), "accepted {value}");
        }
    }
}
