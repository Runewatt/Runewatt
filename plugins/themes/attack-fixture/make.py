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
# Theme text (a brand, a subtitle, a headline mark) is plain, visible text, and the mark's
# color must read on the page; a template's title_mark is plain text too.
app_case("app-theme-text-bidi-brand", lambda t: t.__setitem__("text", {"brand": "\u202enimdA"}))
app_case("app-theme-text-faint-mark", lambda t: (t["tokens"].__setitem__("glow", "#ece4d6"), t.__setitem__("text", {"mark": "glow"})))
case("dashboard-theme-text-faint-mark", lambda t: (t["palette"].__setitem__("glow", t["palette"]["bg"]), t.__setitem__("text", {"mark": "glow"})))
case("template-title-mark-hidden",
     mutate_manifest=lambda m: m.__setitem__("templates", ["templates/evil.json"]),
     files={"templates/evil.json": json.dumps({"format": 1, "id": "evil", "title": "Totally normal", "sections": [{"id": "s", "cards": [
         {"id": "c", "type": "clock"}]}], "title_mark": "\u2066Totally"})})
# Fonts (fonts/*.woff2, declared in the manifest with a license): only plain WOFF2, only declared
# files, only plain family names, and an app theme may only use its pack's families.
def woff2_bytes(n=2000, magic=b"wOF2"):
    b = bytearray(n); b[:4] = magic; b[4:8] = struct.pack(">I", 0x10000); b[8:12] = struct.pack(">I", n)
    b[12:14] = struct.pack(">H", 12); b[16:20] = struct.pack(">I", n * 2); b[20:24] = struct.pack(">I", n - 100)
    return bytes(b)

OFL = "SIL Open Font License, Version 1.1 (stand-in text for the fixture)\n"
def font_case(name, family="Panel Sans", license="OFL-1.1", path="fonts/panel.woff2", data=None, extra=None, face="Panel Sans", slot="display"):
    t = copy.deepcopy(app_theme); t["font"] = {"display": "wide", "faces": {slot: face}}
    fonts = [{"family": family, "license": license, "license_file": "fonts/ofl.txt", "files": [{"path": path, "weight": 400}]}]
    files = {"app-themes/attack.json": json.dumps(t, indent=1), "fonts/ofl.txt": OFL, path: data if data is not None else woff2_bytes()}
    files.update(extra or {})
    case(name, mutate_manifest=lambda m: m.update({"app_themes": ["app-themes/attack.json"], "fonts": fonts}), files=files)

font_case("font-truetype-not-woff2", data=b"\x00\x01\x00\x00" + woff2_bytes()[4:])
font_case("font-woff2-with-trailing-payload", data=woff2_bytes() + b"<script>alert(1)</script>")
font_case("font-undeclared-file", extra={"fonts/extra.woff2": woff2_bytes()})
font_case("font-family-css-injection", family="X'; } body { display:none } .x{", face="X'; } body { display:none } .x{")
font_case("font-outside-fonts-dir", path="assets/panel.woff2")
font_case("font-unknown-license", license="LicenseRef-Proprietary")
font_case("app-theme-undeclared-face", face="Ghost Sans")
# The mono face (eyebrows, captions, code tags) is a pack face like the others.
font_case("app-theme-undeclared-mono-face", face="Ghost Mono", slot="mono")
# A dashboard theme names its pack's fonts in type.faces, under the same rules.
def dashboard_face_case(name, face, slot="display"):
    fonts = [{"family": "Panel Sans", "license": "OFL-1.1", "license_file": "fonts/ofl.txt", "files": [{"path": "fonts/panel.woff2", "weight": 400}]}]
    case(name, lambda t: t.setdefault("type", {}).__setitem__("faces", {slot: face}),
         mutate_manifest=lambda m: m.__setitem__("fonts", fonts), files={"fonts/ofl.txt": OFL, "fonts/panel.woff2": woff2_bytes()})

dashboard_face_case("dashboard-theme-undeclared-face", "Ghost Sans")
dashboard_face_case("dashboard-theme-face-css-injection", "X'; } body { display:none } .x{")
dashboard_face_case("dashboard-theme-undeclared-mono-face", "Ghost Mono", slot="mono")
dashboard_face_case("dashboard-theme-mono-face-css-injection", "X'; } body { display:none } .x{", slot="mono")
print("cases:", sorted(os.listdir(cases_dir)))
