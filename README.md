# 🎬 CLI Video Clips

CLI autónoma en Rust para cortes rápidos o precisos y multitramos, con `ffmpeg` y `ffprobe` portátiles.

## 🚀 Inicio

```bash
./start.sh --mode local doctor
```

`start.sh` ofrece los modos `local`, `docker` y `auto`; sin argumentos en una terminal muestra un selector. El primer build puede descargar FFmpeg y dependencias Rust. La descarga de FFmpeg se verifica con SHA-256 antes de extraerla. Para ejecutar la aplicación ya empaquetada: `./dist/cli-video-clips doctor`.

## 🔒 Aislamiento

La caché de Cargo, las descargas, FFmpeg y el target de compilación quedan en `.local/`; `dist/` contiene el ejecutable estático, FFmpeg, ffprobe, licencias, documentación y `SHA256SUMS`. El modo local requiere Linux x86_64 y Rust 1.93.1 con el target musl; no instala herramientas sin consentimiento. Docker usa una imagen Rust fijada por versión y digest y ejecuta el paquete sin red.

## 📚 Repositorio

Se versionan los fuentes, pruebas, documentación, configuración y `Cargo.lock`. Cargo descarga las dependencias al compilar; no se incluyen bibliotecas descargadas ni binarios generados. `.local/`, `target/`, `dist/` y los medios de `input/` y `output/` están excluidos por `.gitignore`.

## 🧰 Comandos disponibles

- `doctor`: comprueba los binarios multimedia empaquetados; devuelve `3` si faltan o fallan.
- `cut <video>`: corta con `--start` y `--end` o `--duration`; el modo `fast` copia streams y avisa sobre keyframes, `precise` recodifica con `libx264`.
- `multicut <video>`: acepta `--range INICIO..FIN` repetidos; `--join` concatena los tramos procesados.
- `join <video> <video>...`: compara streams y elige copia directa o normalización.
- Sin subcomando: abre el menú interactivo cuando la entrada es una terminal; sin TTY devuelve `2`.
- `--help` y `--version`: ayuda y versión de CLI.

## ✂️ Ejemplos

```bash
./dist/cli-video-clips cut "clip de prueba.mp4" --start 00:00:10 --end 00:00:20 --mode precise
./dist/cli-video-clips cut "clip de prueba.mp4" --start 10 --duration 5 --mode fast
./dist/cli-video-clips multicut "clip de prueba.mp4" --range 00:00:10..00:00:15 --range 00:00:30..00:00:40 --mode precise --join --output resumen.mp4
./dist/cli-video-clips join "parte 1.mp4" "parte 2.mp4" --mode auto --yes --output unido.mp4
./dist/cli-video-clips join "parte 1.mp4" "parte 2.mp4" --mode normalize --width 1920 --height 1080 --fps 24 --yes
```

Los videos se toman del primer nivel de `input/` (también se acepta `input/<archivo>`). `fast` conserva los streams y puede empezar en un keyframe anterior; `precise` usa CRF `18`–`23` (predeterminado `20`) y presets x264, con MP4 predeterminado. `--output` es solo un nombre de archivo, nunca una ruta. Las salidas se escriben primero como temporales en `output/`, se verifican y publican sin sobrescribir; los nombres repetidos reciben un sufijo.

`join --mode auto` usa copia directa solo cuando coinciden códecs, perfiles, dimensiones, pixel format, fps, time base y streams de audio; muestra las diferencias antes de pedir confirmación. Si no coinciden, normaliza resolución, fps, video y audio, y crea silencio para las entradas sin pista de audio. `--width`, `--height` y `--fps` permiten fijar el objetivo; sin ellos toma las propiedades del primer video. Usa `--yes` para confirmar sin TTY; `--mode copy` falla con código `2` si detecta incompatibilidades. La salida predeterminada es `union_<timestamp>.<ext>` y todas las salidas conservan la protección contra sobrescritura.

La recodificación normalizada conserva solo la primera pista de video y audio; las pistas adicionales, subtítulos y adjuntos se omiten y se advierte antes de confirmar.

## 📦 Dependencias directas

| Crate | Uso | Documentación |
|---|---|---|
| `anyhow` | Contexto de errores | [crates.io](https://crates.io/crates/anyhow) · [docs.rs](https://docs.rs/anyhow) |
| `clap` | CLI tipada y ayuda | [crates.io](https://crates.io/crates/clap) · [docs.rs](https://docs.rs/clap) |
| `dialoguer` | Menú interactivo | [crates.io](https://crates.io/crates/dialoguer) · [docs.rs](https://docs.rs/dialoguer) |
| `indicatif` | Spinner compatible con TTY/no-TTY | [crates.io](https://crates.io/crates/indicatif) · [docs.rs](https://docs.rs/indicatif) |
| `serde_json` | Metadatos de `ffprobe` | [crates.io](https://crates.io/crates/serde_json) · [docs.rs](https://docs.rs/serde_json) |
| `ctrlc` | Cancelación de procesos FFmpeg | [crates.io](https://crates.io/crates/ctrlc) · [docs.rs](https://docs.rs/ctrlc) |
| `tempfile` | Temporales de salida y lista concat | [crates.io](https://crates.io/crates/tempfile) · [docs.rs](https://docs.rs/tempfile) |

`config/FFMPEG-BUILD-INFO.md` documenta el build real: GPLv3-or-later, `libx264`/`libx265`, WebP, Opus y los filtros disponibles. `drawtext` y `ffplay` no están incluidos. El archivo del proveedor trae el texto GPLv3, pero no el código fuente correspondiente; antes de redistribuir `dist/`, verifica y cumple las obligaciones de fuentes y avisos según la [guía legal de FFmpeg](https://ffmpeg.org/legal.html).

## 🧹 Limpieza

`./clean.sh` elimina solo el contenido de `output/`. Usa `--build`, `--cache`, `--docker` o `--all` para artefactos adicionales; `--dry-run` previsualiza y `--yes` confirma sin interacción. `input/` nunca se elimina.

Las pruebas de integración generan medios efímeros bajo `.local/test-runs/`; si faltan los binarios empaquetados de FFmpeg, los casos multimedia informan que se omitieron. Se cubren cortes precisos/rápidos, colisiones, fallos parciales, cancelación, unión compatible y normalización de streams incompatibles. Los errores de uso/rangos devuelven `2`, la falta de FFmpeg/ffprobe `3`, y Ctrl+C durante el procesamiento `130`.

`README.en.md` contiene la misma guía en inglés.