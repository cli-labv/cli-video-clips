#![forbid(unsafe_code)]

use std::io::{self, IsTerminal};
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::time::Duration;

use anyhow::Context;
use clap::{Parser, Subcommand};
use dialoguer::{Confirm, Input, MultiSelect, Select, theme::ColorfulTheme};
use indicatif::{ProgressBar, ProgressDrawTarget};

mod cut;
mod error;
mod join;
mod media;
mod time;

use cut::{CutMode, CutRequest, CutSettings, MultiCutRequest, Preset};
use error::{AppError, AppResult};
use join::{JoinMode, JoinRequest};

const APP_NAME: &str = "cli-video-clips";

#[derive(Debug, Parser)]
#[command(name = APP_NAME, version, about = "Corta y une clips de video")]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
enum Commands {
    #[command(about = "Comprueba los binarios multimedia empaquetados")]
    Doctor,

    #[command(about = "Corta un tramo de un video")]
    Cut {
        input: PathBuf,
        #[arg(long)]
        start: String,
        #[arg(
            long,
            required_unless_present = "duration",
            conflicts_with = "duration"
        )]
        end: Option<String>,
        #[arg(long, conflicts_with = "end")]
        duration: Option<String>,
        #[arg(long, value_enum, default_value_t = CutMode::Fast)]
        mode: CutMode,
        #[arg(long)]
        output: Option<String>,
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u8).range(18..=23))]
        crf: u8,
        #[arg(long, value_enum, default_value_t = Preset::Medium)]
        preset: Preset,
    },

    #[command(about = "Corta varios rangos de un mismo video")]
    Multicut {
        input: PathBuf,
        #[arg(long = "range", required = true, value_name = "START..END")]
        ranges: Vec<String>,
        #[arg(long, value_enum, default_value_t = CutMode::Fast)]
        mode: CutMode,
        #[arg(long)]
        join: bool,
        #[arg(long)]
        output: Option<String>,
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u8).range(18..=23))]
        crf: u8,
        #[arg(long, value_enum, default_value_t = Preset::Medium)]
        preset: Preset,
    },

    #[command(about = "Une varios videos compatibles o los normaliza al recodificar")]
    Join {
        #[arg(required = true, value_name = "VIDEO")]
        inputs: Vec<PathBuf>,
        #[arg(long, value_enum, default_value_t = JoinMode::Auto)]
        mode: JoinMode,
        #[arg(long)]
        output: Option<String>,
        #[arg(long)]
        width: Option<u32>,
        #[arg(long)]
        height: Option<u32>,
        #[arg(long)]
        fps: Option<String>,
        #[arg(long)]
        yes: bool,
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u8).range(18..=23))]
        crf: u8,
        #[arg(long, value_enum, default_value_t = Preset::Medium)]
        preset: Preset,
    },
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            let code = error.exit_code().clamp(0, u8::MAX as i32) as u8;
            let _ = error.print();
            return ExitCode::from(code);
        }
    };

    match execute(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error}");
            let code = match error {
                AppError::Usage(_) => 2,
                AppError::MissingTools(_) => 3,
                AppError::Cancelled => 130,
                AppError::Failure(_) => 1,
            };
            ExitCode::from(code)
        }
    }
}

fn execute(cli: Cli) -> AppResult<()> {
    ensure_workdirs()?;
    cut::clean_orphaned_partials()?;
    match cli.command {
        Some(Commands::Doctor) => doctor(),
        Some(Commands::Cut {
            input,
            start,
            end,
            duration,
            mode,
            output,
            crf,
            preset,
        }) => {
            let output = cut::cut_one(CutRequest {
                input: &input,
                start: &start,
                end: end.as_deref(),
                duration: duration.as_deref(),
                output: output.as_deref(),
                settings: CutSettings { mode, crf, preset },
            })?;
            println!("Generado: {}", output.display());
            Ok(())
        }
        Some(Commands::Multicut {
            input,
            ranges,
            mode,
            join,
            output,
            crf,
            preset,
        }) => cut::multicut(MultiCutRequest {
            input: &input,
            range_specs: &ranges,
            join,
            output: output.as_deref(),
            settings: CutSettings { mode, crf, preset },
        })
        .map(|_| ()),
        Some(Commands::Join {
            inputs,
            mode,
            output,
            width,
            height,
            fps,
            yes,
            crf,
            preset,
        }) => join::join(JoinRequest {
            inputs: &inputs,
            output: output.as_deref(),
            mode,
            width,
            height,
            fps: fps.as_deref(),
            yes,
            settings: CutSettings {
                mode: CutMode::Precise,
                crf,
                preset,
            },
        })
        .map(|_| ()),
        None if io::stdin().is_terminal() => menu(),
        None => Err(AppError::Usage(
            "sin argumentos se necesita una terminal interactiva; ejecuta `--help` o `doctor`"
                .to_owned(),
        )),
    }
}

fn ensure_workdirs() -> AppResult<()> {
    for directory in ["input", "output"] {
        match std::fs::symlink_metadata(directory) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(AppError::Usage(format!(
                    "{directory}/ no puede ser un enlace simbólico"
                )));
            }
            Ok(metadata) if !metadata.is_dir() => {
                return Err(AppError::Usage(format!(
                    "{directory}/ debe ser un directorio"
                )));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(directory)
                    .with_context(|| format!("no se pudo crear {directory}/"))?;
            }
            Err(error) => {
                return Err(AppError::Failure(error.into()));
            }
        }
    }
    Ok(())
}

fn menu() -> AppResult<()> {
    loop {
        let selection = Select::with_theme(&ColorfulTheme::default())
            .with_prompt("CLI Video Clips — selecciona una opción")
            .items(&[
                "Cortar un tramo",
                "Cortar varios tramos",
                "Unir videos",
                "Comprobar FFmpeg y ffprobe",
                "Salir",
            ])
            .default(0)
            .interact_opt()
            .map_err(anyhow::Error::from)?;
        match selection {
            Some(0) => interactive_cut()?,
            Some(1) => interactive_multicut()?,
            Some(2) => interactive_join()?,
            Some(3) => doctor()?,
            Some(_) | None => return Ok(()),
        }
    }
}

fn choose_input() -> AppResult<Option<PathBuf>> {
    let files = media::list_input_videos()?;
    if files.is_empty() {
        eprintln!("No hay videos compatibles directamente en input/.");
        return Ok(None);
    }
    let labels = files
        .iter()
        .map(|path| {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        })
        .collect::<Vec<_>>();
    let selection = Select::with_theme(&ColorfulTheme::default())
        .with_prompt("Selecciona un video")
        .items(&labels)
        .default(0)
        .interact_opt()
        .map_err(anyhow::Error::from)?;
    Ok(selection.map(|index| files[index].clone()))
}

fn interactive_cut() -> AppResult<()> {
    let Some(input) = choose_input()? else {
        return Ok(());
    };
    let start = Input::<String>::new()
        .with_prompt("Inicio (SS, MM:SS o HH:MM:SS)")
        .interact_text()
        .map_err(anyhow::Error::from)?;
    let end = Input::<String>::new()
        .with_prompt("Fin (SS, MM:SS o HH:MM:SS)")
        .interact_text()
        .map_err(anyhow::Error::from)?;
    let mode = Select::with_theme(&ColorfulTheme::default())
        .with_prompt("Modo de corte")
        .items(&[
            "Rápido (copia, depende de keyframes)",
            "Preciso (recodifica)",
        ])
        .default(0)
        .interact_opt()
        .map_err(anyhow::Error::from)?;
    let Some(mode) = mode else {
        return Ok(());
    };
    let result = cut::cut_one(CutRequest {
        input: &input,
        start: &start,
        end: Some(&end),
        duration: None,
        output: None,
        settings: CutSettings {
            mode: if mode == 0 {
                CutMode::Fast
            } else {
                CutMode::Precise
            },
            crf: 20,
            preset: Preset::Medium,
        },
    })?;
    println!("Generado: {}", result.display());
    Ok(())
}

fn interactive_multicut() -> AppResult<()> {
    let Some(input) = choose_input()? else {
        return Ok(());
    };
    let ranges = Input::<String>::new()
        .with_prompt("Rangos INICIO..FIN separados por coma")
        .interact_text()
        .map_err(anyhow::Error::from)?
        .split(',')
        .map(|range| range.trim().to_owned())
        .filter(|range| !range.is_empty())
        .collect::<Vec<_>>();
    let mode = Select::with_theme(&ColorfulTheme::default())
        .with_prompt("Modo de corte")
        .items(&[
            "Rápido (copia, depende de keyframes)",
            "Preciso (recodifica)",
        ])
        .default(0)
        .interact_opt()
        .map_err(anyhow::Error::from)?;
    let Some(mode) = mode else {
        return Ok(());
    };
    let join = Confirm::new()
        .with_prompt("¿Unir los tramos en un solo archivo?")
        .default(false)
        .interact()
        .map_err(anyhow::Error::from)?;
    cut::multicut(MultiCutRequest {
        input: &input,
        range_specs: &ranges,
        join,
        output: None,
        settings: CutSettings {
            mode: if mode == 0 {
                CutMode::Fast
            } else {
                CutMode::Precise
            },
            crf: 20,
            preset: Preset::Medium,
        },
    })?;
    Ok(())
}

fn interactive_join() -> AppResult<()> {
    let files = media::list_input_videos()?;
    if files.len() < 2 {
        eprintln!("Selecciona al menos dos videos en input/ para unirlos.");
        return Ok(());
    }
    let labels = files
        .iter()
        .map(|path| {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        })
        .collect::<Vec<_>>();
    let selected = MultiSelect::with_theme(&ColorfulTheme::default())
        .with_prompt("Selecciona los videos que quieres unir")
        .items(&labels)
        .interact_opt()
        .map_err(anyhow::Error::from)?;
    let Some(selected) = selected else {
        return Ok(());
    };
    if selected.len() < 2 {
        return Err(AppError::Usage(
            "join requiere al menos dos videos seleccionados".to_owned(),
        ));
    }
    let mut remaining = selected
        .into_iter()
        .map(|index| files[index].clone())
        .collect::<Vec<_>>();
    let mut ordered = Vec::with_capacity(remaining.len());
    while !remaining.is_empty() {
        let remaining_labels = remaining
            .iter()
            .map(|path| {
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect::<Vec<_>>();
        let selection = Select::with_theme(&ColorfulTheme::default())
            .with_prompt("Elige el siguiente video del orden final")
            .items(&remaining_labels)
            .default(0)
            .interact_opt()
            .map_err(anyhow::Error::from)?;
        let Some(selection) = selection else {
            return Ok(());
        };
        ordered.push(remaining.remove(selection));
    }
    let mode = Select::with_theme(&ColorfulTheme::default())
        .with_prompt("Estrategia de unión")
        .items(&[
            "Automática (copia si coincide; si no, normaliza)",
            "Forzar copia directa",
            "Forzar recodificación normalizada",
        ])
        .default(0)
        .interact_opt()
        .map_err(anyhow::Error::from)?;
    let Some(mode) = mode else {
        return Ok(());
    };
    join::join(JoinRequest {
        inputs: &ordered,
        output: None,
        mode: match mode {
            1 => JoinMode::Copy,
            2 => JoinMode::Normalize,
            _ => JoinMode::Auto,
        },
        width: None,
        height: None,
        fps: None,
        yes: false,
        settings: CutSettings {
            mode: CutMode::Precise,
            crf: 20,
            preset: Preset::Medium,
        },
    })?;
    Ok(())
}

fn doctor() -> AppResult<()> {
    let progress = if io::stderr().is_terminal() {
        ProgressBar::new_spinner()
    } else {
        ProgressBar::with_draw_target(None, ProgressDrawTarget::hidden())
    };
    progress.set_message("Comprobando FFmpeg y ffprobe");
    progress.enable_steady_tick(Duration::from_millis(100));

    let mut missing = Vec::new();
    for tool in ["ffmpeg", "ffprobe"] {
        let Some(path) = media::resolve_tool(tool) else {
            missing.push(format!(
                "{tool} (junto al ejecutable o en {})",
                media::FFMPEG_DIR_ENV
            ));
            continue;
        };
        match Command::new(&path).arg("-version").output() {
            Ok(output) if output.status.success() => {
                let version = String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .next()
                    .unwrap_or("versión desconocida")
                    .to_owned();
                println!("{tool}: {version}");
            }
            Ok(_) => missing.push(format!("{tool} ({})", path.display())),
            Err(error) => missing.push(format!("{tool} ({}: {error})", path.display())),
        }
    }
    progress.finish_and_clear();

    if missing.is_empty() {
        Ok(())
    } else {
        Err(AppError::MissingTools(missing))
    }
}

#[cfg(test)]
mod tests {
    use super::{APP_NAME, Cli, Commands};
    use clap::Parser;

    #[test]
    fn doctor_is_a_non_interactive_command() {
        let cli = Cli::try_parse_from([APP_NAME, "doctor"]).expect("doctor should parse");
        assert!(matches!(cli.command, Some(Commands::Doctor)));
    }

    #[test]
    fn help_is_available_without_a_menu() {
        assert!(Cli::try_parse_from([APP_NAME, "--help"]).is_err());
    }
}
