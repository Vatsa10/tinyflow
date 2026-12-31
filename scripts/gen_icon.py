#!/usr/bin/env python3
"""Draws the app icon (assets/AppIcon.icns, assets/icon.png): white voice bars on black glass.

The bars are the menu bar glyph rendered by tlottie, so the icon and the app share one shape:
    cargo run --release -p tinyflow-cli -- render glyph 1 30 /tmp/glyph.rgba
    python3 scripts/gen_icon.py /tmp/glyph.rgba 540
"""
import os, sys
from PIL import Image, ImageDraw, ImageFilter

glyph_path, glyph_px = sys.argv[1], int(sys.argv[2])
OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "assets")
S = 1024
# Apple's icon grid: the shape takes 824 of 1024 px, with a continuous-corner radius of about 185
BOX, R = 824, 185
x0 = (S - BOX) // 2

# the body: near-black, a little lighter toward the top, as glass catches light
body = Image.new("RGBA", (S, S), (0, 0, 0, 0))
grad = Image.new("RGBA", (S, S))
gd = ImageDraw.Draw(grad)
for y in range(S):
    t = max(0.0, min(1.0, (y - x0) / BOX))
    v = int(46 - 40 * (t ** 0.8))
    gd.line([(0, y), (S, y)], fill=(v, v, v + 1, 255))
mask = Image.new("L", (S, S), 0)
ImageDraw.Draw(mask).rounded_rectangle([x0, x0, x0 + BOX, x0 + BOX], radius=R, fill=255)
body.paste(grad, (0, 0), mask)

# a soft sheen across the upper half, and a hairline of light around the edge
sheen = Image.new("RGBA", (S, S), (0, 0, 0, 0))
ImageDraw.Draw(sheen).ellipse([x0 - 200, x0 - 520, x0 + BOX + 200, x0 + 330], fill=(255, 255, 255, 26))
sheen = sheen.filter(ImageFilter.GaussianBlur(40))
body.alpha_composite(Image.composite(sheen, Image.new("RGBA", (S, S), (0, 0, 0, 0)), mask))
edge = Image.new("RGBA", (S, S), (0, 0, 0, 0))
ImageDraw.Draw(edge).rounded_rectangle([x0 + 2, x0 + 2, x0 + BOX - 2, x0 + BOX - 2], radius=R - 2, outline=(255, 255, 255, 46), width=4)
body.alpha_composite(edge)

# the bars, white, with a faint glow
alpha = Image.frombytes("RGBA", (glyph_px, glyph_px), open(glyph_path, "rb").read()).getchannel("A")
bars = Image.new("RGBA", (S, S), (0, 0, 0, 0))
off = (S - glyph_px) // 2
bars.paste(Image.new("RGBA", (glyph_px, glyph_px), (255, 255, 255, 255)), (off, off), alpha)
glow = bars.filter(ImageFilter.GaussianBlur(22)).point(lambda v: int(v * 0.35))
body.alpha_composite(glow)
body.alpha_composite(bars)

# a drop shadow under the whole shape, as system icons have
shadow = Image.new("RGBA", (S, S), (0, 0, 0, 0))
ImageDraw.Draw(shadow).rounded_rectangle([x0, x0 + 12, x0 + BOX, x0 + BOX + 12], radius=R, fill=(0, 0, 0, 90))
shadow = shadow.filter(ImageFilter.GaussianBlur(14))
icon = Image.alpha_composite(shadow, body)

icon.save(os.path.join(OUT, "icon.png"))
icon.save(os.path.join(OUT, "AppIcon.icns"), sizes=[(16, 16), (32, 32), (64, 64), (128, 128), (256, 256), (512, 512), (1024, 1024)])
print("wrote assets/icon.png and assets/AppIcon.icns")
