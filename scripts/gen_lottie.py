#!/usr/bin/env python3
"""Generates the Lottie animations TinyFlow renders with tlottie (assets/*.json).

level.json  The overlay's voice bars. Its timeline is the microphone level rather than time: frame 0 is silence,
            frame 60 full volume. Every bar has its own ripple along that axis, so as the level moves with the
            voice the bars move against each other instead of rising as one block.
busy.json   The same bars as a travelling wave, a seamless 1 s loop shown while the last words are recognized.
glyph.json  The menu bar icon: frame 0 idle, frame 10 recording.
"""
import json, math, os

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "assets")
LINEAR_IN, LINEAR_OUT = {"x": [1, 1], "y": [1, 1]}, {"x": [0, 0], "y": [0, 0]}


def static(v):
    return {"a": 0, "k": v}


def animated(frames):
    """frames: [(t, [w, h])] -> linear keyframes."""
    k = [{"t": t, "s": v, "i": LINEAR_IN, "o": LINEAR_OUT} for t, v in frames[:-1]]
    k.append({"t": frames[-1][0], "s": frames[-1][1]})
    return {"a": 1, "k": k}


def bar(name, cx, cy, width, size, color, opacity=100):
    return {
        "ty": "gr", "nm": name,
        "it": [
            {"ty": "rc", "nm": "r", "d": 1, "p": static([cx, cy]), "s": size, "r": static(width / 2)},
            {"ty": "fl", "nm": "f", "c": static(color + [1]), "o": static(opacity), "r": 1},
            {"ty": "tr", "p": static([0, 0]), "a": static([0, 0]), "s": static([100, 100]), "r": static(0), "o": static(100)},
        ],
    }


def comp(name, w, h, frames, shapes, fr=60):
    transform = {"o": static(100), "r": static(0), "p": static([0, 0, 0]), "a": static([0, 0, 0]), "s": static([100, 100, 100])}
    layer = {"ddd": 0, "ind": 1, "ty": 4, "nm": name, "sr": 1, "ks": transform, "ao": 0, "shapes": shapes, "ip": 0, "op": frames, "st": 0, "bm": 0}
    return {"v": "5.7.4", "fr": fr, "ip": 0, "op": frames, "w": w, "h": h, "nm": name, "ddd": 0, "assets": [], "layers": [layer]}


W, H, N, BAR_W, GAP = 48, 28, 7, 3.2, 3.0
WHITE = [1, 1, 1]
# Monochrome: the bars are white on dark glass; the outer ones are a little fainter so the row reads as one shape
# with depth rather than seven equal sticks.
ALPHA = [58, 76, 90, 100, 90, 76, 58]
X0 = (W - (N * BAR_W + (N - 1) * GAP)) / 2 + BAR_W / 2
# how tall each bar gets at full volume: highest in the middle, like a voice print
PEAK = [0.42, 0.68, 0.88, 1.0, 0.84, 0.62, 0.40]


def level():
    shapes = []
    for i in range(N):
        frames = []
        for t in range(0, 61, 2):
            lv = t / 60
            # the bar's own ripple along the level axis: a different wavelength and phase per bar, and it fades in
            # with the level so silence is a calm row of dots
            ripple = 0.72 + 0.28 * math.sin(2 * math.pi * (lv * (2.3 + 0.9 * ((i * 3) % N)) + i * 0.37))
            h = BAR_W + (H - 4 - BAR_W) * PEAK[i] * (lv ** 0.8) * (ripple if 0 < t < 60 else 0.86)
            frames.append((t, [BAR_W, round(h, 3)]))
        shapes.append(bar(f"bar{i}", round(X0 + i * (BAR_W + GAP), 3), H / 2, BAR_W, animated(frames), WHITE, ALPHA[i]))
    return comp("level", W, H, 61, shapes)


def busy():
    shapes = []
    for i in range(N):
        frames = []
        for t in range(0, 61, 3):
            wave = 0.5 + 0.5 * math.sin(2 * math.pi * (t / 60 - i / N))
            frames.append((t, [BAR_W, round(BAR_W + 9.0 * wave ** 1.5, 3)]))
        shapes.append(bar(f"bar{i}", round(X0 + i * (BAR_W + GAP), 3), H / 2, BAR_W, animated(frames), WHITE, ALPHA[i]))
    return comp("busy", W, H, 60, shapes)


def glyph():
    # 18 x 18 pt template image: five bars; they stand taller while recording
    idle, rec = [5, 9, 13, 8, 4], [8, 13, 16, 12, 7]
    bw, gap = 2.0, 1.4
    x0 = (18 - (5 * bw + 4 * gap)) / 2 + bw / 2
    shapes = [bar(f"bar{i}", round(x0 + i * (bw + gap), 3), 9, bw, animated([(0, [bw, idle[i]]), (10, [bw, rec[i]])]), [0, 0, 0]) for i in range(5)]
    return comp("glyph", 18, 18, 11, shapes)


for name, c in [("level", level()), ("busy", busy()), ("glyph", glyph())]:
    path = os.path.join(OUT, name + ".json")
    with open(path, "w") as f:
        json.dump(c, f, separators=(",", ":"))
    print(f"{name}.json: {os.path.getsize(path)} bytes, {c['op']} frames")
