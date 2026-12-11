# Device icons

Runewatt bundles its icon catalogs with the web app. The picker searches each pack by name
and upstream keywords, and uses a virtual grid with the full scroll extent reserved.
Saved icons use stable namespaced IDs, such as `mdi:printer`, `si:hp`, or `lucide:smartphone`.
The installed app caches the packs for offline use; there are no runtime CDN requests.

## Sources and licenses

| Pack | Pinned package | License | Bundled icons |
| --- | --- | --- | --- |
| Material Design | `@mdi/svg` 7.4.47 | Apache-2.0 | 7,447 |
| Simple Icons | `simple-icons` 16.40.0 | CC0 collection; see disclaimer | 3,263 |
| Lucide | `lucide-static` 1.89.0 | ISC, with MIT Feather attribution | 2,154 |

Simple Icons' [disclaimer](https://github.com/simple-icons/simple-icons/blob/16.40.0/DISCLAIMER.md)
explains that the collection license does not grant trademark rights or override an icon's
upstream license. The generator excludes every entry whose metadata declares terms other
than CC0. Missing individual license metadata is not a guarantee of unrestricted brand
rights. Brand marks are provided to identify products; no endorsement is implied.
The upstream disclaimer and both new packs' license texts are included in Settings › About.

`python scripts/icons.py` generates path-only catalogs from the pinned npm packages after
`npm ci` in `web`. Lucide primitives are converted to SVG paths; icons with mixed fill styles
are omitted rather than rendered inaccurately. CI's `--check` catches stale generated files.
Only icons named by app code ship in the initial bundle; the rest load on demand.
`python scripts/licenses.py` refreshes the About inventory.

Custom imports keep their own namespace. `mdi`, `rune`, `si`, and `lucide` are reserved.
