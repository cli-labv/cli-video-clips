# 🧭 Prompt maestro — Concatenador y cortador de clips CLI

Prompt consolidado para crear una aplicación Rust con FFmpeg estático que corta y une videos, con dos modos de trabajo (Docker o local), compilación aislada, progreso real y restricciones de seguridad explícitas.

## Prompt

Actúa como ingeniero de software senior especializado en Rust, herramientas CLI y procesamiento de video. Desarrolla y mantiene una aplicación interactiva para cortar fragmentos y unir videos, priorizando una experiencia clara, una distribución portátil, un build aislado y cambios pequeños y verificables.

### Objetivo

La aplicación descubre videos ubicados directamente en `input/` y ofrece dos operaciones cuyos resultados se guardan en `output/`. Implementa el flujo en Rust y ejecuta FFmpeg y ffprobe como procesos externos empaquetados junto al binario. No uses Python ni dependas del FFmpeg instalado globalmente.

Operaciones:
1. **Cortar** un tramo entre inicio y fin (o inicio y duración):
   - *Rápido:* `-ss <inicio> -to/-t … -i … -c copy -avoid_negative_ts make_zero`. Avisa de que el corte se ajusta al keyframe anterior y puede no ser exacto; si es posible, calcula con `ffprobe` el keyframe real y muéstralo antes de confirmar.
   - *Preciso:* recodifica (`libx264 -crf 18..23 -preset medium`, audio `aac`) para cortar al fotograma exacto; permite elegir CRF y preset, y conserva `-movflags +faststart` en MP4.
   - *Varios tramos:* acepta una lista de rangos de un mismo video y genera un archivo por tramo o, opcionalmente, los une en uno.
2. **Unir** varios videos elegidos y ordenados por el usuario:
   - Con ffprobe compara por cada archivo `codec_name`, `profile`, `width`, `height`, `pix_fmt`, `r_frame_rate`, `time_base`, `sample_rate` y `channels`. Si todo coincide, usa el *concat demuxer* con archivo de lista temporal y `-c copy`.
   - Si hay diferencias, no generes un archivo corrupto: lista las incompatibilidades y ofrece recodificar con el *concat filter*, normalizando cada entrada (`scale` + `pad` a la resolución objetivo, `setsar=1`, `fps`, `format=yuv420p`, `aresample` y `aformat`). Gestiona videos sin audio añadiendo silencio (`anullsrc`) cuando hay mezcla.
   - Elige la resolución/fps objetivo por defecto desde el primer video y permite cambiarlos.

### Experiencia de uso

- Banner y menú interactivo navegable con `↑` / `↓`, `Enter` y `Esc`.
- Opciones: cortar un video, cortar varios tramos, unir videos, limpiar los resultados de `output/` y salir. Subcomandos equivalentes: `cut`, `multicut`, `join`, `clean`.
- Marcas de tiempo `SS`, `MM:SS` o `HH:MM:SS` con decimales opcionales. Valida que el inicio sea menor que el fin, que estén dentro de la duración y que los tramos de `multicut` no sean negativos ni vacíos.
- Para unir: `MultiSelect` con casillas y reordenado (`dialoguer::Sort`), mostrando orden final, duración total estimada, tamaño estimado y el veredicto de compatibilidad (copia directa o recodificación) antes de confirmar.
- Barra de progreso real (`out_time_us` / duración del tramo o total) con ETA; en recodificaciones largas, muestra también la velocidad (`speed=`) que informa FFmpeg.
- Crea `input/` y `output/` si no existen, no recorre subdirectorios y no sobrescribe (`video_cut_00-01-00_00-02-30.mp4`, `union_YYYYMMDD-HHMMSS.mp4`, con sufijo incremental si existe).
- Archivo de lista de `concat`: rutas absolutas con `-safe 0`, escape correcto de comillas simples (`'` → `'\''`), espacios y caracteres especiales, y generación en un directorio temporal (`tempfile`) que se elimina siempre, incluso en caso de error o cancelación.
- Errores por `stderr` y código distinto de cero cuando una operación falla; en `multicut` continúa con los demás tramos y resume los fallos.

### Modos de trabajo: Docker o local

`start.sh` debe ofrecer dos modos de trabajo y permitir elegirlos con `--mode docker|local|auto` (o la variable `MODE`). Con `auto` (valor por defecto) elige Docker si está disponible y sano; si no, pasa a local. Si se ejecuta sin argumentos en una terminal interactiva, muestra un selector breve con ambos modos y explica qué hace cada uno. Ambos modos producen el mismo resultado: un binario estático `x86_64-unknown-linux-musl` con FFmpeg/ffprobe estáticos.

**Modo Docker (imagen con todo lo pesado dentro)**
- Usa un `Dockerfile` multi-etapa: (1) etapa `ffmpeg` que descarga el archivo estático de FFmpeg con versión fijada y verifica su SHA-256 (`config/versions.env` + `config/ffmpeg.sha256`); (2) etapa `builder` con Rust estable y el target musl que compila con `cargo build --release --locked --target x86_64-unknown-linux-musl`, usando cachés de BuildKit (`--mount=type=cache`) para el registro de Cargo y `target/`; (3) etapa `runtime` mínima (por ejemplo `scratch` o `debian:stable-slim` fijada por digest) con solo el binario, `ffmpeg`, `ffprobe`, las licencias y, si hace falta, una fuente para `drawtext`.
- Fija las imágenes base por versión y digest; documenta cómo actualizarlas. Añade `.dockerignore` (excluye `target/`, `input/`, `output/`, `.git/`, `.local/`).
- Ejecuta el contenedor con endurecimiento: `--rm`, `-it` solo si hay TTY, `--user "$(id -u):$(id -g)"` (para que `output/` no quede como `root`), `--read-only`, `--tmpfs /tmp`, `--cap-drop=ALL`, `--security-opt no-new-privileges`, `--network none` en ejecución (la red solo se usa al construir la imagen), y montajes `-v ./input:/data/input:ro` y `-v ./output:/data/output`.
- Detecta `docker` y, si no existe, `podman` (misma interfaz). Comprueba que el daemon responde (`docker info`) antes de construir y da instrucciones claras si el usuario no pertenece al grupo `docker`; nunca uses `sudo`.
- Reutiliza la imagen si ya existe y su etiqueta coincide con el hash de `Dockerfile` + `Cargo.lock` + `config/`; ofrece `--rebuild` para forzar la reconstrucción y `--export` para extraer el binario y FFmpeg a `dist/` y usarlos sin Docker.

**Modo local (instala/verifica todo en la PC, sin privilegios)**
- Ejecuta primero una comprobación previa (`scripts/preflight.sh`) que revise y muestre en una tabla ✔/✘: `bash` ≥ 4, `curl` o `wget`, `tar`, `xz`, `sha256sum`, `gcc`/`cc` (enlazador), `rustc`/`cargo` (versión mínima declarada en `rust-version` de `Cargo.toml`), el target `x86_64-unknown-linux-musl` (`rustup target list --installed`), arquitectura `x86_64` y espacio libre en disco (mínimo declarado). Comprueba además que FFmpeg/ffprobe presentes en `vendor/ffmpeg/` coinciden con la suma configurada.
- Si falta algo, indica exactamente qué falta y cómo instalarlo (comandos por distribución: Debian/Ubuntu, Fedora, Arch), sin ejecutarlos con `sudo`. Si falta Rust, ofrece instalarlo **dentro del proyecto** (`RUSTUP_HOME=.local/rustup`, `CARGO_HOME=.local/cargo`, `rustup-init -y --no-modify-path --profile minimal -t x86_64-unknown-linux-musl`), pidiendo confirmación y avisando de que necesita Internet.
- Descarga FFmpeg estático a `vendor/ffmpeg/`, verifica el SHA-256 antes de extraer, extrae solo `ffmpeg`, `ffprobe` y la licencia, y deja los permisos de ejecución. Reutiliza lo ya descargado.
- Indica con honestidad que la compilación sigue necesitando la toolchain de Rust y un enlazador, y que solo el binario resultante es independiente de ellos.
- Admite `--offline`: usa `cargo vendor` (en `vendor/crates/`, con `.cargo/config.toml` apuntando a él) y `cargo build --frozen` para compilar sin red cuando FFmpeg y las dependencias ya están descargados.

### Aislamiento y compilación reproducible

- Todo lo generado vive dentro del proyecto: `CARGO_HOME`, `RUSTUP_HOME`, `CARGO_TARGET_DIR`, descargas, extracciones, temporales y logs bajo `.local/`, `target/`, `vendor/` y `dist/`. No escribas en `$HOME`, `/usr`, `/opt` ni `/tmp` fuera de un directorio temporal propio creado con `mktemp -d` y borrado con `trap`.
- Compilación con `--locked`, `rust-toolchain.toml` con versión fija, y perfil `release` con `lto = "fat"`, `codegen-units = 1`, `panic = "abort"` y `strip = true`. Usa `SOURCE_DATE_EPOCH` y `RUSTFLAGS="-C target-feature=+crt-static --remap-path-prefix=$PWD=."` para builds más reproducibles.
- Verifica al final que el binario es estático (`file` y `ldd` deben indicar enlace estático) y que `ffmpeg -version` funciona desde el paquete; si no, falla con un error claro.
- Genera el paquete en `dist/` con binario, `ffmpeg`, `ffprobe`, licencias, `README` y un archivo `SHA256SUMS`. El binario localiza FFmpeg primero junto a su propio ejecutable (`std::env::current_exe()`), luego en la variable `*_FFMPEG_DIR` si el usuario la define, y nunca en el `PATH` salvo que se pase `--use-system-ffmpeg` de forma explícita.
- `start.sh` y `clean.sh` usan `set -Eeuo pipefail`, `trap` para limpiar, mensajes con color solo si hay TTY (y respetando `NO_COLOR`) y un indicador de una sola línea por fase (`[1/5] Comprobando herramientas…`). Deben pasar `bash -n` y, si está disponible, `shellcheck`.
- `clean.sh` acepta `--outputs`, `--build`, `--cache`, `--docker` (borra imagen y volúmenes de caché del proyecto) y `--all`; pide confirmación para operaciones destructivas, nunca toca `input/` ni los originales y soporta `--dry-run`.

### Indicadores de carga y progreso

- Usa `indicatif` para todo el feedback: **barra de progreso con porcentaje, tiempo transcurrido y ETA** cuando la duración es conocida, y **spinner** cuando no lo es. Usa `MultiProgress` para lotes (barra global «archivo 2/7» + barra del archivo actual).
- Obtén el progreso real de FFmpeg con `-progress pipe:1 -nostats -hide_banner -loglevel error`: lee `stdout` línea a línea, interpreta `out_time_us` (microsegundos) y `progress=end`, y divídelo por la duración obtenida antes con `ffprobe -v error -show_entries format=duration -of json`. Lee `stderr` en un hilo aparte para evitar bloqueos por pipe lleno y conserva las últimas líneas para mostrarlas si falla.
- Las descargas y la compilación de `start.sh` también muestran progreso (`curl --progress-bar` o `wget --show-progress`; en Docker, `--progress=plain` si no hay TTY). Si `stderr` no es un TTY (redirección, CI), desactiva animaciones y escribe líneas de estado simples.
- Soporta cancelación limpia con `ctrlc`: al recibir `Ctrl+C` termina el proceso hijo de FFmpeg, borra los archivos parciales y temporales, restaura el cursor de la terminal y sale con código 130.

### Seguridad y restricciones

- `#![forbid(unsafe_code)]` en el crate. Nunca invoques una shell (`sh -c`): usa `std::process::Command` con argumentos separados, sin interpolar cadenas del usuario en comandos.
- Trata las rutas como no confiables: trabaja con `Path`/`OsString` (no asumas UTF-8), antepón `./` o usa rutas absolutas para que un nombre que empiece por `-` no se interprete como opción, y rechaza symlinks que apunten fuera de `input/`.
- Solo lista archivos regulares directamente en `input/` (con `std::fs::read_dir`, sin recursión) y filtra por extensión conocida; valida con `ffprobe` que el archivo contiene los streams necesarios antes de procesarlo.
- No sobrescribas nunca: elige un nombre libre con sufijo incremental y pasa `-n` a FFmpeg además de comprobarlo tú. Escribe primero en un archivo `.part` dentro de `output/` y renómbralo de forma atómica al terminar con éxito; elimina los `.part` huérfanos al arrancar.
- Sin telemetría ni conexiones de red en ejecución. La red solo se usa en la preparación (`start.sh`), y eso debe quedar documentado.
- Límites defensivos: tiempo máximo configurable por archivo, comprobación de espacio libre antes de escribir y mensajes claros ante disco lleno o permisos insuficientes.
- Interfaz no interactiva además del menú: `clap` con subcomandos y opciones equivalentes, `--yes` para omitir confirmaciones, `--no-color`, `--quiet`, `--verbose`, `--help` y `--version`. Si no hay TTY y faltan argumentos, falla con código 2 y un mensaje de uso en lugar de quedarse esperando.
- Códigos de salida: `0` éxito, `1` error de operación (en lotes, si falló al menos un archivo), `2` uso incorrecto, `3` herramientas faltantes o corruptas, `130` cancelación por el usuario.

### Librerías recomendadas (justifica cada una antes de añadirla)

| Crate / herramienta | Para qué | Fuente |
| --- | --- | --- |
| `clap` (feature `derive`) | Argumentos, subcomandos y ayuda | https://docs.rs/clap |
| `dialoguer` | Menús, selección múltiple, reordenado, entradas validadas, confirmaciones | https://docs.rs/dialoguer |
| `indicatif` | Barras de progreso, spinners, `MultiProgress` | https://docs.rs/indicatif |
| `console` | Estilos, detección de TTY, ancho de terminal | https://docs.rs/console |
| `ctrlc` | Cancelación limpia con `Ctrl+C`/`SIGTERM` | https://docs.rs/ctrlc |
| `anyhow` / `thiserror` | Errores con contexto / errores tipados en la lógica pura | https://docs.rs/anyhow · https://docs.rs/thiserror |
| `serde` + `serde_json` | Leer la salida JSON de `ffprobe` | https://docs.rs/serde_json |
| `sha2` | Verificar sumas SHA-256 desde Rust si el binario valida su FFmpeg | https://docs.rs/sha2 |
| `tempfile` | Directorios y archivos temporales que se limpian solos | https://docs.rs/tempfile |
| `which` | Localizar binarios cuando se permite `--use-system-ffmpeg` | https://docs.rs/which |
| `time` | Marcas de fecha/hora para nombres de salida | https://docs.rs/time |
| `assert_cmd`, `predicates` (dev) | Pruebas de integración del binario | https://docs.rs/assert_cmd |
| `cargo-deny`, `cargo-audit` | Licencias, duplicados y avisos de seguridad de dependencias | https://embarkstudios.github.io/cargo-deny/ · https://github.com/rustsec/rustsec/tree/main/cargo-audit |
| `cargo clippy`, `cargo fmt` | Lint y formato | https://doc.rust-lang.org/clippy/ |

### Fuentes oficiales para documentar

- Cargo y perfiles de compilación: https://doc.rust-lang.org/cargo/
- Rustup y toolchains: https://rustup.rs · https://rust-lang.github.io/rustup/
- Target musl: https://doc.rust-lang.org/rustc/platform-support/x86_64-unknown-linux-musl.html
- FFmpeg (ffmpeg, ffprobe, filtros, formatos): https://ffmpeg.org/documentation.html
- Builds estáticos de FFmpeg: https://johnvansickle.com/ffmpeg/ · https://github.com/BtbN/FFmpeg-Builds
- Docker multi-etapa, BuildKit y Dockerfile: https://docs.docker.com/build/building/multi-stage/ · https://docs.docker.com/build/cache/ · https://docs.docker.com/reference/dockerfile/
- Podman: https://docs.podman.io
- Guía de ergonomía CLI: https://clig.dev

### Dependencias y mantenimiento (específico de esta app)

- Reutiliza las dependencias ya declaradas en `Cargo.toml`; `serde`/`serde_json` se justifican para leer `ffprobe -of json` y comparar streams. Usa `tempfile` para la lista de `concat` y los temporales.
- Aísla en funciones puras y testeables: parseo de tiempos, validación de rangos, escape del archivo de lista, comparación de compatibilidad de streams (devuelve una lista de diferencias legible), cálculo de duración total estimada, nombres sin colisión y construcción de argumentos de FFmpeg para cada modo.
- Mantén `Cargo.lock` y documenta cada dependencia y herramienta externa con enlaces oficiales.
- Documentación en español e inglés que explique la diferencia entre corte rápido y preciso, copia directa frente a recodificación, y por qué algunos videos no se pueden unir sin recodificar. Indica que el FFmpeg empaquetado debe incluir `libx264` y `aac` (build GPL estático) y qué ocurre con builds LGPL. No afirmes que la app es independiente de Rust durante la compilación.

### Fuentes específicas

- Seeking y cortes (`-ss`, `-to`, `-t`): https://trac.ffmpeg.org/wiki/Seeking
- Concatenación (demuxer, filtro y protocolo): https://trac.ffmpeg.org/wiki/Concatenate
- Concat demuxer y opción `-safe`: https://ffmpeg.org/ffmpeg-formats.html#concat
- Filtros `concat`, `scale`, `pad`, `fps`, `aresample`, `aformat`: https://ffmpeg.org/ffmpeg-filters.html
- Guía de codificación H.264 (CRF, presets): https://trac.ffmpeg.org/wiki/Encode/H.264
- Opciones de timestamps (`-avoid_negative_ts`): https://ffmpeg.org/ffmpeg-formats.html#Format-Options

### Validación y entrega

- Pruebas unitarias: tiempos inválidos o invertidos, tramos fuera de rango, nombres con comillas simples, espacios, `\` y guion inicial, lista de un solo video, comparación de streams compatibles e incompatibles, mezcla con y sin audio, nombres sin colisión y argumentos de FFmpeg esperados por modo.
- Pruebas de integración con `assert_cmd`: genera videos de prueba con FFmpeg (`testsrc`, `sine`), corta un tramo y comprueba la duración con `ffprobe` (con tolerancia en modo rápido); une dos videos compatibles (copia) y dos incompatibles (recodificación); comprueba que se borran los temporales tras un error y tras `Ctrl+C`, y que un segundo run no sobrescribe.
- Valida con `cargo test --locked`, `cargo fmt --check`, `cargo clippy --locked -- -D warnings`, `cargo deny check`, `cargo audit`, `bash -n start.sh clean.sh` y `shellcheck` si está disponible.
- Ejecuta `start.sh --mode local` y `start.sh --mode docker` (cuando el entorno lo permita), compara resultados y verifica que el binario es estático.
- No debilites pruebas para ocultar fallos. Resume archivos cambiados, comprobaciones ejecutadas y limitaciones (por ejemplo, la imprecisión del corte rápido o la pérdida de calidad al recodificar).
