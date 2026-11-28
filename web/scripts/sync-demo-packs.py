#!/usr/bin/env python3
"""Copy the example theme packs (plugins/themes/*) into the demo-mode mock.

The browser demo can't read .rwp files, so it ships the packs' themes, templates and images.
`src/dashboards/demo.test.ts` fails if this copy drifts from the real packs.
"""
import json, os, shutil

here = os.path.dirname(os.path.abspath(__file__))
src = os.path.join(here, "..", "..", "plugins", "themes")
out = os.path.join(here, "..", "src", "dashboards", "demo")
packs = []
for name in ["neon-arcade", "linen"]:
    pkg = os.path.join(src, name, "pkg")
    m = json.load(open(os.path.join(pkg, "runewatt-plugin.json")))
    themes = [json.load(open(os.path.join(pkg, t))) for t in m["themes"]]
    templates = [json.load(open(os.path.join(pkg, t))) for t in m.get("templates", [])]
    images = sorted(f for f in os.listdir(os.path.join(pkg, "assets")) if f != "icon.png")
    for img in images:
        shutil.copy(os.path.join(pkg, "assets", img), os.path.join(out, f"{name}-{img}"))
    packs.append({"id": m["id"], "name": m["name"], "version": m["version"], "description": m["description"],
                  "keywords": m.get("keywords", []), "themes": themes, "templates": templates,
                  "images": [f"assets/{i}" for i in images], "dir": name})
json.dump(packs, open(os.path.join(out, "packs.json"), "w"), indent=1)
print("synced", [p["id"] for p in packs])
