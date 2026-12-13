#!/usr/bin/env python3
"""Copy the official theme packs (plugins/themes/*) into the demo-mode mock.

The browser demo can't read .rwp files, so it ships the packs' themes, app themes, templates,
images and fonts. `src/dashboards/editor.test.ts` fails if this copy drifts from the real packs.
"""
import hashlib, json, os, shutil

here = os.path.dirname(os.path.abspath(__file__))
src = os.path.join(here, "..", "..", "plugins", "themes")
out = os.path.join(here, "..", "src", "dashboards", "demo")
packs = []
# The dashboard-theme examples first, then the app-theme packs by name.
for name in sorted(os.listdir(src), key=lambda n: (n not in ("neon-arcade", "linen"), n != "neon-arcade", n)):
    pkg = os.path.join(src, name, "pkg")
    if name == "attack-fixture" or not os.path.isfile(os.path.join(pkg, "runewatt-plugin.json")):
        continue
    m = json.load(open(os.path.join(pkg, "runewatt-plugin.json"), encoding="utf-8"))
    themes = [json.load(open(os.path.join(pkg, t), encoding="utf-8")) for t in m.get("themes", [])]
    app_themes = [json.load(open(os.path.join(pkg, t), encoding="utf-8")) for t in m.get("app_themes", [])]
    templates = [json.load(open(os.path.join(pkg, t), encoding="utf-8")) for t in m.get("templates", [])]
    images = sorted(f for f in os.listdir(os.path.join(pkg, "assets")) if f != "icon.png")
    for img in images:
        shutil.copy(os.path.join(pkg, "assets", img), os.path.join(out, f"{name}-{img}"))
    fonts = []
    for fam in m.get("fonts", []):
        for f in fam["files"]:
            data = open(os.path.join(pkg, f["path"]), "rb").read()
            file = f"{name}-{os.path.basename(f['path'])}"
            open(os.path.join(out, file), "wb").write(data)
            w = f.get("weight", 400)
            fonts.append({"family": fam["family"], "weight": " ".join(map(str, w)) if isinstance(w, list) else str(w),
                          "style": f.get("style", "normal"), "font_id": hashlib.sha256(data).hexdigest(), "file": file})
    packs.append({"id": m["id"], "name": m["name"], "version": m["version"], "description": m["description"],
                  "keywords": m.get("keywords", []), "themes": themes, "app_themes": app_themes, "templates": templates,
                  "images": [f"assets/{i}" for i in images], "fonts": fonts, "dir": name})
json.dump(packs, open(os.path.join(out, "packs.json"), "w", encoding="utf-8", newline="\n"), indent=1)
print("synced", [p["id"] for p in packs])
