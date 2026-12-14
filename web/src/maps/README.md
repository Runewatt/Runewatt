# Bundled offline map data

Natural Earth 5.1.2, public-domain 1:110 million country boundaries and populated places.
Source: https://github.com/nvkelso/natural-earth-vector/tree/v5.1.2/geojson
License: https://www.naturalearthdata.com/about/terms-of-use/

- `countries.json`: `ne_110m_admin_0_countries.geojson`, geometry unchanged; properties reduced to NAME as name.
  Original SHA-256: `6866c877d39cba9c357620878839b336d569f8c662d3cfab4cb1dbe2d39c977f`
- `cities.json`: `ne_110m_populated_places.geojson`, reduced to NAME, ADM0NAME and point coordinates.
  Original SHA-256: `a86028b083182b68c7620fc6e1a8a47ee547cb9cd2fb62ccbb78bea786440899`

Both files are committed and bundled by Vite with the lazy-loaded location picker.
Builds and runtime never download this data. Updates are deliberate repository changes.
This dataset is a coarse world overview with selected major cities, not street/address data.
The picker shows it when online maps are off (Settings › Local network › Maps and places), in
the demo, and when street tiles don't load. Street tiles and address search come from
OpenStreetMap through the Runewatt server (docs/api.md, "Maps and places").
Country boundaries reflect the upstream dataset and do not imply political endorsement.
