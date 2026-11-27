"""Builds the Windows icons from misc/openmeters.svg.

Outputs, next to this script:
  openmeters.ico       multi-size icon embedded in openmeters.exe
  openmeters-64.rgba   raw 64x64 RGBA pixels for the window and taskbar icon

The white stroke is widened at small sizes so the wave stays visible.
Needs resvg (https://github.com/linebender/resvg) on PATH, or its path in
RESVG, and Pillow:

  cargo install resvg
  python -m pip install pillow
  python packaging/windows/make_icons.py
"""

import os
import pathlib
import re
import subprocess
import tempfile

from PIL import Image

HERE = pathlib.Path(__file__).resolve().parent
SVG = HERE.parents[1] / "misc" / "openmeters.svg"
VIEWBOX = 680
# Icon size -> rendered stroke width in pixels.
STROKES = {16: 1.25, 24: 1.4, 32: 1.5, 48: 1.75, 64: 2.0, 128: 2.25, 256: 2.5}
WINDOW_ICON = 64


def render(svg: str, size: int, workdir: pathlib.Path) -> Image.Image:
    stroke = STROKES[size] * VIEWBOX / size
    variant = re.sub(r'stroke-width="2\.5px"', f'stroke-width="{stroke:.2f}px"', svg)
    source, target = workdir / f"{size}.svg", workdir / f"{size}.png"
    source.write_text(variant, encoding="utf-8")
    subprocess.run(
        [os.environ.get("RESVG", "resvg"), "-w", str(size), "-h", str(size), str(source), str(target)],
        check=True,
        capture_output=True,
    )
    return Image.open(target).convert("RGBA")


def main() -> None:
    svg = SVG.read_text(encoding="utf-8")
    with tempfile.TemporaryDirectory() as tmp:
        images = {size: render(svg, size, pathlib.Path(tmp)) for size in STROKES}
        largest = images[max(images)]
        largest.save(
            HERE / "openmeters.ico",
            format="ICO",
            sizes=[(size, size) for size in images],
            append_images=[images[size] for size in images if size != max(images)],
        )
        (HERE / f"openmeters-{WINDOW_ICON}.rgba").write_bytes(images[WINDOW_ICON].tobytes())


if __name__ == "__main__":
    main()
