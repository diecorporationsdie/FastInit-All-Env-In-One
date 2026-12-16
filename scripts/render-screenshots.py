#!/usr/bin/env python3
"""Render ratatui screen dumps into polished PNG screenshots for readme.md.

Pipeline:
    1. cargo test -p fastinit-tui dump_screens -- --ignored
       -> writes target/screenshots/<name>.json (real frames from `draw()`)
    2. python scripts/render-screenshots.py
       -> writes assets/screenshots/<name>.png

Requires Pillow and a font with Cyrillic + box-drawing glyphs (Cascadia Mono
or Consolas on Windows, DejaVu Sans Mono elsewhere). Emoji are drawn from a
separate emoji font when available.
"""

from __future__ import annotations

import json
import os
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
SRC_DIR = ROOT / "target" / "screenshots"
OUT_DIR = ROOT / "assets" / "screenshots"

CELL_W = 10
CELL_H = 21
PAD_X = 22
PAD_Y = 18
FONT_SIZE = 15
TITLE = "fastinit — {title}"

# Colors the TUI paints cells with; used for the window chrome.
DEFAULT_BG = (10, 14, 26)
DEFAULT_FG = (230, 236, 255)
BORDER = (0, 255, 224)


def find_font(candidates: list[str]) -> str | None:
    for candidate in candidates:
        if Path(candidate).is_file():
            return candidate
    return None


MONO = find_font(
    [
        "C:/Windows/Fonts/CascadiaMono.ttf",
        "C:/Windows/Fonts/consola.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
        "/System/Library/Fonts/Menlo.ttc",
    ]
)
MONO_BOLD = find_font(
    [
        "C:/Windows/Fonts/CascadiaMono.ttf",
        "C:/Windows/Fonts/consolab.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationMono-Bold.ttf",
        "/System/Library/Fonts/Menlo.ttc",
    ]
)
EMOJI = find_font(
    [
        "C:/Windows/Fonts/seguiemj.ttf",
        "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf",
        "/System/Library/Fonts/Apple Color Emoji.ttc",
    ]
)
SYMBOL = find_font(
    [
        "C:/Windows/Fonts/seguisym.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ]
)

# Code points that are not present in Cascadia Mono and are better served by
# the emoji or symbol font.
EMOJI_RANGES = [
    (0x1F300, 0x1FAFF),
    (0x2600, 0x27BF),
    (0x2B50, 0x2B55),
    (0x23F0, 0x23FF),
]
EMOJI_EXCEPTIONS = {0x2500, 0x2502, 0x250C, 0x2510, 0x2514, 0x2518, 0x2605, 0x2610}


def is_emoji(ch: str) -> bool:
    cp = ord(ch)
    if cp in EMOJI_EXCEPTIONS:
        return False
    if cp == 0xFE0F:
        return False
    return any(lo <= cp <= hi for lo, hi in EMOJI_RANGES)


class Renderer:
    def __init__(self) -> None:
        if MONO is None:
            sys.exit("No monospace font found; install Cascadia Mono or DejaVu Sans Mono")
        self.font = ImageFont.truetype(MONO, FONT_SIZE)
        self.font_bold = ImageFont.truetype(MONO_BOLD or MONO, FONT_SIZE)
        self.emoji_font = ImageFont.truetype(EMOJI, FONT_SIZE) if EMOJI else None
        self.symbol_font = ImageFont.truetype(SYMBOL, FONT_SIZE) if SYMBOL else None
        self.ascent, self.descent = self.font.getmetrics()

    def font_for(self, ch: str, bold: bool) -> tuple[ImageFont.FreeTypeFont, bool]:
        """Return (font, is_emoji) for a single character."""
        if is_emoji(ch) and self.emoji_font is not None:
            return self.emoji_font, True
        if ch in "★⚠✅❌💾" and self.symbol_font is not None:
            # Segoe UI Symbol has monochrome versions of these that fit the
            # terminal look better than the color emoji.
            return self.symbol_font, False
        return (self.font_bold if bold else self.font), False

    def draw_char(self, draw: ImageDraw.ImageDraw, x: int, y: int, ch: str, fg, bold: bool) -> None:
        font, emoji = self.font_for(ch, bold)
        if emoji:
            # Color emoji need embedded_color; center them in the cell.
            draw.text((x, y + 1), ch, font=font, embedded_color=True)
        else:
            draw.text((x, y), ch, font=font, fill=fg)

    def render(self, data: dict, title: str) -> Image.Image:
        width = data["width"]
        height = data["height"]
        cells = {(c["x"], c["y"]): c for c in data["cells"]}

        content_w = width * CELL_W
        content_h = height * CELL_H
        title_h = 34
        img_w = content_w + PAD_X * 2
        img_h = content_h + PAD_Y * 2 + title_h

        img = Image.new("RGB", (img_w, img_h), DEFAULT_BG)
        draw = ImageDraw.Draw(img)

        # Subtle window chrome.
        draw.rounded_rectangle(
            (0, 0, img_w - 1, img_h - 1),
            radius=10,
            outline=(38, 52, 84),
            width=1,
        )
        draw.rectangle((0, 0, img_w, title_h), fill=(14, 20, 36))
        draw.line((0, title_h, img_w, title_h), fill=(30, 42, 70))
        # Traffic-light dots.
        for i, color in enumerate([(255, 95, 86), (255, 189, 46), (39, 201, 63)]):
            cx = 18 + i * 18
            cy = title_h // 2
            draw.ellipse((cx - 5, cy - 5, cx + 5, cy + 5), fill=color)
        if MONO_BOLD:
            title_font = ImageFont.truetype(MONO_BOLD, 13)
        else:
            title_font = ImageFont.truetype(MONO, 13)
        title_text = TITLE.format(title=title)
        tw = draw.textlength(title_text, font=title_font)
        draw.text(
            ((img_w - tw) / 2, (title_h - 16) / 2),
            title_text,
            font=title_font,
            fill=(170, 184, 214),
        )

        origin_x = PAD_X
        origin_y = PAD_Y + title_h

        # Background pass: fill each cell's background so wide glyphs that
        # occupy two cells keep a continuous highlight.
        for y in range(height):
            for x in range(width):
                cell = cells.get((x, y))
                if not cell:
                    continue
                bg = tuple(cell["bg"]) if cell["bg"] else DEFAULT_BG
                if bg != DEFAULT_BG:
                    draw.rectangle(
                        (
                            origin_x + x * CELL_W,
                            origin_y + y * CELL_H,
                            origin_x + (x + 1) * CELL_W - 1,
                            origin_y + (y + 1) * CELL_H - 1,
                        ),
                        fill=bg,
                    )

        # Glyph pass. Ratatui stores wide glyphs in the first cell and leaves
        # the following cell empty (" "), so draw exactly the stored symbol.
        for y in range(height):
            for x in range(width):
                cell = cells.get((x, y))
                if not cell:
                    continue
                symbol = cell["s"]
                if not symbol:
                    continue
                fg = tuple(cell["fg"]) if cell["fg"] else DEFAULT_FG
                bold = bool(cell["mod"] & 0b1)
                px = origin_x + x * CELL_W
                py = origin_y + y * CELL_H + (CELL_H - self.ascent - self.descent) // 2
                for ch in symbol:
                    self.draw_char(draw, px, py, ch, fg, bold)
                    if is_emoji(ch):
                        px += CELL_W
                    else:
                        px += CELL_W

        return img


SCREENS = {
    "dashboard": "Dashboard",
    "toolchain-actions": "Действия для уже скачанного тулчейна",
    "version-picker": "Выбор другой версии",
    "profiles": "Профили",
    "profile-menu": "Управление профилем",
    "cache": "Кеш",
    "toolchains": "Тулчейны",
    "settings": "Настройки и версия",
}


def main() -> None:
    if not SRC_DIR.is_dir():
        sys.exit(
            f"{SRC_DIR} not found. Run: cargo test -p fastinit-tui dump_screens -- --ignored"
        )
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    renderer = Renderer()
    rendered = 0
    for path in sorted(SRC_DIR.glob("*.json")):
        data = json.loads(path.read_text(encoding="utf-8"))
        name = data.get("name", path.stem)
        title = SCREENS.get(name, name)
        img = renderer.render(data, title)
        out = OUT_DIR / f"{name}.png"
        img.save(out, optimize=True)
        print(f"wrote {out.relative_to(ROOT)} ({img.width}x{img.height})")
        rendered += 1
    if rendered == 0:
        sys.exit("No screen dumps found")


if __name__ == "__main__":
    main()
