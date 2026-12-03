"""Fetch checksum-pinned Pocket TTS inputs at build time. No runtime downloads."""
import argparse
import hashlib
import json
from pathlib import Path
import urllib.request


def prepare(out, noncommercial=False):
    root = Path(__file__).parent
    lock = json.loads((root / 'assets.json').read_text())
    out.mkdir(parents=True, exist_ok=True)
    voices = []
    for asset in lock['assets']:
        if asset.get('noncommercial') and not noncommercial:
            continue
        dest = out / asset['file']
        dest.parent.mkdir(parents=True, exist_ok=True)
        if not dest.exists() or hashlib.sha256(dest.read_bytes()).hexdigest() != asset['sha256']:
            with urllib.request.urlopen(asset['url'], timeout=120) as response:
                data = response.read()
            if hashlib.sha256(data).hexdigest() != asset['sha256']:
                raise ValueError(f"Checksum mismatch: {asset['file']}")
            dest.write_bytes(data)
        if 'voice' in asset:
            voices.append(asset['voice'])
    import shutil
    shutil.copyfile(root / 'dependencies.json', out / 'DEPENDENCY-LICENSES.json')
    shutil.copyfile(root / 'NOTICE.txt', out / 'NOTICE.txt')
    (out / 'voices.json').write_text(json.dumps(voices, indent=2) + '\n')
    # Paths are relative to the helper's working directory, including in native archives.
    config = (out / 'upstream-model.yaml').read_text()
    import re
    config = re.sub(r'^weights_path:.*$', 'weights_path: model.safetensors', config, flags=re.M)
    config = re.sub(r'^weights_path_without_voice_cloning:.*\n', '', config, flags=re.M)
    config = re.sub(r'tokenizer_path:.*', 'tokenizer_path: tokenizer.model', config)
    if 'hf://' in config or 'https://' in config:
        raise ValueError('Model config still references remote assets')
    (out / 'model.yaml').write_text(config)
    return voices


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--noncommercial', action='store_true')
    args = parser.parse_args()
    prepare(args.out, args.noncommercial)
