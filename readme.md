<div align="center">

```
  ███████╗ █████╗ ███████╗████████╗██╗███╗   ██╗██╗████████╗
  ██╔════╝██╔══██╗██╔════╝╚══██╔══╝██║████╗  ██║██║╚══██╔══╝
  █████╗  ███████║███████╗   ██║   ██║██╔██╗ ██║██║   ██║
  ██╔══╝  ██╔══██║╚════██║   ██║   ██║██║╚██╗██║██║   ██║
  ██║     ██║  ██║███████║   ██║   ██║██║ ╚████║██║   ██║
  ╚═╝     ╚═╝  ╚═╝╚══════╝   ╚═╝   ╚═╝╚═╝  ╚═══╝╚═╝   ╚═╝
```

### ⚡ Один запуск. Всё окружение готово. ⚡

**Локальный инициализатор тулчейнов с киберпанк-UI.**
Python, Node, Go, Rust, Deno, Bun, Zig — за одну команду.
Без sudo. Без мусора в системе. Без интернета после первого запуска.

[![Rust](https://img.shields.io/badge/Rust-1.80+-000000?style=for-the-badge&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20macOS%20%7C%20Linux-00ffe0?style=for-the-badge)](#)
[![License](https://img.shields.io/badge/License-MIT-ff2d95?style=for-the-badge)](#)
[![Version](https://img.shields.io/badge/Version-0.1.0-b4ff39?style=for-the-badge)](#)

</div>

---

## 🎯 Что это такое?

**fastinit** — это утилита, которая в один запуск настраивает всё рабочее окружение разработчика.

Забудьте про «а какую версию python я ставил в прошлом году?», «куда npm положил кеш?», «почему node не видит go?». **fastinit** сам:

- 🔍 **Сканирует систему** — что уже есть, а чего нет
- 📦 **Доинсталлирует** недостающее в изолированную папку `~/.fastinit/`
- 💾 **Кеширует по SHA-256** — повторные установки мгновенные
- 🧩 **Изолирует окружение** через `PATH` и env-переменные
- 🎨 **Показывает красивый UI** — TUI в терминале или GUI на десктопе

---

## 💡 Зачем?

**Проблема:** новый проект — новый набор тулчейнов. Новый ноутбук — два дня настройки. Хочется Python 3.12, а система даёт 3.10. Нужен Node 20, а менеджер пакетов тянет 18. Ставишь через `curl | sh` — потом не помнишь, что и куда установилось.

**Решение:** `fastinit`. Он **никогда не трогает систему**. Всё ставится в `~/.fastinit/`, активируется одной строкой в терминале, деактивируется закрытием терминала.

```bash
# Было: 40 минут ручной настройки
# Стало: одна команда
fastinit.sh fasty
```

---

## ✨ Возможности

### 🚀 Мгновенный старт

```bash
fastinit.sh fasty
```

Программа сама определит среду — **GUI** на десктопе, **TUI** в терминале, **plain-text** в CI — и запустит подходящий интерфейс.

### 📦 12 встроенных тулчейнов

| | | | |
|---|---|---|---|
| 🐍 **Python** | 🟢 **Node.js** | 🔵 **Go** | 🦀 **Rust** |
| 🦕 **Deno** | 🥟 **Bun** | ⚡ **Zig** | 🔧 **CMake** |
| 🥷 **Ninja** | 📦 **Git** | 🐍 **uv** | 📱 **Android cmdline-tools** |

Все рецепты — с проверкой SHA-256.

### ➕ Свои тулчейны за секунду

```bash
fastinit add "mytool=https://github.com/user/mytool"
```

- Автоматически найдёт latest release
- Подберёт правильный ассет под вашу платформу (linux/darwin/windows × x86_64/aarch64)
- Скачает, посчитает SHA-256, определит `strip_root`
- Сгенерирует TOML-рецепт и положит в `~/.fastinit/recipes/`

Или напрямую — из локального файла или прямого URL:

```bash
fastinit add "mytool=./local.tar.gz"
fastinit add "mytool=https://example.com/binary.tar.xz"
```

### 💾 Умный кеш

Content-addressed storage. Каждый скачанный файл хранится **один раз** и привязан к SHA-256:

```
~/.fastinit/blobs/
├── ab/cdef1234...   # ← 12 MB
├── 34/5678abcd...   # ← 34 MB
└── ef/90123456...   # ← 8 MB
```

- **Повторная установка** — < 2 секунды (распаковка из кеша)
- **Параллельные установки** — один и тот же файл не скачается дважды
- **GC** — `fastinit cache gc` удалит всё, что не используется

### 🧩 Профили окружений

Создавайте наборы тулчейнов под разные проекты:

```bash
fastinit profile create rust-web
fastinit profile add rust-web node
fastinit profile add rust-web rust
fastinit profile use rust-web
```

Активация в текущей сессии:

```bash
eval "$(fastinit profile env rust-web)"
```

Поддерживаются **bash, zsh, fish, PowerShell, cmd**.

### 🎯 Умное действие по Enter

В UI нажмите **Enter** на тулчейне — fastinit сам решит, что делать:

| Статус | Что произойдёт |
|---|---|
| ✅ в системе + ✅ в кеше | `Ничего не делаем, всё готово` |
| ✅ в системе + ❌ нет в кеше | `Скачиваем в кеш (без установки)` |
| ❌ нет в системе | `Устанавливаем в ~/.fastinit/` |

### 🎨 Киберпанк-UI

- Тёмная палитра: `#0a0e1a` / cyan `#00ffe0` / magenta `#ff2d95` / lime `#b4ff39`
- Моноширинный шрифт, неоновые рамки, glitch-эффекты
- **Один и тот же UI** — в GUI (Tauri) и в TUI (ratatui)
- 4 экрана: Dashboard, Profiles, Toolchains, Settings
- **Онбординг** при первом запуске — 3 шага, можно пропустить
- **Все ошибки — на человеческом языке**, без стектрейсов

### 🛡️ Безопасность и изоляция

- ✅ **Никогда не требует sudo / администратора**
- ✅ **Никогда не трогает** системные пути (`Program Files`, `/usr/local`)
- ✅ **Никогда не редактирует** `.bashrc` / реестр автоматически
- ✅ **Все скачивания проверяются по SHA-256**
- ✅ **Никакого MITM, прокси, перехвата трафика**
- ✅ **Никаких системных установок** — всё в `~/.fastinit/`

---

## 🚀 Быстрый старт

### Linux / macOS

```bash
curl -fsSL https://github.com/fastinit/fastinit/releases/latest/download/fastinit.sh | sh
./fastinit.sh fasty
```

### Windows (PowerShell)

```powershell
irm https://github.com/fastinit/fastinit/releases/latest/download/fastinit.ps1 | iex
.\fastinit.ps1 fasty
```

### Из исходников

```bash
git clone https://github.com/fastinit/fastinit.git
cd fastinit
cargo build --release
./target/release/fastinit fasty
```

---

## 🎮 Использование

### Интерактивный UI

```bash
fastinit fasty
```

| Клавиша | Действие |
|---|---|
| `Tab` / `Shift+Tab` | Переключить раздел |
| `1`–`4` | Перейти на раздел (Dashboard / Profiles / Toolchains / Settings) |
| `↑` / `↓` или `j` / `k` | Навигация |
| `Enter` | Умное действие (установить / кешировать / ничего) |
| `r` | Перепроверить систему |
| `Esc` | Назад / отмена |
| `q` | Выход |

### CLI

```bash
# Проверить, что есть в системе
fastinit check

# Установить всё отсутствующее
fastinit install

# Установить конкретное
fastinit install python node rust

# Установить конкретную версию
fastinit install python@3.12.4

# Показать установленное
fastinit list

# Удалить
fastinit uninstall python 3.12.4

# Добавить свой тулчейн
fastinit add "deno=https://github.com/denoland/deno"

# Управление профилями
fastinit profile create dev
fastinit profile add dev python
fastinit profile add dev node
fastinit profile env dev
fastinit profile use dev

# Управление кешем
fastinit cache stats
fastinit cache gc

# Рецепты
fastinit recipes list
fastinit recipes show python
fastinit recipes edit mytool
fastinit recipes remove mytool
```

---

## 📁 Структура

```
~/.fastinit/
├── bin/                       # сам бинарь fastinit
├── blobs/                     # content-addressed by SHA-256
│   ├── ab/cdef...
│   └── 34/5678...
├── toolchains/                # распакованные тулчейны
│   ├── python/3.12.4/
│   ├── node/20.11.0/
│   └── go/1.22.0/
├── profiles/                  # TOML-профили
│   ├── default.toml
│   └── rust-web.toml
├── recipes/                   # пользовательские рецепты
│   └── deno.toml
├── downloads/                 # временный стейджинг
├── fastinit.db                # SQLite
└── config.toml                # настройки
```

**Система не тронута.** Удалить всё = `rm -rf ~/.fastinit`.

---

## 🧠 Как это работает

### Рецепты

Каждый тулчейн описан TOML-рецептом:

```toml
[meta]
name = "python"
display_name = "Python"
description = "Python интерпретатор"
homepage = "https://python.org"

[probe]
commands = ["python3 --version", "python --version"]
version_regex = "Python (\\d+\\.\\d+\\.\\d+)"
min_version = "3.10.0"

path_prepend = [
    "{install_dir}",
    "{install_dir}/bin",
]

[env]
PYTHONHOME = "{install_dir}"
PIP_CACHE_DIR = "{install_dir}/_pipcache"

[[versions."3.12.4".asset]]
platform = "linux-x86_64"
url = "https://github.com/astral-sh/python-build-standalone/releases/download/..."
sha256 = "abc123..."
archive = "tar.gz"
strip_root = "python"
```

### Как добавляется свой тулчейн

```
fastinit add "deno=https://github.com/denoland/deno"
         │
         ├─→ GitHub API: latest release
         │   └─→ находит тег v2.1.4
         │
         ├─→ Выбирает ассет под платформу
         │   └─→ deno-x86_64-unknown-linux-gnu.zip
         │
         ├─→ Скачивает во временный файл
         │   └─→ считает SHA-256
         │
         ├─→ Определяет strip_root
         │   └─→ (если все файлы в одной папке — использует её)
         │
         └─→ Генерирует ~/.fastinit/recipes/deno.toml
```

---

## 🛠️ Технологии

- **Язык:** Rust 1.80+
- **GUI:** Tauri 2 + Svelte 5 + TypeScript
- **TUI:** ratatui + crossterm
- **HTTP:** reqwest (rustls, без OpenSSL)
- **БД:** rusqlite (bundled SQLite)
- **Архивы:** tar, flate2, xz2, zstd, zip
- **Хеши:** sha2
- **CLI:** clap 4

**Никаких тяжёлых зависимостей.** Один бинарь. Кроссплатформенность.

---

## 🗺️ Roadmap

- [x] M1 — Core CLI (check / install / list / cache)
- [x] M2 — 12 встроенных рецептов
- [x] M3 — `add` пользовательских тулчейнов
- [x] M4 — Profiles + Shell-интеграция (5 шеллов)
- [x] M5 — TUI с киберпанк-стилем
- [ ] M6 — GUI (Tauri + Svelte)
- [ ] M7 — Автоопределение среды + bootstrap-обёртки
- [ ] M8 — Полировка, README, CI-матрица

---

## 🤝 Вклад

PR, issues, идеи — приветствуются!

```bash
git clone https://github.com/fastinit/fastinit.git
cd fastinit
cargo build
cargo test
```

Перед PR:
- ✅ `cargo clippy --all-targets -- -D warnings`
- ✅ `cargo fmt --check`
- ✅ `cargo test --all`

---

## 📄 Лицензия

MIT. Делайте что хотите.

---

## ⭐ Поддержите проект

Если fastinit сэкономил вам время — поставьте ⭐ и расскажите друзьям.

```
    ╔═══════════════════════════════════════════╗
    ║   Один запуск. Всё окружение готово.     ║
    ║   fastinit — потому что настройка — зло. ║
    ╚═══════════════════════════════════════════╝
```

---

[![Поддержать проект](https://free-png.ru/wp-content/uploads/2021/12/free-png.ru-58-370x162.png)](https://pay.cloudtips.ru/p/1cc0e1e4)

**Главный автор: Роман Агафонов**
