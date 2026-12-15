#!/usr/bin/env sh
# fastinit.sh — bootstrap-обёртка. Скачивает бинарь при первом запуске.
# Использование: ./fastinit.sh [args...]

set -eu

FASTINIT_HOME="${HOME}/.fastinit"
BIN_DIR="${FASTINIT_HOME}/bin"
BIN_PATH="${BIN_DIR}/fastinit"

# TODO: заменить на реальный репозиторий после первого релиза
REPO="diecorporationsdie/FastInit-All-Env-In-One"
VERSION="latest"

detect_target() {
    os="$(uname -s | tr '[:upper:]' '[:lower:]')"
    arch="$(uname -m)"
    case "${os}" in
        linux)
            case "${arch}" in
                x86_64|amd64) echo "linux-x86_64" ;;
                aarch64|arm64) echo "linux-aarch64" ;;
                *) echo "unsupported" ;;
            esac
            ;;
        darwin)
            case "${arch}" in
                x86_64) echo "darwin-x86_64" ;;
                arm64) echo "darwin-aarch64" ;;
                *) echo "unsupported" ;;
            esac
            ;;
        *) echo "unsupported" ;;
    esac
}

download_bin() {
    target="$(detect_target)"
    if [ "${target}" = "unsupported" ]; then
        echo "❌ Не поддерживаемая платформа: $(uname -s)/$(uname -m)" >&2
        exit 1
    fi

    mkdir -p "${BIN_DIR}"

    url="https://github.com/${REPO}/releases/${VERSION}/download/fastinit-${target}"
    echo "→ Скачиваем fastinit (${target})..."
    echo "   ${url}"

    if command -v curl >/dev/null 2>&1; then
        curl -fsSL "${url}" -o "${BIN_PATH}" || {
            echo "❌ Не удалось скачать бинарь. Проверьте интернет." >&2
            exit 1
        }
    elif command -v wget >/dev/null 2>&1; then
        wget -q "${url}" -O "${BIN_PATH}" || {
            echo "❌ Не удалось скачать бинарь. Проверьте интернет." >&2
            exit 1
        }
    else
        echo "❌ Нужен curl или wget" >&2
        exit 1
    fi

    chmod +x "${BIN_PATH}"
    echo "✅ Установлен в ${BIN_PATH}"
}

if [ ! -x "${BIN_PATH}" ]; then
    download_bin
fi

exec "${BIN_PATH}" "$@"
