# Images

| File | Size | Use |
|---|---|---|
| `hero-light.png`, `hero-dark.png` | 2560 × 960 | README banner (switched by `prefers-color-scheme`) |
| `hero-fr-light.png`, `hero-fr-dark.png` | 2560 × 960 | docs/i18n/README.fr.md banner |
| `social.png` | 1280 × 640 | GitHub social preview (Settings → General → Social preview) and Open Graph |
| `overview`, `plugins`, `install`, `automation`, `energy` (`-light.png`, `-dark.png`) | 2880 wide | README screenshots |
| `phone-light.png`, `phone-dark.png` | 1170 × 2532 | README phone screenshot |
| `icon.png` | 512 × 512 | The app icon, rounded, with transparent corners |
| `avatar.png` | 1024 × 1024 | Square, full-bleed icon for the GitHub org and repo avatars (GitHub rounds the corners) |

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

The icon's source is `src/icon.svg`: the rune R (ᚱ), its whole front one tapering lightning bolt. The
script exports it to the PNGs above and to `web/public/apple-touch-icon.png`; `web/public/favicon.svg`
is a copy of it, and the app's own nav mark (`NavRail.vue`, `PhoneNav.vue`) is the same glyph,
themed, on a 32 grid.

Change the screenshots by editing `capture()` in `build.py`, not by hand, so they stay
reproducible.
