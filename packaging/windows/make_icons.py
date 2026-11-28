"""Builds the Windows icons of this fork.

The mark is OpenMeters' original one-period sine (misc/openmeters.svg), a fine
white line over a black tile, with the two lobes between the wave and its axis
filled by a left-to-right sweep through the spectrogram's colours: violet, red,
orange, yellow, the way time runs through a spectrogram.

Outputs, next to this script:
  openmeters.svg       the 256-unit master
  openmeters.ico       multi-size icon embedded in openmeters.exe
  openmeters-64.rgba   raw 64x64 RGBA pixels for the window and taskbar icon

The line is about 1.5 pixels at small sizes and fine at large ones.
Needs resvg (https://github.com/linebender/resvg) on PATH, or its path in
RESVG, and Pillow:

  cargo install resvg
  python -m pip install pillow
  python packaging/windows/make_icons.py
"""

import math
import os
import pathlib
import subprocess
import tempfile

from PIL import Image

HERE = pathlib.Path(__file__).resolve().parent
SIZES = [16, 24, 32, 48, 64, 128, 256]
WINDOW_ICON = 64

# One period, up first, then down, as in the original logo.
LEFT, RIGHT, MID, AMPLITUDE = 40.0, 216.0, 128.0, 66.0
# Line width in 256-unit space: about 1.5 pixels small, a fine line large.
STROKES = {16: 22.0, 24: 15.0, 32: 11.0, 48: 7.0, 64: 5.5, 128: 4.0, 256: 3.5}
# The spectrogram's colours, swept from the wave's start to its end.
SWEEP = [
    (0.0, "#3800AD"),
    (0.45, "#C0003A"),
    (0.6, "#FF0000"),
    (0.8, "#FF7A10"),
    (1.0, "#FFFF21"),
]


def wave_path(steps=96):
    points = (
        (LEFT + (RIGHT - LEFT) * i / steps, MID - AMPLITUDE * math.sin(2 * math.pi * i / steps))
        for i in range(steps + 1)
    )
    return "M" + " L".join(f"{x:.2f},{y:.2f}" for x, y in points)


def svg(stroke):
    wave = wave_path()
    stops = "".join(f'<stop offset="{o}" stop-color="{c}"/>' for o, c in SWEEP)
    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256">
  <defs>
    <clipPath id="tile"><rect x="8" y="8" width="240" height="240" rx="56"/></clipPath>
    <clipPath id="lobes"><path d="{wave} L{RIGHT},{MID} L{LEFT},{MID} Z"/></clipPath>
    <linearGradient id="sweep" gradientUnits="userSpaceOnUse" x1="{LEFT}" y1="0" x2="{RIGHT}" y2="0">{stops}</linearGradient>
  </defs>
  <g clip-path="url(#tile)">
    <rect width="256" height="256" fill="#06030C"/>
    <g clip-path="url(#lobes)"><rect width="256" height="256" fill="url(#sweep)"/></g>
    <path d="{wave}" fill="none" stroke="#FFFFFF" stroke-width="{stroke}" stroke-linecap="butt" stroke-linejoin="round"/>
  </g>
  <rect x="9" y="9" width="238" height="238" rx="55" fill="none" stroke="#FFFFFF" stroke-opacity="0.07" stroke-width="2"/>
</svg>
"""


def render(size, workdir):
    source, target = workdir / f"{size}.svg", workdir / f"{size}.png"
    source.write_text(svg(STROKES[size]), encoding="utf-8")
    subprocess.run(
        [os.environ.get("RESVG", "resvg"), "-w", str(size), "-h", str(size), str(source), str(target)],
        check=True,
        capture_output=True,
    )
    return Image.open(target).convert("RGBA")


def main():
    (HERE / "openmeters.svg").write_text(svg(STROKES[256]), encoding="utf-8")
    with tempfile.TemporaryDirectory() as tmp:
        images = {size: render(size, pathlib.Path(tmp)) for size in SIZES}
        largest = images[max(SIZES)]
        largest.save(
            HERE / "openmeters.ico",
            format="ICO",
            sizes=[(size, size) for size in SIZES],
            append_images=[images[size] for size in SIZES if size != max(SIZES)],
        )
        (HERE / f"openmeters-{WINDOW_ICON}.rgba").write_bytes(images[WINDOW_ICON].tobytes())


if __name__ == "__main__":
    main()
