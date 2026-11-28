"""Builds the Windows icons of Sightline Meters.

The mark: three nested waveform layers in translucent white, wide and faint
outside, narrow and bright inside, standing on a horizon line; under the line
their reflection, half as bright. The tile is a day sky: deep azure at the
top, paling towards the horizon; under it, water, mid blue to deep blue; and a
soft glow spreading from the middle of the horizon, behind the waveform.

The artwork is drawn once at 2048 px and scaled down. The horizon line is
drawn afterwards at each size, on whole pixels, fading out towards the tile's
edges, so it stays one clean row even at 16 px.

Outputs, next to this script:
  icon-1024.png        the master, for documents and the web
  openmeters.ico       multi-size icon embedded in the exe
  openmeters-64.rgba   raw 64x64 RGBA pixels for the window and taskbar icon

Needs numpy and Pillow:

  python -m pip install numpy pillow
  python packaging/windows/make_icons.py
"""

import math
import pathlib

import numpy as np
from PIL import Image, ImageDraw

HERE = pathlib.Path(__file__).resolve().parent
SIZES = [16, 24, 32, 48, 64, 128, 256]
WINDOW_ICON = 64

S = 2048  # working size
U = S / 256  # one unit of the 256-unit design


def u(v):
    return v * U


# The sky from the zenith (0) down to the horizon (1).
SKY = [(0.0, (18, 64, 150)), (0.55, (52, 126, 210)), (1.0, (150, 205, 240))]
# The water from just under the horizon to the bottom of the tile.
WATER_NEAR, WATER_DEEP = (48, 116, 193), (14, 51, 120)
# The glow behind the waveform: its colour, strength and half-widths (fractions of the tile).
GLOW, GLOW_STRENGTH, GLOW_WIDTH, GLOW_HEIGHT = (150, 205, 240), 0.75, 0.40, 0.17
# The tile, inset 8 units with 54-unit corners.
INSET, RADIUS = 8, 54
# The horizon, in 256-unit space.
AXIS, LINE = 128, 1.6
# Nested layers: (centre, width, ripple frequency, ripple phase, height, opacity).
LAYERS = [
    (0.50, 0.21, 2.2, 0.3, 1.00, 0.22),
    (0.50, 0.14, 3.0, 1.1, 0.78, 0.38),
    (0.50, 0.08, 3.8, 0.6, 0.58, 0.80),
]
REFLECTION = 0.5
WAVE_LEFT, WAVE_RIGHT, WAVE_HEIGHT = 34, 222, 62


def gradient():
    y, x = np.mgrid[0:S, 0:S] / S
    horizon = AXIS / 256
    sky = np.zeros((S, S, 3))
    for c in range(3):
        sky[..., c] = np.interp(np.clip(y / horizon, 0, 1), [p for p, _ in SKY], [col[c] for _, col in SKY])
    depth = np.clip((y - horizon) / (1 - horizon), 0, 1)[..., None]
    water = np.array(WATER_NEAR) + (np.array(WATER_DEEP) - np.array(WATER_NEAR)) * depth
    rgb = np.where((y <= horizon)[..., None], sky, water)
    glow = GLOW_STRENGTH * np.exp(-(((x - 0.5) / GLOW_WIDTH) ** 2 + ((y - horizon) / GLOW_HEIGHT) ** 2))
    rgb = rgb * (1 - glow[..., None]) + np.array(GLOW) * glow[..., None]
    return Image.fromarray(np.clip(rgb, 0, 255).astype(np.uint8), "RGB").convert("RGBA")


def layer_height(xs, centre, width, freq, phase):
    bell = np.exp(-((xs - centre) ** 2) / (2 * width**2))
    ripple = 0.62 + 0.38 * np.cos(2 * math.pi * freq * xs + phase) ** 2
    return bell * ripple


def artwork():
    """Gradient and waveform layers, without the horizon line, at 2048 px."""
    img = gradient()
    xs = np.linspace(0, 1, 1200)
    px = u(WAVE_LEFT) + xs * u(WAVE_RIGHT - WAVE_LEFT)
    axis = u(AXIS)
    # Every layer meets the line at both ends instead of stopping on a step.
    taper = np.sin(math.pi * xs) ** 0.5
    for centre, width, freq, phase, height, opacity in LAYERS:
        a = layer_height(xs, centre, width, freq, phase) * taper * height * u(WAVE_HEIGHT)
        # Cut the nearly flat tails: they would thicken the horizon line.
        a = np.clip(a - u(1.2), 0, None)
        for sign, strength in ((-1, 1.0), (1, REFLECTION)):
            layer = Image.new("RGBA", (S, S), (0, 0, 0, 0))
            edge = list(zip(px, axis + sign * a))
            ImageDraw.Draw(layer).polygon(
                edge + [(px[-1], axis), (px[0], axis)],
                fill=(255, 255, 255, int(255 * opacity * strength)),
            )
            img.alpha_composite(layer)
    return img


def tile_mask():
    mask = Image.new("L", (S, S), 0)
    ImageDraw.Draw(mask).rounded_rectangle(
        [u(INSET), u(INSET), S - u(INSET), S - u(INSET)], radius=int(u(RADIUS)), fill=255
    )
    return mask


def horizon(size):
    """The horizon line at `size` px: whole pixels, fading out near the edges."""
    scale = size / 256
    thickness = max(1, round(LINE * scale))
    top = round(AXIS * scale - thickness / 2)
    left, right = INSET * scale, size - INSET * scale
    xs = np.arange(size) + 0.5
    # Full in the middle, fading over the outer 14% on each side.
    t = np.clip((xs - left) / (right - left), 0, 1)
    fade = np.clip(np.minimum(t, 1 - t) / 0.14, 0, 1)
    alpha = (fade * 240).astype(np.uint8)
    line = np.zeros((size, size, 4), np.uint8)
    line[top : top + thickness, :, :3] = 255
    line[top : top + thickness, :, 3] = alpha
    return Image.fromarray(line, "RGBA")


def icon(size, art, mask):
    img = art.resize((size, size), Image.LANCZOS)
    img.alpha_composite(horizon(size))
    out = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    out.paste(img, (0, 0), mask.resize((size, size), Image.LANCZOS))
    return out


def main():
    art, mask = artwork(), tile_mask()
    images = {size: icon(size, art, mask) for size in SIZES}
    icon(1024, art, mask).save(HERE / "icon-1024.png")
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
