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
Python, Node, Go, Deno, Bun, Zig, CMake, Ninja, Git, uv, Android cmdline-tools — за одну команду.
Без sudo. Без мусора в системе. Без интернета после первого запуска.

[![Rust](https://img.shields.io/badge/Rust-1.80+-000000?style=for-the-badge&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20macOS%20%7C%20Linux-00ffe0?style=for-the-badge)](#)
[![License](https://img.shields.io/badge/License-MIT-ff2d95?style=for-the-badge)](#)
[![Version](https://img.shields.io/badge/Version-0.1.0-b4ff39?style=for-the-badge)](#)

</div>

---

![fastinit — экран Dashboard](assets/screenshots/dashboard.png)

---

## 🎯 Что это такое?

**fastinit** — это утилита, которая в один запуск настраивает всё рабочее окружение разработчика.

Забудьте про «а какую версию python я ставил в прошлом году?», «куда npm положил кеш?», «почему node не видит go?». **fastinit** сам:

- 🔍 **Сканирует систему** — что уже есть, а чего нет
- 📦 **Доинсталлирует** недостающее в изолированную папку `~/.fastinit/`
- 💾 **Кеширует по SHA-256** — повторные установки мгновенные
- 🧩 **Изолирует окружение** через `PATH` и env-переменные
- 🎨 **Показывает красивый UI** — TUI в терминале (ratatui)

---

## 📸 Как это выглядит

| | |
|---|---|
| ![Действия для уже скачанного тулчейна](assets/screenshots/toolchain-actions.png) | ![Профили](assets/screenshots/profiles.png) |
| **Enter на уже скачанном** — модалка: переустановить из кеша, закешировать, выбрать другую версию, удалить | **Профили** — активный помечен ★, видно env и подсказку активации |
| ![Управление профилем](assets/screenshots/profile-menu.png) | ![Кеш](assets/screenshots/cache.png) |
| **Управление профилем** — активировать, добавить/удалить тулчейн, задать env, переименовать, удалить | **Кеш** — content-addressed блобы, размер, кто использует, GC и очистка |
| ![Выбор версии](assets/screenshots/version-picker.png) | ![Тулчейны](assets/screenshots/toolchains.png) |
| **Выбор другой версии** — все версии из рецепта, 💾 в кеше, ✓ установлена | **Тулчейны** — те же действия, что и в Dashboard |

Скриншоты — реальные кадры ratatui; как их пересобрать, см. [«Скриншоты в README»](#-скриншоты-в-readme).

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

Программа сама определит среду — **TUI** в терминале, **plain-text** в CI/не-интерактивном запуске — и запустит подходящий интерфейс. Флаг `--ui tui|plain` позволяет выбрать явно.

### 📦 11 встроенных тулчейнов

| | | | |
|---|---|---|---|
| 🐍 **Python** | 🟢 **Node.js** | 🔵 **Go** | 🦀 **Rust** *(рецепт можно добавить)* |
| 🦕 **Deno** | 🥟 **Bun** | ⚡ **Zig** | 🔧 **CMake** |
| 🥷 **Ninja** | 📦 **Git** | 🐍 **uv** | 📱 **Android cmdline-tools** |

Рецепты с проверкой SHA-256 (встроенные версии пока используют `PLACEHOLDER` и скачиваются с предупреждением — заполните хеши перед публикацией).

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

Если тулчейн уже скачан (установлен или лежит в кеше), **Enter** открывает модалку действий:
установить / переустановить из кеша, закешировать без установки, выбрать другую версию из
рецепта или удалить установленную версию.

### 🧑‍💻 Профили в UI

В разделе **Profiles** нажмите **n**, чтобы создать профиль, и **Enter** (или **m**) на
существующем, чтобы открыть меню управления: сделать активным, добавить/удалить тулчейн,
задать переменную окружения, переименовать или удалить профиль.

### 📦 Переносной инсталлер (bundle)

```bash
fastinit bundle create            # ~/.fastinit/bundles/fastinit-bundle-<ts>.zip
fastinit bundle create -o D:\dist\fastinit-bundle.zip
fastinit bundle list
```

Внутри — бинарь, кеш, тулчейны, профили, рецепты, группы, консистентный снимок БД и
`install.sh` / `install.ps1`. На другой машине: распаковать и запустить установщик —
дальше всё работает без интернета.

### 🗂️ Группы тулчейнов

```bash
fastinit group list
fastinit group show webdev
fastinit group check webdev
fastinit group install webdev
fastinit group cache webdev
fastinit group create my-stack
fastinit group add my-stack cmake
fastinit group delete my-stack
```

### 🎨 Киберпанк-UI

- Тёмная палитра: `#0a0e1a` / cyan `#00ffe0` / magenta `#ff2d95` / lime `#b4ff39`
- Моноширинный шрифт, неоновые рамки, glitch-эффекты
- **6 экранов**: Groups, Dashboard, Toolchains, Profiles, Cache, Settings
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

> `cargo build --release` поднимает patch-версию воркспейса, если исходники
> изменились с прошлой релизной сборки. Подробнее — [Версионирование](#-версионирование).

---

## 🎮 Использование

### Интерактивный UI

```bash
fastinit fasty
```

| Клавиша | Действие |
|---|---|
| `Tab` / `Shift+Tab` | Переключить раздел |
| `1`–`6` | Перейти на раздел (Groups / Dashboard / Toolchains / Profiles / Cache / Settings) |
| `↑` / `↓` или `j` / `k` | Навигация |
| `Enter` | Умное действие (установить / кешировать / ничего) |
| `n` / `m` | Профили: создать / открыть меню управления |
| `r` | Перепроверить систему |
| `Esc` | Назад / отмена |
| `q` | Выход |

На экране **Cache**: `Enter`/`Del` — удалить выбранный блоб, `g` — GC неиспользуемых,
`x` — очистить неиспользуемые, `b` — собрать переносной инсталлер.

### CLI

```bash
# Проверить, что есть в системе
fastinit check

# Версия и окружение
fastinit --version
fastinit info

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
fastinit profile set-env dev RUST_LOG debug
fastinit profile unset-env dev RUST_LOG
fastinit profile list
fastinit profile show dev
fastinit profile rename dev backend
fastinit profile delete backend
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
├── fastinit.db                # SQLite (кеш, установленные тулчейны)
├── groups/                    # пользовательские группы
├── bundles/                   # собранные переносные инсталлеры
└── config.toml                # настройки
```

**Система не тронута.** Удалить всё = `rm -rf ~/.fastinit` (или просто удалите
каталог, который печатает `fastinit info`).

### Где лежат данные

По умолчанию — `~/.fastinit`. Если этот каталог нельзя создать или в него
нельзя писать (политики, перенесённый профиль, блокировка антивирусом), fastinit
по очереди пробует:

1. `~/.fastinit`
2. `%LOCALAPPDATA%\fastinit` (Linux/macOS: `~/.local/share/fastinit`)
3. `fastinit-data` рядом с исполняемым файлом — портативный режим
4. `fastinit-data` во временном каталоге

Первый доступный на запись каталог становится домашним. Фактический путь всегда
виден в `fastinit info` и на экране **Settings** в TUI. Переопределить можно
переменной `FASTINIT_HOME`.

Если ни один каталог недоступен, fastinit не падает молча: он печатает причину
по каждому проверенному пути и ждёт Enter, чтобы окно не закрылось.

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
- **TUI:** ratatui + crossterm
- **HTTP:** reqwest (rustls, без OpenSSL)
- **БД:** rusqlite (bundled SQLite)
- **Архивы:** tar, flate2, xz2, zstd, zip
- **Хеши:** sha2
- **CLI:** clap 4

**Никаких тяжёлых зависимостей.** Один бинарь. Кроссплатформенность.

---

## 🔖 Версионирование

Версия живёт в одном месте — `[workspace.package] version` в корневом `Cargo.toml`.
Все крейты наследуют её через `version.workspace = true`, а код читает
`fastinit_core::VERSION`, поэтому `--version`, `fastinit info`, `VERSION` внутри
bundle и `User-Agent` HTTP-запросов всегда совпадают.

### Автоувеличение при `--release`

```bash
cargo build              # debug: версия не меняется
cargo build --release    # release: patch +1, если исходники изменились
```

Как это работает:

1. `crates/core/build.rs` собирается раньше остальных крейтов.
2. В release-профиле он считает отпечаток дерева (пути, размеры, mtime всех
   файлов вне `target/`, `.git`, `node_modules`).
3. Если отпечаток отличается от прошлого раза — поднимает patch в
   `[workspace.package] version` (`0.1.0` → `0.1.1`) и сохраняет состояние в
   `target/fastinit/version-bump.state`.
4. Новая версия пробрасывается в код через `cargo:rustc-env=FASTINIT_VERSION`
   (cargo фиксирует `CARGO_PKG_VERSION` до запуска build-скриптов, поэтому
   напрямую его использовать нельзя).

Повторная сборка без правок версию **не** двигает — иначе patch рос бы на каждом
`cargo build --release`.

```bash
cargo build --release                      # 0.1.0 -> 0.1.1
cargo build --release                      # без изменений: остаётся 0.1.1
$EDITOR crates/core/src/lib.rs
cargo build --release                      # 0.1.1 -> 0.1.2
```

| Переменная | Действие |
|---|---|
| `FASTINIT_SKIP_VERSION_BUMP=1` | не трогать версию |
| `FASTINIT_VERSION_BUMP=major` | `1.2.3` → `2.0.0` |
| `FASTINIT_VERSION_BUMP=minor` | `1.2.3` → `1.3.0` |
| `FASTINIT_VERSION_BUMP=patch` | `1.2.3` → `1.2.4` (по умолчанию) |

Версию можно поднять и вручную — просто поправьте `version` в корневом
`Cargo.toml`: отпечаток не учитывает сам манифест, поэтому следующий
`cargo build --release` не станет спорить с вашей правкой.

### Иконка Windows

`crates/cli/build.rs` встраивает `assets/icon.ico` в `.exe`. Компилятор ресурсов
подбирается автоматически, и каждый вызывается со своими аргументами:

| Компилятор | Аргументы | Приоритет |
|---|---|---|
| `rc.exe` из Windows SDK | `/nologo /fo out.res in.rc` | 1 |
| `rc.exe` / `llvm-rc.exe` из `PATH` | `/nologo /fo …` | 2 |
| `windres` (MinGW) | `--input in.rc --output out.res --output-format=coff` | 3 |

`windres` идёт последним: 32-битный объект из `C:\mingw32` не слинкуется с
64-битным MSVC-линкером, поэтому при возможности выбирается версия из
`C:\mingw64`. Если компилятор не найден, сборка проходит без иконки — это
предупреждение, а не ошибка.

---

## 🗺️ Roadmap

- [x] M1 — Core CLI (check / install / list / cache)
- [x] M2 — 11 встроенных рецептов
- [x] M3 — `add` пользовательских тулчейнов
- [x] M4 — Profiles + Shell-интеграция (5 шеллов)
- [x] M5 — TUI с киберпанк-стилем
- [ ] M6 — GUI (Tauri + Svelte)
- [x] M7 — Автоопределение среды + bootstrap-обёртки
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

### 🧱 Структура кода

| Крейт | Что внутри |
|---|---|
| `crates/core` | рецепты, кеш, установка, профили, группы, bundle, БД |
| `crates/cli` | бинарь `fastinit` (clap), встраивание иконки |
| `crates/tui` | интерактивный UI на ratatui |
| `crates/build-support` | общий код build-скриптов: bump версии и иконка |

`fastinit-build` — не runtime-библиотека: он подключается только через
`[build-dependencies]` и намеренно не имеет внешних зависимостей, иначе
build-скрипты тянули бы сетевые крейты в сборку.

### 📸 Скриншоты в README

Скриншоты в `assets/screenshots/` — настоящие кадры ratatui (`draw()`), а не мокапы.
После изменения UI пересоберите их:

```bash
cargo test -p fastinit-tui dump_screens -- --ignored   # кадры -> target/screenshots/*.json
python scripts/render-screenshots.py                   # JSON -> assets/screenshots/*.png
```

Рендерер использует Pillow и Cascadia Mono / Consolas (или DejaVu Sans Mono на Linux).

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
