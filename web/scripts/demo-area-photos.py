"""Draw the demo's area photos: soft, painted-looking rooms, made from shapes here.

Writes web/src/ha/demo-photos/<area>.jpg. Run after changing a scene:
    python web/scripts/demo-area-photos.py
Needs Pillow and NumPy. The output is deterministic (fixed noise seed).
"""
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

W, H = 960, 640
S = 2  # drawn at twice the size, then shrunk, for smooth edges
OUT = Path(__file__).resolve().parents[1] / 'src/ha/demo-photos'


def rgb(h):
    h = h.lstrip('#')
    return tuple(int(h[i:i + 2], 16) for i in (0, 2, 4))


def canvas(color):
    return Image.new('RGB', (W * S, H * S), rgb(color))


def box(x0, y0, x1, y1):
    return [x0 * S, y0 * S, x1 * S, y1 * S]


def vgrad(img, x0, y0, x1, y1, top, bottom):
    """A vertical gradient in a rectangle."""
    h = max(1, (y1 - y0) * S)
    col = np.linspace(np.array(rgb(top), float), np.array(rgb(bottom), float), h)
    band = np.repeat(col[:, None, :], (x1 - x0) * S, axis=1).astype(np.uint8)
    img.paste(Image.fromarray(band), (x0 * S, y0 * S))


def light(img, cx, cy, radius, strength, tint='#fff6e4'):
    """Warm light falling from a point: brightens towards it."""
    a = np.asarray(img).astype(float)
    yy, xx = np.mgrid[0:a.shape[0], 0:a.shape[1]]
    d = np.sqrt((xx - cx * S) ** 2 + (yy - cy * S) ** 2) / (radius * S)
    k = np.clip(1 - d, 0, 1) ** 2 * strength
    a = a * (1 - k[..., None]) + np.array(rgb(tint), float) * k[..., None]
    return Image.fromarray(a.clip(0, 255).astype(np.uint8))


def finish(img, name):
    img = img.filter(ImageFilter.GaussianBlur(1.2 * S))
    img = img.resize((W, H), Image.LANCZOS)
    a = np.asarray(img).astype(float)
    # A gentle vignette and film grain, so it reads as a photo more than a diagram.
    yy, xx = np.mgrid[0:H, 0:W]
    v = 1 - 0.22 * (((xx - W / 2) / (W / 2)) ** 2 + ((yy - H / 2) / (H / 2)) ** 2) / 2
    a *= v[..., None]
    a += np.random.default_rng(7).normal(0, 3.2, a.shape)
    out = Image.fromarray(a.clip(0, 255).astype(np.uint8))
    OUT.mkdir(parents=True, exist_ok=True)
    out.save(OUT / f'{name}.jpg', quality=80, optimize=True, progressive=True)


def plant(d, x, y, scale=1.0, pot='#d9d2c3'):
    d.rounded_rectangle(box(x - 26 * scale, y - 46 * scale, x + 26 * scale, y), radius=8 * S, fill=rgb(pot))
    leaves = ['#5d6e4f', '#6f805d', '#4f5f43', '#7c8c69']
    for i, (dx, dy, w, h) in enumerate([(-40, -150, 44, 110), (6, -170, 40, 124), (-14, -130, 36, 90), (24, -126, 48, 80), (-56, -110, 50, 70)]):
        dx, dy, w, h = (v * scale for v in (dx, dy, w, h))
        d.ellipse(box(x + dx, y + dy, x + dx + w, y + dy + h), fill=rgb(leaves[i % 4]))


def arch_window(img, d, x0, y0, x1, y1, sky_top='#dfe8ee', sky_bottom='#f4f1e6', frame='#f7f5ee'):
    r = (x1 - x0) // 2
    vgrad(img, x0, y0, x1, y1, sky_top, sky_bottom)
    # Mask the top into an arch by painting the wall color back around it.
    return r


def living_room():
    wall, floor = '#c9cdbb', '#b48d66'
    img = canvas(wall)
    vgrad(img, 0, 0, W, 470, '#d3d6c6', '#bfc4b0')
    vgrad(img, 0, 470, W, H, '#a8825e', '#8c6a4b')
    d = ImageDraw.Draw(img)
    # Floor boards.
    for x in range(-200, W + 200, 90):
        d.line(box(x, 470, x - 60, H), fill=rgb('#9a7655'), width=2 * S)
    d.rectangle(box(0, 462, W, 474), fill=rgb('#e8e4d8'))  # skirting
    # An arched window, left.
    d.rounded_rectangle(box(70, 70, 290, 430), radius=110 * S, fill=rgb('#f4f1e8'))
    sky = Image.new('RGB', ((290 - 84) * S, (430 - 84) * S))
    vgrad(sky, 0, 0, 290 - 84, 430 - 84, '#d7e3ea', '#eef0e6')
    mask = Image.new('L', sky.size, 0)
    ImageDraw.Draw(mask).rounded_rectangle([0, 0, sky.size[0], sky.size[1]], radius=100 * S, fill=255)
    img.paste(sky, (84 * S, 84 * S), mask)
    d.line(box(180, 84, 180, 416), fill=rgb('#f4f1e8'), width=8 * S)
    d.line(box(84, 260, 276, 260), fill=rgb('#f4f1e8'), width=8 * S)
    d.ellipse(box(110, 300, 250, 420), fill=rgb('#9fb08f'))  # a tree beyond
    # A framed print over the sofa.
    d.rectangle(box(520, 120, 720, 270), fill=rgb('#3f4636'))
    d.rectangle(box(532, 132, 708, 258), fill=rgb('#efe9db'))
    d.ellipse(box(570, 160, 670, 240), fill=rgb('#a9b596'))
    # The sofa.
    d.rounded_rectangle(box(410, 330, 900, 470), radius=34 * S, fill=rgb('#e9e3d5'))
    d.rounded_rectangle(box(400, 380, 470, 490), radius=26 * S, fill=rgb('#e2dbcb'))
    d.rounded_rectangle(box(840, 380, 910, 490), radius=26 * S, fill=rgb('#e2dbcb'))
    d.rounded_rectangle(box(460, 400, 860, 470), radius=18 * S, fill=rgb('#f2ede2'))
    d.rounded_rectangle(box(480, 352, 600, 420), radius=20 * S, fill=rgb('#8e9a7a'))
    d.rounded_rectangle(box(700, 352, 820, 420), radius=20 * S, fill=rgb('#c7a982'))
    for lx in (440, 880):
        d.rectangle(box(lx - 6, 488, lx + 6, 506), fill=rgb('#5a4634'))
    # A round side table and a plant.
    d.ellipse(box(300, 420, 380, 440), fill=rgb('#7a5c42'))
    d.rectangle(box(336, 430, 344, 500), fill=rgb('#6a4e38'))
    d.ellipse(box(316, 392, 350, 426), fill=rgb('#e9e4d8'))
    plant(d, 940, 520, 1.1)
    img = light(img, 180, 250, 620, 0.55)
    finish(img, 'living_room')


def kitchen():
    img = canvas('#ece7dc')
    vgrad(img, 0, 0, W, 520, '#f1ede4', '#e3ddd0')
    vgrad(img, 0, 520, W, H, '#b7a58c', '#9c8a72')
    d = ImageDraw.Draw(img)
    # Upper cabinets with open shelf in the middle.
    for x in (40, 200):
        d.rounded_rectangle(box(x, 60, x + 150, 230), radius=4 * S, fill=rgb('#a3ad94'))
        d.rectangle(box(x + 14, 74, x + 136, 216), outline=rgb('#909a82'), width=3 * S)
    for x in (650, 810):
        d.rounded_rectangle(box(x, 60, x + 150, 230), radius=4 * S, fill=rgb('#a3ad94'))
        d.rectangle(box(x + 14, 74, x + 136, 216), outline=rgb('#909a82'), width=3 * S)
    d.rectangle(box(390, 150, 610, 162), fill=rgb('#8a6a4c'))
    for i, c in enumerate(['#f6f3ec', '#d9cdb6', '#f6f3ec', '#b9c2aa']):
        d.rounded_rectangle(box(404 + i * 50, 96, 440 + i * 50, 150), radius=10 * S, fill=rgb(c))
    # Pendant lights.
    for x in (330, 630):
        d.line(box(x, 0, x, 250), fill=rgb('#3d3a33'), width=2 * S)
        d.pieslice(box(x - 50, 240, x + 50, 320), 180, 360, fill=rgb('#3f4636'))
        d.ellipse(box(x - 14, 268, x + 14, 290), fill=rgb('#fff3d6'))
    # Counter and lower cabinets.
    d.rectangle(box(0, 330, W, 350), fill=rgb('#a98563'))
    d.rectangle(box(0, 350, W, 520), fill=rgb('#a3ad94'))
    for x in range(0, W, 160):
        d.rectangle(box(x + 10, 362, x + 150, 508), outline=rgb('#909a82'), width=3 * S)
        d.rounded_rectangle(box(x + 70, 376, x + 90, 382), radius=3 * S, fill=rgb('#b8975e'))
    # A sink window over the counter.
    d.rectangle(box(400, 190, 600, 330), fill=rgb('#f7f4ec'))
    vgrad(img, 412, 202, 588, 322, '#dce6ea', '#f1efe6')
    d.line(box(500, 202, 500, 322), fill=rgb('#f7f4ec'), width=6 * S)
    # A bowl of lemons and a jar on the counter.
    d.chord(box(150, 300, 250, 350), 0, 180, fill=rgb('#efeae0'))
    for cx in (175, 200, 225):
        d.ellipse(box(cx - 14, 296, cx + 14, 322), fill=rgb('#e8cb6a'))
    d.rounded_rectangle(box(760, 270, 800, 332), radius=10 * S, fill=rgb('#d8d2c4'))
    plant(d, 860, 332, 0.6, pot='#f1ede4')
    img = light(img, 500, 260, 560, 0.45)
    finish(img, 'kitchen')


def bedroom():
    img = canvas('#e6ddd0')
    vgrad(img, 0, 0, W, 480, '#ece5da', '#ddd3c4')
    vgrad(img, 0, 480, W, H, '#b9a184', '#a28a6e')
    d = ImageDraw.Draw(img)
    # Board-and-batten wall.
    for x in range(30, W, 80):
        d.rectangle(box(x, 0, x + 6, 470), fill=rgb('#e2d9cb'))
    d.rectangle(box(0, 470, W, 482), fill=rgb('#f0ebe2'))
    # Window with linen curtains, right.
    d.rectangle(box(700, 70, 880, 330), fill=rgb('#f6f2ea'))
    vgrad(img, 712, 82, 868, 318, '#d6e1e8', '#efeee6')
    d.rectangle(box(670, 50, 720, 400), fill=rgb('#f3ede2'))
    d.rectangle(box(860, 50, 910, 400), fill=rgb('#f3ede2'))
    d.line(box(650, 52, 930, 52), fill=rgb('#5a4a3a'), width=4 * S)
    # The bed: headboard, duvet, pillows.
    d.rounded_rectangle(box(150, 190, 590, 420), radius=24 * S, fill=rgb('#7f8a6c'))
    d.rounded_rectangle(box(120, 330, 620, 520), radius=22 * S, fill=rgb('#f4efe6'))
    d.rectangle(box(120, 420, 620, 440), fill=rgb('#e3dccf'))
    d.rounded_rectangle(box(180, 280, 350, 350), radius=22 * S, fill=rgb('#fbf8f2'))
    d.rounded_rectangle(box(390, 280, 560, 350), radius=22 * S, fill=rgb('#fbf8f2'))
    d.rounded_rectangle(box(300, 300, 440, 360), radius=20 * S, fill=rgb('#c7a982'))
    d.rectangle(box(120, 440, 620, 520), fill=rgb('#d6cdbc'))
    # A nightstand and lamp, left.
    d.rounded_rectangle(box(30, 350, 120, 470), radius=6 * S, fill=rgb('#8b6b4e'))
    d.rectangle(box(70, 300, 76, 350), fill=rgb('#3f4636'))
    d.polygon([(48 * S, 300 * S), (98 * S, 300 * S), (88 * S, 250 * S), (58 * S, 250 * S)], fill=rgb('#efe6d4'))
    plant(d, 640, 560, 0.8)
    img = light(img, 790, 200, 640, 0.5)
    img = light(img, 73, 280, 160, 0.35, tint='#ffe7b8')
    finish(img, 'bedroom')


def outside():
    img = canvas('#cfdde3')
    vgrad(img, 0, 0, W, 380, '#bcd1dc', '#eef0e4')
    d = ImageDraw.Draw(img)
    # Rolling hills.
    d.ellipse(box(-300, 300, 700, 700), fill=rgb('#9fae86'))
    d.ellipse(box(300, 320, 1300, 760), fill=rgb('#8b9c74'))
    d.rectangle(box(0, 470, W, H), fill=rgb('#7c8d66'))
    # A white barn in the distance.
    d.rectangle(box(600, 300, 720, 370), fill=rgb('#f2efe6'))
    d.polygon([(590 * S, 300 * S), (660 * S, 250 * S), (730 * S, 300 * S)], fill=rgb('#3f4636'))
    d.rectangle(box(645, 330, 675, 370), fill=rgb('#5a4a3a'))
    # A big tree, left.
    d.rectangle(box(196, 260, 222, 480), fill=rgb('#5a4634'))
    for (x0, y0, x1, y1, c) in [(90, 120, 270, 300, '#5d6e4f'), (160, 90, 340, 270, '#6c7d5a'), (120, 190, 320, 340, '#56663f')]:
        d.ellipse(box(x0, y0, x1, y1), fill=rgb(c))
    # A post-and-rail fence in front.
    for x in range(0, W + 1, 120):
        d.rectangle(box(x - 6, 470, x + 6, 600), fill=rgb('#f1ece2'))
    for y in (500, 550):
        d.rectangle(box(0, y, W, y + 10), fill=rgb('#f1ece2'))
    img = light(img, 820, 80, 700, 0.45, tint='#fff4da')
    finish(img, 'outside')


if __name__ == '__main__':
    living_room()
    kitchen()
    bedroom()
    outside()
    for p in sorted(OUT.glob('*.jpg')):
        print(p.name, p.stat().st_size)
