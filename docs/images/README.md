# Images

| File | Size | Use |
|---|---|---|
| `hero-light.png`, `hero-dark.png` | 2560 × 960 | README banner (switched by `prefers-color-scheme`) |
| `hero-fr-light.png`, `hero-fr-dark.png` | 2560 × 960 | README.fr.md banner |
| `social.png` | 1280 × 640 | GitHub social preview (Settings → General → Social preview) and Open Graph |
| `overview`, `plugins`, `install`, `automation` (`-light.png`, `-dark.png`) | 2880 wide | README screenshots |

Everything here is rebuilt by one script:

```sh
pip install playwright        # drives your installed Chrome or Edge; no browser download needed
(cd web && npm ci)
python docs/images/src/build.py
```

It serves the built web UI with `vite preview`, captures the demo house (`?demo`) in the app's
default themes, Porcelain (light) and Dusk (dark), with the clock pinned to 10:00 AM so every
run gives the same picture. It then lays `src/hero.html` over those captures, once per
language and theme. The banner's text lives in `src/hero.html` (`TEXT`): to add a language,
add an entry there and a line to the `render()` jobs in `build.py`. oxipng shrinks the PNGs
when it's on PATH.

Change the screenshots by editing `capture()` in `build.py`, not by hand, so they stay
reproducible.
