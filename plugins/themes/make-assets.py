#!/usr/bin/env python3
"""Regenerate the example theme packs' images (procedural, no third-party art)."""
import json, math, os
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

def icon_app_theme(path, theme):
    """A swatch icon for an app-theme pack: a card in the theme's own colors over its backdrop."""
    k = {n: tuple(int(v.lstrip("#")[i:i + 2], 16) for i in (0, 2, 4)) + (255,) for n, v in theme["tokens"].items()}
    img = Image.new("RGBA", (128, 128), k["bg"])
    d = ImageDraw.Draw(img)
    colors = [tuple(int(c.lstrip("#")[i:i + 2], 16) for i in (0, 2, 4)) + (255,) for c in theme.get("backdrop", {}).get("colors", [])]
    for i, c in enumerate(colors[:4]):
        d.rectangle((0, 92 + i * 9, 128, 100 + i * 9), fill=c)
    r = min(18, int(theme.get("radius", {}).get("l", 12)))
    d.rounded_rectangle((14, 14, 114, 96), r, fill=k["surface"], outline=k["line"], width=3)
    d.rectangle((26, 28, 84, 36), fill=k["ink"])
    d.rectangle((26, 44, 70, 49), fill=k["ink-muted"])
    d.rounded_rectangle((26, 62, 66, 80), min(r, 9), fill=k["accent"])
    for i, n in enumerate(["on", "notice", "glow"]):
        c = k.get(n, k["accent"])
        d.ellipse((76 + i * 11, 66, 84 + i * 11, 74), fill=c)
    img.save(path)

def plaster(path, side=256, seed=7):
    """A faint, seamless plaster texture: warm gray at a few percent alpha, so it darkens a light
    page and lifts a dark one by about the same small amount (theme_pack.rs checks ink over it)."""
    import random
    rnd = random.Random(seed)
    alpha = [[0.0] * side for _ in range(side)]
    # Soft clouds: wrapped random grids, smoothly scaled up, several octaves.
    for cells, weight in ((4, 0.45), (8, 0.3), (16, 0.17), (32, 0.08)):
        grid = Image.new("L", (cells, cells))
        grid.putdata([rnd.randrange(256) for _ in range(cells * cells)])
        tiled = Image.new("L", (cells * 3, cells * 3))
        for ty in range(3):
            for tx in range(3):
                tiled.paste(grid, (tx * cells, ty * cells))
        big = tiled.resize((side * 3, side * 3), Image.BICUBIC).crop((side, side, side * 2, side * 2))
        bp = big.load()
        for y in range(side):
            row = alpha[y]
            for x in range(side):
                row[x] += bp[x, y] / 255.0 * weight
    img = Image.new("RGBA", (side, side))
    px = img.load()
    for y in range(side):
        for x in range(side):
            a = 0.015 + 0.065 * max(0.0, alpha[y][x] - 0.3) + rnd.random() * 0.02
            px[x, y] = (128, 122, 108, int(a * 255))
    img.save(path, optimize=True)

def icon_shipboard(path):
    """A console frame: a rounded elbow of flat blocks turning into a bar, pills on black."""
    s = 4
    peach, amber, lavender, blue, rose = (255, 188, 128), (255, 158, 89), (194, 162, 231), (154, 174, 232), (223, 155, 185)
    img = Image.new("RGB", (128 * s, 128 * s), (0, 0, 0))
    d = ImageDraw.Draw(img)
    box = lambda x0, y0, x1, y1: tuple(v * s for v in (x0, y0, x1, y1))
    # The elbow: a cap with a wide rounded corner turning into the bar, with a rounded inner corner.
    d.rounded_rectangle(box(8, 8, 74, 44), 26 * s, fill=peach, corners=(True, False, False, False))
    d.rounded_rectangle(box(40, 22, 96, 60), 10 * s, fill=(0, 0, 0), corners=(True, False, False, False))
    d.rectangle(box(78, 8, 100, 22), fill=lavender)
    d.rounded_rectangle(box(104, 8, 120, 22), 7 * s, fill=amber)
    # The column of blocks, ending in a rounded foot.
    for i, c in enumerate([lavender, blue, rose]):
        d.rectangle(box(8, 48 + i * 18, 40, 62 + i * 18), fill=c)
    d.rounded_rectangle(box(8, 102, 40, 120), 14 * s, fill=amber, corners=(False, False, False, True))
    # Pills on the page.
    d.rounded_rectangle(box(52, 56, 120, 72), 8 * s, fill=blue)
    d.rounded_rectangle(box(52, 80, 104, 96), 8 * s, fill=peach)
    d.rounded_rectangle(box(52, 108, 120, 114), 3 * s, fill=lavender)
    img.resize((128, 128), Image.LANCZOS).save(path)

def deck_plan(path, w=1600, h=900):
    """A deck plan in the console's pastels on black: a hull outline, rooms in flat blocks, one corridor."""
    s = 2
    peach, amber, lavender, blue, rose, mint = (255, 188, 128), (255, 158, 89), (194, 162, 231), (154, 174, 232), (223, 155, 185), (163, 212, 188)
    grid, dim = (23, 20, 31), (58, 50, 71)
    img = Image.new("RGB", (w * s, h * s), (0, 0, 0))
    d = ImageDraw.Draw(img)
    P = lambda *v: tuple(int(x * s) for x in v)
    for x in range(0, w, 40):
        d.line(P(x, 0, x, h), fill=grid, width=s)
    for y in range(0, h, 40):
        d.line(P(0, y, w, y), fill=grid, width=s)
    # The hull: square at the stern (left), tapering to a rounded bow (right).
    top, bot, mid = 180, 720, 450
    hull = [(160, top), (1180, top), (1440, 330), (1480, mid), (1440, 570), (1180, bot), (160, bot), (120, 640), (120, 260)]
    d.polygon([P(*q) for q in hull], fill=(12, 11, 18))
    d.line([P(*q) for q in hull + hull[:1]], fill=blue, width=6 * s, joint="curve")
    # Engines at the stern.
    for y0 in (230, 610):
        d.rounded_rectangle(P(40, y0 - 40, 116, y0 + 40), 18 * s, fill=amber)
    # The corridor down the middle, with a rounded end before the bow.
    d.rounded_rectangle(P(170, mid - 26, 1300, mid + 26), 26 * s, fill=(36, 31, 46))
    # Rooms above and below the corridor: (x0, x1, color or None for an outlined room).
    rooms = [(170, 380, lavender), (390, 560, None), (570, 820, peach), (830, 990, None), (1000, 1160, blue)]
    for i, (x0, x1, c) in enumerate(rooms):
        for y0, y1 in ((top + 20, mid - 40), (mid + 40, bot - 20)):
            fill = c if (y0 < mid) == (i % 2 == 0) else None
            box = P(x0, y0, x1, y1)
            if fill:
                d.rounded_rectangle(box, 10 * s, fill=fill)
            else:
                d.rounded_rectangle(box, 10 * s, outline=lavender if c is None else dim, width=4 * s)
            # A door onto the corridor.
            cx = (x0 + x1) // 2
            dy = y1 if y0 < mid else y0
            d.rounded_rectangle(P(cx - 22, dy - 6, cx + 22, dy + 6), 6 * s, fill=rose)
    # The bridge in the bow: a rounded block with a ring of consoles.
    d.ellipse(P(1220, mid - 110, 1440, mid + 110), outline=amber, width=6 * s)
    d.ellipse(P(1290, mid - 40, 1370, mid + 40), fill=peach)
    for k in range(8):
        a = k * math.pi / 4
        cx, cy = 1330 + 82 * math.cos(a), mid + 82 * math.sin(a)
        d.ellipse(P(cx - 9, cy - 9, cx + 9, cy + 9), fill=mint)
    # A few lit fittings in the rooms.
    for x, y, c in ((260, 260, amber), (700, 640, lavender), (1080, 260, mint), (470, 640, peach), (900, 260, rose)):
        d.ellipse(P(x - 12, y - 12, x + 12, y + 12), fill=c)
    img.resize((w, h), Image.LANCZOS).save(path, "WEBP", quality=90, method=6)

# Packs whose icon shows a theme other than the first by file name.
ICON_THEME = {"farmhouse-modern": "farmhouse-modern.json"}
# Packs with an icon of their own rather than a swatch of their theme.
OWN_ICON = {"shipboard": icon_shipboard}

def app_theme_icons():
    for name in sorted(os.listdir(here)):
        folder = os.path.join(here, name, "pkg", "app-themes")
        if name in OWN_ICON:
            OWN_ICON[name](os.path.join(here, name, "pkg", "assets", "icon.png"))
        elif os.path.isdir(folder):
            first = ICON_THEME.get(name) or sorted(os.listdir(folder))[0]
            theme = json.load(open(os.path.join(folder, first), encoding="utf-8"))
            icon_app_theme(os.path.join(here, name, "pkg", "assets", "icon.png"), theme)

def main():
    skyline(os.path.join(here, "neon-arcade/pkg/assets/skyline.jpg"))
    icon_arcade(os.path.join(here, "neon-arcade/pkg/assets/icon.png"))
    icon_linen(os.path.join(here, "linen/pkg/assets/icon.png"))
    plaster(os.path.join(here, "farmhouse-modern/pkg/assets/plaster.png"))
    deck_plan(os.path.join(here, "shipboard/pkg/assets/deck-plan.webp"))
    app_theme_icons()
    print("assets written")

if __name__ == "__main__":
    main()
