"""Make web/src/dashboards/plan3d/decor.json, the furniture models of the 3D floor plan.

They come from Quaternius' Ultimate House Interior Pack (CC0), which isn't kept here:
https://poly.pizza/bundle/Ultimate-House-Interior-Pack-2SXnFbwFzm, as GLB. Then:

    python -I scripts/decor.py pack.zip

The models it takes are the ones furniture.ts names. Only their shapes are kept: each is fitted
to a box from 0 to 4095 on every side, with its triangles grouped by color, the color there's most
of first. furniture.ts has each one's colors in that order, which this prints, and its real size.
"""
import base64
import json
from pathlib import Path
import re
import struct
import sys
import zipfile

HERE = Path(__file__).resolve().parents[1] / "web/src/dashboards/plan3d"
STEPS = 4095
# Longer from front to back, where ours are longer from side to side.
TURNED = {"bathtub", "rug"}
TYPES = {5121: "B", 5123: "H", 5125: "I", 5126: "f"}
WIDTH = {"SCALAR": 1, "VEC3": 3}


def rotated(q, v):
    x, y, z, w = q
    return [
        (1 - 2 * (y * y + z * z)) * v[0] + 2 * (x * y - z * w) * v[1] + 2 * (x * z + y * w) * v[2],
        2 * (x * y + z * w) * v[0] + (1 - 2 * (x * x + z * z)) * v[1] + 2 * (y * z - x * w) * v[2],
        2 * (x * z - y * w) * v[0] + 2 * (y * z + x * w) * v[1] + (1 - 2 * (x * x + y * y)) * v[2],
    ]


def colors_of(data):
    """The corners of a GLB's triangles, for each of its materials."""
    if data[:4] != b"glTF":
        raise SystemExit("not a GLB file")
    size = struct.unpack_from("<I", data, 12)[0]
    doc, blob = json.loads(data[20:20 + size]), data[20 + size + 8:]
    out = {}

    def values(index):
        a = doc["accessors"][index]
        view = doc["bufferViews"][a["bufferView"]]
        fmt = f"<{WIDTH[a['type']]}{TYPES[a['componentType']]}"
        step = view.get("byteStride", struct.calcsize(fmt))
        start = view.get("byteOffset", 0) + a.get("byteOffset", 0)
        return [struct.unpack_from(fmt, blob, start + i * step) for i in range(a["count"])]

    def walk(index, place):
        node = doc["nodes"][index]
        move, turn, scale = node.get("translation", [0, 0, 0]), node.get("rotation", [0, 0, 0, 1]), node.get("scale", [1, 1, 1])

        def here(v):
            return place([a + b for a, b in zip(rotated(turn, [a * b for a, b in zip(v, scale)]), move)])

        for part in doc["meshes"][node["mesh"]]["primitives"] if "mesh" in node else []:
            corners = [here(v) for v in values(part["attributes"]["POSITION"])]
            order = [i[0] for i in values(part["indices"])] if "indices" in part else range(len(corners))
            name = doc["materials"][part["material"]]["name"].split(".")[0]
            out.setdefault(name, []).extend(corners[i] for i in order)
        for child in node.get("children", []):
            walk(child, here)

    for root in doc["scenes"][doc.get("scene", 0)]["nodes"]:
        walk(root, lambda v: v)
    return out


def area(corners):
    total = 0
    for i in range(0, len(corners), 3):
        a, b, c = corners[i:i + 3]
        u, w = [q - p for p, q in zip(a, b)], [q - p for p, q in zip(a, c)]
        total += sum((u[k - 2] * w[k - 1] - u[k - 1] * w[k - 2]) ** 2 for k in range(3)) ** 0.5
    return total


def packed(numbers):
    return base64.b64encode(struct.pack(f"<{len(numbers)}H", *numbers)).decode()


def main():
    if len(sys.argv) != 2:
        raise SystemExit(__doc__)
    wanted = set(re.findall(r"model: '([\w-]+)'", (HERE / "furniture.ts").read_text(encoding="utf-8")))
    models = {}
    with zipfile.ZipFile(sys.argv[1]) as pack:
        for file in sorted(pack.namelist()):
            name = file.removesuffix(".glb").lower().replace(" ", "-")
            if name not in wanted:
                continue
            colors = colors_of(pack.read(file))
            if name in TURNED:
                colors = {k: [[z, y, -x] for x, y, z in v] for k, v in colors.items()}
            every = [v for corners in colors.values() for v in corners]
            low = [min(v[k] for v in every) for k in range(3)]
            size = [max(v[k] for v in every) - low[k] for k in range(3)]
            seen, parts = {}, []
            for color, corners in sorted(colors.items(), key=lambda c: -area(c[1])):
                order = []
                for i in range(0, len(corners), 3):
                    three = [seen.setdefault(tuple(round((v[k] - low[k]) / size[k] * STEPS) for k in range(3)), len(seen)) for v in corners[i:i + 3]]
                    if len(set(three)) == 3:
                        order += three
                parts.append(packed(order))
                print(f"{name}: {color}")
            models[name] = {"p": packed([n for v in seen for n in v]), "parts": parts}
    if missing := wanted - set(models):
        raise SystemExit(f"not in the pack: {', '.join(sorted(missing))}")
    (HERE / "decor.json").write_text(json.dumps(models, separators=(",", ":")), encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
