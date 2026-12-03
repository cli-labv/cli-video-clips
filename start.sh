#!/usr/bin/env bash
set -Eeuo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
APP_NAME="$(sed -n 's/^name = "\(.*\)"$/\1/p' "$ROOT/Cargo.toml" | head -n 1)"
source "$ROOT/config/versions.env"
EXPECTED_SHA="$(tr -d '[:space:]' < "$ROOT/config/ffmpeg.sha256")"
IMAGE_TAG="$APP_NAME:local"
MODE="${MODE:-auto}"
REBUILD=0
OFFLINE=0
INSTALL_TOOLCHAIN=0
declare -a APP_ARGS=()
ORIGINAL_ARGS=$#
PHASE=0
PHASES=5

usage() {
    printf 'Uso: %s [--mode auto|local|docker] [--rebuild] [--offline] [--install-toolchain] [--] [argumentos de la app]\n' "${0##*/}"
}

rustup_outside_project() {
    (cd / && rustup "$@")
}

while (($#)); do
    case "$1" in
        --mode)
            (($# >= 2)) || { usage >&2; exit 2; }
            MODE="$2"
            shift 2
            ;;
        --mode=*) MODE="${1#*=}"; shift ;;
        --rebuild) REBUILD=1; shift ;;
        --offline) OFFLINE=1; shift ;;
        --install-toolchain) INSTALL_TOOLCHAIN=1; shift ;;
        --help) usage; exit 0 ;;
        --)
            shift
            APP_ARGS+=("$@")
            break
            ;;
        *) APP_ARGS+=("$1"); shift ;;
    esac
done

if ((ORIGINAL_ARGS == 0)) && [[ -t 0 && "$MODE" == auto ]]; then
    printf 'Selecciona el modo de compilación:\n' >&2
    select choice in 'Auto (Docker si está disponible)' 'Docker' 'Local'; do
        case "$choice" in
            'Auto (Docker si está disponible)') MODE=auto; break ;;
            Docker) MODE=docker; break ;;
            Local) MODE=local; break ;;
            *) printf 'Selecciona una de las opciones listadas.\n' >&2 ;;
        esac
    done
fi

case "$MODE" in
    auto|local|docker) ;;
    *) printf 'Modo no válido: %s\n' "$MODE" >&2; usage >&2; exit 2 ;;
esac

for directory in .local input output dist .local/cargo .local/target .local/rustup .local/downloads .local/ffmpeg .local/ffmpeg.stage .local/logs; do
    if [[ -L "$ROOT/$directory" ]]; then
        printf 'Error: %s/ no puede ser un enlace simbólico.\n' "$directory" >&2
        exit 3
    fi
done
mkdir -p "$ROOT/.local/logs" "$ROOT/input" "$ROOT/output"

phase() {
    local label="$1"
    shift
    local log="$ROOT/.local/logs/phase-$((PHASE + 1)).log"
    local pid status
    local -a frames=('⠋' '⠙' '⠹' '⠸' '⠼' '⠴' '⠦' '⠧' '⠇' '⠏')
    PHASE=$((PHASE + 1))
    "$@" >"$log" 2>&1 &
    pid=$!
    if [[ -t 2 && -z "${NO_COLOR:-}" ]]; then
        local frame=0
        while kill -0 "$pid" 2>/dev/null; do
            printf '\r[%s/%s] %s %s' "$PHASE" "$PHASES" "${frames[$frame]}" "$label" >&2
            frame=$(((frame + 1) % ${#frames[@]}))
            sleep 0.1
        done
    else
        printf '[%s/%s] %s\n' "$PHASE" "$PHASES" "$label" >&2
    fi
    if wait "$pid"; then
        if [[ -t 2 && -z "${NO_COLOR:-}" ]]; then
            printf '\r[%s/%s] listo: %s\033[K\n' "$PHASE" "$PHASES" "$label" >&2
        fi
    else
        status=$?
        printf '\nFallo: %s (últimas líneas del registro):\n' "$label" >&2
        tail -n 40 "$log" >&2 || true
        return "$status"
    fi
}

fail() {
    printf 'Error: %s\n' "$1" >&2
    exit "${2:-1}"
}

package_local() {
    mkdir -p "$ROOT/dist"
    install -m 755 "$BINARY" "$ROOT/dist/$APP_NAME"
    install -m 755 "$FFMPEG_DIR/ffmpeg" "$ROOT/dist/ffmpeg"
    install -m 755 "$FFMPEG_DIR/ffprobe" "$ROOT/dist/ffprobe"
    install -m 644 "$FFMPEG_DIR/GPLv3.txt" "$ROOT/dist/FFMPEG-LICENSE.txt"
    install -m 644 "$ROOT/config/FFMPEG-BUILD-INFO.md" "$ROOT/dist/FFMPEG-BUILD-INFO.md"
    cp "$ROOT/README.md" "$ROOT/README.en.md" "$ROOT/dist/"
    (cd "$ROOT/dist" && sha256sum "$APP_NAME" ffmpeg ffprobe FFMPEG-LICENSE.txt FFMPEG-BUILD-INFO.md README.md README.en.md > SHA256SUMS)
}

if [[ "$MODE" == auto ]]; then
    if command -v docker >/dev/null 2>&1 && docker info --format '{{.ServerVersion}}' >/dev/null 2>&1; then
        MODE=docker
    else
        MODE=local
    fi
fi

[[ "$(uname -s)" == Linux && "$(uname -m)" == x86_64 ]] || fail 'el paquete objetivo requiere Linux x86_64' 3

if [[ "$MODE" == docker ]]; then
    PHASES=3
    ((OFFLINE == 0)) || fail '--offline solo está disponible en modo local' 2
    command -v docker >/dev/null 2>&1 || fail 'Docker no está instalado; usa --mode local si tienes Rust y el target musl' 3
    docker info --format '{{.ServerVersion}}' >/dev/null 2>&1 || fail 'el daemon Docker no está disponible; no se usa sudo' 3
    BUILD_KEY="$(
        cd "$ROOT"
        shopt -s globstar nullglob
        build_inputs=(Dockerfile Cargo.toml Cargo.lock rust-toolchain.toml config/* src/**/*.rs)
        sha256sum "${build_inputs[@]}" | sha256sum | cut -c1-16
    )"
    EXISTING_KEY="$(docker image inspect --format='{{index .Config.Labels "dev.junie.build-key"}}' "$IMAGE_TAG" 2>/dev/null || true)"
    if ((REBUILD == 1)) || [[ "$EXISTING_KEY" != "$BUILD_KEY" ]]; then
        phase 'Construyendo imagen Docker fijada' docker build --platform linux/amd64 \
            --build-arg "APP_NAME=$APP_NAME" \
            --build-arg "RUST_IMAGE=$RUST_IMAGE" \
            --build-arg "FFMPEG_URL=$FFMPEG_URL" \
            --build-arg "FFMPEG_VERSION=$FFMPEG_VERSION" \
            --build-arg "BUILD_KEY=$BUILD_KEY" \
            --label "dev.junie.build-key=$BUILD_KEY" \
            --tag "$IMAGE_TAG" "$ROOT"
    else
        printf '[1/%s] Imagen Docker reutilizada (%s)\n' "$PHASES" "$BUILD_KEY" >&2
        PHASE=1
    fi

    PHASES=3
    CONTAINER_NAME="${APP_NAME}-export-$$"
    trap 'docker rm -f "$CONTAINER_NAME" >/dev/null 2>&1 || true' EXIT
    phase 'Exportando el paquete Docker a dist/' docker create --name "$CONTAINER_NAME" "$IMAGE_TAG"
    mkdir -p "$ROOT/dist"
    docker cp "$CONTAINER_NAME:/app/cli" "$ROOT/dist/$APP_NAME"
    docker cp "$CONTAINER_NAME:/app/ffmpeg" "$ROOT/dist/ffmpeg"
    docker cp "$CONTAINER_NAME:/app/ffprobe" "$ROOT/dist/ffprobe"
    docker cp "$CONTAINER_NAME:/app/FFMPEG-LICENSE.txt" "$ROOT/dist/FFMPEG-LICENSE.txt"
    docker cp "$CONTAINER_NAME:/app/FFMPEG-BUILD-INFO.md" "$ROOT/dist/FFMPEG-BUILD-INFO.md"
    docker rm "$CONTAINER_NAME" >/dev/null
    trap - EXIT
    cp "$ROOT/README.md" "$ROOT/README.en.md" "$ROOT/dist/"
    chmod 755 "$ROOT/dist/$APP_NAME" "$ROOT/dist/ffmpeg" "$ROOT/dist/ffprobe"
    (cd "$ROOT/dist" && sha256sum "$APP_NAME" ffmpeg ffprobe FFMPEG-LICENSE.txt FFMPEG-BUILD-INFO.md README.md README.en.md > SHA256SUMS)
    PHASE=2
    PHASES=3
    phase 'Verificando imagen lista para ejecutar' docker image inspect "$IMAGE_TAG" >/dev/null
    PHASE=3
    DOCKER_ARGS=(run --rm --read-only --tmpfs /tmp:rw,noexec,nosuid,size=256m \
        --cap-drop=ALL --security-opt no-new-privileges --network none \
        --user "$(id -u):$(id -g)" \
        --volume "$ROOT/input:/data/input:ro" --volume "$ROOT/output:/data/output:rw" \
        --workdir /data)
    if [[ -t 0 && -t 1 ]]; then
        DOCKER_ARGS+=(--interactive --tty)
    fi
    exec docker "${DOCKER_ARGS[@]}" "$IMAGE_TAG" "${APP_ARGS[@]}"
fi

for tool in rustup sha256sum tar xz file ldd; do
    command -v "$tool" >/dev/null 2>&1 || fail "falta la herramienta requerida: $tool" 3
done
if ! command -v curl >/dev/null 2>&1 && ! command -v wget >/dev/null 2>&1; then
    fail 'se necesita curl o wget para la primera descarga' 3
fi
command -v cargo >/dev/null 2>&1 && command -v rustc >/dev/null 2>&1 || fail 'se necesita Rust/Cargo preinstalado; no se instala globalmente' 3

TOOLCHAINS="$(rustup_outside_project toolchain list 2>/dev/null || true)"
TOOLCHAIN=''
if [[ -d "$ROOT/.local/rustup" ]]; then
    LOCAL_TOOLCHAINS="$(RUSTUP_HOME="$ROOT/.local/rustup" CARGO_HOME="$ROOT/.local/cargo" rustup_outside_project toolchain list 2>/dev/null || true)"
    if [[ "$LOCAL_TOOLCHAINS" == *"$RUST_VERSION"* ]]; then
        export RUSTUP_HOME="$ROOT/.local/rustup"
        export CARGO_HOME="$ROOT/.local/cargo"
        TOOLCHAIN="$RUST_VERSION"
    fi
fi
if [[ -z "$TOOLCHAIN" && "$TOOLCHAINS" == *"$RUST_VERSION"* ]]; then
    TOOLCHAIN="$RUST_VERSION"
elif [[ -z "$TOOLCHAIN" && "$TOOLCHAINS" == *stable* && "$(rustc +stable --version 2>/dev/null || true)" == "rustc $RUST_VERSION "* ]]; then
    TOOLCHAIN=stable
fi

if [[ -z "$TOOLCHAIN" || "$(rustup_outside_project target list --installed --toolchain "$TOOLCHAIN" 2>/dev/null || true)" != *x86_64-unknown-linux-musl* ]]; then
    ((INSTALL_TOOLCHAIN == 1)) || fail "falta Rust $RUST_VERSION con x86_64-unknown-linux-musl; revisa --install-toolchain para instalarlo dentro de .local/"
    [[ -t 0 ]] || fail '--install-toolchain requiere confirmación interactiva y una terminal' 2
    printf 'Se descargará Rust %s y el target musl dentro de %s/.local/. ¿Continuar? [y/N] ' "$RUST_VERSION" "$ROOT" >&2
    read -r confirmation
    [[ "$confirmation" == [yY] || "$confirmation" == [yY][eE][sS] ]] || fail 'instalación cancelada' 130
    export RUSTUP_HOME="$ROOT/.local/rustup"
    export CARGO_HOME="$ROOT/.local/cargo"
    mkdir -p "$RUSTUP_HOME" "$CARGO_HOME"
    phase 'Instalando toolchain local solicitada' rustup_outside_project toolchain install "$RUST_VERSION" --profile minimal --target x86_64-unknown-linux-musl
    TOOLCHAIN="$RUST_VERSION"
fi

export RUSTUP_TOOLCHAIN="$TOOLCHAIN"
export CARGO_HOME="$ROOT/.local/cargo"
export CARGO_TARGET_DIR="$ROOT/.local/target"
mkdir -p "$CARGO_HOME" "$CARGO_TARGET_DIR"

ARCHIVE="$ROOT/.local/downloads/ffmpeg-${FFMPEG_VERSION}-amd64-static.tar.xz"
if [[ ! -f "$ARCHIVE" ]]; then
    mkdir -p "${ARCHIVE%/*}"
    rm -f "$ARCHIVE.part"
    if command -v curl >/dev/null 2>&1; then
        phase "Descargando FFmpeg estático $FFMPEG_VERSION" curl --fail --location --retry 2 --silent --show-error --output "$ARCHIVE.part" "$FFMPEG_URL"
    else
        phase "Descargando FFmpeg estático $FFMPEG_VERSION" wget --quiet --output-document "$ARCHIVE.part" "$FFMPEG_URL"
    fi
    mv "$ARCHIVE.part" "$ARCHIVE"
fi
printf '%s  %s\n' "$EXPECTED_SHA" "$ARCHIVE" | sha256sum --check --status || fail 'el SHA-256 de FFmpeg no coincide; archivo rechazado' 3

FFMPEG_DIR="$ROOT/.local/ffmpeg"
if [[ ! -x "$FFMPEG_DIR/ffmpeg" || ! -x "$FFMPEG_DIR/ffprobe" || ! -f "$FFMPEG_DIR/GPLv3.txt" ]]; then
    rm -rf "$ROOT/.local/ffmpeg.stage"
    mkdir -p "$ROOT/.local/ffmpeg.stage"
    phase 'Extrayendo FFmpeg y sus licencias' tar -xJf "$ARCHIVE" --strip-components=1 -C "$ROOT/.local/ffmpeg.stage" \
        "ffmpeg-${FFMPEG_VERSION}-amd64-static/ffmpeg" \
        "ffmpeg-${FFMPEG_VERSION}-amd64-static/ffprobe" \
        "ffmpeg-${FFMPEG_VERSION}-amd64-static/GPLv3.txt"
    chmod 755 "$ROOT/.local/ffmpeg.stage/ffmpeg" "$ROOT/.local/ffmpeg.stage/ffprobe"
    rm -rf "$FFMPEG_DIR"
    mv "$ROOT/.local/ffmpeg.stage" "$FFMPEG_DIR"
fi

if [[ ! -f "$ARCHIVE" ]]; then
    fail 'no se encontró el archivo FFmpeg preparado' 3
fi
export CARGO_HOME CARGO_TARGET_DIR RUSTUP_TOOLCHAIN
CARGO_BUILD=(cargo build --locked --release --target x86_64-unknown-linux-musl --bin "$APP_NAME")
if ((OFFLINE == 1)); then
    CARGO_BUILD+=(--offline)
fi
phase "Compilando $APP_NAME con Rust $RUST_VERSION" "${CARGO_BUILD[@]}"

BINARY="$CARGO_TARGET_DIR/x86_64-unknown-linux-musl/release/$APP_NAME"
[[ -x "$BINARY" ]] || fail 'Cargo no produjo el binario esperado'
FILE_DESCRIPTION="$(file -b "$BINARY")"
[[ "$FILE_DESCRIPTION" == *'statically linked'* || "$FILE_DESCRIPTION" == *'static-pie linked'* ]] || fail "el binario Rust no es estático: $FILE_DESCRIPTION" 3
LDD_DESCRIPTION="$(ldd "$BINARY" 2>&1 || true)"
[[ "$LDD_DESCRIPTION" == *'not a dynamic executable'* || "$LDD_DESCRIPTION" == *'statically linked'* ]] || fail "ldd detectó dependencias dinámicas: $LDD_DESCRIPTION" 3

phase 'Empaquetando y creando SHA256SUMS' package_local

cd "$ROOT"
exec "$ROOT/dist/$APP_NAME" "${APP_ARGS[@]}"