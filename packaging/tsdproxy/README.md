# Runewatt icon for TSDProxy v3

1. Copy [`icons/local/runewatt.svg`](icons/local/runewatt.svg) into your TSDProxy
   data directory at `icons/local/runewatt.svg`. If you configured `icons.dir`, put
   `local/runewatt.svg` inside that directory instead. The file must be visible to
   the TSDProxy container.
2. Add this to the **Runewatt service's existing labels**, then recreate that app
   container to apply the label:

   ```yaml
   tsdproxy.dash.icon: "local/runewatt.svg"
   ```

TSDProxy serves the file without a proxy restart. No custom image or icon download
service is needed. Keep your existing proxy configuration and routing labels.
This setup requires v3; v2 cannot load these custom files.

The SVG is an unchanged copy of [`web/public/favicon.svg`](../../web/public/favicon.svg). When the app logo
changes, refresh this copy too. It uses explicit colors for light and dark themes.

[TSDProxy custom-icon documentation](https://almeidapaulopt.github.io/tsdproxy/docs/v3/advanced/icons/)
