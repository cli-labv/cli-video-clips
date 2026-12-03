#!/usr/bin/env bash
set -Eeuo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
APP_NAME="$(sed -n 's/^name = "\(.*\)"$/\1/p' "$ROOT/Cargo.toml" | head -n 1)"
DRY_RUN=0
YES=0
OUTPUTS=0
BUILD=0
CACHE=0
DOCKER=0
ALL=0

usage() {
    printf 'Uso: %s [--outputs] [--build] [--cache] [--docker] [--all] [--dry-run] [--yes]\n' "${0##*/}"
}

while (($#)); do
    case "$1" in
        --outputs) OUTPUTS=1 ;;
        --build) BUILD=1 ;;
        --cache) CACHE=1 ;;
        --docker) DOCKER=1 ;;
        --all) ALL=1 ;;
        --dry-run) DRY_RUN=1 ;;
        --yes) YES=1 ;;
        --help) usage; exit 0 ;;
        *) printf 'Opción desconocida: %s\n' "$1" >&2; usage >&2; exit 2 ;;
    esac
    shift
done

if ((OUTPUTS == 0 && BUILD == 0 && CACHE == 0 && DOCKER == 0 && ALL == 0)); then
    OUTPUTS=1
fi
if ((ALL == 1)); then
    OUTPUTS=1
    BUILD=1
    CACHE=1
    DOCKER=1
fi

if ((DRY_RUN == 0 && YES == 0)); then
    [[ -t 0 ]] || { printf 'La limpieza requiere --yes sin terminal interactiva.\n' >&2; exit 2; }
    printf 'Se eliminarán los artefactos seleccionados; input/ y sus originales se conservarán. ¿Continuar? [y/N] ' >&2
    read -r confirmation
    [[ "$confirmation" == [yY] || "$confirmation" == [yY][eE][sS] ]] || exit 0
fi

remove_path() {
    local path="$1"
    [[ -e "$path" || -L "$path" ]] || return 0
    if ((DRY_RUN == 1)); then
        printf 'Se eliminaría: %s\n' "$path"
    else
        rm -rf -- "$path"
        printf 'Eliminado: %s\n' "$path"
    fi
}

if ((OUTPUTS == 1)); then
    shopt -s dotglob nullglob
    OUTPUT_ITEMS=("$ROOT/output/"*)
    for path in "${OUTPUT_ITEMS[@]}"; do
        remove_path "$path"
    done
fi
if ((BUILD == 1)); then
    remove_path "$ROOT/.local/target"
    remove_path "$ROOT/dist"
fi
if ((CACHE == 1)); then
    remove_path "$ROOT/.local/cargo"
    remove_path "$ROOT/.local/rustup"
    remove_path "$ROOT/.local/downloads"
    remove_path "$ROOT/.local/ffmpeg"
    remove_path "$ROOT/.local/ffmpeg.stage"
    remove_path "$ROOT/.local/logs"
    remove_path "$ROOT/.local/test-runs"
fi
if ((DOCKER == 1)); then
    if command -v docker >/dev/null 2>&1 && docker image inspect "$APP_NAME:local" >/dev/null 2>&1; then
        if ((DRY_RUN == 1)); then
            printf 'Se eliminaría la imagen Docker: %s:local\n' "$APP_NAME"
        else
            docker image rm "$APP_NAME:local"
        fi
    fi
fi