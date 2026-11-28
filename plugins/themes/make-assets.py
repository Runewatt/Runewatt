#!/usr/bin/env python3
"""Regenerate the example theme packs' images (procedural, no third-party art)."""
import math, os
from PIL import Image, ImageDraw, ImageFilter

here = os.path.dirname(os.path.abspath(__file__))

def skyline(path, w=1600, h=1000):
    img = Image.new("RGB", (w, h))
    px = img.load()
    horizon = int(h * 0.62)
    top, mid, low = (18, 8, 42), (94, 22, 120), (255, 92, 168)
    for y in range(horizon):
        t = y / horizon
        if t < 0.6:
            k = t / 0.6; c = tuple(int(top[i] + (mid[i] - top[i]) * k) for i in range(3))
        else:
            k = (t - 0.6) / 0.4; c = tuple(int(mid[i] + (low[i] - mid[i]) * k) for i in range(3))
        for x in range(w):
            px[x, y] = c
    d = ImageDraw.Draw(img)
    # Sun with scanline cut-outs.
    cx, cy, r = w // 2, horizon - 40, 230
    sun = Image.new("L", (w, h), 0)
    ImageDraw.Draw(sun).ellipse((cx - r, cy - r, cx + r, cy + r), fill=255)
    sd = ImageDraw.Draw(sun)
    for i in range(9):
        y0 = cy + 10 + i * 24
        sd.rectangle((0, y0, w, y0 + 4 + i), fill=0)
    sun_col = Image.new("RGB", (w, h))
    sp = sun_col.load()
    for y in range(cy - r, cy + r):
        t = (y - (cy - r)) / (2 * r)
        c = (255, int(214 - 120 * t), int(90 + 60 * t))
        for x in range(cx - r, cx + r):
            sp[x, y] = c
    img.paste(sun_col, (0, 0), sun)
    # Floor.
    d.rectangle((0, horizon, w, h), fill=(16, 6, 34))
    grid = (0, 229, 255)
    for i in range(-30, 31):
        x_far = cx + i * 18
        x_near = cx + i * 160
        d.line((x_far, horizon, x_near, h), fill=grid, width=2)
    y, step = horizon, 6
    while y < h:
        d.line((0, int(y), w, int(y)), fill=grid, width=2)
        step *= 1.28
        y += step
    glow = img.filter(ImageFilter.GaussianBlur(6))
    img = Image.blend(img, glow, 0.35)
    # Mountains.
    d = ImageDraw.Draw(img)
    pts = [(0, horizon)]
    for x in range(0, w + 80, 80):
        pts.append((x, horizon - 60 - int(70 * abs(math.sin(x * 0.011)) + 40 * abs(math.sin(x * 0.037)))))
    pts.append((w, horizon))
    d.polygon(pts, fill=(36, 10, 64))
    img.save(path, "JPEG", quality=88)

def icon_arcade(path):
    img = Image.new("RGBA", (128, 128), (18, 8, 42, 255))
    d = ImageDraw.Draw(img)
    d.rounded_rectangle((6, 6, 122, 122), 26, outline=(255, 79, 216, 255), width=6)
    d.ellipse((34, 26, 94, 86), fill=(255, 170, 110, 255))
    for i in range(4):
        d.rectangle((30, 58 + i * 8, 98, 60 + i * 8 + i), fill=(18, 8, 42, 255))
    d.line((14, 100, 114, 100), fill=(0, 229, 255, 255), width=4)
    img.save(path)

def icon_linen(path):
    img = Image.new("RGBA", (128, 128), (246, 243, 238, 255))
    d = ImageDraw.Draw(img)
    d.rounded_rectangle((10, 10, 118, 118), 22, outline=(58, 90, 64, 255), width=4)
    for i in range(5):
        y = 34 + i * 14
        d.line((30, y, 98 - (i % 2) * 22, y), fill=(35, 32, 27, 255), width=4)
    img.save(path)

skyline(os.path.join(here, "neon-arcade/pkg/assets/skyline.jpg"))
icon_arcade(os.path.join(here, "neon-arcade/pkg/assets/icon.png"))
icon_linen(os.path.join(here, "linen/pkg/assets/icon.png"))
print("assets written")
