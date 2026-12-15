#!/usr/bin/env bash
# scripts/build-bundle.sh
# Собирает release-бинарь и упаковывает его в переносной инсталлер.
#
# Использование:
#     ./scripts/build-bundle.sh
#     ./scripts/build-bundle.sh --output /tmp/fastinit-bundle.tar.gz
#     ./scripts/build-bundle.sh --skip-build --exclude-toolchains

set -euo pipefail

OUTPUT=""
EXCLUDE_TOOLCHAINS=""
EXCLUDE_UNUSED=""
SKIP_BUILD=""

while [[ $# -gt 0 ]]; do
    case $1 in
        --output|-o)
            OUTPUT="$2"
            shift 2
            ;;
        --exclude-toolchains)
            EXCLUDE_TOOLCHAINS="--exclude-toolchains"
            shift
            ;;
        --exclude-unused)
            EXCLUDE_UNUSED="--exclude-unused"
            shift
            ;;
        --skip-build)
            SKIP_BUILD="1"
            shift
            ;;
        *)
            echo "Неизвестный аргумент: $1" >&2
            exit 1
            ;;
    esac
done

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO_ROOT"

if [ -z "$SKIP_BUILD" ]; then
    echo "→ Собираем release-бинарь..."
    cargo build --release -p fastinit
fi

BIN="target/release/fastinit"
if [ ! -x "$BIN" ]; then
    echo "Не найден $BIN. Соберите проект сначала." >&2
    exit 1
fi

ARGS=(bundle create)
if [ -n "$OUTPUT" ]; then
    ARGS+=(--output "$OUTPUT")
fi
if [ -n "$EXCLUDE_TOOLCHAINS" ]; then
    ARGS+=("$EXCLUDE_TOOLCHAINS")
fi
if [ -n "$EXCLUDE_UNUSED" ]; then
    ARGS+=("$EXCLUDE_UNUSED")
fi

echo "→ Упаковываем bundle..."
"$BIN" "${ARGS[@]}"

echo ""
echo "✅ Готово"
