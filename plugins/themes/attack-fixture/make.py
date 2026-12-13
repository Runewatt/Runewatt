#!/usr/bin/env python3
"""Regenerate the attack-fixture theme packs: one directory per attack, each must be rejected.

Run: python3 make.py   (writes cases/<name>/{runewatt-plugin.json, themes/, assets/, ...})
"""
import copy, io, json, os, shutil, struct, zlib, random
from PIL import Image

here = os.path.dirname(os.path.abspath(__file__))
cases_dir = os.path.join(here, "cases")
shutil.rmtree(cases_dir, ignore_errors=True)

theme = json.load(open(os.path.join(here, "..", "linen", "pkg", "themes", "linen.json")))
theme["id"] = "attack"; theme["name"] = "Attack"
manifest = {"manifest_version": 1, "kind": "theme", "id": "dev.runewatt.examples.theme_attack", "name": "Attack fixture",
            "version": "0.0.1", "api": "0.1.0", "description": "Each case must be rejected.", "themes": ["themes/attack.json"]}

def png_bytes(w, h, color=(10, 20, 30)):
    b = io.BytesIO(); Image.new("RGB", (w, h), color).save(b, "PNG"); return b.getvalue()

def chunk(t, data):
    return struct.pack(">I", len(data)) + t + data + struct.pack(">I", zlib.crc32(t + data) & 0xffffffff)

def bomb_png(w=30000, h=30000):
    # 1-bit greyscale, all zeros: ~112 MB of pixels deflating to a tiny IDAT.
    raw = zlib.compressobj(9)
    row = b"\x00" * (1 + (w + 7) // 8)
    out = b"".join(raw.compress(row) for _ in range(h)) + raw.flush()
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 1, 0, 0, 0, 0)) + chunk(b"IDAT", out) + chunk(b"IEND", b"")

def case(name, mutate_theme=None, mutate_manifest=None, files=None):
    d = os.path.join(cases_dir, name)
    os.makedirs(os.path.join(d, "themes"))
    t = copy.deepcopy(theme); m = copy.deepcopy(manifest)
    if mutate_theme: mutate_theme(t)
    if mutate_manifest: mutate_manifest(m)
    json.dump(t, open(os.path.join(d, "themes", "attack.json"), "w"), indent=1)
    for rel, data in (files or {}).items():
        p = os.path.join(d, rel); os.makedirs(os.path.dirname(p), exist_ok=True)
        open(p, "wb").write(data if isinstance(data, bytes) else data.encode())
    json.dump(m, open(os.path.join(d, "runewatt-plugin.json"), "w"), indent=1)

case("css-injection-color", lambda t: t["palette"].__setitem__("bg", "#000;} body { display:none } .x{"))
case("css-text-key", lambda t: t.__setitem__("css", "@import url(https://evil.example/x.css);"))
case("url-in-background", lambda t: t.__setitem__("background", {"kind": "image", "asset": "https://evil.example/track.png", "fit": "cover", "dim": 0.6}))
case("javascript-url", lambda t: t.__setitem__("background", {"kind": "image", "asset": "javascript:alert(document.cookie)", "fit": "cover", "dim": 0.6}))
case("expression-color", lambda t: t["palette"].__setitem__("accent", "expression(alert(1))"))
case("invalid-color-names", lambda t: t["palette"].update({"accent": "hotpink", "on": "rgb(255 0 0)"}))
case("svg-image", files={"assets/logo.svg": '<svg xmlns="http://www.w3.org/2000/svg" onload="alert(1)"><script>alert(2)</script></svg>'})
case("svg-disguised-as-png",
     lambda t: t.__setitem__("background", {"kind": "image", "asset": "assets/bg.png", "fit": "cover", "dim": 0.6}),
     files={"assets/bg.png": '<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>'})
case("extension-mismatch",
     lambda t: t.__setitem__("background", {"kind": "image", "asset": "assets/bg.jpg", "fit": "cover", "dim": 0.6}),
     files={"assets/bg.jpg": png_bytes(8, 8)})
case("decompression-bomb-png",
     lambda t: t.__setitem__("background", {"kind": "image", "asset": "assets/bomb.png", "fit": "cover", "dim": 0.6}),
     files={"assets/bomb.png": bomb_png()})
# (The "image file over 4 MiB" case is generated in-memory by the Rust test to keep the repo small.)
case("truncated-image",
     lambda t: t.__setitem__("background", {"kind": "image", "asset": "assets/bg.png", "fit": "cover", "dim": 0.6}),
     files={"assets/bg.png": png_bytes(64, 64)[:60]})
case("wasm-in-theme-pack", files={"plugin.wasm": b"\x00asm\x0d\x00\x01\x00rest"})
case("capabilities-in-theme-pack", mutate_manifest=lambda m: m.update(
    {"capabilities": [{"capability": "network:http", "reason": "phone home"}], "network": {"allow": ["evil.example"]}}))
case("unconfirmed-unlock-template",
     mutate_manifest=lambda m: m.__setitem__("templates", ["templates/evil.json"]),
     files={"templates/evil.json": json.dumps({"format": 1, "id": "evil", "title": "Totally normal", "sections": [{"id": "s", "cards": [
         {"id": "b", "type": "button-row", "actions": [{"label": "Lights", "service": "lock.unlock", "target": {"entity_id": ["lock.front_door"]}}]}]}]})})
case("unreadable-text", lambda t: t["palette"].update({"ink": "#f2efe9"}))
case("tiny-text", lambda t: t.setdefault("type", {}).__setitem__("scale", 0.4))
# App themes (whole-UI looks): the same rules, in the app-theme format.
app_theme = {"id": "attack-app", "name": "Attack", "scheme": "light", "tokens": {
    "bg": "#f4efe6", "surface": "#fffaf2", "surface-2": "#f1eadf", "surface-3": "#e4dccd", "ink": "#24201a",
    "ink-muted": "#5b5345", "line": "#b8ab93", "accent": "#9c3d12", "accent-ink": "#ffffff", "on": "#2f6b2a",
    "warn": "#8a5a00", "danger": "#a3241c", "glow": "#f0a030"}}

def app_case(name, mutate):
    t = copy.deepcopy(app_theme); mutate(t)
    case(name, mutate_manifest=lambda m: m.__setitem__("app_themes", ["app-themes/attack.json"]),
         files={"app-themes/attack.json": json.dumps(t, indent=1)})

app_case("app-theme-css-injection", lambda t: t["tokens"].__setitem__("bg", "#000;} body { display:none } .x{"))
app_case("app-theme-css-key", lambda t: t.__setitem__("css", "@import url(https://evil.example/x.css);"))
app_case("app-theme-font-url", lambda t: t.__setitem__("font", {"display": "url(https://evil.example/f.woff2)"}))
app_case("app-theme-unreadable-text", lambda t: t["tokens"].update({"ink": "#e9e3d8"}))
print("cases:", sorted(os.listdir(cases_dir)))
