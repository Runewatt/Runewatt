"""Bundle third-party licenses for About. Run after npm ci: python scripts/licenses.py.

--check verifies source fingerprints without downloading dependencies or running Cargo.
Normal dependencies are followed transitively, including optional/platform dependencies.
Build/test-only tools are excluded. Plugin dependencies describe the first-party catalog,
not a claim about which plugins a particular server has installed.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "web/src/generated/licenses.json"


def inputs():
    paths = [ROOT / p for p in ["Cargo.lock", "plugins/Cargo.lock", "web/package-lock.json",
                               "scripts/licenses.py", "web/src/maps/README.md", "packaging/tts/assets.json", "packaging/tts/dependencies.json"]]
    paths += [ROOT / "Cargo.toml", ROOT / "plugins/Cargo.toml", ROOT / "sdk/Cargo.toml"]
    paths += list((ROOT / "crates").glob("*/Cargo.toml"))
    paths += list((ROOT / "plugins").glob("*/Cargo.toml"))
    return {p.relative_to(ROOT).as_posix(): hashlib.sha256(p.read_bytes().replace(b"\r\n", b"\n")).hexdigest()
            for p in sorted(paths)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--offline", action="store_true")
    args = parser.parse_args()
    if args.check:
        if not OUT.exists() or json.loads(OUT.read_text(encoding="utf-8"))["inputs"] != inputs():
            raise SystemExit("License inventory is stale. Run npm ci in web, then python scripts/licenses.py and commit the result.")
        print("Bundled license inventory is current.")
        return

    texts, packages = [], {}

    def license_texts(directory, explicit=None):
        files = [p for p in directory.iterdir() if p.is_file() and
                 p.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE", "OFL"))
                 and p.suffix.lower() not in (".rs", ".js", ".html", ".json")]
        if explicit and (directory / explicit).is_file():
            files.append(directory / explicit)
        ids = []
        for path in sorted(set(files)):
            value = path.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip()
            if not value:
                continue
            if value not in texts:
                texts.append(value)
            ids.append(texts.index(value))
        return sorted(set(ids))

    def add(kind, name, version, license, url, ids):
        key = f"{'npm' if kind == 'web' else 'data' if kind == 'data' else 'crate'}:{name}@{version}"
        if key in packages:
            packages[key]["groups"].append(kind)
        else:
            packages[key] = dict(id=key, name=name, version=version, license=license or "Not declared",
                                 url=url, texts=ids, groups=[kind])

    for workspace, kind in [(ROOT, "server"), (ROOT / "plugins", "plugins")]:
        cmd = ["cargo", "metadata", "--format-version", "1", "--locked", "--all-features"]
        if args.offline:
            cmd.append("--offline")
        meta = json.loads(subprocess.check_output(cmd, cwd=workspace))
        nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
        todo = list(meta["workspace_members"])
        seen = set()
        while todo:
            id = todo.pop()
            if id in seen:
                continue
            seen.add(id)
            # ts-rs is only on in tests (the `ts` feature of the crates that have one); it never ships.
            todo += [d["pkg"] for d in nodes[id]["deps"]
                     if d["name"] != "ts_rs" and any(k["kind"] is None for k in d["dep_kinds"])]
        for p in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
            if p["id"] not in seen or p["source"] is None:
                continue
            add(kind, p["name"], p["version"], p["license"],
                p["repository"] or p["homepage"] or f'https://crates.io/crates/{p["name"]}/{p["version"]}',
                license_texts(Path(p["manifest_path"]).parent, p.get("license_file")))

    lock = json.loads((ROOT / "web/package-lock.json").read_text(encoding="utf-8"))
    for path, entry in sorted(lock["packages"].items()):
        if not path or entry.get("dev"):
            continue
        directory = ROOT / "web" / path
        p = json.loads((directory / "package.json").read_text(encoding="utf-8"))
        if p["version"] != entry["version"]:
            raise SystemExit(f"{path} does not match the lockfile; run npm ci")
        add("web", p["name"], p["version"], p.get("license"),
            f'https://www.npmjs.com/package/{p["name"]}/v/{p["version"]}',
            license_texts(directory, 'DISCLAIMER.md' if p['name'] == 'simple-icons' else None))

    text = "Natural Earth map data is in the public domain. No permission is needed to use Natural Earth.\nSource and terms: https://www.naturalearthdata.com/about/terms-of-use/"
    texts.append(text)
    add("data", "Natural Earth", "5.1.2", "Public domain", "https://www.naturalearthdata.com/about/terms-of-use/", [len(texts)-1])
    text = "The furniture of the 3D floor plan is made from Quaternius' Ultimate House Interior Pack, released under CC0 1.0.\nSource: https://poly.pizza/bundle/Ultimate-House-Interior-Pack-2SXnFbwFzm\nTerms: https://creativecommons.org/publicdomain/zero/1.0/"
    texts.append(text)
    add("data", "Quaternius Ultimate House Interior Pack", "2022-07-11", "CC0-1.0", "https://quaternius.com/", [len(texts)-1])
    tts = ROOT / "packaging/tts"
    dependencies = json.loads((tts / "dependencies.json").read_text())
    for package in dependencies["packages"]:
        ids = []
        for tid in package["texts"]:
            text = dependencies["texts"][tid].replace("\r\n", "\n").strip()
            if text not in texts:
                texts.append(text)
            ids.append(texts.index(text))
        add("server", package["name"], package["version"], package["license"], package["url"], ids)
    lock = json.loads((tts / "assets.json").read_text())
    add("data", "Pocket TTS English model", "english_18m_2026-10", "CC-BY-4.0",
        "https://huggingface.co/kyutai/pocket-tts-without-voice-cloning", [])
    for asset in lock["assets"]:
        if "voice" in asset:
            v = asset["voice"]
            text = f'{v["attribution"]}. {v["license"]}. Voice embeddings by Kyutai. Source and terms: {v["url"]}'
            texts.append(text)
            add("data", "Pocket TTS voice: " + v["id"] + (" (optional noncommercial pack)" if asset.get("noncommercial") else ""),
                "english_18m_2026-10", v["license"], v["url"], [len(texts)-1])
    OUT.parent.mkdir(exist_ok=True)
    OUT.write_text(json.dumps(dict(inputs=inputs(), packages=sorted(packages.values(), key=lambda p: (p["name"].lower(), p["version"])), texts=texts),
                              ensure_ascii=False, separators=(",", ":")) + "\n", encoding="utf-8")
    print(f"Bundled {len(packages)} dependencies, {len(texts)} license texts ({OUT.stat().st_size // 1024} KiB).")


if __name__ == "__main__":
    main()
