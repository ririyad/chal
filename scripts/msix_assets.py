#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Renders the Microsoft Store (MSIX) tile and logo images from the app icon.

Run from the repository root after changing crates/chal-app/icons/chal.svg:

    pip install cairosvg
    python3 scripts/msix_assets.py

The images go to packaging/msix/Assets/. Windows picks the right size by the
.scale-N and .targetsize-N qualifiers, which makepri indexes when the release
workflow builds the package.
"""

import pathlib
import re

import cairosvg

ROOT = pathlib.Path(__file__).resolve().parent.parent
SOURCE = ROOT / "crates/chal-app/icons/chal.svg"
OUT = ROOT / "packaging/msix/Assets"

# Logo name -> (width, height) at scale 100.
LOGOS = {
    "StoreLogo": (50, 50),
    "Square44x44Logo": (44, 44),
    "Square150x150Logo": (150, 150),
    "Wide310x150Logo": (310, 150),
}
SCALES = (100, 200, 400)
# Taskbar and Start list icons, drawn without the tile plate behind them.
TARGET_SIZES = (16, 24, 32, 48, 256)


def icon_svg(width: int, height: int) -> str:
    """The icon as a square, centred on a transparent canvas of this size."""
    svg = SOURCE.read_text()
    side = min(width, height)
    inner = re.sub(r"^<svg[^>]*>", "", svg.strip()).removesuffix("</svg>")
    x = (width - side) / 2
    y = (height - side) / 2
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" '
        f'height="{height}" viewBox="0 0 {width} {height}">'
        f'<svg x="{x}" y="{y}" width="{side}" height="{side}" '
        f'viewBox="0 0 512 512">{inner}</svg></svg>'
    )


def render(name: str, width: int, height: int) -> None:
    cairosvg.svg2png(
        bytestring=icon_svg(width, height).encode(),
        write_to=str(OUT / name),
        output_width=width,
        output_height=height,
    )


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    for old in OUT.glob("*.png"):
        old.unlink()
    for logo, (width, height) in LOGOS.items():
        for scale in SCALES:
            render(
                f"{logo}.scale-{scale}.png",
                width * scale // 100,
                height * scale // 100,
            )
    for size in TARGET_SIZES:
        render(f"Square44x44Logo.targetsize-{size}.png", size, size)
        render(f"Square44x44Logo.targetsize-{size}_altform-unplated.png", size, size)
        render(f"Square44x44Logo.targetsize-{size}_altform-lightunplated.png", size, size)


if __name__ == "__main__":
    main()
